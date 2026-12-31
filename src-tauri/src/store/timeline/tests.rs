use super::*;

fn fixture(h: &Harness) -> Result<String> {
    let p = s(&h.snapshot()?["projects"][0], "id").to_owned();
    h.write(|tx|{
        tx.put("chats",&json!({"id":"room","project":p,"branch":"main"}))?;
        tx.put("runs",&json!({"id":"run","project":p,"chat":"room","branch":"main","permission":1,"sessionReads":[],"revision":1,"status":"completed","objective":"PRIVATE"}))?;
        for id in ["sound","model"] {
            tx.put("tasks",&json!({"id":id,"project":p,"chat":"room","branch":"main","revision":1,"run":"run","role":"implementer","worker":id,"status":"completed","objective":"PRIVATE"}))?;
        }
        Ok(())
    })?;
    Ok(p)
}

fn read(
    h: &Harness,
    p: &str,
    task: Option<&str>,
    before: Option<i64>,
    limit: usize,
) -> Result<Value> {
    page(h, p, "room", "main", "run", task, before, limit)
}

#[test]
fn reopening_retains_real_samples_and_attempt_links_without_command_or_prompt_text() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(dir.path())?;
    let p = fixture(&h)?;
    let first = n(&h.snapshot()?, "seq");
    h.write(|tx|{
        let mut attempt=json!({"id":"workerOne","project":p,"chat":"room","branch":"main","task":"sound","run":"run","revision":1,"worker":"person","role":"implementer","status":"working","text":"PRIVATE"});
        tx.put("attempts",&attempt)?;
        for i in 0..22 {
            attempt["tools"]=json!({"recent":[{"tool":"ffmpeg","failed":i==0,"ms":i+5,"repeated":i>0,"command":"PRIVATE input.wav","arguments":"PRIVATE"}]});
            tx.put_attempt(&attempt,Sample::Command)?;
        }
        tx.audit(&attempt,"file_change · completed","PRIVATE path")?;
        tx.audit(&attempt,"reasoning · completed","PRIVATE reasoning")?;
        tx.audit(&attempt,"PRIVATE label","PRIVATE body")?;
        attempt["workload"]=json!({"cpuMs":231,"peakBytes":73560,"written":91200,"gpu":51.5,"vram":9.0,"progress":"Assigned output grew","frame":3,"frames":8,"path":"PRIVATE"});
        tx.put_attempt(&attempt,Sample::Load)?;
        attempt["workload"]=json!({"cpuMs":260,"gpu":-1,"progress":"PRIVATE","frame":"PRIVATE"});
        tx.put_attempt(&attempt,Sample::Load)?;
        attempt["usage"]=json!({"total_tokens":4455,"private":"PRIVATE"});
        tx.put_attempt(&attempt,Sample::Usage)?;
        attempt["text"]=json!("PRIVATE changed");
        tx.put_attempt(&attempt,Sample::Output)?;
        attempt["status"]=json!("blocked");
        tx.put("attempts",&attempt)?;
        let mut t=tx.get("tasks","sound")?;
        t["revision"]=json!(2);t["attempt"]=json!("workerTwo");
        tx.put("tasks",&t)?;
        attempt["revision"]=json!(2);attempt["id"]=json!("workerTwo");attempt["status"]=json!("completed");
        tx.put("attempts",&attempt)
    })?;
    let delta = h.replay(first)?;
    assert!(!delta.to_string().contains("eventHistory"));
    let saved = read(&h, &p, Some("sound"), None, 100)?;
    assert!(!saved.to_string().contains("PRIVATE"));
    drop(h);
    let h = Harness::open(dir.path())?;
    let before = h.snapshot()?;
    assert!(before.get("eventHistory").is_none());
    let history = read(&h, &p, Some("sound"), None, 100)?;
    assert_eq!(history, saved);
    assert_eq!(before, h.snapshot()?);
    let all = history["events"].as_array().unwrap();
    assert!(all.windows(2).all(|w| n(&w[0], "seq") > n(&w[1], "seq")));
    assert!(
        all.iter()
            .all(|row| row["task"] == "sound" && n(row, "at") > 0)
    );
    assert!(
        all.iter()
            .any(|r| r["kind"] == "file" && r["attempt"] == "workerOne" && r["revision"] == 1)
    );
    assert!(
        all.iter()
            .any(|r| r["kind"] == "usage" && r["tokens"] == 4455)
    );
    let load = all
        .iter()
        .find(|r| r["cpuMs"] == 231)
        .context("First sample overwritten")?;
    assert_eq!(load["frame"], 3);
    assert_eq!(load["frames"], 8);
    assert_eq!(load["gpu"], 51.5);
    assert_eq!(load["vram"], 9.0);
    assert_eq!(load["peakBytes"], 73560);
    assert_eq!(load["written"], 91200);
    let later = all.iter().find(|r| r["cpuMs"] == 260).unwrap();
    assert!(later.get("gpu").is_none() && later.get("frame").is_none());
    let tools = all
        .iter()
        .filter(|r| r["kind"] == "command")
        .collect::<Vec<_>>();
    assert_eq!(tools.len(), 22);
    assert_eq!(tools[0]["ms"], 26);
    assert_eq!(tools[0]["repeated"], true);
    assert_eq!(tools[21]["status"], "failed");
    assert_eq!(tools[21]["tool"], "ffmpeg");
    assert_eq!(all[0]["attempt"], "workerTwo");
    assert_eq!(all[0]["revision"], 2);
    Ok(())
}

#[test]
fn older_pages_do_not_drift_across_new_inserts_or_sparse_workers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(dir.path())?;
    let p = fixture(&h)?;
    h.write(|tx|{
        let t=tx.get("tasks","model")?;
        for i in 0..(SCAN+7){
            tx.put("inbox",&json!({"id":format!("note{i}"),"project":p,"chat":"room","task":t["id"],"run":"run","status":"pending","text":"PRIVATE"}))?;
        }
        Ok(())
    })?;
    let first = read(&h, &p, None, None, 7)?;
    let cursor = first["before"].as_i64().unwrap();
    assert_eq!(first["events"][6]["seq"], cursor);
    let older = read(&h, &p, None, Some(cursor), 7)?;
    assert_eq!(older["events"][0]["seq"], cursor - 1);
    h.write(|tx| tx.audit(&tx.get("runs", "run")?, "Routing", "PRIVATE"))?;
    assert_eq!(read(&h, &p, None, Some(cursor), 7)?, older);
    let empty = read(&h, &p, Some("sound"), None, 10)?;
    assert_eq!(empty["events"], json!([]));
    let more = read(
        &h,
        &p,
        Some("sound"),
        Some(empty["before"].as_i64().unwrap()),
        10,
    )?;
    assert_eq!(more["events"][0]["id"], "sound");
    assert!(more["before"].is_null());
    Ok(())
}

#[test]
fn wrong_scope_changed_permissions_and_invalid_bounds_are_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(dir.path())?;
    let p = fixture(&h)?;
    for (chat, branch, run) in [
        ("room", "fork", "run"),
        ("other", "main", "run"),
        ("room", "main", "other"),
    ] {
        assert!(page(&h, &p, chat, branch, run, None, None, 1).is_err());
    }
    assert!(read(&h, &p, Some("other"), None, 2).is_err());
    for (before, limit) in [(Some(-1), 1), (Some(0), 1), (None, 0), (None, 101)] {
        assert!(read(&h, &p, None, before, limit).is_err());
    }
    let cursor = read(&h, &p, None, None, 1)?["before"].as_i64();
    assert!(!swarm(&h, "run")?.as_array().unwrap().is_empty());
    h.write(|tx| {
        let mut task = tx.get("tasks", "sound")?;
        task["denied"] = json!(["read"]);
        tx.put("tasks", &task)
    })?;
    assert!(read(&h, &p, Some("sound"), cursor, 2).is_err());
    assert!(swarm(&h, "run").is_err());
    assert!(!read(&h, &p, None, None, 50)?.to_string().contains("sound"));
    h.write(|tx| {
        let mut task = tx.get("tasks", "sound")?;
        task["denied"] = json!([]);
        tx.put("tasks", &task)?;
        let mut project = tx.get("projects", &p)?;
        project["permission"] = json!(2);
        tx.put("projects", &project)
    })?;
    assert!(read(&h, &p, None, cursor, 2).is_err());
    assert!(swarm(&h, "run").is_err());
    Ok(())
}

#[test]
fn wrapped_detail_never_rewrites_old_states_or_uses_new_measurements() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(dir.path())?;
    let p = fixture(&h)?;
    h.write(|tx|{
        let mut row=json!({"id":"author","project":p,"chat":"room","branch":"main","run":"run","task":"sound","status":"working","revision":1,"usage":{"total_tokens":20}});
        tx.put_attempt(&row,Sample::Usage)?;
        let old=seq(&tx.0)?;
        row["usage"]["total_tokens"]=json!(99999);
        capture(tx,old+SLOTS,"attempts",&row,Some(Sample::Usage))?;
        row["status"]=json!("cancelled");
        tx.put("attempts",&row)
    })?;
    let history = read(&h, &p, None, None, 10)?;
    assert_eq!(history["events"][0]["status"], "cancelled");
    assert_eq!(history["events"][1]["status"], "working");
    assert!(!history.to_string().contains("tokens"));
    assert!(!history.to_string().contains("99999"));
    Ok(())
}
