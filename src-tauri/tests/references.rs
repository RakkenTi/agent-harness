use serde_json::{Value, json};
use std::{fs, path::Path};
use agent_workspace::{Harness, Request};

fn request(p: &Value, c: &str, a: Value) -> Request {
    serde_json::from_value(json!({"id":uuid::Uuid::new_v4(),"project":p,"chat":c,"branch":format!("branch-{c}"),"expected":0,"action":a})).unwrap()
}
fn add(h: &Harness, p: &Value, path: &Path) -> anyhow::Result<Value> {
    Ok(h.apply(request(
        p,
        "local",
        json!({"kind":"addProject","root":path}),
    ))?["project"]
        .clone())
}

#[test]
fn onboard_index_preview_isolate_and_link_explicitly() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let repo = temp.path().join("example game");
    fs::create_dir_all(repo.join("docs"))?;
    fs::write(
        repo.join("docs/page.md"),
        "# Scope\nNever collect this API_KEY=hidden-word\ninclude me\nfourth\n",
    )?;
    fs::write(repo.join("src.gd"), "func respawn():\n    pass\n")?;
    fs::write(repo.join(".env"), "SOME_SECRET=value")?;
    let h = Harness::open(&temp.path().join("profile"))?;
    let home = &h.snapshot()?["projects"][0]["id"];
    let other = add(&h, home, &repo)?;
    assert_ne!(other, *home);
    assert_eq!(h.snapshot()?["projects"][1]["trusted"], false);
    assert_eq!(other, add(&h, home, &repo)?);
    let project = other.as_str().unwrap();
    h.index(project)?;
    assert_eq!(h.children(project, "", 0, 1)?[0]["id"], "docs");
    assert_eq!(h.children(project, "", 1, 1)?[0]["id"], "src.gd");
    assert_eq!(
        h.children(project, "docs", 0, 100)?[0]["id"],
        "docs/page.md"
    );
    assert!(h.children(project, "../profile", 0, 100).is_err());
    assert!(
        h.search(project, "respawn", 50)?
            .to_string()
            .contains("src.gd")
    );
    assert!(!h.search(project, "", 50)?.to_string().contains(".env"));
    let file = json!({"type":"file","id":"docs/page.md","range":"2-3"});
    let preview = h.preview(project, &file, "")?;
    assert!(preview["preview"].as_str().unwrap().contains("include me"));
    assert!(
        !preview.to_string().contains("hidden-word") && !preview.to_string().contains("fourth")
    );
    for name in [
        "../profile/workspace.sqlite",
        "docs/../../secret",
        ".env",
        "C:/Windows/system.ini",
        "docs/page.md:other",
    ] {
        assert!(
            h.preview(project, &json!({"type":"file","id":name}), "")
                .is_err(),
            "{name}"
        );
    }
    h.apply(request(
        &other,
        "remote",
        json!({"kind":"send","text":"Special requirement for this project"}),
    ))?;
    let reference = json!({"type":"session","id":"remote"});
    let local = home.as_str().unwrap();
    assert!(h.preview(local, &reference, "").is_err());
    h.apply(request(
        home,
        "local",
        json!({"kind":"link","target":other,"enabled":true}),
    ))?;
    assert!(
        h.preview(local, &reference, "")?["preview"]
            .as_str()
            .unwrap()
            .contains("Special requirement")
    );
    h.apply(request(
        home,
        "local",
        json!({"kind":"link","target":other,"enabled":false}),
    ))?;
    assert!(
        h.apply(request(
            home,
            "local",
            json!({"kind":"send","text":"use context","attachments":[reference]})
        ))
        .is_err()
    );
    fs::remove_file(repo.join("src.gd"))?;
    h.index(project)?;
    assert_eq!(h.search(project, "respawn", 50)?, json!([]));
    Ok(())
}

#[test]
fn edit_and_retry_are_atomic_and_preserve_the_original_draft() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(&dir.path().join("profile"))?;
    let p = h.snapshot()?["projects"][0]["id"].clone();
    let send=h.apply(request(&p,"original",json!({"kind":"send","text":"Compare the colors 🎨","options":{"astra":"persistent","access":"read"}})))?;
    let id = h.snapshot()?["messages"][0]["id"].clone();
    let at = |action: Value| {
        let mut r = request(&p, "original", action);
        r.expected = 1;
        r
    };
    let retry = at(json!({"kind":"replayMessage","message":id,"edit":false,"restore":false}));
    assert!(h.apply(retry.clone()).is_err());
    assert_eq!(h.snapshot()?["chats"].as_array().unwrap().len(), 1);
    h.apply(at(
        json!({"kind":"control","run":send["run"],"command":"cancel"}),
    ))?;
    h.apply(at(json!({"kind":"draft","text":"Unsent original","selection":[0,4],"attachments":[],"stamp":21})))?;
    let edit = h.apply(at(
        json!({"kind":"replayMessage","message":id,"edit":true,"restore":false}),
    ))?;
    let replay = h.apply(retry.clone())?;
    assert_eq!(replay, h.apply(retry)?);
    let snap = h.snapshot()?;
    assert_ne!(edit["chat"], replay["chat"]);
    assert_eq!(snap["messages"].as_array().unwrap().len(), 2);
    assert_eq!(snap["messages"][0]["id"], id);
    assert_eq!(snap["messages"][1]["text"], snap["messages"][0]["text"]);
    assert_eq!(snap["drafts"][0]["text"], "Unsent original");
    assert_eq!(snap["drafts"][1]["text"], snap["messages"][0]["text"]);
    assert_eq!(
        snap["drafts"][1]["selection"][0],
        "Compare the colors 🎨".encode_utf16().count()
    );
    assert_eq!(snap["runs"][1]["options"]["astra"], "persistent");
    assert_eq!(snap["runs"][1]["retriedMessage"], id);
    Ok(())
}
