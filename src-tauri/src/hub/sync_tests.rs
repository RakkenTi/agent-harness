use super::*;
use std::{cell::RefCell, fs};

const SOURCE: &str = "11111111111111111111111111111111";
pub(super) const TARGET: &str = "22222222222222222222222222222222";
const WORK: &str = "33333333333333333333333333333333";
const TRANSFER: &str = "44444444444444444444444444444444";
pub(super) const BEFORE: &str = "First version.\r\n";
const AFTER: &str = "Edited version.\r\n";

pub(super) fn account(device: &str) -> Account {
    Account {
        origin: LOCAL.into(),
        tunnel: true,
        name: "fixture".into(),
        kind: "desktop".into(),
        id: device.into(),
        expires: u64::MAX,
        capabilities: vec!["edit".into()],
        token: "x".repeat(43),
    }
}
fn payload(status: &str) -> Value {
    json!({"id":TRANSFER,"source":SOURCE,"target":TARGET,"work":WORK,"fence":3,
        "project":"alias","resources":[],"files":[{"path":"doc.md","baseSha256":hash(BEFORE),"sha256":hash(AFTER),"text":AFTER}],
        "status":status,"now":500,"leaseUntil":120500,"expires":777777})
}
fn state(device: &str) -> Value {
    let d = |name: &str| json!({"id":name,"role":"worker","capabilities":["edit"],"writeProtocol":1,"status":"idle","available":1});
    json!({"self":d(device),"writeProtocol":1,"transferProtocol":1,"devices":[d(TARGET),d(SOURCE)],
        "work":[{"id":WORK,"owner":SOURCE,"fence":3,"access":"write","status":"complete","resources":[],
            "project":"alias","transferOpen":1,"needsRecovery":0}]})
}
#[derive(Default)]
struct Mock {
    posted: RefCell<Vec<Value>>,
    fault: std::cell::Cell<bool>,
}
impl Client for Mock {
    fn load(&self, _: &Path) -> Result<Option<Account>> {
        unreachable!()
    }
    fn store(&self, _: &Path, _: &Account) -> Result<()> {
        unreachable!()
    }
    fn erase(&self, _: &Path) -> Result<()> {
        unreachable!()
    }
    fn post(&self, _: &tauri::Url, op: &str, token: Option<&str>, p: &Value) -> Result<Value> {
        assert!(token.is_some());
        self.posted.borrow_mut().push(p.clone());
        match (op, s(p, "kind")) {
            ("state", "") => Ok(state(
                if self.posted.borrow().iter().any(|v| v["kind"] == "fetch") {
                    TARGET
                } else {
                    SOURCE
                },
            )),
            ("transfer", "send") => Ok(payload("offered")),
            ("transfer", "fetch") if p["preview"] == 1 => Ok(payload("offered")),
            ("transfer", "fetch") => Ok(payload("reserved")),
            ("transfer", "resolve") => {
                if self.fault.replace(false) {
                    bail!("Simulated lost receipt.")
                }
                Ok(payload(s(p, "status")))
            }
            _ => panic!("Unexpected operation"),
        }
    }
}
pub(super) fn fixture(
    text: &str,
    check: impl FnOnce(&crate::Harness, &Path) -> Result<()>,
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = crate::Harness::open(&dir.path().join("profile"))?;
    let project = dir.path().join("editable");
    fs::create_dir(&project)?;
    let root = project.canonicalize()?;
    let (_, fid) = crate::projects::identity::identify(&root)?;
    h.write(|tx|{
        tx.put("projects",&json!({"id":"local","root":root,"folderId":fid,"trusted":true,"trustId":"trust","permission":1}))?;
        tx.put("approvals",&json!({"id":"trust","project":"local","status":"active","operation":"trust","source":"desktop",
            "root":hash(root.to_str().unwrap()),"folderId":fid}))
    })?;
    let path = project.join("doc.md");
    fs::write(&path, text)?;
    check(&h, &path)
}
fn selection() -> Selection {
    Selection {
        project: "local".into(),
        path: "doc.md".into(),
    }
}

pub(in crate::hub) fn review_loopback(
    source: (&Account, &impl Client),
    target: (&Account, &impl Client),
    work: &Value,
) -> Result<()> {
    fixture(AFTER, |sender, _| {
        let slot = Mutex::new(None);
        let send = |proof| {
            process(
                sender,
                source.0,
                Action::Share {
                    file: selection(),
                    work: s(work, "id").into(),
                    fence: work["fence"].as_u64().unwrap(),
                    target: target.0.id.clone(),
                    base: hash(BEFORE),
                    proof,
                },
                source.1,
                &slot,
            )
        };
        let review = send(None)?;
        ensure!(review["after"] == AFTER);
        let offer = send(Some(s(&review, "proof").into()))?;
        ensure!(offer["status"] == "offered");
        let id = s(&offer, "id").to_string();
        fixture(BEFORE, |receiver, path| {
            let slot = Mutex::new(None);
            let receive = |proof| {
                process(
                    receiver,
                    target.0,
                    Action::Receive {
                        file: selection(),
                        id: id.clone(),
                        proof,
                    },
                    target.1,
                    &slot,
                )
            };
            let preview = receive(None)?;
            ensure!(preview["before"] == BEFORE && preview["after"] == AFTER);
            ensure!(fs::read_to_string(path)? == BEFORE);
            ensure!(receive(Some(s(&preview, "proof").into()))?["status"] == "applied");
            let backup = process(
                receiver,
                target.0,
                Action::Backup {
                    file: selection(),
                    id,
                },
                target.1,
                &slot,
            )?;
            ensure!(backup["before"] == BEFORE && fs::read_to_string(path)? == AFTER);
            Ok(())
        })
    })
}

#[test]
fn preview_receipt_retry_and_local_backup() -> Result<()> {
    fixture(BEFORE, |h, path| {
        let mock = Mock::default();
        let slot = Mutex::new(None);
        let action = |proof| {
            process(
                h,
                &account(TARGET),
                Action::Receive {
                    file: selection(),
                    id: TRANSFER.into(),
                    proof,
                },
                &mock,
                &slot,
            )
        };
        let first = action(None)?;
        assert_eq!(first["before"], BEFORE);
        assert_eq!(first["after"], AFTER);
        assert_eq!(fs::read_to_string(path)?, BEFORE);
        assert!(action(Some("wrong".into())).is_err());
        assert!(
            !mock
                .posted
                .borrow()
                .iter()
                .any(|v| v["kind"] == "fetch" && v["preview"].is_null())
        );
        let proof = s(&action(None)?, "proof").to_string();
        mock.fault.set(true);
        assert!(action(Some(proof)).is_err());
        assert_eq!(fs::read_to_string(path)?, AFTER);
        let again = action(None)?;
        assert_eq!(again["already"], true);
        assert_eq!(
            action(Some(s(&again, "proof").into()))?["status"],
            "applied"
        );
        let backup = process(
            h,
            &account(TARGET),
            Action::Backup {
                file: selection(),
                id: TRANSFER.into(),
            },
            &mock,
            &slot,
        )?;
        assert_eq!(backup["before"], BEFORE);
        assert_eq!(fs::read_to_string(path)?, AFTER);
        Ok(())
    })
}

#[test]
fn stale_local_file_conflict_and_expired_lease() -> Result<()> {
    fixture(BEFORE, |h, path| {
        let mock = Mock::default();
        let slot = Mutex::new(None);
        let action = |proof| {
            process(
                h,
                &account(TARGET),
                Action::Receive {
                    file: selection(),
                    id: TRANSFER.into(),
                    proof,
                },
                &mock,
                &slot,
            )
        };
        let proof = s(&action(None)?, "proof").to_owned();
        fs::write(path, "Keep these edits")?;
        assert!(action(Some(proof)).is_err());
        let conflict = action(None)?;
        assert_eq!(conflict["conflict"], true);
        assert!(action(Some(s(&conflict, "proof").into())).is_err());
        assert_eq!(fs::read_to_string(path)?, "Keep these edits");
        assert!(!mock.posted.borrow().iter().any(|v| v["kind"] == "resolve"));
        let mut lease = payload("reserved");
        lease["leaseUntil"] = json!(501);
        assert!(guarded(&lease, Deadline::start()).is_err());
        Ok(())
    })
}

#[test]
fn send_binds_approval_to_exact_file_and_job() -> Result<()> {
    fixture(AFTER, |h, path| {
        let mock = Mock::default();
        let slot = Mutex::new(None);
        let send = |proof| {
            process(
                h,
                &account(SOURCE),
                Action::Share {
                    file: selection(),
                    work: WORK.into(),
                    target: TARGET.into(),
                    fence: 3,
                    base: hash(BEFORE),
                    proof,
                },
                &mock,
                &slot,
            )
        };
        let proof = s(&send(None)?, "proof").to_owned();
        assert!(mock.posted.borrow().iter().all(|v| v == &json!({})));
        fs::write(path, r"C:\Users\Fixture\private.txt")?;
        assert!(send(None).is_err());
        fs::write(path, "unreviewed")?;
        assert!(send(Some(proof)).is_err());
        fs::write(path, AFTER)?;
        for _ in 0..2 {
            let proof = s(&send(None)?, "proof").to_owned();
            assert_eq!(send(Some(proof.clone()))?["status"], "offered");
            assert!(send(Some(proof)).is_err());
        }
        let sent: Vec<_> = mock
            .posted
            .borrow()
            .iter()
            .filter(|v| v["kind"] == "send")
            .cloned()
            .collect();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0], sent[1]);
        assert_eq!(sent[0]["files"][0]["text"], AFTER);
        assert!(!sent[0].to_string().contains("local"));
        fs::hard_link(path, path.with_file_name("linked.md"))?;
        assert!(send(None).is_err());
        Ok(())
    })
}

#[test]
fn metadata_and_untrusted_inputs() {
    let item = payload("offered");
    let snap = snapshot(&json!({"transfers":[item],"self":{"id":TARGET}})).unwrap();
    assert_eq!(snap.as_array().unwrap().len(), 1);
    assert!(snap[0]["files"][0].get("text").is_none());
    for path in [
        "../doc.md",
        "a//b.md",
        "a\\b.md",
        ".env",
        "private/file.md",
        "CON.txt",
        "foo.exe",
        "a/credentials.json",
        "file.txt:stream",
    ] {
        assert!(file::path(path).is_err(), "{path}");
    }
    let a = account(TARGET);
    for text in [
        "",
        "\u{202e}abc",
        "Bearer abcdefghijklmnopqrstuvwxyz",
        "api_key=secretvalue12345678",
        a.token.as_str(),
    ] {
        assert!(file::content(text, &a.token).is_err());
    }
    let mut item = item;
    item["files"][0]["text"] = json!("different");
    assert!(incoming(&item, &a, TRANSFER, "doc.md").is_err());
    let mut v = state(SOURCE);
    v["work"][0]["transferOpen"] = json!(0);
    assert!(outbound(&v, &account(SOURCE), WORK, 3, TARGET).is_err());
}

#[test]
fn expired_during_write_restores_bytes_and_partial_recovery_remains_readable() -> Result<()> {
    fixture(BEFORE, |h, path| {
        let a = account(TARGET);
        let remote = incoming(&payload("reserved"), &a, TRANSFER, "doc.md")?;
        let calls = std::cell::Cell::new(0);
        h.write(|tx| {
            let mut f = file::select(tx, &a, &selection(), Access::Apply)?;
            let outcome = file::install(h.profile(), TRANSFER, &mut f, &remote, || {
                calls.set(calls.get() + 1);
                ensure!(calls.get() == 1, "Lease lost");
                Ok(())
            });
            assert!(outcome.is_err());
            Ok(())
        })?;
        assert_eq!(calls.get(), 2);
        assert_eq!(fs::read_to_string(path)?, BEFORE);
        fs::write(path, [0xff, 0])?;
        let result = process(
            h,
            &a,
            Action::Backup {
                file: selection(),
                id: TRANSFER.into(),
            },
            &Mock::default(),
            &Mutex::new(None),
        )?;
        assert_eq!(result["before"], BEFORE);
        assert_eq!(result["after"], "");
        Ok(())
    })
}

#[test]
fn batch_mixed_files_require_bound_approval_then_restore_with_fresh_lease() -> Result<()> {
    use batch::Command;
    let old = b"\x89PNG\r\n\x1a\n\x10\x11".to_vec();
    let mut new = old.clone();
    new.resize(70000, 0);
    let paths = vec!["doc.md".to_string(), "sample.png".to_string()];
    let bases = vec![hash(BEFORE), hash(&old)];
    let receipt = RefCell::new(Value::Null);
    let slot = Mutex::new(None);
    let state = |device: &str| {
        let mut v = state(device);
        v["bundleProtocol"] = json!(1);
        for d in v["devices"].as_array_mut().unwrap() {
            d["capabilities"] = json!(["edit", "asset-batch-v1"]);
        }
        v["self"]["capabilities"] = json!(["edit", "asset-batch-v1"]);
        Ok(v)
    };
    fixture(AFTER, |h, path| {
        fs::write(path.with_file_name("sample.png"), &new)?;
        let offer = |proof| {
            batch::run(
                h,
                &account(SOURCE),
                Command::Offer {
                    project: "local".into(),
                    paths: paths.clone(),
                    bases: bases.clone(),
                    work: WORK.into(),
                    fence: 3,
                    target: TARGET.into(),
                    proof,
                },
                &slot,
                || state(SOURCE),
                |payload| {
                    let mut result = self::payload("offered");
                    result["files"] = payload["files"].clone();
                    receipt.replace(result.clone());
                    Ok(result)
                },
            )
        };
        assert!(offer(None).is_err());
        h.write(|tx|tx.put("runs",&json!({"id":"job","project":"local","technical":"verified",
            "status":"completed","hubStages":{},"commit":"fixture",
            "reviewedAssets":{"doc.md":hash(AFTER),"sample.png":hash(&new)},
            "options":{"hub":{"work":WORK,"fence":3,"edit":{"alias":"alias","project":"local","paths":paths}}}})))?;
        let preview = offer(None)?;
        assert!(receipt.borrow().is_null());
        assert!(preview["files"][1]["after"].is_null());
        assert!(preview["files"][1]["data"].is_null());
        assert_eq!(
            offer(Some(s(&preview, "proof").into()))?["status"],
            "offered"
        );
        Ok(())
    })?;
    fixture(BEFORE, |h, path| {
        let asset = path.with_file_name("sample.png");
        fs::write(&asset, &old)?;
        let action = |restore: bool, proof| {
            batch::run(
                h,
                &account(TARGET),
                if restore {
                    Command::Restore {
                        project: "local".into(),
                        paths: paths.clone(),
                        id: TRANSFER.into(),
                        proof,
                    }
                } else {
                    Command::Receive {
                        project: "local".into(),
                        paths: paths.clone(),
                        id: TRANSFER.into(),
                        proof,
                    }
                },
                &slot,
                || state(TARGET),
                |request| {
                    let mut row = receipt.borrow().clone();
                    if request["kind"] == "resolve" {
                        row["status"] = request["status"].clone();
                    } else if request["preview"] != 1 {
                        row["status"] = json!("reserved");
                    }
                    Ok(row)
                },
            )
        };
        let proof = |restore| -> Result<Option<String>> {
            Ok(Some(s(&action(restore, None)?, "proof").into()))
        };
        let stale = proof(false)?;
        fs::write(path, "Later edit")?;
        assert!(action(false, stale).is_err());
        assert_eq!(action(false, None)?["conflict"], true);
        assert_eq!(fs::read(&asset)?, old);
        fs::write(path, BEFORE)?;
        assert_eq!(action(false, proof(false)?)?["status"], "applied");
        assert_eq!(fs::read_to_string(path)?, AFTER);
        assert_eq!(fs::read(&asset)?, new);
        assert_eq!(action(false, None)?["already"], true);
        assert_eq!(action(true, proof(true)?)?["status"], "restored");
        assert_eq!(fs::read_to_string(path)?, BEFORE);
        assert_eq!(fs::read(&asset)?, old);
        Ok(())
    })
}

#[test]
fn phone_preview_is_scoped_one_use_private_and_derived_from_real_rows()->Result<()> {
    use super::super::preview;
    fixture(BEFORE,|h,_|{
        let a=account(SOURCE);
        let approval=Mutex::new(None);
        let sent=RefCell::new(Vec::new());
        h.write(|tx|{
            tx.put("chats",&json!({"id":"thread","project":"local","branch":"main"}))?;
            tx.put("runs",&json!({"id":"run","chat":"thread","branch":"main","project":"local","permission":1,"hubSession":"approved","hubTask":"task","message":"message","status":"completed","options":{"access":"read","hub":{"work":WORK,"fence":2}}}))?;
            for (id,role,branch,text) in [
                ("message","user","main","Draft a note.\nC:\\Users\\private\\sample.txt"),
                ("reply","assistant","main","Here is the note."),
                ("other","assistant","other","Wrong branch"),
                ("sys","system","main","Hidden instructions"),
            ]{tx.put("messages",&json!({"id":id,"project":"local","chat":"thread","run":"run","branch":branch,"role":role,"text":text}))?;}
            tx.put("tasks",&json!({"id":"task","run":"run","project":"local","chat":"thread","branch":"main","role":"assistant","status":"completed","objective":"Never include"}))?;
            tx.put("attempts",&json!({"id":"attempt","run":"run","task":"task","project":"local","chat":"thread","branch":"main","usage":{"total_tokens":73}}))
        })?;
        let send=|mode:&str,chat:&str,proof:Value,phone:&str|{
            let action=serde_json::from_value(json!({"request":TRANSFER,"device":SOURCE,"chat":chat,"project":"local","proof":proof}))?;
            preview::process(h,&a,action,&approval,|op,p|match op{
                "state"=>Ok(json!({"previewProtocol":1,"self":{"id":SOURCE,"role":"worker","capabilities":["phone-preview-v1"]},
                    "requests":[{"id":TRANSFER,"target":SOURCE,"sender":phone,"work":WORK,"kind":"preview","fence":2,"status":"pending","recipientLabel":"Phone","outcome":mode}],
                    "work":[{"id":WORK,"owner":SOURCE,"status":"review","fence":2,"needsRecovery":0,"access":"read"}]})),
                "respond"=>{sent.borrow_mut().push(p);Ok(json!({"id":TRANSFER,"work":WORK,"status":"accepted"}))},
                _=>panic!("Unknown operation")
            })
        };
        assert!(send("conversation","other",Value::Null,TARGET).is_err());
        let first=send("conversation","thread",Value::Null,TARGET)?;
        let text=s(&first,"text");
        assert!(text.contains("Draft a note.")&&text.contains("Here is the note.")&&text.contains("omitted"));
        assert!(!text.contains("sample.txt")&&!text.contains("Wrong branch")&&!text.contains("Hidden instructions"));
        assert!(send("conversation","thread",first["proof"].clone(),WORK).is_err());
        let next=send("swarm","thread",Value::Null,TARGET)?;
        assert_eq!(next["text"],"assistant · completed · 73 reported tokens");
        assert!(sent.borrow().is_empty());
        send("swarm","thread",next["proof"].clone(),TARGET)?;
        assert_eq!(sent.borrow()[0],json!({"decision":"accept","request":TRANSFER,"excerpt":next["text"]}));
        assert!(send("swarm","thread",next["proof"].clone(),TARGET).is_err());
        let ready=send("conversation","thread",Value::Null,TARGET)?;
        h.write(|tx|tx.remove("messages","reply"))?;
        assert!(send("conversation","thread",ready["proof"].clone(),TARGET).is_err());
        assert_eq!(sent.borrow().len(),1);
        Ok(())
    })
}
