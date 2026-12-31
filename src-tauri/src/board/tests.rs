use super::*;
use rusqlite::Connection;

fn fixture(check: impl FnOnce(&Tx) -> Result<()>) -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    let temp = tempfile::tempdir()?;
    let root = crate::projects::canonical_root(temp.path())?;
    let (_held, folder) = crate::projects::identity::identify(&root)?;
    let tx = Tx(db.transaction()?, std::path::Path::new("."));
    tx.put("settings", &json!({"id":"global"}))?;
    tx.put(
        "projects",
        &json!({"id":"project","permission":1,"root":root,"folderId":folder}),
    )?;
    check(&tx)
}
fn submit(tx: &Tx, items: Value) -> Result<Value> {
    save(
        tx,
        "project",
        "chat",
        &serde_json::from_value(json!({"items":items}))?,
    )
}
fn card(tx: &Tx, title: &str) -> Result<String> {
    let result = submit(
        tx,
        json!([{"op":"create","title":title,"source":"manual","checked":true}]),
    )?;
    Ok(result["entries"][0].as_str().unwrap().into())
}

#[test]
fn board_revision_branches_require_consent_exact_files_and_current_approvals() -> Result<()> {
    use crate::integration::{ensure_edit_base,git};
    use std::path::Path;
    fixture(|tx|{
        let mut project=tx.get("projects","project")?;
        project["trusted"]=json!(true);
        project["git"]=json!(true);
        project["trustId"]=json!("allowed");
        tx.put("projects",&project)?;
        let root=Path::new(s(&project,"root"));
        tx.put("approvals",&json!({"id":"allowed","project":"project","operation":"trust","source":"desktop","status":"active","root":crate::store::hash(s(&project,"root")),"folderId":project["folderId"]}))?;
        // Only the disposable fixture owns this repository.
        ensure_edit_base(root)?;
        let previous=git(root,&["rev-parse","HEAD"])?.trim().to_string();
        std::fs::write(root.join("note.txt"),"hello")?;
        git(root,&["add","--","note.txt"])?;
        git(root,&["-c","user.name=Fixture","-c","user.email=fixture@localhost","-c","commit.gpgSign=false","commit","-m","sample"])?;
        let commit=git(root,&["rev-parse","HEAD"])?.trim().to_string();
        let tree=git(root,&["rev-parse","HEAD^{tree}"])?.trim().to_string();
        tx.put("chats",&json!({"project":"project","id":"chat","branch":"draft","revision":1}))?;
        tx.put("drafts",&json!({"project":"project","id":"chat","chat":"chat","branch":"draft","text":"unsent"}))?;
        let run=json!({"id":"source","project":"project","chat":"chat","branch":"draft","editing":true,
            "permission":1,"revision":2,"technical":"verified","user":"not_required","status":"completed",
            "commit":commit,"testedTree":tree,"reviewedAssets":{"note.txt":crate::store::hash("hello")},
            "providerRevision":crate::providers::revision(&tx.0)?,"options":{"access":"write","astra":"standard"}});
        tx.put("runs",&run)?;
        tx.put("tasks",&json!({"project":"project","chat":"chat","branch":"draft","run":"source","id":"one",
            "worker":"author","revision":3,"number":1,"role":"implementer","criteria":["preserve meaning"],
            "specialty":"Editing","status":"completed","paths":["note.txt"]}))?;
        tx.put("tasks",&json!({"project":"project","chat":"chat","branch":"draft","run":"source","id":"verify",
            "role":"verification","criteria":["ownership"],"status":"completed","candidate":{"tree":tree,"touched":["note.txt"]}}))?;
        tx.put("effects",&json!({"project":"project","chat":"chat","run":"source","id":"integration",
            "revision":2,"kind":"integration","status":"delivered","receipt":{"tree":tree,"commit":commit,"previous":previous,"branch":"refs/heads/main"}}))?;
        tx.put("receipts",&json!({"project":"project","chat":"chat","run":"source","id":"integration",
            "kind":"integration","tree":tree,"commit":commit,"previous":previous}))?;
        let dep=card(tx,"Requirement")?;
        let key=submit(tx,json!([{"source":"run","reference":"source","sourceVersion":2,"op":"create","dependencies":[dep]}]))?["entries"][0].clone();
        submit(tx,json!([{"op":"review","entry":key,"version":1}]))?;
        submit(tx,json!([{"op":"revise","entry":key,"version":2,"checkpointName":"Original","note":"Change greeting"}]))?;
        let item=json!({"entry":key,"version":3,"task":"one","revision":3,"commit":commit,"text":"Change greeting","paths":["note.txt"]});
        let apply=|items:Value,consent|crate::intent::handle(tx,&serde_json::from_value(json!({
            "id":id(),"project":"project","chat":"chat","branch":"draft","expected":1,
            "action":{"kind":"boardRevisions","change":{"permission":1,"items":items}}
        }))?,Path::new("."),consent);
        let items=json!([item]);
        assert!(apply(items.clone(),true).is_err());
        submit(tx,json!([{"op":"approve","entry":dep,"version":1}]))?;
        assert!(apply(items.clone(),false).is_err());
        for (field,value) in [("version",json!(2)),("task",json!("verify")),("paths",json!(["other.txt"])),
            ("text",json!("Other card")),("revision",json!(2)),("commit",json!(previous))]{
            let mut bad=item.clone();
            bad[field]=value;
            assert!(apply(json!([bad]),true).is_err(),"{field}");
        }
        std::fs::write(root.join("note.txt"),"later")?;
        assert!(apply(items.clone(),true).is_err());
        std::fs::write(root.join("note.txt"),"hello")?;
        assert_eq!(tx.list("runs")?.len(),1);
        let result=apply(items.clone(),true)?;
        assert!(apply(items,true).is_err());
        let next=tx.get("runs",result["board"]["runs"][0].as_str().unwrap())?;
        let queued=tx.get("board",key.as_str().unwrap())?;
        assert_eq!(queued["run"],next["id"]);
        assert_eq!(queued["history"][2]["checkpoint"]["versionRef"]["commit"],commit);
        assert_eq!(queued["history"][3]["revisionOrigin"]["run"],"source");
        assert_eq!(next["options"]["paths"],json!(["note.txt"]));
        assert_eq!(tx.get("chats",s(&next,"chat"))?["parent"],"chat");
        assert_eq!(tx.get("drafts","chat")?["text"],"unsent");
        assert_eq!(tx.get("runs","source")?,run);
        let jobs=crate::plan::for_run(tx,&next)?;
        assert_eq!(jobs.iter().filter(|t|t["role"]=="implementer").count(),1);
        assert!(jobs.iter().any(|t|t["role"]=="critic"));
        Ok(())
    })
}

#[test]
fn draft_review_batch_is_private_version_bound_and_never_approves() -> Result<()> {
    fixture(|tx| {
        let a = card(tx, "First")?;
        let b = card(tx, "Second")?;
        let saved = submit(tx, json!([
            {"op":"draft","entry":a,"version":1,"draftDecision":"approve"},
            {"op":"draft","entry":b,"version":1,"draftDecision":"revise","note":"Adjust spacing"}
        ]))?;
        for key in [&a, &b] {
            let row = tx.get("board", key)?;
            assert_eq!(row["draftReview"]["batch"], saved["batch"]);
            assert_eq!(row["draftReview"]["version"], 2);
            assert_eq!(row["draftReview"]["count"], 2);
            assert_eq!(row["status"], "review");
            assert_eq!(row["decision"], "");
            assert_eq!(row["history"].as_array().unwrap().len(), 1);
        }
        assert!(submit(tx, json!([{"op":"approve","entry":a,"version":2,
            "draftDecision":"approve"}])).is_err());
        submit(tx, json!([{"op":"edit","entry":b,"version":2,"title":"Updated"}]))?;
        let changed = tx.get("board", &b)?;
        assert!(changed["draftReview"].is_null());
        assert_eq!(changed["draft"], "Adjust spacing");
        assert!(submit(tx, json!([{"op":"revise","entry":b,"version":2}])).is_err());
        submit(tx, json!([{"op":"approve","entry":a,"version":2}]))?;
        let approved = tx.get("board", &a)?;
        assert!(approved["draftReview"].is_null());
        assert_eq!(approved["decision"], "approve");
        Ok(())
    })
}

#[test]
fn edits_patch_legacy_cards_and_recover_fields_without_reviving_authority() -> Result<()> {
    fixture(|tx| {
        let dep = card(tx, "Reviewed")?;
        submit(tx, json!([{"op":"approve","entry":dep,"version":1}]))?;
        let id = card(tx, "Existing")?;
        let mut old = tx.get("board", &id)?;
        for k in ["owner", "requirements", "acceptanceCriteria"] {
            old.as_object_mut().unwrap().remove(k);
        }
        old["dependencies"] = json!([dep]);
        tx.put("board", &old)?;
        submit(
            tx,
            json!([{"op":"edit","entry":id,"version":1,"owner":"  Design  ",
            "requirements":"Support keyboard input","acceptanceCriteria":"Tab moves focus\nEnter confirms."}]),
        )?;
        let saved = tx.get("board", &id)?;
        assert_eq!(saved["title"], "Existing");
        assert_eq!(saved["owner"], "Design");
        assert_eq!(saved["dependencies"], json!([dep]));
        assert_eq!(saved["history"][1]["previous"]["owner"], "");
        submit(
            tx,
            json!([{"op":"edit","entry":id,"version":2,"title":"Updated","owner":"","body":"More details"}]),
        )?;
        let latest = tx.get("board", &id)?;
        assert_eq!(latest["requirements"], saved["requirements"]);
        assert_eq!(latest["owner"], "");
        let prior = &latest["history"][2]["previous"];
        assert_eq!(prior["version"], 2);
        assert_eq!(prior["owner"], "Design");
        assert_eq!(prior["dependencies"], saved["dependencies"]);
        for key in [
            "history",
            "decision",
            "status",
            "draft",
            "permission",
            "project",
        ] {
            assert!(prior.get(key).is_none());
        }
        let mut recovery = json!({"op":"edit","entry":id,"version":2,"owner":prior["owner"],
            "title":prior["title"],"body":prior["body"],"requirements":prior["requirements"],
            "acceptanceCriteria":prior["acceptanceCriteria"]});
        assert!(submit(tx, json!([recovery])).is_err());
        recovery["version"] = json!(3);
        submit(tx, json!([recovery]))?;
        let restored = tx.get("board", &id)?;
        assert_eq!(restored["version"], 4);
        assert_eq!(restored["owner"], "Design");
        assert_eq!(restored["title"], "Existing");
        assert_eq!(restored["dependencies"], json!([dep]));
        submit(tx, json!([{"op":"approve","entry":id,"version":4}]))?;
        assert!(
            submit(
                tx,
                json!([{"op":"edit","entry":id,"version":5,"owner":"Other"}])
            )
            .is_err()
        );
        assert_eq!(tx.get("board", &dep)?["version"], 2);
        for kind in [
            "tasks",
            "attempts",
            "approvals",
            "messages",
            "effects",
            "runs",
        ] {
            assert!(tx.list(kind)?.is_empty());
        }
        Ok(())
    })
}

#[test]
fn fields_are_bounded_and_permission_checked_before_mutating_a_batch() -> Result<()> {
    fixture(|tx| {
        let a = card(tx, "A")?;
        let b = card(tx, "B")?;
        let change = |permission: i64| -> Result<Value> {
            let request = serde_json::from_value(json!({"permission":permission,"items":[
                {"op":"edit","entry":a,"version":1,"owner":"Team"}
            ]}))?;
            save(tx, "project", "chat", &request)
        };
        assert!(change(2).is_err());
        for (key, invalid) in [
            ("owner", "a".repeat(101)),
            ("owner", "two\nlines".into()),
            ("requirements", "é".repeat(2049)),
            ("acceptanceCriteria", "x".repeat(4097)),
            (
                "acceptanceCriteria",
                "client_secret = \"synthetic-fixture\"".into(),
            ),
        ] {
            let mut item = json!({"op":"edit","entry":b,"version":1});
            item[key] = json!(invalid);
            assert!(
                submit(
                    tx,
                    json!([{"op":"edit","entry":a,"version":1,"owner":"Team"},item])
                )
                .is_err()
            );
        }
        assert_eq!(tx.get("board", &a)?["version"], 1);
        tx.put("settings", &json!({"id":"global","denied":["read"]}))?;
        assert!(change(1).is_err());
        assert!(
            submit(
                tx,
                json!([{"op":"edit","entry":a,"version":1,"owner":"Team"}])
            )
            .is_err()
        );
        tx.put("settings", &json!({"id":"global"}))?;
        change(1)?;
        assert_eq!(tx.get("board", &a)?["owner"], "Team");
        Ok(())
    })
}

#[test]
fn prerequisites_keep_their_source_revision_even_after_field_changes() -> Result<()> {
    fixture(|tx| {
        tx.put("runs",&json!({"id":"build","project":"project","status":"ready_to_test","revision":3,"objective":"Never copy the source"}))?;
        let source = submit(
            tx,
            json!([{"op":"create","source":"run","reference":"build","sourceVersion":3}]),
        )?["entries"][0]
            .clone();
        submit(tx, json!([{"op":"approve","entry":source,"version":1}]))?;
        let created = submit(
            tx,
            json!([{"op":"create","source":"manual","title":"Release","checked":true,
            "owner":"QA","requirements":"Passed tests","acceptanceCriteria":"No regressions","dependencies":[source]}]),
        )?;
        let release = created["entries"][0].as_str().unwrap();
        let saved = tx.get("board", release)?;
        assert_eq!(saved["dependencies"], json!([source]));
        assert_eq!(saved["owner"], "QA");
        tx.put(
            "runs",
            &json!({"id":"build","project":"project","status":"ready_to_test","revision":4}),
        )?;
        assert!(submit(tx, json!([{"op":"approve","entry":release,"version":1}])).is_err());
        submit(tx, json!([{"op":"reopen","entry":source,"version":2}]))?;
        submit(
            tx,
            json!([{"op":"edit","entry":source,"version":3,"owner":"Review","sourceVersion":4}]),
        )?;
        let linked = tx.get("board", source.as_str().unwrap())?;
        assert_eq!(linked["sourceVersion"], 3);
        assert_eq!(linked["history"][3]["previous"]["sourceVersion"], 3);
        assert!(!linked.to_string().contains("Never copy"));
        submit(tx, json!([{"op":"review","entry":source,"version":4}]))?;
        assert!(submit(tx,json!([{"op":"approve","entry":source,"version":5},{"op":"approve","entry":release,"version":1}])).is_err());
        submit(
            tx,
            json!([{"op":"sync","entry":source,"version":5,"sourceVersion":4}]),
        )?;
        submit(
            tx,
            json!([{"op":"approve","entry":source,"version":6},{"op":"approve","entry":release,"version":1}]),
        )?;
        assert_eq!(tx.get("board", release)?["status"], "complete");
        Ok(())
    })
}

#[test]
fn snapshot_retention_keeps_the_complete_event_history() -> Result<()> {
    fixture(|tx| {
        let id = card(tx, "History")?;
        for version in 1..=16 {
            submit(
                tx,
                json!([{"op":"edit","entry":id,"version":version,"owner":format!("Group {version}")}]),
            )?;
        }
        let row = tx.get("board", &id)?;
        let history = row["history"].as_array().unwrap();
        assert_eq!(history.len(), 17);
        assert_eq!(
            history
                .iter()
                .filter(|event| event["previous"].is_object())
                .count(),
            12
        );
        assert_eq!(history[16]["previous"]["owner"], "Group 15");
        Ok(())
    })
}
#[test]
fn mixed_revision_requests_are_atomic_local_and_preserve_approvals() -> Result<()> {
    fixture(|tx| {
        let base = card(tx, "Keep")?;
        let one = card(tx, "First")?;
        let two = card(tx, "Second")?;
        let done = card(tx, "Done")?;
        submit(
            tx,
            json!([
                {"op":"approve","entry":base,"version":1},
                {"op":"reject","entry":one,"version":1,"note":"Old"},
                {"op":"edit","entry":two,"version":1,"dependencies":[one]},
                {"op":"draft","entry":done,"version":1,"note":"Ready"}
            ]),
        )?;
        let kept = tx.get("board", &base)?;
        for invalid in [
            json!({"op":"revise","entry":base,"version":2,"note":"Must preserve"}),
            json!({"op":"revise","entry":one,"version":2,"note":"  "}),
            json!({"op":"revise","entry":two,"version":1,"note":"Stale"}),
            json!({"op":"approve","entry":two,"version":2}),
        ] {
            assert!(
                submit(
                    tx,
                    json!([{"op":"approve","entry":done,"version":2},invalid])
                )
                .is_err()
            );
            assert_eq!(tx.get("board", &done)?["draft"], "Ready");
        }
        let result = submit(
            tx,
            json!([
                {"op":"revise","entry":one,"version":2,"note":"Fix layout"},
                {"op":"revise","entry":two,"version":2,"note":"Check spacing after layout"},
                {"op":"approve","entry":done,"version":2}
            ]),
        )?;
        for key in [&one, &two] {
            let row = tx.get("board", key)?;
            assert_eq!(row["status"], "backlog");
            assert_eq!(row["decision"], "incomplete");
            assert_eq!(row["history"][2]["batch"], result["batch"]);
            assert_eq!(row["history"][2]["op"], "revise");
            assert!(
                submit(
                    tx,
                    json!([{"op":"revise","entry":key,"version":3,"note":"Duplicate"}])
                )
                .is_err()
            );
        }
        assert_eq!(tx.get("board", &one)?["history"][1]["note"], "Old");
        assert_eq!(tx.get("board", &done)?["decision"], "approve");
        assert_eq!(tx.get("board", &base)?, kept);
        for name in [
            "runs",
            "tasks",
            "attempts",
            "effects",
            "approvals",
            "messages",
        ] {
            assert!(tx.list(name)?.is_empty());
        }
        Ok(())
    })
}

#[test]
fn upstream_reapproval_requires_fresh_dependent_review_but_notes_do_not() -> Result<()> {
    fixture(|tx| {
        let base = card(tx, "Foundation")?;
        let middle = card(tx, "Section")?;
        let leaf = card(tx, "Report")?;
        submit(
            tx,
            json!([
                {"op":"edit","entry":middle,"version":1,"dependencies":[base]},
                {"op":"edit","entry":leaf,"version":1,"dependencies":[middle]}
            ]),
        )?;
        submit(
            tx,
            json!([
                {"op":"approve","entry":middle,"version":2},
                {"op":"approve","entry":base,"version":1}
            ]),
        )?;
        let unchanged = tx.get("board", &middle)?;
        submit(
            tx,
            json!([{"op":"annotate","entry":base,"version":2,"note":"Looks good"}]),
        )?;
        submit(tx, json!([{"op":"approve","entry":leaf,"version":2}]))?;
        submit(
            tx,
            json!([
                {"op":"reopen","entry":leaf,"version":3},
                {"op":"reopen","entry":base,"version":3}
            ]),
        )?;
        submit(
            tx,
            json!([
                {"op":"review","entry":leaf,"version":4},
                {"op":"review","entry":base,"version":4}
            ]),
        )?;
        assert!(
            submit(
                tx,
                json!([
                    {"op":"approve","entry":base,"version":5},
                    {"op":"approve","entry":leaf,"version":5}
                ])
            )
            .is_err()
        );
        submit(tx, json!([{"op":"approve","entry":base,"version":5}]))?;
        assert!(submit(tx, json!([{"op":"approve","entry":leaf,"version":5}])).is_err());
        assert_eq!(tx.get("board", &middle)?, unchanged);
        submit(tx, json!([{"op":"reopen","entry":middle,"version":3}]))?;
        submit(tx, json!([{"op":"review","entry":middle,"version":4}]))?;
        submit(
            tx,
            json!([
                {"op":"approve","entry":leaf,"version":5},
                {"op":"approve","entry":middle,"version":5}
            ]),
        )?;
        assert_eq!(tx.get("board", &leaf)?["decision"], "approve");
        Ok(())
    })
}

#[test]
fn review_is_local_and_batch_conflicts_are_atomic() -> Result<()> {
    fixture(|tx| {
        let a = card(tx, "first")?;
        let b = card(tx, "second")?;
        submit(
            tx,
            json!([{"op":"draft","entry":a,"version":1,"note":"fix this"}]),
        )?;
        assert!(submit(tx,json!([{"op":"approve","entry":b,"version":1},{"op":"approve","entry":a,"version":1}])).is_err());
        assert_eq!(tx.get("board", &b)?["status"], "review");
        let batch = submit(
            tx,
            json!([{"op":"approve","entry":b,"version":1},{"op":"incomplete","entry":a,"version":2}]),
        )?;
        let row = tx.get("board", &a)?;
        assert_eq!(row["status"], "working");
        assert_eq!(row["draft"], "");
        assert_eq!(row["history"][1]["note"], "fix this");
        assert_eq!(row["history"][1]["batch"], batch["batch"]);
        assert_eq!(tx.get("board", &b)?["decision"], "approve");
        submit(
            tx,
            json!([{"op":"reopen","entry":b,"version":2},{"op":"reject","entry":a,"version":3,"note":"obsolete"}]),
        )?;
        assert_eq!(tx.get("board", &b)?["status"], "backlog");
        assert_eq!(tx.get("board", &a)?["decision"], "reject");
        for name in [
            "runs",
            "tasks",
            "attempts",
            "effects",
            "approvals",
            "messages",
        ] {
            assert!(tx.list(name)?.is_empty());
        }
        Ok(())
    })
}
#[test]
fn cycles_unknown_ids_and_blocked_approvals_fail_closed() -> Result<()> {
    fixture(|tx| {
        let a = card(tx, "first")?;
        let b = card(tx, "second")?;
        submit(
            tx,
            json!([{"op":"edit","entry":a,"version":1,"title":"first","dependencies":[b]}]),
        )?;
        for prerequisite in [&a, &"missing".to_string()] {
            assert!(submit(tx,json!([{"op":"edit","entry":b,"version":1,"title":"second","dependencies":[prerequisite]}])).is_err());
        }
        assert!(submit(tx, json!([{"op":"approve","entry":a,"version":2}])).is_err());
        submit(
            tx,
            json!([{"op":"approve","entry":a,"version":2},{"op":"approve","entry":b,"version":1}]),
        )?;
        assert_eq!(tx.get("board", &a)?["status"], "complete");
        Ok(())
    })
}
#[test]
fn linked_sources_are_scoped_versioned_references_only() -> Result<()> {
    fixture(|tx| {
        tx.put("runs",&json!({"id":"r","project":"project","status":"working","revision":2,"objective":"private context"}))?;
        tx.put(
            "messages",
            &json!({"id":"m","project":"other","chat":"chat","role":"user","revision":3}),
        )?;
        assert!(
            submit(
                tx,
                json!([{"op":"create","source":"message","reference":"m","sourceVersion":3}])
            )
            .is_err()
        );
        let import = json!([{"op":"create","source":"run","reference":"r","sourceVersion":2}]);
        let added = submit(tx, import.clone())?;
        assert!(submit(tx, import).is_err());
        let key = added["entries"][0].as_str().unwrap();
        assert!(
            !tx.get("board", key)?
                .to_string()
                .contains("private context")
        );
        submit(tx, json!([{"op":"review","entry":key,"version":1}]))?;
        tx.put(
            "runs",
            &json!({"id":"r","project":"project","status":"completed","revision":3}),
        )?;
        assert!(submit(tx, json!([{"op":"approve","entry":key,"version":2}])).is_err());
        submit(
            tx,
            json!([{"op":"sync","entry":key,"version":2,"sourceVersion":3}]),
        )?;
        submit(tx, json!([{"op":"approve","entry":key,"version":3}]))?;
        assert_eq!(tx.get("runs", "r")?["status"], "completed");
        Ok(())
    })
}

#[test]
fn markdown_copies_resolve_forward_edges_and_keep_reviews_as_history_only() -> Result<()> {
    fixture(|tx| {
        let review = json!({"status":"complete","decision":"approve","version":15});
        let tasks = json!([
            {"op":"create","source":"checklist","title":"Finish","imported":review,
            "dependencies":["@1"],"owner":"Team","requirements":"Offline","acceptanceCriteria":"Reloads"},
            {"op":"create","source":"checklist","title":"Start","imported":review,"checked":true}
        ]);
        submit(tx, tasks.clone())?;
        let rows = tx.list("board")?;
        let first = rows.iter().find(|r| r["title"] == "Start").unwrap();
        let last = rows.iter().find(|r| r["title"] == "Finish").unwrap();
        assert_eq!(last["dependencies"], json!([first["id"]]));
        assert_eq!(last["owner"], "Team");
        assert_eq!(last["requirements"], "Offline");
        assert_eq!(last["acceptanceCriteria"], "Reloads");
        for row in &rows {
            assert_eq!(row["status"], "review");
            assert_eq!(row["decision"], "");
            assert_eq!(row["version"], 1);
            assert_eq!(row["history"][0]["imported"], review);
        }
        assert!(submit(tx, json!([{"op":"approve","entry":last["id"],"version":1}])).is_err());
        let mut second = tasks;
        second[1]["imported"] = json!({"status":"working","decision":"incomplete","version":2});
        second[1]["checked"] = json!(false);
        submit(tx, second)?;
        let copies = tx.list("board")?;
        let new_first = copies.iter().find(|r| r["status"] == "working").unwrap();
        let new_last = copies
            .iter()
            .find(|r| r["id"] != last["id"] && r["title"] == "Finish")
            .unwrap();
        assert_eq!(new_last["dependencies"], json!([new_first["id"]]));
        for name in [
            "runs",
            "tasks",
            "attempts",
            "approvals",
            "messages",
            "effects",
        ] {
            assert!(tx.list(name)?.is_empty());
        }
        Ok(())
    })
}

#[test]
fn malformed_markdown_graph_or_review_rolls_back_the_whole_batch() -> Result<()> {
    fixture(|tx| {
        let existing = card(tx, "Keep")?;
        let copy = json!({"op":"create","source":"checklist","title":"Copy",
            "imported":{"status":"complete","decision":"reject","version":4}});
        let edit = json!({"op":"edit","entry":existing,"version":1,"owner":"Changed","dependencies":["@1"]});
        for deps in [
            json!(["@0"]),
            json!(["@1"]),
            json!(["@2"]),
            json!(["unknown"]),
            json!([existing]),
        ] {
            let mut bad = copy.clone();
            bad["dependencies"] = deps;
            assert!(submit(tx, json!([edit, bad])).is_err());
        }
        for field in ["decision", "status", "version", "permission", "note"] {
            let mut bad = copy.clone();
            bad["imported"][field] = json!("unexpected");
            assert!(submit(tx, json!([edit, bad])).is_err());
        }
        assert!(
            submit(
                tx,
                json!([{"op":"edit","entry":existing,"version":1,"imported":copy["imported"]}])
            )
            .is_err()
        );
        assert_eq!(tx.list("board")?.len(), 1);
        assert_eq!(tx.get("board", &existing)?["owner"], "");
        submit(tx, json!([edit, copy]))?;
        let saved = tx.get("board", &existing)?;
        let parent = tx.get("board", saved["dependencies"][0].as_str().unwrap())?;
        assert_eq!(parent["status"], "review");
        assert_eq!(parent["decision"], "");
        assert_eq!(saved["history"][1]["previous"]["owner"], "");
        assert!(submit(tx, json!([edit, copy])).is_err());
        assert_eq!(tx.list("board")?.len(), 2);
        Ok(())
    })
}

#[test]
fn checkpoint_survives_restart_and_rolling_history_and_restores_only_selected_fields() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let root = crate::projects::canonical_root(dir.path())?;
    let (_held, folder) = crate::projects::identity::identify(&root)?;
    let file = dir.path().join("example.sqlite");
    let key = {
        let mut db = crate::store::open(&file)?;
        let tx = Tx(db.transaction()?, dir.path());
        tx.put("settings", &json!({"id":"global"}))?;
        tx.put(
            "projects",
            &json!({"id":"project","permission":1,"root":root,"folderId":folder}),
        )?;
        let key = card(&tx, "Keyboard support")?;
        submit(
            &tx,
            json!([{"op":"edit","entry":key,"version":1,"owner":"Tester","requirements":"Enter submits","acceptanceCriteria":"Keyboard test"}]),
        )?;
        submit(
            &tx,
            json!([{"op":"annotate","entry":key,"version":2,"note":"Keep this note"}]),
        )?;
        submit(
            &tx,
            json!([{"op":"checkpoint","entry":key,"version":3,"checkpointName":"  First pass  "}]),
        )?;
        for version in 4..=18 {
            submit(
                &tx,
                json!([{"op":"edit","entry":key,"version":version,"owner":"Team","requirements":"New goal","title":format!("Round {version}")}]),
            )?;
        }
        submit(
            &tx,
            json!([{"op":"draft","entry":key,"version":19,"note":"Unsatisfied"}]),
        )?;
        tx.commit()?;
        key
    };
    let mut db = crate::store::open(&file)?;
    let tx = Tx(db.transaction()?, dir.path());
    let saved = tx.get("board", &key)?;
    assert_eq!(saved["history"][3]["checkpoint"]["name"], "First pass");
    assert!(saved["history"][4]["previous"].is_null());
    submit(
        &tx,
        json!([{"op":"restore","entry":key,"version":20,"checkpointVersion":3,"restoreFields":["owner","title"]}]),
    )?;
    let restored = tx.get("board", &key)?;
    assert_eq!(restored["owner"], "Tester");
    assert_eq!(restored["requirements"], "New goal");
    assert_eq!(restored["title"], "Keyboard support");
    assert_eq!(restored["draft"], "Unsatisfied");
    assert_eq!(restored["status"], "review");
    assert_eq!(restored["decision"], "");
    assert_eq!(restored["history"][2]["note"], "Keep this note");
    assert_eq!(restored["history"][19]["previous"]["title"], "Round 18");
    assert_eq!(
        restored["history"][19]["checkpoint"]["fields"],
        json!(["owner", "title"])
    );
    submit(
        &tx,
        json!([{"op":"retire","entry":key,"version":21,"checkpointVersion":3}]),
    )?;
    let retired = tx.get("board", &key)?;
    assert_eq!(
        retired["history"][3]["checkpoint"],
        json!({"name":"First pass","version":3})
    );
    assert!(submit(&tx, json!([{"op":"branch","entry":key,"version":22,"checkpointVersion":3,"title":"From retired"}])).is_err());
    Ok(())
}

#[test]
fn checkpoint_bookmarks_only_current_commits_and_does_not_copy_access() -> Result<()> {
    fixture(|tx| {
        let commit = "a".repeat(40);
        tx.put(
            "runs",
            &json!({"id":"r","project":"project","status":"completed",
            "revision":3,"commit":commit,"objective":"Private source text"}),
        )?;
        let key = submit(
            tx,
            json!([{"op":"create","source":"run","reference":"r","sourceVersion":3}]),
        )?["entries"][0]
            .clone();
        let save_point = |version: i64, name: &str| {
            submit(
                tx,
                json!([{"op":"checkpoint","entry":key,"version":version,"checkpointName":name}]),
            )
        };
        save_point(1, "First")?;
        let card = tx.get("board", key.as_str().unwrap())?;
        let point = &card["history"][1]["checkpoint"];
        assert_eq!(
            point["versionRef"],
            json!({"run":"r","revision":3,"commit":commit})
        );
        assert!(!point["snapshot"].to_string().contains(&commit));
        assert!(!card.to_string().contains("Private source"));
        let copy = submit(
            tx,
            json!([{"op":"branch","entry":key,"version":2,
            "checkpointVersion":1,"title":"New idea"}]),
        )?;
        let fork = tx.get("board", copy["entries"][0].as_str().unwrap())?;
        assert!(!fork.to_string().contains(&commit));
        assert_eq!(fork["run"], "");
        tx.put(
            "runs",
            &json!({"id":"r","project":"project","status":"completed",
            "revision":4,"commit":"b".repeat(40)}),
        )?;
        save_point(2, "Changed source")?;
        let updated = tx.get("board", key.as_str().unwrap())?;
        assert!(
            updated["history"][2]["checkpoint"]
                .get("versionRef")
                .is_none()
        );
        assert_eq!(updated["history"][1]["checkpoint"], *point);
        submit(
            tx,
            json!([{"op":"retire","entry":key,"version":3,"checkpointVersion":1}]),
        )?;
        let retired = tx.get("board", key.as_str().unwrap())?;
        assert!(!retired.to_string().contains(&commit));
        assert!(tx.list("tasks")?.is_empty());
        Ok(())
    })
}

#[test]
fn closed_card_can_branch_without_copying_sources_approvals_or_drafts() -> Result<()> {
    fixture(|tx| {
        let prerequisite = card(tx, "Prerequisite")?;
        submit(
            tx,
            json!([{"op":"approve","entry":prerequisite,"version":1}]),
        )?;
        tx.put("runs",&json!({"id":"build","project":"project","status":"ready_to_test","revision":5,"objective":"Restricted source"}))?;
        let key = submit(tx,json!([{"op":"create","source":"run","reference":"build","sourceVersion":5,
            "owner":"Team","dependencies":[prerequisite],"requirements":"Test","acceptanceCriteria":"Pass"}]))?["entries"][0].as_str().unwrap().to_string();
        submit(
            tx,
            json!([{"op":"approve","entry":key,"version":1,"note":"Human approval"}]),
        )?;
        submit(
            tx,
            json!([{"op":"draft","entry":key,"version":2,"note":"Local feedback"}]),
        )?;
        submit(
            tx,
            json!([{"op":"checkpoint","entry":key,"version":3,"checkpointName":"Golden"}]),
        )?;
        let before = tx.get("board", &key)?;
        let snapshot = &before["history"][2]["checkpoint"]["snapshot"];
        assert_eq!(snapshot.as_object().unwrap().len(), 6);
        for key in [
            "run",
            "reference",
            "sourceVersion",
            "decision",
            "draft",
            "history",
        ] {
            assert!(snapshot.get(key).is_none());
        }
        let branch = json!({"op":"branch","entry":key,"version":4,"checkpointVersion":3,"title":"Alternative"});
        for (field, value) in [
            ("version", json!(3)),
            ("checkpointVersion", json!(1)),
            ("run", json!("build")),
            ("checked", json!(true)),
            ("dependencies", json!([])),
        ] {
            let mut bad = branch.clone();
            bad[field] = value;
            assert!(submit(tx, json!([bad])).is_err());
        }
        assert!(submit(tx,json!([{"op":"restore","entry":key,"version":4,"checkpointVersion":3,"restoreFields":["owner"]}])).is_err());
        let receipt = submit(tx, json!([branch]))?;
        let copy = tx.get("board", receipt["entries"][0].as_str().unwrap())?;
        assert_eq!(copy["version"], 1);
        assert_eq!(copy["source"], "manual");
        assert_eq!(copy["status"], "backlog");
        assert_eq!(copy["title"], "Alternative");
        assert_eq!(copy["owner"], "Team");
        assert_eq!(copy["dependencies"], json!([prerequisite]));
        assert_eq!(copy["history"].as_array().unwrap().len(), 1);
        assert_eq!(copy["history"][0]["checkpoint"]["origin"], key);
        for field in ["draft", "decision", "reference", "run"] {
            assert_eq!(copy[field], "");
        }
        for phrase in ["Restricted source", "Local feedback", "Human approval"] {
            assert!(!copy.to_string().contains(phrase));
        }
        assert_eq!(tx.get("board", &key)?, before);
        assert!(submit(tx, json!([{"op":"approve","entry":copy["id"],"version":1}])).is_err());
        for kind in ["tasks", "attempts", "effects", "approvals", "messages"] {
            assert!(tx.list(kind)?.is_empty());
        }
        Ok(())
    })
}

#[test]
fn stale_or_invalid_checkpoint_and_cyclic_restore_leave_the_board_untouched() -> Result<()> {
    fixture(|tx| {
        let a = card(tx, "A")?;
        let b = card(tx, "B")?;
        for name in [
            " ",
            "unsafe\nname",
            "client_secret = \"synthetic-fixture\"",
            &"x".repeat(81),
        ] {
            assert!(
                submit(
                    tx,
                    json!([{"op":"checkpoint","entry":a,"version":1,"checkpointName":name}])
                )
                .is_err()
            );
        }
        submit(
            tx,
            json!([{"op":"edit","entry":a,"version":1,"dependencies":[b]}]),
        )?;
        submit(
            tx,
            json!([{"op":"checkpoint","entry":a,"version":2,"checkpointName":"Before"}]),
        )?;
        assert!(
            submit(
                tx,
                json!([{"op":"checkpoint","entry":a,"version":3,"checkpointName":"before"}])
            )
            .is_err()
        );
        submit(
            tx,
            json!([{"op":"edit","entry":a,"version":3,"dependencies":[],"owner":"Lead"},
            {"op":"edit","entry":b,"version":1,"dependencies":[a]}]),
        )?;
        let before = tx.get("board", &a)?;
        for fields in [
            json!([]),
            json!(["decision"]),
            json!(["owner", "owner"]),
            json!(["dependencies", "owner"]),
        ] {
            assert!(submit(tx,json!([{"op":"restore","entry":a,"version":4,"checkpointVersion":2,"restoreFields":fields}])).is_err());
        }
        assert!(submit(tx,json!([{"op":"restore","entry":a,"version":3,"checkpointVersion":2,"restoreFields":["owner"]}])).is_err());
        assert_eq!(tx.get("board", &a)?, before);
        submit(
            tx,
            json!([{"op":"restore","entry":a,"version":4,"checkpointVersion":2,"restoreFields":["owner"]}]),
        )?;
        assert_eq!(tx.get("board", &a)?["dependencies"], json!([]));
        Ok(())
    })
}

#[test]
fn linked_worker_changes_recheck_scope_approvals_and_preserve_the_plan() -> Result<()> {
    fixture(|tx| {
        let mut project = tx.get("projects", "project")?;
        project["trusted"] = json!(true);
        project["trustId"] = json!("trust");
        tx.put("projects", &project)?;
        tx.put("approvals",&json!({"id":"trust","project":"project","operation":"trust","source":"desktop","status":"active","root":crate::store::hash(s(&project,"root")),"folderId":project["folderId"]}))?;
        tx.put(
            "chats",
            &json!({"id":"chat","branch":"main","project":"project","revision":1}),
        )?;
        let run = json!({"id":"run","project":"project","chat":"chat","branch":"main","permission":1,"sessionReads":[],"editing":true,"status":"working","revision":1,"objective":"Edit layout","options":{"access":"write","astra":"standard"}});
        tx.put("runs", &run)?;
        crate::plan::build(
            tx,
            &run,
            &serde_json::from_value::<Vec<crate::plan::Assignment>>(json!([
                {"objective":"Edit layout","specialty":"Layout","paths":["layout.ts"]},
                {"objective":"Edit colors","specialty":"Colors","paths":["colors.ts"]}
            ]))?,
            None,
        )?;
        let tasks = crate::plan::for_run(tx, &run)?;
        let first = tasks.iter().find(|t| t["number"] == 1).unwrap();
        let other = tasks.iter().find(|t| t["number"] == 2).unwrap();
        let key = s(first, "id");
        let entry = submit(
            tx,
            json!([{"op":"create","source":"run","reference":"run","sourceVersion":1}]),
        )?["entries"][0]
            .clone();
        let saved = tx.get("board", entry.as_str().unwrap())?;
        let apply = |change: Value| {
            crate::intent::handle(
                tx,
                &serde_json::from_value(json!({
                    "id":id(),"project":"project","chat":"chat","branch":"main","expected":1,
                    "action":{"kind":"boardWorker","change":change}
                }))?,
                std::path::Path::new("."),
                false,
            )
        };
        let change = json!({"entry":entry,"version":1,"permission":1,"task":key,"worker":first["worker"],"status":"queued","revision":1,"specialty":" Keyboard accessibility "});
        for (key, value) in [
            ("version", json!(2)),
            ("permission", json!(2)),
            ("revision", json!(0)),
            ("worker", other["worker"].clone()),
            ("status", json!("working")),
            ("specialty", json!("short\nline")),
            (
                "specialty",
                json!("Create original sound effects from scratch"),
            ),
            ("provider", json!({"revision":1,"team":"dev"})),
        ] {
            let mut invalid = change.clone();
            invalid[key] = value;
            assert!(apply(invalid).is_err(), "{key}");
        }
        tx.0.execute("INSERT INTO leases VALUES('slot',?,'token',1)", [key])?;
        assert!(apply(change.clone()).is_err());
        tx.0.execute("DELETE FROM leases WHERE owner=?", [key])?;
        let mut approved = saved.clone();
        approved["id"] = json!("another");
        approved["decision"] = json!("approve");
        tx.put("board", &approved)?;
        assert!(apply(change.clone()).is_err());
        approved["decision"] = json!("");
        tx.put("board", &approved)?;
        let mut waiting = saved.clone();
        waiting["dependencies"] = json!(["another"]);
        tx.put("board", &waiting)?;
        assert!(apply(change.clone()).is_err());
        tx.put("board", &saved)?;
        let mut attempted = first.clone();
        attempted["attempts"] = json!(1);
        tx.put("tasks", &attempted)?;
        assert!(apply(change.clone()).is_err());
        tx.put("tasks", first)?;
        apply(change.clone())?;
        assert!(apply(change.clone()).is_err());
        let task = tx.get("tasks", key)?;
        assert_eq!(task["specialty"], "Keyboard accessibility");
        assert_eq!(task["revision"], 2);
        for field in [
            "status",
            "paths",
            "dependencies",
            "criteria",
            "objective",
            "outputChecks",
            "resolvedMode",
            "provider",
        ] {
            assert_eq!(task[field], first[field]);
        }
        assert_eq!(&tx.get("tasks", s(other, "id"))?, other);
        assert_eq!(tx.get("runs", "run")?, run);
        assert_eq!(tx.get("board", entry.as_str().unwrap())?, saved);
        assert!(tx.scoped("plans", "project", None)?.iter().any(|p| {
            p["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["id"] == first["id"] && t["specialty"] == task["specialty"])
        }));
        let mut policy = crate::providers::settings(&tx.0, json!({"op":"get"}))?["policy"].clone();
        policy["enabled"] = json!(true);
        policy["teams"] = json!([{"id":"dev","name":"Dev","roles":[],"workers":[]}]);
        crate::providers::settings(&tx.0, json!({"op":"save","expected":0,"policy":policy}))?;
        let mut route = change;
        route["revision"] = json!(2);
        route["specialty"] = Value::Null;
        route["provider"] = json!({"revision":1,"team":"dev"});
        apply(route)?;
        let routed = tx.get("tasks", key)?;
        assert_eq!(routed["provider"]["team"], "dev");
        assert_eq!(routed["status"], "queued");
        assert!(tx.scoped("attempts", "project", None)?.is_empty());
        let transfer = json!({"entry":entry,"version":1,"permission":1,"task":key,
            "worker":routed["worker"],"status":"queued","revision":routed["revision"],
            "exchange":{"task":other["id"],"worker":other["worker"],"status":"queued",
                "revision":other["revision"]}});
        let mut invalid = transfer.clone();
        invalid["exchange"]["revision"] = json!(5);
        assert!(apply(invalid).is_err());
        for (field, value) in [
            ("attempts", json!(1)), ("status", json!("completed")), ("tree", json!("saved")),
            ("denied", json!(["read"])), ("paths", first["paths"].clone()),
            ("role", json!("critic")), ("dependencies", json!([key])),
            ("provider",json!({"revision":999,"team":"dev"})),
        ] {
            let mut changed = other.clone();
            changed[field] = value;
            tx.put("tasks", &changed)?;
            assert!(apply(transfer.clone()).is_err(), "{field}");
            assert_eq!(tx.get("tasks", key)?, routed);
        }
        tx.put("tasks", other)?;
        apply(transfer.clone())?;
        assert!(apply(transfer).is_err());
        for (before, incoming) in [(&routed, other), (other, &routed)] {
            let updated = tx.get("tasks", s(before,"id"))?;
            for field in ["worker", "number", "status", "specialty", "provider", "dependencies"] {
                assert_eq!(updated[field], before[field]);
            }
            for field in ["objective", "paths", "criteria", "outputs", "outputChecks"] {
                assert_eq!(updated[field], incoming[field]);
            }
            assert_eq!(n(&updated,"revision"), n(before,"revision")+1);
        }
        assert!(tx.scoped("attempts", "project", None)?.is_empty());
        Ok(())
    })
}

#[test]
fn revision_checkpoints_share_one_batch_and_restore_only_selected_fields() -> Result<()> {
    fixture(|tx| {
        let first = card(tx, "First draft")?;
        let second = card(tx, "Second draft")?;
        let done = card(tx, "Keep")?;
        submit(tx, json!([
            {"op":"edit","entry":first,"version":1,"owner":"Design","requirements":"Small screen"},
            {"op":"checkpoint","entry":second,"version":1,"checkpointName":"Baseline"},
            {"op":"draft","entry":done,"version":1,"note":"Ready"}
        ]))?;
        let original = tx.get("board", &first)?;
        let untouched = tx.get("board", &done)?;
        let batch = |name: &str| submit(tx, json!([
            {"op":"approve","entry":done,"version":2},
            {"op":"revise","entry":first,"version":2,"note":"Fit title","checkpointName":name},
            {"op":"revise","entry":second,"version":2,"note":"Adjust height","checkpointName":name}
        ]));
        assert!(batch("baseline").is_err());
        assert_eq!(tx.get("board", &first)?, original);
        assert_eq!(tx.get("board", &done)?, untouched);
        let receipt = batch("Before updates")?;
        let accepted = tx.get("board", &done)?;
        assert_eq!(accepted["decision"], "approve");
        assert!(accepted["history"][1]["checkpoint"].is_null());
        for key in [&first, &second] {
            let row = tx.get("board", key)?;
            let latest = row["history"].as_array().unwrap().last().unwrap();
            assert_eq!(row["version"], 3);
            assert_eq!(row["status"], "backlog");
            assert_eq!(latest["op"], "revise");
            assert_eq!(latest["batch"], receipt["batch"]);
            assert_eq!(latest["checkpoint"]["version"], 2);
            assert_eq!(latest["checkpoint"]["name"], "Before updates");
            let saved = &latest["checkpoint"]["snapshot"];
            assert_eq!(saved["title"], row["title"]);
            assert!(saved.get("draft").is_none() && saved.get("decision").is_none());
        }
        assert!(submit(tx,json!([{"op":"checkpoint","entry":first,"version":3,"checkpointName":"Before updates"}])).is_err());
        submit(tx,json!([{"op":"edit","entry":first,"version":3,"owner":"QA","requirements":"Large screen"}]))?;
        submit(tx,json!([{"op":"restore","entry":first,"version":4,"checkpointVersion":2,"restoreFields":["owner"]}]))?;
        let restored = tx.get("board", &first)?;
        assert_eq!(restored["owner"], "Design");
        assert_eq!(restored["requirements"], "Large screen");
        assert_eq!(restored["status"], "review");
        submit(tx,json!([{"op":"retire","entry":second,"version":3,"checkpointVersion":2}]))?;
        let retired = tx.get("board", &second)?;
        assert!(retired["history"][2]["checkpoint"]["snapshot"].is_null());
        assert_eq!(retired["history"][2]["note"],"Adjust height");
        assert_eq!(tx.get("board", &done)?, accepted);
        assert!(tx.list("runs")?.is_empty() && tx.list("tasks")?.is_empty());
        Ok(())
    })
}
