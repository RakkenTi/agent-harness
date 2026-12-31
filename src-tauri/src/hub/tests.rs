use super::*;
use std::cell::RefCell;
mod loopback;
struct Fixture {
    stored: RefCell<Option<Vec<u8>>>,
    replies: RefCell<Vec<Value>>,
    posted: RefCell<Vec<String>>,
    payloads: RefCell<Vec<Value>>,
}
impl Fixture {
    fn new() -> Self {
        Self {
            stored: RefCell::new(None),
            replies: RefCell::new(vec![]),
            posted: RefCell::new(vec![]),
            payloads: RefCell::new(vec![]),
        }
    }
    fn next(&self, value: Value) {
        self.replies.borrow_mut().push(value);
    }
    fn pair(&self, root: &Path) -> Result<Value> {
        self.next(
            json!({"token":"A".repeat(43),"id":"c".repeat(32),"role":"worker","expires":123456789}),
        );
        process(
            root,
            Request::Pair {
                origin: LOCAL.into(),
                tunnel: true,
                name: "Offline".into(),
                kind: "laptop".into(),
                code: "z".repeat(27),
                capabilities: vec![],
            },
            self,
        )
    }
}
impl Client for Fixture {
    fn load(&self, _: &Path) -> Result<Option<Account>> {
        Ok(self
            .stored
            .borrow()
            .as_ref()
            .map(|v| serde_json::from_slice(v).unwrap()))
    }
    fn store(&self, _: &Path, a: &Account) -> Result<()> {
        *self.stored.borrow_mut() = Some(serde_json::to_vec(a)?);
        Ok(())
    }
    fn erase(&self, _: &Path) -> Result<()> {
        *self.stored.borrow_mut() = None;
        Ok(())
    }
    fn post(
        &self,
        _: &tauri::Url,
        op: &str,
        token: Option<&str>,
        payload: &Value,
    ) -> Result<Value> {
        self.payloads.borrow_mut().push(payload.clone());
        assert_eq!(token.is_none(), op == "enroll");
        self.posted.borrow_mut().push(op.into());
        self.replies.borrow_mut().pop().context("Missing fixture")
    }
}
#[test]
fn exact_origins_and_private_headers() {
    assert!(endpoint(LOCAL, true).is_ok());
    assert!(endpoint(LOCAL, false).is_err());
    assert!(endpoint("https://hub.invalid:8443", false).is_ok());
    for bad in [
        "http://localhost:18765",
        "http://127.0.0.1:80",
        "https://name@hub.invalid",
        "https://hub.invalid/path",
        "https://hub.invalid?value",
        "https://hub.invalid#fragment",
        "https://hub.invalid\\outside",
        "https://hub.invalid:0",
        "https://hub.invalid\n",
    ] {
        assert!(endpoint(bad, false).is_err() && endpoint(bad, true).is_err());
    }
    assert!(decode(302, b"{}").is_err());
    assert!(
        !decode(409, b"private")
            .unwrap_err()
            .to_string()
            .contains("private")
    );
    assert!(decode(200, &vec![0; MAX_RESPONSE + 1]).is_err());
    assert!(check("Authorization: Bearer synthetic_value_for_redaction", 120).is_err());
    assert!(
        serde_json::from_value::<Request>(
            json!({"op":"sync","status":"idle","capabilities":[],"origin":LOCAL})
        )
        .is_err()
    );
}
#[test]
fn proposal_recovery_confirms_same_target_and_only_returns_receipt_fields() -> Result<()> {
    let root = Path::new("fixture-proposal");
    let f = Fixture::new();
    f.pair(root)?;
    let submit = json!({"op":"request","title":"Check","detail":"Draft","target":"b".repeat(32),
        "requestId":uuid::Uuid::new_v4().to_string(),"required":["render"]});
    let receipt = json!({"kind":"new","id":"d".repeat(32),"work":"a".repeat(32),
        "target":submit["target"],"status":"accepted"});
    let send = || process(root, serde_json::from_value(submit.clone())?, &f);
    assert!(send().is_err());
    let mut retry = receipt.clone();
    retry["reply"] = json!("Other worker's response");
    f.next(retry);
    assert_eq!(send()?, receipt);
    assert_eq!(f.payloads.borrow()[1], f.payloads.borrow()[2]);
    for (key, value) in [
        ("target", "c".repeat(32)),
        ("id", "bad".into()),
        ("status", "working".into()),
    ] {
        let mut bad = receipt.clone();
        bad[key] = json!(value);
        f.next(bad);
        assert!(send().is_err());
    }
    assert!(!lease_valid(root, receipt["work"].as_str().unwrap(), 1));
    Ok(())
}

#[test]
fn elapsed_sleep_and_clock_reversal_both_invalidate_leases() {
    let mut deadline = Deadline::start();
    deadline.wall = SystemTime::now() - WINDOW;
    assert!(deadline.remaining().is_zero());
    deadline.wall = SystemTime::now() + WINDOW;
    assert!(deadline.remaining().is_zero());
}
#[test]
fn no_token_or_action_on_receiving_remote_items() -> Result<()> {
    let root = Path::new("fixture-receive");
    let f = Fixture::new();
    let local = f.pair(root)?;
    assert!(local.get("token").is_none());
    let t = "A".repeat(43);
    f.next(json!({"self":{"id":"c".repeat(32),"role":"worker","token":t},"devices":[],"work":[],
        "requests":[{"id":"a".repeat(32),"kind":"stop","text":t,"token":t,"command":"forbidden"}],"events":[]}));
    let result = process(
        root,
        Request::Sync {
            write_protocol: None,
            capacity: None,
            status: "idle".into(),
            capabilities: vec![],
        },
        &f,
    )?;
    assert!(!result.to_string().contains(&t));
    assert!(!result.to_string().contains("forbidden"));
    assert_eq!(*f.posted.borrow(), ["enroll", "sync"]);
    Ok(())
}
#[test]
fn live_refresh_is_bound_to_pairing_and_cannot_publish_pending_controls() -> Result<()> {
    let root = Path::new("fixture-live-refresh");
    let f = Fixture::new();
    f.pair(root)?;
    let other = Request::Refresh { device: "b".repeat(32) };
    assert!(process(root, other, &f).is_err());
    assert_eq!(*f.posted.borrow(), ["enroll"]);
    let id = "c".repeat(32);
    assert!(serde_json::from_value::<Request>(json!({
        "op":"refresh","device":id,"capabilities":["edit"]
    })).is_err());
    f.next(json!({"self":{"id":id,"role":"worker","token":"A".repeat(43)},
        "devices":[],"work":[],"requests":[],"events":[]}));
    let reply = process(root, Request::Refresh {device:id}, &f)?;
    assert!(reply["self"].get("token").is_none());
    assert_eq!(*f.posted.borrow(), ["enroll","state"]);
    assert_eq!(f.payloads.borrow().last(), Some(&json!({})));
    Ok(())
}
#[test]
fn worker_limits_and_feedback_are_explicit_and_filtered() -> Result<()> {
    let root = Path::new("fixture-limits");
    let f = Fixture::new();
    f.pair(root)?;
    let sync = |capacity| {
        process(
            root,
            Request::Sync {
                write_protocol: None,
                status: "idle".into(),
                capabilities: vec![],
                capacity: Some(capacity),
            },
            &f,
        )
    };
    assert!(sync(9).is_err());
    let respond = |reply: &str| {
        process(
            root,
            Request::Respond {
                access: None,
                fence: None,
                request: "a".repeat(32),
                decision: "reject".into(),
                reservation: None,
                reply: Some(reply.to_string()),
            },
            &f,
        )
    };
    assert!(respond(&"x".repeat(601)).is_err());
    assert_eq!(*f.posted.borrow(), ["enroll"]);
    f.next(json!({"self":{"id":"c".repeat(32),"role":"worker","capacity":3,"available":2,"reserved":1},"devices":[],"work":[{"reported":0,"blockedReason":"Waiting"}],"requests":[{"reply":"Later","private":"hidden"}],"events":[]}));
    let snapshot = sync(3)?;
    assert_eq!(snapshot["self"]["available"], 2);
    assert_eq!(snapshot["work"][0]["blockedReason"], "Waiting");
    assert_eq!(snapshot["requests"][0]["reply"], "Later");
    assert!(snapshot["requests"][0].get("private").is_none());
    f.next(json!({"id":"a".repeat(32),"status":"rejected","reply":"Later"}));
    assert_eq!(respond("Later")?["reply"], "Later");
    Ok(())
}
#[test]
fn grants_are_local_fenced_and_terminal() -> Result<()> {
    let root = Path::new("fixture-owner");
    let f = Fixture::new();
    f.pair(root)?;
    let id = "d".repeat(32);
    let status = |status: &str| Request::Progress {
        work: id.clone(),
        status: status.into(),
        fence: 4,
        progress: 50,
        tokens: 30,
        summary: "OK".into(),
    };
    assert!(process(root, status("working"), &f).is_err());
    f.next(
        json!({"id":id,"owner":"c".repeat(32),"status":"working","fence":4,"leaseUntil":123456}),
    );
    process(
        root,
        Request::Claim {
            access: None,
            work: id.clone(),
            fence: None,
            reservation: None,
        },
        &f,
    )?;
    assert!(lease_valid(root, &id, 4));
    assert!(!lease_valid(root, &id, 3));
    assert!(!lease_valid(Path::new("another"), &id, 4));
    f.next(json!({"id":id,"owner":"c".repeat(32),"status":"complete","fence":4,"leaseUntil":0}));
    process(root, status("complete"), &f)?;
    assert!(!lease_valid(root, &id, 4));
    assert!(process(root, status("working"), &f).is_err());
    Ok(())
}

#[test]
fn scoped_hub_work_requires_the_reviewed_aliases_and_queue_revision() -> Result<()> {
    let root = Path::new("fixture-reservation");
    let f = Fixture::new();
    f.pair(root)?;
    let work = "b".repeat(32);
    let request = "a".repeat(32);
    let reservation = json!({"project":"sample","resources":["art/icon","docs"]});
    let act = |v| process(root, serde_json::from_value(v)?, &f);
    for bad in [
        json!(["../personal"]),
        json!(["C:/file"]),
        json!(["a//b"]),
        json!(["art", "art"]),
        json!(["."]),
        json!(["a/b/c/d/e/f/g/h/i"]),
    ] {
        assert!(act(json!({"op":"respond","request":request,"decision":"accept","reservation":{"project":"sample","resources":bad}})).is_err());
    }
    assert_eq!(*f.posted.borrow(), ["enroll"]);
    f.next(json!({"id":request,"status":"accepted"}));
    act(json!({"op":"respond","request":request,"decision":"accept","reservation":reservation}))?;
    assert_eq!(
        f.payloads.borrow().last().unwrap(),
        &json!({"request":request,"decision":"accept","project":"sample","resources":["art/icon","docs"]})
    );
    let claim = json!({"op":"claim","work":work,"fence":4,"reservation":reservation});
    let mut receipt = json!({"id":work,"owner":"c".repeat(32),"status":"working","fence":5,"leaseUntil":123456,"project":"sample","resources":["art/icon","docs"],"needsRecovery":0});
    for (field, bad) in [
        ("fence", json!(6)),
        ("project", json!("different")),
        ("resources", json!([])),
        ("needsRecovery", json!(1)),
    ] {
        let mut changed = receipt.clone();
        changed[field] = bad;
        f.next(changed);
        assert!(act(claim.clone()).is_err());
        assert!(!lease_valid(root, &work, 5));
    }
    f.next(receipt.clone());
    act(claim)?;
    assert_eq!(
        f.payloads.borrow().last().unwrap(),
        &json!({"work":work,"fence":4})
    );
    assert!(lease_valid(root, &work, 5));
    receipt["resources"] = json!(["another"]);
    f.next(json!({"self":{"id":"c".repeat(32),"role":"worker"},"schema":3,"devices":[],"work":[receipt],"requests":[],"events":[]}));
    let sync = act(json!({"op":"sync","status":"idle","capabilities":[]}))?;
    assert_eq!(sync["schema"], 3);
    assert_eq!(sync["work"][0]["resources"], json!(["another"]));
    assert!(!lease_valid(root, &work, 5));
    Ok(())
}


#[cfg(windows)]
#[test]
fn write_claim_is_exclusive_targeted_and_cannot_downgrade_on_refresh() -> Result<()> {
    let root = Path::new("fixture-write-claim");
    let f = Fixture::new();
    f.pair(root)?;
    let work = "b".repeat(32);
    let device = "c".repeat(32);
    let job = json!({"id":work, "owner":device, "target":device, "required":["edit"],
        "fence":3,"project":"draft","resources":[],"needsRecovery":0,"leaseUntil":100,"access":"write","status":"working",
        "meter":0,"progress":0});
    let claim = json!({"op":"claim","work":work, "fence":2,"access":"write",
        "reservation":{"project":"draft","resources":[]}});
    let send = |payload:Value|process(root,serde_json::from_value(payload)?,&f);
    for (k,v) in [("project",json!("other")),("target",json!("d".repeat(32))),
        ("access",json!("read")),("fence",json!(4)),("resources",json!(["one"]))]{
        let mut bad = job.clone();
        bad[k]=v;
        f.next(bad);
        assert!(send(claim.clone()).is_err());
        assert!(!lease_valid(root,&work,3));
    }
    f.next(job.clone());
    assert_eq!(send(claim)?["access"],"write");
    assert_eq!(*f.payloads.borrow().last().unwrap(),json!({"work":work,"fence":2,"access":"write"}));
    let mut read = job.clone();
    read["access"]=json!("read");
    f.next(read);
    assert!(send(json!({"op":"progress","work":work,"fence":3,"status":"working",
        "progress":0,"tokens":0,"summary":""})).is_err());
    assert!(!lease_valid(root,&work,3));
    Ok(())
}

#[cfg(windows)]
#[test]
fn inspection_never_changes_status_on_reopen_or_for_a_different_account() -> Result<()> {
    let root = Path::new("fixture-placement");
    let f = Fixture::new();
    let account=f.pair(root)?;
    let device=&account["id"];
    let base=json!({"op":"inspect","device":device});
    let snapshot=json!({"self":{"id":device,"role":"worker","status":"paused",
        "capabilities":["render","edit"],"writeProtocol":1},"devices":[],"events":[],
        "work":[],"requests":[],"schema":3,"writeProtocol":1});
    let send=|input:Value|process(root,serde_json::from_value(input)?,&f);
    f.next(snapshot.clone());
    assert_eq!(send(base.clone())?["self"],snapshot["self"]);
    assert_eq!(f.posted.borrow().last().unwrap(),"state");
    assert_eq!(f.payloads.borrow().last().unwrap(),&json!({}));
    let mut changed=base;
    changed["update"]=json!({"status":"busy","writeProtocol":1,"capacity":2,"capabilities":["edit","code"]});
    let mut stale=changed.clone();
    stale["device"]=json!("d".repeat(32));
    assert!(send(stale).is_err());
    assert_eq!(f.posted.borrow().len(),2);
    f.next(snapshot);
    send(changed.clone())?;
    assert_eq!(f.posted.borrow().last().unwrap(),"sync");
    assert_eq!(f.payloads.borrow().last().unwrap(),&changed["update"]);
    changed["update"]["capacity"]=json!(9);
    assert!(send(changed).is_err());
    assert_eq!(f.posted.borrow().len(),3);
    Ok(())
}
