use super::*;

#[test]
fn desktop_migration_and_recovery_commit_together_after_a_failed_open() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace with spaces");
    let file = root.join("chats.sqlite3");
    let mut desk = Desk::open(&root)?;
    assert!(Desk::open(&root).is_err());
    let chat = desk.register("folder", "identity")?;
    desk.note(&chat, "Keep this note")?;
    let pending = desk.request(&chat, "unfinished")?;
    desk.begin(&pending)?;
    desk.db.execute(
        "INSERT INTO check_sessions(id,chat,started,status,body) VALUES ('test',?,1,'running','{}')",
        [&chat],
    )?;
    // An older desktop lacks the library table. A mismatched message column
    // fails later, after setup and check recovery have both started.
    desk.db.execute_batch(
        "DROP TABLE library_items; ALTER TABLE messages RENAME COLUMN text TO legacy_text;",
    )?;
    drop(desk);
    assert!(Desk::open(&root).is_err());
    {
        let db = Connection::open(&file)?;
        assert!(!db.prepare("SELECT 1 FROM sqlite_schema WHERE name='library_items'")?.exists([])?);
        assert!(db.prepare("SELECT 1 FROM check_sessions WHERE status='running'")?.exists([])?);
        assert!(db.prepare("SELECT 1 FROM messages WHERE role='pending'")?.exists([])?);
        db.execute_batch("ALTER TABLE messages RENAME COLUMN legacy_text TO text;")?;
    }
    for _ in 0..2 {
        let desk = Desk::open(&root)?;
        assert!(desk.db.prepare("SELECT 1 FROM sqlite_schema WHERE name='library_items'")?.exists([])?);
        assert!(desk.db.prepare("SELECT 1 FROM check_sessions WHERE status='interrupted'")?.exists([])?);
        let state = desk.snapshot(Some(&chat), None)?;
        assert_eq!(state["messages"][0]["text"], "Keep this note");
        assert_eq!(state["messages"][2]["role"], "error");
        assert_eq!(state["messages"].as_array().unwrap().len(), 3);
    }
    Ok(())
}

#[test]
fn desktop_rejects_incompatible_profiles_before_reconciling_work() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let mut desk = Desk::open(root)?;
    let chat = desk.register("folder", "identity")?;
    let pending = desk.request(&chat, "unfinished")?;
    desk.begin(&pending)?;
    desk.db.execute_batch("PRAGMA user_version=42;")?;
    drop(desk);
    assert!(Desk::open(root).is_err());
    let db = Connection::open(root.join("chats.sqlite3"))?;
    assert!(db.prepare("SELECT 1 FROM messages WHERE role='pending'")?.exists([])?);
    db.execute_batch(
        "PRAGMA user_version=0; PRAGMA foreign_keys=OFF;
         INSERT INTO messages(chat,role,text,at) VALUES ('missing','note','orphan',0);",
    )?;
    drop(db);
    assert!(Desk::open(root).is_err());
    let db = Connection::open(root.join("chats.sqlite3"))?;
    assert!(db.prepare("SELECT 1 FROM messages WHERE role='pending'")?.exists([])?);
    Ok(())
}

#[cfg(unix)]
#[test]
fn desktop_rejects_shared_lock_database_and_recovery_files() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let original = temp.path().join("untouched");
    fs::write(&original, "keep")?;
    for name in ["desktop.lock", "chats.sqlite3", "chats.sqlite3-journal", "chats.sqlite3-wal", "chats.sqlite3-shm"] {
        let root = temp.path().join(id());
        fs::create_dir(&root)?;
        fs::hard_link(&original, root.join(name))?;
        assert!(Desk::open(&root).is_err());
        assert_eq!(fs::read_to_string(&original)?, "keep");
    }
    Ok(())
}

#[test]
fn local_notes_survive_reopening_without_entering_the_prompt() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut d = Desk::open(dir.path())?;
    let first = d.snapshot(None, None)?["chat"].as_str().unwrap().to_owned();
    d.note(&first, "offline")?;
    assert!(d.request(&first, "read").is_err());
    let a = d.register("project", "id-1")?;
    assert_eq!(a, d.register("project", "id-1")?);
    let b = d.register("project", "replacement")?;
    assert_ne!(a, b);
    d.note(&a, "local only")?;
    d.note(&a, "password = \"do-not-store-this\"")?;
    let r = d.request(&a, "summarize")?;
    assert_eq!(r.path, "project");
    assert_eq!(r.identity, "id-1");
    assert_eq!(r.history, 0);
    let seq = d.begin(&r)?;
    d.finish(seq, Ok("First answer".into()))?;
    assert!(d.finish(seq, Ok("Second answer".into())).is_err());
    let later = d.request(&a, "follow-up")?;
    assert_eq!(later.history, 1);
    assert!(later.prompt.contains("First answer") && !later.prompt.contains("local only"));
    assert!(
        !d.request(&b, "another chat")?
            .prompt
            .contains("First answer")
    );
    assert!(
        !d.snapshot(Some(&a), None)?
            .to_string()
            .contains("do-not-store-this")
    );
    d.begin(&later)?;
    drop(d);
    let d = Desk::open(dir.path())?;
    let state = d.snapshot(Some(&a), None)?;
    assert_eq!(state["messages"][5]["role"], "error");
    assert!(!d.request(&a, "new question")?.prompt.contains("follow-up"));
    assert_eq!(
        d.snapshot(Some(&first), None)?["messages"][0]["text"],
        "offline"
    );
    Ok(())
}

#[test]
fn conversation_bounds_and_stale_confirmation_are_enforced() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut d = Desk::open(dir.path())?;
    let chat = d.register("folder", "trusted")?;
    let pending = d.request(&chat, "first")?;
    for i in 0..42 {
        d.note(&chat, &format!("note {i}"))?;
    }
    assert!(d.begin(&pending).is_err());
    let last = d.snapshot(Some(&chat), None)?;
    assert_eq!(last["messages"][0]["text"], "note 2");
    assert_eq!(last["older"], true);
    let older = d.snapshot(Some(&chat), last["messages"][0]["id"].as_i64())?;
    assert_eq!(older["messages"][1]["text"], "note 1");
    assert_eq!(older["older"], false);
    assert!(d.note(&chat, &"a".repeat(16385)).is_err());
    assert!(d.request("unknown", "read").is_err());
    for i in 0..6 {
        let r = d.request(&chat, &format!("question {i}"))?;
        let seq = d.begin(&r)?;
        d.finish(seq, Ok("answer".into()))?;
    }
    let r = d.request(&chat, "current")?;
    assert_eq!(r.history, 4);
    assert!(r.prompt.contains("question 5") && !r.prompt.contains("question 1"));
    Ok(())
}

#[test]
fn read_only_arguments_and_only_complete_public_answers() {
    assert!(
        ARGS.windows(2)
            .any(|pair| pair == ["--sandbox", "read-only"])
    );
    for flag in [
        "--ignore-user-config",
        "--no-subagents",
        "--no-read-memories",
        "--ephemeral",
    ] {
        assert!(ARGS.contains(&flag));
    }
    assert_eq!(ARGS.last(), Some(&"-"));
    let events = br#"{"type":"item.completed","item":{"type":"reasoning","text":"private"}}
{"type":"item.completed","item":{"type":"agent_message","text":"public"}}
{"type":"turn.completed"}"#;
    assert_eq!(answer(events).unwrap(), "public");
    assert!(
        answer(br#"{"type":"item.completed","item":{"type":"agent_message","text":"partial"}}"#)
            .is_err()
    );
    assert!(
        answer(br#"{"type":"turn.failed","message":"private"}"#)
            .unwrap_err()
            .find("private")
            .is_none()
    );
}

#[test]
fn only_completed_cli_counters_are_attributed_once() {
    let mut meter = Meter::default();
    let reported=br#"{"type":"item.completed","item":{"type":"agent_message","text":"done"}}
{"type":"turn.completed","usage":{"input_tokens":120,"cached_input_tokens":110,"output_tokens":4}}"#;
    assert_eq!(answer_with_usage(reported, &mut meter).unwrap(), "done");
    assert_eq!(meter.total, Some(124));
    assert_eq!(meter.usage.input_tokens, Some(120));
    assert_eq!(meter.usage.output_tokens, Some(4));
    meter.observe(&json!({"usage":{"total_tokens":35}}));
    assert_eq!(meter.total, Some(35));
    meter.observe(&json!({"usage":{"input_tokens":-1,"output_tokens":10}}));
    assert_eq!(meter.total, None);
    meter.observe(&json!({"usage":{"cached_input_tokens":90}}));
    assert_eq!(meter.total, None);
}

#[cfg(unix)]
mod library_flow {
    use super::*;
    use crate::library::portable::{dispatch, packet, recheck, record};
    use std::os::unix::fs::symlink;

    #[test]
    fn prompt_templates_persist_by_scope_and_render_only_reviewed_revisions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = dir.path().join("profile");
        let mut desk = Desk::open(&profile)?;
        let mut register = |name: &str| -> Result<(String, String)> {
            let root = dir.path().join(name);
            fs::create_dir(&root)?;
            let (path, identity) = runner::folder(&root, &profile)?;
            let chat = desk.register(&path, &identity)?;
            let snapshot = desk.snapshot(Some(&chat), None)?;
            Ok((snapshot["project"].as_str().unwrap().to_owned(), chat))
        };
        let (project, chat) = register("sample")?;
        let (other_project, other_chat) = register("another")?;
        let sibling = desk.new_chat(&project, "Sibling")?;
        let action = |desk: &mut Desk, conversation: &str, mut request: Value| {
            request["project"] = json!(project);
            request["chat"] = json!(conversation);
            dispatch(&mut desk.db, &profile, request)
        };
        let save = json!({
            "op":"save", "kind":"prompt", "scope":"project", "title":"Outline",
            "body":"For {{reader}}, explain {{topic}}. Check {{topic}}."
        });
        let saved = action(&mut desk, &chat, save.clone())?;
        assert_eq!(saved["variables"], json!(["reader", "topic"]));
        drop(desk);
        let mut desk = Desk::open(&profile)?;
        let list = json!({"op":"list"});
        assert_eq!(action(&mut desk, &sibling, list.clone())?["items"], json!([saved]));
        assert!(action(&mut desk, &other_chat, list.clone()).is_err());
        let mut request = json!({
            "op":"render", "id":saved["id"], "digest":saved["digest"],
            "values":{"reader":"peers","topic":"{{literal}}"}
        });
        assert_eq!(
            action(&mut desk, &sibling, request.clone())?["text"],
            "For peers, explain {{literal}}. Check {{literal}}."
        );
        let mut other = request.clone();
        other["project"] = json!(other_project);
        other["chat"] = json!(other_chat);
        assert!(dispatch(&mut desk.db, &profile, other).is_err());
        request["values"] = json!({"reader":"peers"});
        assert!(action(&mut desk, &chat, request.clone()).is_err());
        let mut edit = save;
        edit["scope"] = json!("chat");
        edit["body"] = json!("For {{reader}}.");
        edit["id"] = saved["id"].clone();
        edit["digest"] = saved["digest"].clone();
        let revised = action(&mut desk, &chat, edit.clone())?;
        assert!(action(&mut desk, &chat, edit).is_err());
        assert!(action(&mut desk, &chat, request.clone()).is_err());
        request["digest"] = revised["digest"].clone();
        assert_eq!(action(&mut desk, &chat, request.clone())?["text"], "For peers.");
        assert!(action(&mut desk, &sibling, request).is_err());
        assert_eq!(action(&mut desk, &sibling, list.clone())?["items"], json!([]));
        let mut remove = json!({"op":"enable","id":revised["id"],"digest":revised["digest"]});
        assert!(action(&mut desk, &chat, remove.clone()).is_err());
        assert!(packet(&desk.db, &profile, &project, &chat)?.0.is_empty());
        remove["op"] = json!("remove");
        assert!(action(&mut desk, &sibling, remove.clone()).is_err());
        action(&mut desk, &chat, remove)?;
        drop(desk);
        let mut desk = Desk::open(&profile)?;
        assert_eq!(action(&mut desk, &chat, list)?["items"], json!([]));
        Ok(())
    }

    #[test]
    fn skills_follow_reviewed_revisions_and_only_their_conversation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = dir.path().join("profile");
        let folder = dir.path().join("project");
        fs::create_dir(&folder)?;
        let mut d = Desk::open(&profile)?;
        let (path, identity) = runner::folder(&folder, &profile)?;
        let chat = d.register(&path, &identity)?;
        let project = d.snapshot(Some(&chat), None)?["project"]
            .as_str()
            .unwrap()
            .to_owned();
        let other = d.new_chat(&project, "Other")?;
        let action = |d: &mut Desk, mut v: Value| {
            v["project"] = json!(project);
            v["chat"] = json!(chat);
            dispatch(&mut d.db, &profile, v)
        };
        let saved = action(
            &mut d,
            json!({"op":"save","kind":"skill","scope":"chat","title":"Style","body":"Keep this concise."}),
        )?;
        assert_eq!(packet(&d.db, &profile, &project, &chat)?.0, "");
        let enabled = action(
            &mut d,
            json!({"op":"enable","id":saved["id"],"digest":saved["digest"]}),
        )?;
        let approved = packet(&d.db, &profile, &project, &chat)?;
        assert!(approved.0.contains("Keep this concise."));
        assert_eq!(packet(&d.db, &profile, &project, &other)?.0, "");
        assert!(
            !d.request(&chat, "Inspect")?
                .prompt
                .contains("Keep this concise.")
        );
        recheck(&d.db, &profile, &project, &chat, &approved)?;
        record(&d.db, &chat, 1, &approved.1)?;
        drop(d);
        let mut d = Desk::open(&profile)?;
        assert_eq!(packet(&d.db, &profile, &project, &chat)?, approved);
        let list = action(&mut d, json!({"op":"list"}))?;
        assert_eq!(list["receipts"][0]["worker"], 2);
        assert_eq!(
            list["receipts"][0]["entries"][0]["digest"],
            enabled["digest"]
        );
        assert!(
            action(
                &mut d,
                json!({"op":"remove","id":saved["id"],"digest":saved["digest"]})
            )
            .is_err()
        );
        action(
            &mut d,
            json!({"op":"save","kind":"skill","scope":"chat","title":"Style","body":"New revision","id":enabled["id"],"digest":enabled["digest"]}),
        )?;
        assert!(recheck(&d.db, &profile, &project, &chat, &approved).is_err());
        assert_eq!(packet(&d.db, &profile, &project, &chat)?.0, "");
        fs::rename(&folder, dir.path().join("original"))?;
        fs::create_dir(&folder)?;
        assert!(action(&mut d, json!({"op":"list"})).is_err());
        assert!(packet(&d.db, &profile, &project, &chat).is_err());
        Ok(())
    }

    #[test]
    fn project_candidates_are_bounded_pinned_and_never_follow_links() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = dir.path().join("profile");
        let folder = dir.path().join("project");
        let prompts = folder.join(".agents/prompts");
        let skills = folder.join(".agent-harness/skills");
        fs::create_dir_all(&prompts)?;
        fs::create_dir_all(skills.join("Clear"))?;
        fs::write(skills.join("Clear/SKILL.md"), "Choose a short title")?;
        fs::write(prompts.join("Outline.md"), "Outline {{topic}}")?;
        let outside = dir.path().join("untouched.md");
        fs::write(&outside, "Sample")?;
        fs::hard_link(&outside, prompts.join("hard.md"))?;
        symlink(&outside, prompts.join("link.md"))?;
        symlink(skills.join("Clear"), skills.join("Copy"))?;
        fs::write(prompts.join("large.md"), "a".repeat(8193))?;
        let mut d = Desk::open(&profile)?;
        let (path, identity) = runner::folder(&folder, &profile)?;
        let chat = d.register(&path, &identity)?;
        let project = d.snapshot(Some(&chat), None)?["project"].clone();
        let mut run = |mut v: Value| {
            v["project"] = project.clone();
            v["chat"] = json!(chat);
            dispatch(&mut d.db, &profile, v)
        };
        let list = run(json!({"op":"list"}))?;
        assert_eq!(list["skipped"], true);
        let items = list["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let item = items.iter().find(|v| v["kind"] == "prompt").unwrap();
        let render = json!({"op":"render","id":item["id"],"digest":item["digest"],"values":{"topic":"{{name}}"}});
        assert_eq!(run(render.clone())?["text"], "Outline {{name}}");
        fs::write(prompts.join("Outline.md"), "Other")?;
        assert!(run(render).is_err());
        for i in 0..5 {
            let item = run(
                json!({"op":"save","scope":"project","kind":"skill","title":format!("skill{i}"),"body":"Prefer small steps."}),
            )?;
            assert_eq!(
                run(json!({"op":"enable","id":item["id"],"digest":item["digest"]})).is_ok(),
                i < 4
            );
        }
        assert_eq!(
            run(json!({"op":"list"}))?["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["shared"] == 1)
                .count(),
            4
        );
        Ok(())
    }
}
