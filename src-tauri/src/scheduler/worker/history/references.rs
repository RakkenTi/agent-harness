use super::*;

const NOTE: &str = "Museum schedule 4B at dusk";

fn linked() -> Result<(Conversation, Value)> {
    let c = Conversation::new()?;
    let path = c._temp.path().join("museum");
    std::fs::create_dir(&path)?;
    let p = c.h.write(|tx| {
        let p = projects::add(tx, path.to_str().unwrap(), c.h.profile())?;
        tx.put("chats", &json!({"id":"museum-note","project":p,"title":"Opening time","branch":"gallery","revision":1}))?;
        tx.put("messages", &json!({"id":"visitor","project":p,"chat":"museum-note","branch":"gallery","role":"user","revision":1,"text":NOTE}))?;
        projects::link(tx, c.project.as_str().unwrap(),p.as_str().unwrap(),true)?;
        Ok(p)
    })?;
    Ok((c, p))
}

fn reading(c: &Conversation, project: &Value, block: bool, version: u64) -> Result<()> {
    let value = if block { json!(["read"]) } else { json!([]) };
    c.h.apply_checked(serde_json::from_value(json!({"id":id(),"project":project,
        "chat":"museum-note","branch":"gallery","expected":1,
        "action":{"kind":"configure","target":"project","key":"denied","value":value,"version":version}}))?, !block)?;
    Ok(())
}

fn with_note(c: &Conversation) -> Result<Value> {
    c.h.apply(serde_json::from_value(
        json!({"id":id(),"project":c.project,
        "chat":"history","branch":"main","expected":0,"action":{
        "kind":"send","text":"When does the museum open?",
        "attachments":[{"type":"session","id":"museum-note"}],
        "options":{"route":"queue","access":"read","mode":"solo"}}}),
    )?)?;
    Ok(c.h.snapshot()?["runs"][0].clone())
}

fn retry(c: &Conversation, run: &Value) -> Result<()> {
    c.h.apply(serde_json::from_value(
        json!({"id":id(),"project":c.project,
        "chat":"history","branch":"main","expected":1,
        "action":{"kind":"control","run":run["id"],"command":"retry"}}),
    )?)?;
    Ok(())
}

#[test]
fn linked_note_requires_access_on_the_source_when_queued() -> Result<()> {
    let (c, p) = linked()?;
    with_note(&c)?;
    reading(&c, &p, true, 0)?;
    assert!(c.h.write(|tx| projects::linked(
        tx,
        c.project.as_str().unwrap(),
        p.as_str().unwrap()
    ))?);
    if let Some(job) = c.h.write(|tx| queue::claim(tx, 0))? {
        let turn = c.h.turn(&job, None, false);
        assert!(
            !turn.is_ok_and(|t| t.text.contains(NOTE)),
            "A restricted note reached the prompt builder"
        );
        anyhow::bail!("A restricted note should not create an attempt");
    }
    assert_eq!(c.h.snapshot()?["tasks"][0]["status"], "blocked");
    assert!(c.h.snapshot()?["attempts"].as_array().unwrap().is_empty());
    assert_eq!(
        c.h.write(|tx| Ok(tx
            .0
            .query_row("SELECT count(*) FROM leases", [], |r| r.get::<_, i64>(0))?))?,
        0
    );
    Ok(())
}

#[test]
fn linked_note_stops_during_a_turn_but_another_chat_continues() -> Result<()> {
    let (c, p) = linked()?;
    with_note(&c)?;
    let own = c.next("assistant")?;
    assert!(c.h.turn(&own, None, false)?.text.contains(NOTE));
    c.h.apply(serde_json::from_value(json!({"id":id(),"project":c.project,
        "chat":"separate","branch":"other","expected":0,
        "action":{"kind":"send","text":"Keep this chat open","options":{"route":"queue","access":"read","mode":"solo"}}}))?)?;
    let other = c.next("assistant")?;
    reading(&c, &p, true, 0)?;
    assert!(
        c.h.progress(&own, Progress::Poll).is_err(),
        "Restricted job remained active"
    );
    assert!(c.h.turn(&own, None, true).is_err());
    c.h.finish(&own, Err(anyhow::anyhow!("interrupted")))?;
    c.h.progress(&other, Progress::Poll)?;
    assert!(!c.h.turn(&other, None, false)?.text.contains(NOTE));
    c.finish(&other, "Still working")?;
    Ok(())
}

#[test]
fn linked_note_interruption_rechecks_the_source_after_reopen_and_retry() -> Result<()> {
    let (c, p) = linked()?;
    let run = with_note(&c)?;
    let job = c.next("assistant")?;
    assert!(c.h.turn(&job, None, false)?.text.contains(NOTE));
    c.h.finish(&job, Err(anyhow::anyhow!("interrupted")))?;
    reading(&c, &p, true, 0)?;
    let c = c.reopen()?;
    assert!(
        retry(&c, &run).is_err(),
        "A restricted source was silently retried"
    );
    assert!(c.h.write(|tx| queue::claim(tx, 0))?.is_none());
    assert_eq!(c.h.snapshot()?["attempts"].as_array().unwrap().len(), 1);
    reading(&c, &p, false, 1)?;
    retry(&c, &run)?;
    let fresh = c.next("assistant")?;
    let turn = c.h.turn(&fresh, None, false)?;
    assert!(turn.resume.is_none() && turn.text.contains(NOTE));
    Ok(())
}

#[test]
fn linked_note_permission_revision_prevents_stale_reuse_after_fast_restore() -> Result<()> {
    let (c, p) = linked()?;
    let run = with_note(&c)?;
    reading(&c, &p, true, 0)?;
    reading(&c, &p, false, 1)?;
    let c = c.reopen()?;
    assert!(c.h.write(|tx| queue::claim(tx, 0))?.is_none());
    retry(&c, &run)?;
    let job = c.next("assistant")?;
    assert!(c.h.turn(&job, None, false)?.text.contains(NOTE));
    Ok(())
}

#[test]
fn linked_note_rechecks_even_if_a_recovery_path_has_left_the_task_queued() -> Result<()> {
    let (c, p) = linked()?;
    with_note(&c)?;
    c.h.write(|tx| {
        let mut project = tx.get("projects", p.as_str().unwrap())?;
        project["denied"] = json!(["read"]);
        tx.put("projects", &project)
    })?;
    let c = c.reopen()?;
    assert!(c.h.write(|tx| queue::claim(tx, 0))?.is_none());
    assert_eq!(c.h.snapshot()?["tasks"][0]["status"], "blocked");
    assert!(c.h.snapshot()?["attempts"].as_array().unwrap().is_empty());
    Ok(())
}

#[test]
fn linked_note_cannot_continue_a_stale_thread_after_a_source_change() -> Result<()> {
    let (c, p) = linked()?;
    with_note(&c)?;
    let original = c.next("assistant")?;
    let first = c.h.turn(&original, None, false)?;
    assert!(first.text.contains(NOTE));
    c.finish(&original, NOTE)?;
    c.say(1, "standard", "Repeat your previous answer.")?;
    reading(&c, &p, true, 0)?;
    let c = c.reopen()?;
    assert!(c.h.write(|tx| queue::claim(tx, 0))?.is_none());
    c.h.apply(serde_json::from_value(json!({"id":id(),"project":c.project,
        "chat":"independent","branch":"museum-free","expected":0,
        "action":{"kind":"send","text":"Start a new conversation","options":{"route":"queue","access":"read","mode":"solo"}}}))?)?;
    let independent = c.next("assistant")?;
    assert_eq!(independent.task["chat"], "independent");
    let clean = c.h.turn(&independent, None, false)?;
    assert!(clean.resume.is_none() && !clean.text.contains(NOTE));
    Ok(())
}

#[test]
fn linked_note_rechecks_snapshot_and_binding_before_the_first_turn() -> Result<()> {
    for field in ["snapshot", "project"] {
        let (c, _) = linked()?;
        with_note(&c)?;
        let j = c.next("assistant")?;
        c.h.write(|tx| {
            let mut row = tx.get("messages", s(&j.run, "message"))?;
            row["attachments"][0][field] = json!("unexpected");
            tx.put("messages", &row)
        })?;
        assert!(c.h.turn(&j, None, false).is_err());
    }
    Ok(())
}

#[test]
fn linked_note_later_in_the_queue_does_not_interrupt_a_previous_turn() -> Result<()> {
    let (c, p) = linked()?;
    c.say(0, "standard", "Leave my current request running.")?;
    let original = c.next("assistant")?;
    c.h.apply(serde_json::from_value(
        json!({"id":id(),"project":c.project,
        "chat":"history","branch":"main","expected":1,
        "action":{"kind":"send","text":"Also check this note.",
        "attachments":[{"type":"session","id":"museum-note"}],
        "options":{"route":"queue","access":"read","mode":"solo"}}}),
    )?)?;
    reading(&c, &p, true, 0)?;
    c.h.progress(&original, Progress::Poll)?;
    assert!(!c.h.turn(&original, None, false)?.text.contains(NOTE));
    c.finish(&original, "Done")?;
    assert!(c.h.write(|tx| queue::claim(tx, 0))?.is_none());
    assert_eq!(c.h.snapshot()?["attempts"].as_array().unwrap().len(), 1);
    Ok(())
}

fn quote_linked(c: &Conversation) -> Result<Value> {
    with_note(c)?;
    let first = c.next("assistant")?;
    assert!(c.h.turn(&first, None, false)?.text.contains(NOTE));
    c.finish(&first, NOTE)?;
    c.h.write(|tx| {
        Ok(tx
            .scoped("messages", s(&first.run, "project"), Some("history"))?
            .last()
            .unwrap()["id"]
            .clone())
    })
}

fn excerpt(c: &Conversation, p: &Value, source: &str) -> Result<Value> {
    c.h.write(|tx| {
        projects::resolve(
            tx,
            p.as_str().unwrap(),
            &json!({"type":"session","id":source}),
            "",
        )
    })
}

fn copy_chat(c: &Conversation, p: &Value, source: &str, chat: &str) -> Result<Value> {
    c.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":chat,"branch":chat,"expected":0,
        "action":{"kind":"send","text":"Repeat the opening time","attachments":[{"type":"session","id":source}],
        "options":{"mode":"solo","access":"read","route":"queue"}}}))?)
}

#[test]
fn derived_session_rechecks_same_project_excerpt_fork_and_retry_after_restart() -> Result<()> {
    let (c, p) = linked()?;
    let message = quote_linked(&c)?;
    let branch = c.h.apply(serde_json::from_value(
        json!({"id":id(),"project":c.project,"chat":"history","branch":"main","expected":1,
        "action":{"kind":"fork","message":message,"include":true}}),
    )?)?;
    for source in ["history", s(&branch, "chat")] {
        assert!(s(&excerpt(&c, &c.project, source)?, "preview").contains(NOTE));
    }
    let r = copy_chat(&c, &c.project, "history", "reused")?;
    let job = c.next("assistant")?;
    assert!(c.h.turn(&job, None, true)?.text.contains(NOTE));
    c.h.finish(&job, Err(anyhow::anyhow!("interrupted")))?;
    copy_chat(&c, &c.project, s(&branch, "chat"), "later")?;
    reading(&c, &p, true, 0)?;
    let c = c.reopen()?;
    for source in ["history", s(&branch, "chat")] {
        assert!(
            !excerpt(&c, &c.project, source).is_ok_and(|r| s(&r, "preview").contains(NOTE)),
            "Indirect preview exposed restricted text"
        );
    }
    assert!(c.h.write(|tx| queue::claim(tx, 0))?.is_none());
    let retry = || {
        c.h.apply(serde_json::from_value(
            json!({"id":id(),"project":c.project,"chat":"reused","branch":"reused","expected":1,
        "action":{"kind":"control","run":r["run"],"command":"retry"}}),
        )?)
    };
    assert!(retry().is_err());
    reading(&c, &p, false, 1)?;
    retry()?;
    let fresh = c.next("assistant")?;
    let turn = c.h.turn(&fresh, None, true)?;
    assert!(turn.resume.is_none() && turn.text.contains(NOTE));
    Ok(())
}

#[test]
fn derived_session_requires_each_link_through_a_third_project_and_copied_reply() -> Result<()> {
    let (c, p) = linked()?;
    quote_linked(&c)?;
    let path = c._temp.path().join("guide");
    std::fs::create_dir(&path)?;
    let third = c.h.write(|tx| {
        let key = projects::add(tx, path.to_str().unwrap(), c.h.profile())?;
        projects::link(tx, key.as_str().unwrap(), c.project.as_str().unwrap(), true)?;
        Ok(key)
    })?;
    assert!(
        !excerpt(&c, &third, "history").is_ok_and(|r| s(&r, "preview").contains(NOTE)),
        "Project link unintentionally granted another project"
    );
    c.h.write(|tx| projects::link(tx, third.as_str().unwrap(), p.as_str().unwrap(), true))?;
    copy_chat(&c, &third, "history", "guide-note")?;
    let j = c.next("assistant")?;
    assert!(c.h.turn(&j, None, true)?.text.contains(NOTE));
    c.finish(&j, NOTE)?;
    assert!(s(&excerpt(&c, &third, "guide-note")?, "preview").contains(NOTE));
    copy_chat(&c, &third, "guide-note", "again")?;
    let active = c.next("assistant")?;
    assert!(c.h.turn(&active, None, true)?.text.contains(NOTE));
    c.h.write(|tx| projects::link(tx, c.project.as_str().unwrap(), p.as_str().unwrap(), false))?;
    assert!(c.h.turn(&active, None, true).is_err());
    assert!(c.h.progress(&active, Progress::Poll).is_err());
    let c = c.reopen()?;
    for source in ["history", "guide-note"] {
        assert!(!excerpt(&c, &third, source).is_ok_and(|r| s(&r, "preview").contains(NOTE)));
    }
    Ok(())
}
