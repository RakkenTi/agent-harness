use super::*;

use std::{cell::RefCell, fs};

fn text(body: &str) -> Value {
    json!({"title":"Welcome","note":"","body":body})
}
fn game(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    fs::write(path.join("article.txt"), "sample")?;
    Ok(())
}
#[derive(Default)]
pub(super) struct Fixture {
    state: RefCell<Value>,
    sent: RefCell<Vec<Write>>,
    reads: RefCell<Vec<Read>>,
    timeout: std::cell::Cell<bool>,
}
impl Fixture {
    fn new() -> Self {
        Self {
            state: RefCell::new(json!({
                "card":{"id":9,"state":"Done","priority":"High","title":"A quiet arrival","updated":"now","snapshot":"one","entry__key":"page/0","entry_version":2,"comments":[]},
                "entry":{"key":"page/0","version":2,"status":"Approved","source":text("Before"),"approved":text("After"),"draft":text("PRIVATE_UNPUBLISHED"),"history":[{"number":2,"content":"PRIVATE_HISTORY"}]},
                "request":{"id":7,"key":"diagram/2","summary":"Return light","state":"Queued","revision":4,"edition":1,"worker":"","reviewer":"owner","stale":false,"criteria":"visible","discussion":[]},
                "design":{"key":"diagram/2","version":1,"title":"Beacon","source":{"phase":"Arrival"},"draft":{"note":"PRIVATE_DESIGN"}},
                "preview":{"key":"page/0","text":text("After")}
            })),
            ..Default::default()
        }
    }
}
impl Source for Fixture {
    fn read(&self, call: Read) -> Result<Value> {
        self.reads.borrow_mut().push(call.clone());
        let v = self.state.borrow();
        let card = &v["card"];
        let task = fields(card, &["id", "title", "priority", "feedback", "updated"]);
        Ok(match call {
            Read::Pending if matches!(s(card, "feedback"), "Integrated" | "No game change") => {
                json!({"pending":true,"tasks":[]})
            }
            Read::Pending => json!({"pending":true,"tasks":[task]}),
            Read::Task(9) => card.clone(),
            Read::Queue => json!({"requests":[v["request"]]}),
            Read::Request(7) => v["request"].clone(),
            Read::Library => {
                json!({"entries":[fields(&v["entry"],&["key","version","status"]),{"key":"book/notes","title":"PRIVATE_NOTEBOOK"}]})
            }
            Read::Writing(k) if k == "page/0" => v["entry"].clone(),
            Read::Designs => json!({"designs":[v["design"]]}),
            Read::Design(k) if k == "diagram/2" => v["design"].clone(),
            Read::Tasks => json!({"tasks":v["board"]}),
            Read::Preview(k) if k == "page/0" => v["preview"].clone(),
            _ => bail!("Unauthorised test reference."),
        })
    }
    fn write(&self, call: Write) -> Result<Value> {
        let mut v = self.state.borrow_mut();
        self.sent.borrow_mut().push(call.clone());
        let response = match call {
            Write::Feedback(d) => {
                assert_eq!(d["snapshot"], v["card"]["snapshot"]);
                v["card"]["feedback"] = d["outcome"].clone();
                let mut body = format!("{}\n{}", s(&d, "outcome"), s(&d, "summary"));
                if d["outcome"] == "Integrated" {
                    body.push_str(&format!(
                        "\nIn game · {}\nVerified · {}\nCommit · {}",
                        s(&d, "where"),
                        s(&d, "tests"),
                        s(&d, "commit")
                    ));
                }
                v["card"]["comments"] =
                    json!([{"author":format!("Agent · {}",s(&d,"worker")),"text":body}]);
                json!({"id":9,"feedback":d["outcome"],"posted":true})
            }
            Write::Report(d) => {
                assert_eq!(d["revision"], v["request"]["revision"]);
                v["request"]["state"] = json!(match s(&d, "op") {
                    "ready" => "Ready to test",
                    "blocked" => "In review",
                    _ => "In development",
                });
                v["request"]["worker"] = d["worker"].clone();
                v["request"]["revision"] = json!(n(&d, "revision") + 1);
                v["request"]["commit"] = d["commit"].clone();
                v["request"]["discussion"] = json!([{"author":format!("Agent · {}",s(&d,"worker")),"text":format!("{} · {}",s(&v["request"],"state"),s(&d,"note"))}]);
                v["request"].clone()
            }
            Write::Proposal(d) => {
                v["board"] = json!([{"id":11,"title":d["title"],"description":d["description"],"entry__key":d["entry"]}]);
                json!({"id":11})
            }
            Write::Sync(k) => {
                assert_eq!(k, "page/0");
                v["entry"]["source"] = v["preview"]["text"].clone();
                v["entry"]["status"] = json!("Integrated");
                json!({"key":k,"status":"Integrated"})
            }
        };
        if self.timeout.replace(false) {
            bail!("Simulated network interruption after delivery.");
        }
        Ok(response)
    }
}
fn harness() -> Result<(tempfile::TempDir, Harness, Value)> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("scene");
    game(&root)?;
    let h = Harness::open(&dir.path().join("profile"))?;
    let p=h.write(|tx|{
        let pid=projects::add(tx,root.to_str().unwrap(),h.profile())?;
        let mut p=tx.get("projects",pid.as_str().unwrap())?;crate::extensions::fixture(&mut p);
        for (k,v) in json!({"git":true,"trusted":true,"trustId":"test","connector":true,"connectorGrant":"link","connectorRevision":1,"connectorIdentity":"fake","connectorInterval":2,"applyWriting":true}).as_object().unwrap(){p[k]=v.clone();}
        tx.put("approvals",&json!({"id":"test","project":p["id"],"folderId":p["folderId"],"operation":"trust","status":"active","source":"desktop","root":hash(s(&p,"root"))}))?;
        tx.put("approvals",&json!({"id":"link","project":p["id"],"operation":"connector","source":"desktop","status":"active","revision":1,"root":hash(s(&p,"root"))}))?;
        tx.put("projects",&p)?;Ok(p)
    })?;
    Ok((dir, h, p))
}
#[test]
fn writer_revisions_stay_private_and_significant_changes_wait() -> Result<()> {
    let (_dir, h, p) = harness()?;
    let f = Fixture::new();
    let pid = s(&p, "id");
    h.poll_connector(&p, &f, 1000)?;
    assert_eq!(h.poll_connector(&p, &f, 2000)?["changed"], 0);
    let snapshot = h.snapshot()?;
    assert_eq!(snapshot["writing"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["runs"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["runs"][0]["background"], true);
    assert!(!snapshot.to_string().contains("PRIVATE_"));
    for area in ["design", "writing"] {
        let item = key(
            pid,
            area,
            if area == "design" {
                "diagram/2"
            } else {
                "page/0"
            },
        );
        assert!(!h.detail(&p, &f, &item)?.to_string().contains("PRIVATE_"));
    }
    h.connector_failure(&p, "offline", 2100)?;
    assert!(n(&h.project(pid)?, "connectorDue") > 2100);
    f.state.borrow_mut()["entry"]["version"] = json!(3);
    f.state.borrow_mut()["entry"]["approved"] = text("Requires 50 damage to unlock.");
    h.poll_connector(&p, &f, 900000)?;
    let state = h.snapshot()?;
    assert_eq!(state["writing"][0]["status"], "superseded");
    assert_eq!(state["writing"][1]["status"], "needs_decision");
    assert_eq!(state["runs"].as_array().unwrap().len(), 1);
    let mut a = ConnectorAction {
        op: "approveImpact".into(),
        item: s(&state["writing"][1], "id").into(),
        key: "page/0".into(),
        version: 2,
        ..Default::default()
    };
    assert!(h.approve_impact(&p, &a, "stale").is_err());
    a.version = 3;
    h.approve_impact(&p, &a, "manual")?;
    assert_eq!(h.snapshot()?["runs"].as_array().unwrap().len(), 2);
    assert!(f.sent.borrow().is_empty());
    assert_eq!(h.project(pid)?["connectorLast"], 900000);
    Ok(())
}
#[test]
fn reject_duplicates_no_approval_no_notebook() -> Result<()> {
    let (_dir, h, p) = harness()?;
    let f = Fixture::new();
    let mut a = ConnectorAction {
        op: "draft".into(),
        key: "page/0".into(),
        summary: "A provisional suggestion".into(),
        paths: vec!["stage.gd".into()],
        ..Default::default()
    };
    let first = h.proposal(&p, &a)?;
    assert_eq!(h.proposal(&p, &a)?, first);
    a.item = s(&first, "id").into();
    a.op = "reject".into();
    h.proposal(&p, &a)?;
    a.op = "draft".into();
    a.summary = "A  provisional suggestion".into();
    assert!(h.proposal(&p, &a).is_err());
    a.key = "book/private".into();
    assert!(h.proposal(&p, &a).is_err());
    for op in [
        "approve",
        "publish",
        "announce",
        "markCanonical",
        "complete",
    ] {
        a.op = op.into();
        assert!(h.connector_operation(&p, &f, "try", &a).is_err());
    }
    assert!(f.sent.borrow().is_empty());
    Ok(())
}

#[test]
fn recheck_lost_reply_deduplicate_and_separate_queue() -> Result<()> {
    let (_dir, h, p) = harness()?;
    let f = Fixture::new();
    let pid = s(&p, "id");
    h.poll_connector(&p, &f, 100)?;
    let fb = ConnectorAction {
        op: "feedback".into(),
        key: "9".into(),
        item: key(pid, "board", "9"),
        version: 100,
        kind: "Blocked".into(),
        summary: "Awaiting a gameplay decision on the beacon.".into(),
        ..Default::default()
    };
    f.timeout.set(true);
    let ack = h.deliver(&p, &f, "one", &fb)?;
    assert_eq!(ack["status"], "delivered");
    assert_eq!(f.sent.borrow().len(), 1);
    assert_eq!(h.deliver(&p, &f, "two", &fb)?["id"], ack["id"]);
    assert_eq!(f.sent.borrow().len(), 1);
    let mut bad = fb.clone();
    bad.kind = "Integrated".into();
    assert!(h.deliver(&p, &f, "missing-proof", &bad).is_err());
    f.state.borrow_mut()["card"]["snapshot"] = json!("newer");
    assert!(h.deliver(&p, &f, "outdated", &fb).is_err());
    let mut claim = ConnectorAction {
        op: "claim".into(),
        key: "7".into(),
        item: key(pid, "queue", "7"),
        version: 4,
        ..Default::default()
    };
    assert_eq!(h.deliver(&p, &f, "claim", &claim)?["status"], "delivered");
    assert!(h.deliver(&p, &f, "duplicate", &claim).is_err());
    h.poll_connector(&p, &f, 200)?;
    claim.op = "progress".into();
    claim.version = 5;
    claim.summary = "Testing both seats.".into();
    assert_eq!(
        h.deliver(&p, &f, "progress", &claim)?["status"],
        "delivered"
    );
    assert_eq!(f.sent.borrow().len(), 3);
    assert_eq!(h.snapshot()?["receipts"].as_array().unwrap().len(), 3);
    assert_eq!(h.snapshot()?["runs"][0]["publication"], "none");
    Ok(())
}
#[test]
fn proposal_sent_only_as_board_request_with_no_approval_transition() -> Result<()> {
    let (_dir, h, p) = harness()?;
    let f = Fixture::new();
    h.poll_connector(&p, &f, 100)?;
    let mut a = ConnectorAction {
        op: "draft".into(),
        summary: "The harbor went quiet.".into(),
        key: "page/0".into(),
        ..Default::default()
    };
    a.item = s(&h.proposal(&p, &a)?, "id").to_owned();
    a.op = "sendProposal".into();
    assert_eq!(h.deliver(&p, &f, "send", &a)?["status"], "delivered");
    assert!(h.deliver(&p, &f, "again", &a).is_err());
    let sent = f.sent.borrow();
    assert_eq!(sent.len(), 1);
    let Write::Proposal(payload) = &sent[0] else {
        panic!()
    };
    assert_eq!(payload["entry"], "page/0");
    assert_eq!(payload.as_object().unwrap().len(), 4);
    assert_eq!(
        f.state.borrow()["entry"]["draft"],
        text("PRIVATE_UNPUBLISHED")
    );
    assert!(
        h.snapshot()?["writing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["status"] == "submitted")
    );
    Ok(())
}

#[test]
fn tray_time_jump_reconnect_and_stale_linked_material() -> Result<()> {
    let (dir, h, p) = harness()?;
    let f = Fixture::new();
    let pid = s(&p, "id");
    let now = crate::store::now();
    h.write(|tx| {
        let mut settings = tx.get("settings", "global")?;
        settings["tray"] = json!(true);
        tx.put("settings", &settings)?;
        tx.put(
            "memory",
            &json!({"id":"local-fact","project":pid,"source":"Connector page/0","stale":false}),
        )?;
        tx.put(
            "decisions",
            &json!({"id":"choice","project":pid,"lore":["page/0"],"evidence":["proof"]}),
        )?;
        tx.put(
            "evidence",
            &json!({"id":"proof","project":pid,"status":"passed"}),
        )
    })?;
    h.poll_connector(&p, &f, now)?;
    let run = h.snapshot()?["runs"][0].clone();
    h.connector_context(&p, &run, &f)?;
    assert!(
        !h.snapshot()?["runs"][0]["connectorInputs"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(h.project(pid)?["connectorDue"], now + 120000);
    drop(h);
    let h = Harness::open(&dir.path().join("profile"))?;
    assert!(yes(&h.snapshot()?["settings"][0], "tray"));
    let wake = now + 3 * 86400000;
    assert!(n(&h.project(pid)?, "connectorDue") <= wake);
    f.state.borrow_mut()["entry"]["version"] = json!(3);
    f.state.borrow_mut()["entry"]["approved"] = text("After the storm");
    h.poll_connector(&p, &f, wake)?;
    assert_eq!(h.poll_connector(&p, &f, wake + 1)?["changed"], 0);
    assert_eq!(h.snapshot()?["memory"][0]["stale"], true);
    assert_eq!(h.snapshot()?["decisions"][0]["needsReview"], true);
    assert_eq!(h.snapshot()?["evidence"][0]["status"], "stale");
    assert_eq!(h.snapshot()?["writing"].as_array().unwrap().len(), 2);
    assert!(h.check_writing(&p, &run, &f).is_err());
    h.set_trust(pid, 1, false)?;
    assert!(h.poll_connector(&p, &f, wake + 120000).is_err());
    Ok(())
}
#[test]
fn incomplete_destination_receipt_remains_held_across_restart() -> Result<()> {
    let (dir, h, p) = harness()?;
    let f = Fixture::new();
    let pid = s(&p, "id");
    let payload =
        json!({"op":"feedback","id":9,"worker":"fixture","outcome":"Blocked","summary":"Waiting"});
    h.write(|tx|{
        tx.put("effects",&json!({"id":"uncertain","project":pid,"status":"sending","kind":"connector","channel":"feedback","identity":p["connectorIdentity"]}))?;
        tx.put("connectorPrivate",&json!({"id":"uncertain","project":pid,"payload":payload}))
    })?;
    drop(h);
    let h = Harness::open(&dir.path().join("profile"))?;
    h.reconcile_pending(&p, &f)?;
    assert_eq!(h.snapshot()?["effects"][0]["status"], "hold");
    assert!(f.sent.borrow().is_empty());
    f.state.borrow_mut()["card"]["feedback"] = json!("Blocked");
    f.state.borrow_mut()["card"]["comments"] =
        json!([{"author":"Agent · fixture","text":"Blocked\nWaiting"}]);
    h.reconcile_pending(&p, &f)?;
    h.reconcile_pending(&p, &f)?;
    assert_eq!(h.snapshot()?["receipts"].as_array().unwrap().len(), 1);
    assert!(f.sent.borrow().is_empty());
    Ok(())
}

#[test]
fn manual_revision_scope_and_revocation_preserve_originals() -> Result<()> {
    let (_dir, h, mut p) = harness()?;
    let f = Fixture::new();
    p["applyWriting"] = json!(false);
    h.write(|tx| tx.put("projects", &p))?;
    h.poll_connector(&p, &f, 100)?;
    let pid = s(&p, "id");
    let state = h.snapshot()?;
    assert_eq!(state["runs"], json!([]));
    let mut a = ConnectorAction {
        op: "approveImpact".into(),
        item: s(&state["writing"][0], "id").into(),
        key: "page/0".into(),
        version: 2,
        ..Default::default()
    };
    assert!(h.approve_impact(&p, &a, "wrong-action").is_err());
    a.op = "applyRevision".into();
    h.approve_impact(&p, &a, "one-revision")?;
    let run = h.snapshot()?["runs"][0].clone();
    h.check_writing(&p, &run, &f)?;
    h.connector_context(&p, &run, &f)?;
    h.connector_action(
        pid,
        "disconnect",
        &ConnectorAction {
            op: "configure".into(),
            version: 1,
            ..Default::default()
        },
        false,
    )?;
    assert!(h.check_writing(&p, &run, &f).is_err());
    assert!(
        h.write(|tx| tx.find("connectorContext", s(&run, "id")))?
            .is_none()
    );
    let current = h.snapshot()?;
    assert!(current["runs"][0]["connectorChecked"].is_null());
    assert!(
        current["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["status"] == "paused")
    );
    assert!(!current["messages"].as_array().unwrap().is_empty());
    assert!(f.sent.borrow().is_empty());
    Ok(())
}

impl RunSource {
    /// Link a disposable card through the same polling and context path as the desktop.
    pub(crate) fn card(h: &Harness, pid: &str, rid: &str, marker: &str) -> Result<()> {
        let fixture = Fixture::new();
        fixture.state.borrow_mut()["card"]["description"] = json!(marker);
        let (p, mut run) = h.write(|tx| {
            let mut p=tx.get("projects",pid)?;crate::extensions::fixture(&mut p);
            let rev = n(&p, "connectorRevision") + 1;
            let grant = id();
            p["connector"] = json!(true);
            p["connectorGrant"]=json!(grant);
            p["connectorIdentity"]=json!(id());
            p["connectorRevision"]=json!(rev);
            p["connectorInterval"]=json!(2);
            tx.put("approvals",&json!({"id":grant,"project":pid,"operation":"connector","source":"desktop","status":"active","revision":rev,"root":hash(s(&p,"root"))}))?;
            tx.put("projects", &p)?;
            // The fixture supplies the grant after submission. Model the
            // configuration a run created with that grant would have pinned.
            let mut run = tx.get("runs",rid)?;
            run["pluginPin"] = crate::plugins::pin_for(tx, &p)?;
            tx.put("runs", &run)?;
            Ok((p,run))
        })?;
        h.poll_connector(&p, &fixture, now())?;
        run["objective"] = json!("Check Board #9.");
        h.connector_context(&p, &run, &fixture)?;
        let checked = h.write(|tx| tx.get("connectorContext", rid))?;
        ensure!(
            checked["sources"].to_string().contains(marker),
            "Missing test card."
        );
        Ok(())
    }

    pub(crate) fn synthetic(h: &Harness, pid: &str, rid: &str) -> Result<Self> {
        let fixture = Fixture::new();
        let p=h.write(|tx|{
            let mut p=tx.get("projects",pid)?;crate::extensions::fixture(&mut p);
            for (k,v) in json!({"connector":true,"connectorGrant":"link","connectorRevision":1,"connectorIdentity":"fake","connectorInterval":2,"applyWriting":false,"feedback":true,"syncWriting":false}).as_object().unwrap() {
                p[k]=v.clone();
            }
            tx.put("approvals",&json!({"id":"link","project":pid,"operation":"connector","source":"desktop","status":"active","revision":1,"root":hash(s(&p,"root"))}))?;
            tx.put("projects",&p)?;
            Ok(p)
        })?;
        h.poll_connector(&p, &fixture, 100)?;
        h.write(|tx| {
            let card = tx.get("connector", &key(pid, "board", "9"))?;
            let mut run = tx.get("runs", rid)?;
            run["pluginPin"] = crate::plugins::pin_for(tx, &p)?;
            run["connectorCards"] = json!([{"id":card["id"],"snapshot":card["snapshot"]}]);
            tx.put("runs", &run)
        })?;
        Ok(Self {
            fixture: Some(fixture),
        })
    }
    pub(crate) fn link_revision(h: &Harness, pid: &str, rid: &str) -> Result<Value> {
        h.write(|tx| {
            let change = tx.get("writing", &key(pid, "approved", "page/0/2"))?;
            let mut run = tx.get("runs", rid)?;
            run["writerChange"] = change["id"].clone();
            tx.put("runs", &run)?;
            let mut project = tx.get("projects", pid)?;
            project["syncWriting"] = json!(true);
            project["feedback"] = json!(false);
            tx.put("projects", &project)?;
            Ok(project)
        })
    }
    pub(crate) fn counts(&self) -> (usize, usize) {
        let calls = self.fixture.as_ref().unwrap().sent.borrow();
        (
            calls
                .iter()
                .filter(|c| matches!(c, Write::Feedback(_)))
                .count(),
            calls.iter().filter(|c| matches!(c, Write::Sync(_))).count(),
        )
    }
}
