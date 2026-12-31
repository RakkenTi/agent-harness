use super::*;
use crate::projects;

#[test]
fn linked_work_waits_across_restart_without_receiving_trust_or_context() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let profile = tmp.path().join("profile");
    let h = Harness::open(&profile)?;
    let project = |name: &str| -> Result<String> {
        let dir = tmp.path().join(name);
        std::fs::create_dir_all(dir.join(".git"))?;
        h.write(|tx| {
            Ok(projects::add(tx, dir.to_str().unwrap(), h.profile())?
                .as_str()
                .unwrap()
                .to_owned())
        })
    };
    let a = project("Dependent")?;
    let b = project("Provider")?;
    h.set_trust(&b, 1, true)?;
    let mut other = json!({"id":"provider","project":b,"permission":2,"revision":1,"editing":true,"status":"working","objective":"NEVER-PASS-THIS","technical":"pending"});
    h.write(|tx| tx.put("runs", &other))?;
    let submit = |chat: &str, access: &str, after: Value| -> Result<Value> {
        h.apply(serde_json::from_value(json!({"id":id(),"project":a,"chat":chat,"branch":chat,"expected":0,"action":{"kind":"send","text":"Inspect only the consumer contract","options":{"mode":"solo","priority":"urgent","route":"queue","access":access,"after":after}}}))?)
    };
    let gate = json!({"project":b,"run":"provider","revision":1,"permission":2});
    assert!(submit("no_link", "read", gate.clone()).is_err());
    h.write(|tx| projects::link(tx, &a, &b, true))?;
    assert!(submit("no_trust", "write", gate.clone()).is_err());
    let mut stale = gate.clone();
    stale["revision"] = json!(2);
    assert!(submit("wrong_version", "read", stale).is_err());
    let queued = submit("consumer", "read", gate.clone())?;
    let other_chat = submit("unrelated", "read", Value::Null)?;
    let free = h.write(|tx| queue::claim(tx, 0))?.unwrap();
    assert_eq!(free.run["id"], other_chat["run"]);
    h.finish(&free, Ok(json!({"text":"Independent."})))?;
    assert!(h.write(|tx| queue::claim(tx, 0))?.is_none());
    assert!(
        h.write(|tx| tx.get("runs", s(&queued, "run")))?["reason"]
            .as_str()
            .unwrap()
            .contains("linked")
    );
    drop(h);
    let h = Harness::open(&profile)?;
    assert!(h.write(|tx| queue::claim(tx, 0))?.is_none());
    other["technical"] = json!("verified");
    other["status"] = json!("ready_to_test");
    other["commit"] = json!("foreign-commit");
    other["testedTree"] = json!("foreign-tree");
    h.write(|tx| tx.put("runs", &other))?;
    let local = h.write(|tx| tx.get("runs", s(&queued, "run")))?;
    assert!(h.write(|tx| plan::dependency::require(tx, &local)).is_err());
    let mut receipt = json!({"id":hash("provider/1:integrate"),"run":"provider","project":b,"kind":"integration","commit":"foreign-commit","tree":"wrong"});
    h.write(|tx| tx.put("receipts", &receipt))?;
    assert!(h.write(|tx| plan::dependency::require(tx, &local)).is_err());
    receipt["tree"] = json!("foreign-tree");
    h.write(|tx| tx.put("receipts", &receipt))?;
    let job = h.write(|tx| queue::claim(tx, 0))?.unwrap();
    assert_eq!(job.project["id"], a);
    assert_eq!(job.run["id"], queued["run"]);
    assert_eq!(job.project["trusted"], false);
    assert!(!job.run.to_string().contains("NEVER-PASS-THIS"));
    assert!(!job.task.to_string().contains("foreign-"));
    h.write(|tx| job.check(tx))?;
    h.set_trust(&b, 2, false)?;
    assert!(h.write(|tx| job.check(tx)).is_err());
    assert!(h.finish(&job, Ok(json!({"text":"Stale content"}))).is_ok());
    assert!(
        h.snapshot()?["messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["text"] != "Stale content")
    );
    assert_eq!(
        h.write(|tx| tx.get("runs", s(&queued, "run")))?["status"],
        "blocked"
    );
    Ok(())
}

#[test]
fn permission_or_revision_drift_cannot_release_waiting_work() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let h = Harness::open(&tmp.path().join("profile"))?;
    let a = tmp.path().join("local");
    let b = tmp.path().join("prerequisite");
    std::fs::create_dir(&a)?;
    std::fs::create_dir(&b)?;
    h.write(|tx| {
        let a = projects::add(tx, a.to_str().unwrap(), h.profile())?;
        let b = projects::add(tx, b.to_str().unwrap(), h.profile())?;
        let (a, b) = (a.as_str().unwrap(), b.as_str().unwrap());
        projects::link(tx, a, b, true)?;
        let local = json!({"project":a,"options":{"after":{"project":b,"run":"r","revision":3,"permission":1}}});
        let mut r = json!({"id":"r","project":b,"revision":3,"editing":true,"permission":1,"status":"working"});
        tx.put("runs", &r)?;
        let ready = || plan::dependency::released(tx, &local);
        assert!(!ready()?);

        r["revision"] = json!(4);
        tx.put("runs", &r)?;
        assert!(ready().unwrap_err().to_string().contains("Linked work changed"));
        r["revision"] = json!(3);
        r["permission"] = json!(2);
        tx.put("runs", &r)?;
        assert!(ready().unwrap_err().to_string().contains("permissions changed"));
        r["permission"] = json!(1);
        r["status"] = json!("cancelled");
        tx.put("runs", &r)?;
        assert!(ready().unwrap_err().to_string().contains("no longer eligible"));

        r["status"] = json!("working");
        tx.put("runs", &r)?;
        assert!(!ready()?);
        projects::link(tx, a, b, false)?;
        assert!(ready().unwrap_err().to_string().contains("link is missing"));
        Ok(())
    })
}

#[test]
fn retry_requires_the_same_restoration_and_matching_receipt_across_restart() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("history");
    let h = Harness::open(&home)?;
    let root = tmp.path().join("restore");
    std::fs::create_dir_all(&root)?;
    crate::integration::ensure_edit_base(&root)?;
    let p = h.write(|tx| projects::add(tx, root.to_str().unwrap(), h.profile()))?;
    h.set_trust(p.as_str().unwrap(), 1, true)?;
    let sha = "c".repeat(40);
    let tree = "d".repeat(40);
    let time = now();
    h.write(|tx|{
        let scope=json!({"project":p,"chat":"source","branch":"b","revision":1,"at":time,"run":"original"});
        let entry=|kind:&str,id:&str,body:Value|->Result<()>{
            let mut row=scope.clone();
            row["id"]=json!(id);row.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
            tx.put(kind,&row)
        };
        entry("chats","source",json!({"title":"Source"}))?;
        entry("messages","request",json!({"text":"Keep the second bell","role":"user","attachments":[]}))?;
        entry("messages","response",json!({"text":"Recorded the cue","role":"assistant","at":time+1}))?;
        entry("runs","original",json!({"permission":2,"status":"completed","technical":"verified","testedTree":tree,"commit":sha,"options":{"mode":"solo","access":"read"}}))?;
        entry("tasks","check",json!({"role":"verification","status":"completed","candidate":{"tree":tree,"touched":["rules.txt"]}}))?;
        entry("receipts","point",json!({"kind":"integration","tree":tree,"commit":sha}))?;
        entry("drafts","source",json!({"text":"Original unsent draft","stamp":time}))?;
        Ok(())
    })?;
    let request = serde_json::from_value(
        json!({"id":"retry-once","project":p,"chat":"source","branch":"b","expected":1,
        "action":{"kind":"replayMessage","message":"request","edit":false,"restore":true}}),
    )?;
    let receipt = h.apply(request)?;
    let retry = h.write(|tx| tx.get("runs", s(&receipt, "run")))?;
    assert_eq!(retry["retriedMessage"], "request");
    assert_eq!(retry["turn"], 2);
    let parent = s(&retry["restoreFirst"], "run");
    let mut restore = h.write(|tx| tx.get("runs", parent))?;
    assert!(restore["reverse"].is_array());
    assert!(h.write(|tx| plan::dependency::require(tx, &retry)).is_err());
    assert_eq!(
        h.write(|tx| tx.get("drafts", "source"))?["text"],
        "Original unsent draft"
    );
    drop(h);
    let h = Harness::open(&home)?;
    let mut fake = restore.clone();
    fake["reverse"][0]["paths"] = json!(["unrelated.txt"]);
    h.write(|tx| tx.put("runs", &fake))?;
    assert!(h.write(|tx| plan::dependency::observe(tx, &retry)).is_err());
    restore["status"] = json!("cancelled");
    h.write(|tx| tx.put("runs", &restore))?;
    assert!(h.write(|tx| plan::dependency::observe(tx, &retry)).is_err());
    restore["status"] = json!("blocked");
    h.write(|tx| tx.put("runs", &restore))?;
    assert!(
        h.write(|tx| plan::dependency::observe(tx, &retry))?
            .unwrap()
            .contains("restoration")
    );
    restore["status"] = json!("completed");
    restore["technical"] = json!("verified");
    restore["commit"] = json!("a".repeat(40));
    restore["testedTree"] = json!("e".repeat(40));
    h.write(|tx| tx.put("runs", &restore))?;
    assert!(h.write(|tx| plan::dependency::require(tx, &retry)).is_err());
    h.write(|tx|{
        let key=hash(format!("{parent}/1:integrate"));
        let mut check=json!({"id":key,"project":p,"chat":retry["chat"],"kind":"integration","run":parent,"commit":sha,"tree":restore["testedTree"]});
        tx.put("receipts",&check)?;
        assert!(plan::dependency::require(tx,&retry).is_err());
        check["commit"]=restore["commit"].clone();
        tx.put("receipts",&check)?;
        plan::dependency::require(tx,&retry)
    })?;
    Ok(())
}
