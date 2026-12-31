use super::*;

struct Fixture {
    _tmp: tempfile::TempDir,
    desk: Desk,
    root: std::path::PathBuf,
    profile: std::path::PathBuf,
    project: String,
    chat: String,
}
impl Fixture {
    fn new() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let profile = tmp.path().join("profile");
        let root = tmp.path().join("work");
        fs::create_dir(&root)?;
        let (name, identity) = runner::folder(&root, &profile)?;
        let mut desk = Desk::open(&profile)?;
        let chat = desk.register(&name, &identity)?;
        let project = desk.snapshot(Some(&chat), None)?["project"]
            .as_str()
            .unwrap()
            .to_owned();
        Ok(Self {
            _tmp: tmp,
            desk,
            root,
            profile,
            project,
            chat,
        })
    }
    fn prepare(&self, kind: Kind, paths: &[&str]) -> Result<Session> {
        self.desk.prepare_check(
            &self.profile,
            Check {
                project: self.project.clone(),
                chat: self.chat.clone(),
                kind,
                paths: paths.iter().map(|s| (*s).to_owned()).collect(),
            },
        )
    }
    fn run(&self, kind: Kind, paths: &[&str]) -> Result<Value> {
        let mut s = self.prepare(kind, paths)?;
        s.begin(&self.desk.db, &self.profile)?;
        s.run(&AtomicBool::new(false), |s, state| {
            s.save(&self.desk.db, state)
        })?;
        Ok(self.history()?["sessions"][0].clone())
    }
    fn history(&self) -> Result<Value> {
        self.desk
            .check_history(&self.profile, &self.project, &self.chat)
    }
}

#[test]
fn local_checks_diagnose_selected_text_and_json_without_storing_or_changing_source() -> Result<()> {
    let f = Fixture::new()?;
    let body = "Unstored content \n<<<<<<< HEAD\r\nend";
    fs::write(f.root.join("notes.md"), body)?;
    let result = f.run(Kind::Text, &["notes.md"])?;
    assert_eq!(result["status"], "issues");
    let issue = result["results"][0]["issue"].as_str().unwrap();
    assert!(
        issue.contains("line 2")
            && issue.contains("Trailing")
            && issue.contains("Mixed")
            && issue.contains("final newline")
    );
    assert_eq!(result["results"][0]["digest"].as_str().unwrap().len(), 64);
    assert_eq!(fs::read_to_string(f.root.join("notes.md"))?, body);
    fs::write(f.root.join("batch.jsonl"), "{}\n{Unstored broken line}")?;
    fs::write(f.root.join("ok.json"), "{}")?;
    let result = f.run(Kind::Json, &["batch.jsonl", "ok.json"])?;
    assert!(
        result["results"][0]["issue"]
            .as_str()
            .unwrap()
            .contains("line 2")
    );
    assert!(result["results"][1]["issue"].is_null());
    assert!(!f.history()?.to_string().contains("Unstored"));
    assert!(
        !f.desk
            .request(&f.chat, "Question")?
            .prompt
            .contains("notes.md")
    );
    Ok(())
}

#[test]
fn local_checks_reject_arbitrary_commands_unsafe_inputs_and_folder_swaps() -> Result<()> {
    let f = Fixture::new()?;
    assert!(
        serde_json::from_value::<Check>(
            json!({"project":"id","chat":"chat","kind":"text","paths":["ok"],"command":"anything"})
        )
        .is_err()
    );
    assert!(serde_json::from_str::<Kind>(r#""shell""#).is_err());
    for path in [
        "../other",
        ".env",
        "path/.git/config",
        "nested//file",
        "/absolute",
        "a\nb",
    ] {
        assert!(f.prepare(Kind::Text, &[path]).is_err());
    }
    assert!(f.prepare(Kind::Python, &["sample.txt"]).is_err());
    assert!(f.prepare(Kind::Text, &["abc"; 9]).is_err());
    assert!(f.prepare(Kind::Text, &["a", "A"]).is_err());
    let other = f._tmp.path().join("outside");
    fs::write(&other, "Other file")?;
    std::os::unix::fs::symlink(&other, f.root.join("link"))?;
    fs::hard_link(&other, f.root.join("hard"))?;
    fs::write(f.root.join("big"), "x".repeat(16385))?;
    fs::write(f.root.join("private.txt"), "password = 'two word fixture'")?;
    let output = f.run(Kind::Text, &["link", "hard", "big", "private.txt"])?;
    assert_eq!(output["status"], "issues");
    assert!(
        output["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["issue"].is_string() && r["digest"].is_null())
    );
    assert!(!output.to_string().contains("two word fixture"));
    let s = f.prepare(Kind::Text, &["file"])?;
    fs::rename(&f.root, f._tmp.path().join("previous"))?;
    fs::create_dir(&f.root)?;
    assert!(s.begin(&f.desk.db, &f.profile).is_err());
    assert!(f.history().is_err());
    Ok(())
}

#[test]
fn local_checks_stop_preserves_partial_results_and_crash_history_is_scoped_and_bounded()
-> Result<()> {
    let mut f = Fixture::new()?;
    fs::write(f.root.join("a"), "a\n")?;
    fs::write(f.root.join("b"), "b\n")?;
    let mut s = f.prepare(Kind::Text, &["a", "b"])?;
    s.begin(&f.desk.db, &f.profile)?;
    let other = f.desk.new_chat(&f.project, "Another chat")?;
    assert!(!f.desk.active_check(&f.project, &other, &s.key)?);
    assert!(f.desk.active_check(&f.project, &f.chat, &s.key)?);
    let stop = AtomicBool::new(false);
    s.run(&stop, |s, state| {
        s.save(&f.desk.db, state)?;
        stop.store(true, Ordering::Release);
        Ok(())
    })?;
    assert_eq!(f.history()?["sessions"][0]["status"], "stopped");
    assert_eq!(
        f.history()?["sessions"][0]["results"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(!f.desk.active_check(&f.project, &f.chat, &s.key)?);
    f.prepare(Kind::Text, &["a"])?
        .begin(&f.desk.db, &f.profile)?;
    drop(f.desk);
    f.desk = Desk::open(&f.profile)?;
    assert_eq!(f.history()?["sessions"][0]["status"], "interrupted");
    assert_eq!(
        f.desk.check_history(&f.profile, &f.project, &other)?["sessions"],
        json!([])
    );
    for _ in 0..KEEP {
        assert_eq!(f.run(Kind::Text, &["a"])?["status"], "passed");
    }
    assert_eq!(
        f.history()?["sessions"].as_array().unwrap().len(),
        KEEP as usize
    );
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "Requires an unprivileged Linux account and system Python 3"]
fn local_checks_system_python_compiles_without_running_or_importing_project_code() -> Result<()> {
    let f = Fixture::new()?;
    fs::write(
        f.root.join("syntax.py"),
        "import project_only\nraise RuntimeError('never executed')\n",
    )?;
    fs::write(f.root.join("broken.py"), "# line one\nif :\n  pass\n")?;
    let output = f.run(Kind::Python, &["syntax.py", "broken.py"])?;
    assert!(output["results"][0]["issue"].is_null(), "{output}");
    assert!(
        output["results"][1]["issue"]
            .as_str()
            .unwrap()
            .contains("line 2"),
        "{output}"
    );
    assert!(!output.to_string().contains("never executed"));
    assert!(!f.root.join("__pycache__").exists());
    Ok(())
}
