use serde_json::{Value, json};
use std::time::{Duration, Instant};
use agent_workspace::{Harness, Request};

fn req(project: &Value, chat: &str, expected: i64, action: Value) -> Request {
    serde_json::from_value(json!({"id":uuid::Uuid::new_v4().to_string(),"project":project,"chat":chat,"branch":format!("b-{chat}"),"expected":expected,"action":action})).unwrap()
}

#[test]
fn once_only_operations_reject_scope_confusion_and_replay_in_order() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(dir.path())?;
    assert!(Harness::open(dir.path()).is_err());
    let start = h.snapshot()?;
    let p = &start["projects"][0]["id"];
    let a = req(p, "one", 0, json!({"kind":"send","text":"Alpha"}));
    let r = h.apply(a.clone())?;
    let mut changed = a.clone();
    changed.chat = "other".into();
    assert!(h.apply(changed).is_err());
    let mut stale = a;
    stale.id = "late".into();
    assert!(h.apply(stale.clone()).is_err());
    stale.expected = 1;
    stale.branch = "other".into();
    assert!(h.apply(stale).is_err());
    h.apply(req(p, "two", 0, json!({"kind":"send","text":"Beta"})))?;
    assert!(
        h.apply(req(
            p,
            "two",
            1,
            json!({"kind":"control","command":"cancel","run":r["run"]})
        ))
        .is_err()
    );
    assert!(
        h.apply(req(p, "two", 1, json!({"kind":"archive","archived":true})))
            .is_err()
    );
    let update = h.replay(start["seq"].as_i64().unwrap())?;
    let events = update["events"].as_array().unwrap();
    for pair in events.windows(2) {
        assert_eq!(pair[1]["seq"], pair[0]["seq"].as_i64().unwrap() + 1);
    }
    assert_eq!(h.snapshot()?["runs"].as_array().unwrap().len(), 2);
    assert!(
        h.replay(update["seq"].as_i64().unwrap())?["changes"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    Ok(())
}

#[test]
fn drafts_survive_clear_and_archives_restore_original_history() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(dir.path())?;
    let p = &h.snapshot()?["projects"][0]["id"];
    for cid in ["one", "two"] {
        let r = h.apply(req(p, cid, 0, json!({"kind":"send","text":"Original"})))?;
        h.apply(req(
            p,
            cid,
            1,
            json!({"kind":"control","command":"cancel","run":r["run"]}),
        ))?;
    }
    for (stamp, text) in [(24, "Unsent"), (20, "older")] {
        h.apply(req(
            p,
            "one",
            1,
            json!({"kind":"draft","text":text,"selection":[1,3],"stamp":stamp,"attachments":[]}),
        ))?;
    }
    h.apply(req(p, "one", 1, json!({"kind":"clearInactive"})))?;
    let state = h.snapshot()?;
    assert_eq!(state["drafts"][0]["text"], "Unsent");
    assert_eq!(state["chats"][0]["archived"], false);
    assert_eq!(state["chats"][1]["archived"], true);
    h.apply(req(p, "two", 1, json!({"kind":"archive","archived":false})))?;
    let fork = h.apply(req(
        p,
        "two",
        1,
        json!({"kind":"fork","message":state["messages"][1]["id"],"include":true}),
    ))?;
    let state = h.snapshot()?;
    assert_ne!(fork["branch"], "b-two");
    assert_eq!(state["messages"][2]["text"], "Original");
    assert_eq!(state["chats"][1]["archived"], false);
    Ok(())
}

#[test]
#[ignore = "requires a signed-in Codex at Astra Medium and writes only a new disposable CLI session"]
fn real_chat_survives_process_restart() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut tid = Value::Null;
    for (i, prompt) in [
        "Use no tools. Remember the label REED-728 and reply only OK.",
        "Use no tools. Repeat the label exactly.",
    ]
    .iter()
    .enumerate()
    {
        let h = Harness::open(dir.path())?;
        let p = &h.snapshot()?["projects"][0]["id"];
        let r = h.apply(req(
            p,
            "real",
            i as i64,
            json!({"kind":"send","text":prompt}),
        ))?;
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            h.tick()?;
            let snap = h.snapshot()?;
            let run = snap["runs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["id"] == r["run"])
                .unwrap();
            if run["status"] == "completed" {
                let a = &snap["attempts"][i];
                assert!(a["thread"].is_string());
                if i == 0 {
                    tid = a["thread"].clone();
                } else {
                    assert_eq!(a["thread"], tid);
                    assert!(
                        snap["messages"][3]["text"]
                            .as_str()
                            .unwrap()
                            .contains("REED-728")
                    );
                }
                println!(
                    "Turn {i} actual usage {} context {} window {}",
                    a["usage"], a["context"], a["window"]
                );
                break;
            }
            assert!(
                run["status"] != "blocked" && Instant::now() < deadline,
                "Failed {run}"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
        h.shutdown()?;
    }
    Ok(())
}

#[test]
#[ignore = "exercises real CLI compaction and recovery on a new, disposable session"]
fn real_continuity_after_corruption_and_restarts() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let mut tid = Value::Null;
    let recall = "No tools. Return corrected tag, restriction, unresolved task and path only.";
    let prompts = [
        "Use no tools. Remember the atlas tag LILAC-22. A correction supersedes it with MOSS-997. Do not rename the atlas. The unresolved task is measure snow. The source path is docs/mountain.md. Reply OK.",
        "/compact",
        recall,
        recall,
        recall,
    ];
    for (i, prompt) in prompts.iter().enumerate() {
        let h = Harness::open(temp.path())?;
        let p = &h.snapshot()?["projects"][0]["id"];
        let receipt = h.apply(req(
            p,
            "continuity",
            i as i64,
            json!({"kind":"send","text":prompt}),
        ))?;
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            h.tick()?;
            let snap = h.snapshot()?;
            let r = snap["runs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == receipt["run"])
                .unwrap();
            assert!(r["status"] != "blocked" && Instant::now() < deadline, "{r}");
            if r["status"] == "completed" {
                let a = &snap["attempts"][i];
                assert!(a["thread"].is_string() && a["checkpoint"].is_string());
                assert!(a["resumeVersion"].is_string());
                assert_eq!(a["runtimeModel"], "gpt-6.3-astra");
                assert_eq!(a["runtimeSelector"], "medium");
                assert_eq!(a["runtimeSandbox"], "read-only");
                assert_eq!(i + 1, snap["attempts"].as_array().unwrap().len());
                if i == 0 || i >= 3 {
                    assert_ne!(tid, a["thread"]);
                    assert_eq!(a["reconstructed"], true);
                    tid = a["thread"].clone();
                } else {
                    assert_eq!(tid, a["thread"]);
                    assert_eq!(a["reconstructed"], false);
                }
                if i == 1 {
                    assert_eq!(a["compacted"], true);
                    assert_eq!(a["continuityValid"], true);
                }
                if i >= 2 {
                    let answer = a["text"].as_str().unwrap().to_lowercase();
                    assert!(
                        ["moss-997", "rename", "snow", "docs/mountain.md"]
                            .iter()
                            .all(|w| answer.contains(w))
                            && !answer.contains("lilac"),
                        "{answer}"
                    );
                }
                println!(
                    "Step {i}, thread {tid}, PID {}, reconstructed {}, context {}, compactions {}",
                    a["pid"], a["reconstructed"], a["context"], a["compactions"]
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        h.shutdown()?;
        drop(h);
        if i == 2 {
            let db = rusqlite::Connection::open(temp.path().join("workspace.sqlite"))?;
            db.execute("UPDATE records SET body=json_set(body,'$.packet.objective','CORRUPTED') WHERE collection='packets'",[])?;
        }
        if i == 3 {
            // Change only this fixture's recorded session boundary. Never edit
            // an actual CLI transcript to simulate a newer turn.
            let db = rusqlite::Connection::open(temp.path().join("workspace.sqlite"))?;
            let n = db.execute("UPDATE records SET body=json_set(body,'$.resumeVersion',?1) WHERE collection='attempts' AND json_extract(body,'$.thread')=?2",["0".repeat(64),tid.as_str().unwrap().to_owned()])?;
            assert_eq!(n, 1);
        }
    }
    Ok(())
}
