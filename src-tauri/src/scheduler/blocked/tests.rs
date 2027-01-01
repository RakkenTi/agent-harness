use super::*;

fn claim(text: &str, mode: &str, access: &str) -> Result<(tempfile::TempDir, Harness, Job)> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(&dir.path().join("workspace"))?;
    let root = dir.path().join("fixture");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("notes.txt"), "fixture")?;
    let p = h.write(|tx| crate::projects::add(tx, root.to_str().unwrap(), h.profile()))?;
    h.set_trust(p.as_str().unwrap(), 1, true)?;
    h.apply(serde_json::from_value(
        json!({"id":"send","project":p,"chat":"chat","branch":"main","expected":0,
        "action":{"kind":"send","text":text,"options":{"mode":mode,"access":access}}}),
    )?)?;
    let j = h
        .write(|tx| queue::claim(tx, 0))?
        .context("Missing worker")?;
    Ok((dir, h, j))
}

#[test]
fn task_lookup_skips_automatic_edit_planning_but_keeps_user_choices() -> Result<()> {
    let mut opts = crate::intent::Options {
        mode: "auto".into(),
        access: "write".into(),
        ..Default::default()
    };
    let inspect = |opts: &crate::intent::Options, text: &str| plan::routing::preview(text, opts, 4);
    let connector = inspect(&opts, "Please show the connector task list.")?;
    assert_eq!(connector["count"], 0);
    assert_eq!(connector["editing"], false);
    assert_eq!(connector["local"], "connector");
    for text in [
        "Fetch the open tasks",
        "Look up the task list",
        "Get my assigned tasks",
        "Pull up my queue",
    ] {
        let result = inspect(&opts, text)?;
        assert_eq!(result["count"], 1, "{text}");
        assert_eq!(result["editing"], false, "{text}");
    }
    assert_eq!(
        inspect(&opts, "Get my assigned tasks and update the file")?["editing"],
        true
    );
    opts.mode = "swarm".into();
    opts.count = 3;
    assert_eq!(inspect(&opts, "Get my assigned tasks")?["count"], 3);
    assert_eq!(inspect(&opts, "Get my assigned tasks")?["editing"], true);
    Ok(())
}

#[test]
fn unavailable_planner_lookup_never_records_a_success_or_enqueues_an_editor() -> Result<()> {
    for (response, kind) in [
        (
            json!({"answer":"BLOCKED: Missing permission to read the task list."}),
            "other",
        ),
        (
            json!({"blocked":{"kind":"authentication","reason":"Sign in to the connector. token=EXAMPLE_PRIVATE_SECRET"}}),
            "authentication",
        ),
        (
            json!({"blocked":{"kind":"connection","reason":"Connection timed out. Try again."},
            "tasks":[{"objective":"Unapproved","paths":["change.txt"]}]}),
            "connection",
        ),
    ] {
        let (_dir, h, job) = claim("Update the task list", "solo", "write")?;
        assert_eq!(job.task["role"], "planner");
        h.finish(
            &job,
            Ok(json!({"text":response.to_string(),"usage":{"total_tokens":321}})),
        )?;
        h.write(|tx| {
            let run = tx.get("runs", s(&job.run, "id"))?;
            let attempt = tx.get("attempts", s(&job.attempt, "id"))?;
            let tasks = plan::for_run(tx, &run)?;
            assert_eq!(tasks.len(), 1);
            for item in [&run, &tasks[0], &attempt] {
                assert_eq!(item["status"], "blocked");
                assert_eq!(item["blockedKind"], kind);
                assert!(!s(item, "reason").contains("EXAMPLE_PRIVATE_SECRET"));
            }
            assert_eq!(attempt["usage"]["total_tokens"], 321);
            assert_eq!(
                tx.scoped("messages", s(&run, "project"), Some("chat"))?
                    .len(),
                1
            );
            assert!(queue::claim(tx, 0)?.is_none());
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn direct_blocker_is_terminal_but_ordinary_prose_is_not_a_host_signal() -> Result<()> {
    for (reply, expected) in [
        ("  BLOCKED: waiting for a credential", "blocked"),
        ("FAILED: integration did not respond", "blocked"),
        (
            "A report can start with BLOCKED: followed by a reason.",
            "completed",
        ),
        (
            "The previous attempt failed. Authentication now works.",
            "completed",
        ),
        ("The document says “token expired”.", "completed"),
    ] {
        let (_dir, h, job) = claim("Review the task list", "solo", "read")?;
        h.finish(&job, Ok(json!({"text":reply})))?;
        h.write(|tx| {
            let run = tx.get("runs", s(&job.run, "id"))?;
            assert_eq!(run["status"], expected);
            assert_eq!(
                tx.scoped("messages", s(&run, "project"), Some("chat"))?
                    .len(),
                if expected == "blocked" { 1 } else { 2 }
            );
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn a_settled_direct_response_keeps_metering_when_blocked() -> Result<()> {
    let (_dir, h, job) = claim("Review the task list", "solo", "read")?;
    h.write(|tx| {
        let mut attempt = tx.get("attempts", s(&job.attempt, "id"))?;
        attempt["directSent"] = json!(now());
        tx.put("attempts", &attempt)
    })?;
    h.finish(
        &job,
        Ok(json!({"text":"BLOCKED: Permission denied.", "usage":{"total_tokens":321},
            "directChargeMicros":123})),
    )?;
    h.write(|tx| {
        let attempt = tx.get("attempts", s(&job.attempt, "id"))?;
        assert_eq!(attempt["status"], "blocked");
        assert_eq!(attempt["usage"]["total_tokens"], 321);
        assert_eq!(attempt["directChargeMicros"], 123);
        assert!(queue::claim(tx, 0)?.is_none());
        Ok(())
    })
}

#[test]
fn planner_answer_credits_only_the_reader_and_preserves_manual_options() -> Result<()> {
    let (_dir, h, job) = claim("Update the task list", "solo", "write")?;
    h.finish(
        &job,
        Ok(json!({"text":json!({"answer":"Current list is up to date."}).to_string()})),
    )?;
    h.write(|tx| {
        let run = tx.get("runs", s(&job.run, "id"))?;
        assert_eq!(run["status"], "completed");
        assert_eq!(run["count"], 1);
        assert_eq!(run["editing"], false);
        assert_eq!(run["options"]["access"], "write");
        assert_eq!(plan::for_run(tx, &run)?.len(), 1);
        Ok(())
    })
}
