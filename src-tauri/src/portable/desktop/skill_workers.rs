use super::*;
use std::{sync::mpsc, time::Duration};

#[test]
fn concurrent_prompts_match_approval_and_record_each_completed_worker() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let profile = tmp.path().join("data");
    let root = tmp.path().join("sample");
    fs::create_dir(&root)?;
    let (path, identity) = runner::folder(&root, &profile)?;
    let mut desk = Desk::open(&profile)?;
    let chat = desk.register(&path, &identity)?;
    let tasks = ["one.txt", "two.txt"]
        .into_iter()
        .map(|path| {
            Ok(edits::Assignment {
                path: path.into(),
                baseline: desk.file(&chat, path)?["baseline"].as_str().unwrap().into(),
                provider: None,
                instruction: "Make a concise example.".into(),
                contains: "example".into(),
                content: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut batch = desk.plan_batch(&chat, tasks)?;
    let project = batch.project.clone();
    let make = |db: &mut Connection, mut v: Value| {
        v["project"] = json!(project);
        v["chat"] = json!(chat);
        library::dispatch(db, &profile, v)
    };
    let item = make(
        &mut desk.db,
        json!({"op":"save","kind":"skill","scope":"project","title":"Style","body":"Prefer sentence case."}),
    )?;
    let enabled = make(
        &mut desk.db,
        json!({"op":"enable","id":item["id"],"digest":item["digest"]}),
    )?;
    let skills = library::packet(&desk.db, &profile, &project, &chat)?;
    desk.begin_recovery(&mut batch, None, vec![None, None], vec![None, None])?;
    let host = Local {
        desk: Mutex::new(desk),
        profile: profile.clone(),
        active: Mutex::new(None),
        progress: Mutex::new(None),
        quitting: AtomicBool::new(false),
    };
    host.track(
        &batch,
        &[Some("First".into()), Some("Second".into())],
        &[None, None],
    );
    assert!(host.status("other", &chat).is_null());
    assert!(host.status(&project, "other").is_null());
    host.phase("old-batch", 0, Phase::Failed);
    assert_eq!(host.status(&project, &chat)[0]["phase"], "waiting");
    let (a, wait_a) = mpsc::channel();
    let (b, wait_b) = mpsc::channel();
    let waits = [Mutex::new(wait_b), Mutex::new(wait_a)];
    let announce = [a, b];
    host.stage_approved(
        &mut batch,
        &AtomicBool::new(false),
        &skills,
        &[],
        |slot, r| {
            assert_eq!(host.status(&project, &chat)[slot]["phase"], "working");
            announce[slot].send(())?;
            waits[slot]
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))?;
            assert!(r.prompt.ends_with(&skills.0));
            assert_eq!(r.prompt.matches("Prefer sentence case.").count(), 1);
            assert_eq!(r.prompt.contains("one.txt"), slot == 0);
            assert_eq!(r.prompt.contains("two.txt"), slot == 1);
            Ok(json!({"content":"example"}).to_string())
        },
    )?;
    let status = host.status(&project, &chat);
    assert_eq!(status[0]["phase"], "saved");
    assert_eq!(status[1]["phase"], "saved");
    assert!(!status.to_string().contains("Prefer sentence case."));
    assert!(!status.to_string().contains("example"));
    assert!(!root.join("one.txt").exists());
    let list = make(&mut host.desk.lock().unwrap().db, json!({"op":"list"}))?;
    let rows = list["receipts"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0]["worker"], rows[1]["worker"]);
    for row in rows {
        assert_eq!(row["entries"][0]["digest"], enabled["digest"]);
    }
    make(
        &mut host.desk.lock().unwrap().db,
        json!({"op":"disable","id":item["id"],"digest":enabled["digest"]}),
    )?;
    assert!(
        host.stage_approved(
            &mut batch,
            &AtomicBool::new(false),
            &skills,
            &[],
            |_, _| panic!("Stale approval")
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn paused_selection_never_becomes_a_default_cli_request() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    let desk = Desk::open(&profile)?;
    let mut settings = crate::providers::settings(&desk.db, json!({"op":"get"}))?;
    settings["policy"]["enabled"] = json!(true);
    let saved = crate::providers::settings(
        &desk.db,
        json!({"op":"save","expected":settings["revision"],"policy":settings["policy"]}),
    )?;
    let choice = Selection {
        revision: saved["revision"].as_i64().unwrap(),
        order: Some(vec![]),
        team: None,
    };
    let host = Arc::new(Local {
        desk: Mutex::new(desk),
        profile,
        active: Mutex::new(None),
        progress: Mutex::new(None),
        quitting: AtomicBool::new(false),
    });
    let mut target = Target::new(&host, "project", "batch", 1, Some(&choice), true)
        .map_err(anyhow::Error::msg)?;
    let stop = Arc::new(AtomicBool::new(false));
    let reason = tauri::async_runtime::block_on(target.preview(&host, "unused", &stop))
        .map_err(anyhow::Error::msg)?;
    assert!(reason.unwrap().contains("Worker 2 held"));
    let request = Request {
        chat: String::new(),
        path: String::new(),
        identity: String::new(),
        revision: 0,
        prompt: String::new(),
        message: String::new(),
        history: 0,
    };
    let err = target
        .execute(
            &host,
            &request,
            None,
            temp.path(),
            &stop,
            &mut Meter::default(),
        )
        .unwrap_err();
    assert!(err.to_string().contains("needs approval"));
    assert_eq!(
        crate::providers::settings(&host.desk.lock().unwrap().db, json!({"op":"get"}))?["recent"],
        json!([])
    );
    Ok(())
}

#[test]
#[ignore = "Requires an isolated desktop test environment with no Codex executable"]
fn missing_cli_pauses_without_dispatch_and_local_replacements_still_work() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    let project = temp.path().join("work");
    fs::create_dir(&project)?;
    assert!(runner::cli(&project).is_none());
    let (path, identity) = runner::folder(&project, &profile)?;
    let mut desk = Desk::open(&profile)?;
    let chat = desk.register(&path, &identity)?;
    let stamp = desk.file(&chat, "a.txt")?["baseline"]
        .as_str()
        .unwrap()
        .to_owned();
    let host = Arc::new(Local {
        desk: Mutex::new(desk),
        profile,
        active: Mutex::new(None),
        progress: Mutex::new(None),
        quitting: AtomicBool::new(false),
    });
    let prepare = |manual: bool| {
        let task = edits::Assignment {
            path: "a.txt".into(),
            baseline: stamp.clone(),
            provider: None,
            instruction: if manual {
                String::new()
            } else {
                "Write a sample.".into()
            },
            contains: "sample".into(),
            content: manual.then(|| "sample".into()),
        };
        tauri::async_runtime::block_on(stage(
            &host,
            &chat,
            vec![task],
            None,
            None,
            None,
            Arc::new(AtomicBool::new(false)),
        ))
    };
    assert!(prepare(false).unwrap_err().contains("Worker 1 held."));
    assert!(host.desk.lock().unwrap().recovery_view(&chat)?.is_null());
    assert!(prepare(true).map_err(anyhow::Error::msg)?);
    let desk = host.desk.lock().unwrap();
    assert_eq!(
        desk.snapshot(Some(&chat), None)?["edits"]["status"],
        "ready"
    );
    assert!(
        crate::providers::settings(&desk.db, json!({"op":"get"}))?["recent"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!project.join("a.txt").exists());
    Ok(())
}
