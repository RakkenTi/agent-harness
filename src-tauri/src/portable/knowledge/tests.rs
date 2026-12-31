use super::*;
use crate::portable::Desk;
use std::{fs, os::unix::fs::symlink, path::PathBuf};

struct Fixture {
    _root: tempfile::TempDir,
    desk: Desk,
    profile: PathBuf,
    root: PathBuf,
    project: String,
    chat: String,
}
impl Fixture {
    fn new() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let profile = tmp.path().join("profile");
        let root = tmp.path().join("project");
        fs::create_dir(&root)?;
        let mut desk = Desk::open(&profile)?;
        let (name, identity) = runner::folder(&root, &profile)?;
        let chat = desk.register(&name, &identity)?;
        let project = desk.snapshot(Some(&chat), None)?["project"]
            .as_str()
            .unwrap()
            .to_owned();
        Ok(Self {
            _root: tmp,
            desk,
            profile,
            root,
            project,
            chat,
        })
    }
    fn run(&mut self, mut args: Value) -> Result<Value> {
        args["project"] = json!(self.project);
        args["chat"] = json!(self.chat);
        dispatch(
            &mut self.desk.db,
            &self.profile,
            serde_json::from_value(args)?,
        )
    }
    fn refresh(&mut self) -> Result<Value> {
        self.run(json!({"op":"refresh"}))
    }
}
fn entry(data: &Value, name: &str) -> Value {
    data["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|it| it["source"] == name)
        .unwrap()
        .clone()
}
fn action(op: &str, item: &Value) -> Value {
    json!({"op":op,"id":item["id"],"digest":item["digest"],"pinned":true,"title":"Owner","body":"Local correction"})
}

#[test]
fn selective_refresh_retains_local_edits_and_checks_digest_before_mutation() -> Result<()> {
    let mut f = Fixture::new()?;
    let readme = f.root.join("README.md");
    fs::write(&readme, "\nAlpha")?;
    fs::write(f.root.join("AGENTS.md"), "Run tests.")?;
    let data = f.refresh()?;
    let before = entry(&data, "README.md");
    assert_eq!(before["line"], 2);
    fs::write(&readme, "\nBravo")?;
    assert!(f.run(action("pin", &before)).is_err());
    let after = f.refresh()?;
    assert_eq!(entry(&data, "AGENTS.md"), entry(&after, "AGENTS.md"));
    let changed = entry(&after, "README.md");
    assert_eq!(changed["revision"], 2);
    let edited = f.run(action("save", &changed))?;
    assert_eq!(entry(&edited, "README.md")["pinned"], true);
    fs::write(&readme, "Third")?;
    let saved = entry(&f.refresh()?, "README.md");
    assert_eq!(saved["body"], "Local correction");
    assert_eq!(saved["freshness"], "changed");
    assert_eq!(saved["latest"], "Third");
    let restored = entry(&f.run(action("restore", &saved))?, "README.md");
    assert_eq!(restored["body"], "Third");
    assert_eq!(restored["pinned"], true);
    f.run(action("remove", &restored))?;
    assert!(!f.refresh()?.to_string().contains("Third"));
    fs::write(&readme, "Fourth")?;
    assert_eq!(entry(&f.refresh()?, "README.md")["body"], "Fourth");
    Ok(())
}

#[test]
fn private_notes_survive_restart_without_chat_context_or_cross_project_access() -> Result<()> {
    let mut f = Fixture::new()?;
    let data =
        f.run(json!({"op":"save","title":"Fix","body":"Use fixture inputs","pinned":true}))?;
    let item = &data["items"][0];
    assert!(
        !f.desk
            .request(&f.chat, "Question")?
            .prompt
            .contains("fixture inputs")
    );
    let profile = f.profile.clone();
    drop(f.desk);
    f.desk = Desk::open(&profile)?;
    assert_eq!(&f.refresh()?["items"][0], item);
    let second = f.desk.new_chat(&f.project, "Second")?;
    f.chat = second;
    assert_eq!(&f.refresh()?["items"][0], item);
    let other = f._root.path().join("other");
    fs::create_dir(&other)?;
    let (name, identity) = runner::folder(&other, &profile)?;
    let other_chat = f.desk.register(&name, &identity)?;
    let original = f.chat.clone();
    f.chat = other_chat.clone();
    assert!(f.refresh().is_err());
    let first_project = f.project.clone();
    f.project = f.desk.snapshot(Some(&other_chat), None)?["project"]
        .as_str()
        .unwrap()
        .into();
    assert_eq!(f.refresh()?["items"], json!([]));
    assert!(f.run(action("remove", item)).is_err());
    f.project = first_project;
    f.chat = original;
    assert_eq!(f.run(action("remove", item))?["items"], json!([]));
    fs::rename(&f.root, f._root.path().join("previous"))?;
    fs::create_dir(&f.root)?;
    assert!(f.refresh().is_err());
    Ok(())
}

#[test]
fn links_secrets_invalid_files_and_oversize_sources_are_skipped_and_recoverable() -> Result<()> {
    let mut f = Fixture::new()?;
    let external = f._root.path().join("architecture.md");
    fs::write(&external, "Outside project")?;
    symlink(&external, f.root.join("AGENTS.md"))?;
    symlink(f._root.path(), f.root.join("docs"))?;
    fs::hard_link(&external, f.root.join("BUILD.md"))?;
    fs::write(f.root.join("README.md"), "Oversized".repeat(9000))?;
    let secret = "password = \"private-example-value\"";
    fs::write(f.root.join("TESTING.md"), secret)?;
    fs::write(f.root.join("package.json"), "malformed")?;
    let data = f.refresh()?;
    assert_eq!(data["partial"], true);
    assert_eq!(data["items"], json!([]));
    assert!(
        f.run(json!({"op":"save","title":"No","body":secret,"pinned":false}))
            .is_err()
    );
    let readme = f.root.join("README.md");
    fs::write(&readme, "Start here")?;
    let old = entry(&f.refresh()?, "README.md");
    fs::write(&readme, secret)?;
    assert_eq!(
        entry(&f.refresh()?, "README.md")["freshness"],
        "unavailable"
    );
    fs::write(&readme, "Start here")?;
    assert_eq!(entry(&f.refresh()?, "README.md"), old);
    Ok(())
}

#[test]
fn onboarding_exposes_only_safe_manifest_facts_and_selected_chat_records() -> Result<()> {
    let mut f = Fixture::new()?;
    fs::create_dir_all(f.root.join(".agents/skills"))?;
    fs::write(
        f.root.join("package.json"),
        r#"{"scripts":{"test":"never-run","private-task":"omit"},"dependencies":{"internal-name":"private-location"}}"#,
    )?;
    let other = f.desk.new_chat(&f.project, "Another")?;
    f.desk.append(&other, "error", "Do not read another chat")?;
    f.desk.append(&f.chat, "error", "No error body")?;
    for (key, chat) in [("ours", &f.chat), ("theirs", &other)] {
        f.desk.db.execute("INSERT INTO board_cards VALUES(?,?,?)",params![f.project,key,json!({
            "id":key,"project":f.project,"chat":chat,"title":"A decision","version":3,"decision":"approve","status":"complete","draft":"No feedback"
        })])?;
    }
    let data = f.refresh()?;
    assert_eq!(data["skills"], json!([".agents/skills"]));
    assert!(data["tools"]["Node.js"].is_boolean());
    let text = data.to_string();
    assert!(text.contains("include test") && text.contains("Declared dependencies · 1"));
    for forbidden in [
        "never-run",
        "private-task",
        "internal-name",
        "private-location",
        "No feedback",
        "No error body",
        "theirs",
    ] {
        assert!(!text.contains(forbidden));
    }
    assert_eq!(data["history"].as_array().unwrap().len(), 2);
    assert_eq!(data["history"][0]["id"], "ours");
    assert_eq!(data["history"][1]["kind"], "failure");
    Ok(())
}
