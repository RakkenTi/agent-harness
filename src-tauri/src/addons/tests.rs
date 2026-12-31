use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
#[path = "input_tests.rs"]
mod input_tests;
#[path = "lifecycle_tests.rs"]
mod lifecycle_tests;

fn fixture(key: u8, version: &str) -> Vec<u8> {
    let mut raw = json!({"api":1,"id":"sample","name":"Title tester","description":"Inspect titles.","version":version,
        "skill":"Inspect a title manually.","tools":[{"id":"titles","name":"Check titles"}],"sha256":package::digest(b"sample")});
    raw["platform"] = json!(format!(
        "{}-{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    sign(key, &raw, b"sample")
}
fn sign(key: u8, raw: &Value, server: &[u8]) -> Vec<u8> {
    let key = SigningKey::from_bytes(&[key; 32]);
    let bytes = serde_json::to_vec(raw).unwrap();
    serde_json::to_vec(&json!({"publicKey":STANDARD.encode(key.verifying_key().as_bytes()),"signature":STANDARD.encode(key.sign(&bytes).to_bytes()),
        "manifest":STANDARD.encode(bytes),"server":STANDARD.encode(server)})).unwrap()
}
fn drafts() -> Value {
    json!({"api":1, "id":"sample", "name":"Writing", "version":"1.0.0", "description":"Text drafts.",
        "platform":"any", "sha256":package::digest(b""), "tools":[],
        "entries":[{"id":"outline","kind":"prompt","title":"Outline","body":"Review {{topic}} and summarize {{topic}}.",
                    "choices":{"topic":["Design","Testing"]}},
            {"id":"style","kind":"skill","title":"Style","body":"Use plain text."}]})
}

#[test]
#[cfg(windows)]
fn desktop_updates_preserve_verified_extensions_and_previous_packages_across_projects() -> Result<()>
{
    let db = Connection::open_in_memory()?;
    verify_update_profile(&db)?;
    let v1 = fixture(1, "1.0.0");
    let v2 = fixture(1, "1.1.0");
    install(&db, "alpha", &v1, &Package::read(&v1)?, None)?;
    install(&db, "beta", &v1, &Package::read(&v1)?, None)?;
    install(&db, "beta", &v2, &Package::read(&v2)?, None)?;
    let changes = db.total_changes();
    verify_update_profile(&db)?;
    assert_eq!(db.total_changes(), changes);
    for wrong in [None, Some(fixture(2, "1.0.0")), Some(v2.clone())] {
        db.execute(
            "UPDATE offline_extensions SET previous=? WHERE project='beta'",
            [wrong],
        )?;
        assert!(verify_update_profile(&db).is_err());
    }
    db.execute(
        "UPDATE offline_extensions SET previous=? WHERE project='beta'",
        [&v1],
    )?;
    verify_update_profile(&db)?;
    db.execute(
        "UPDATE offline_extensions SET package=? WHERE project='alpha'",
        [&v2],
    )?;
    assert!(verify_update_profile(&db).is_err());
    Ok(())
}

#[test]
fn declarative_entries_reject_ambiguous_packages_and_active_fields() -> Result<()> {
    let mut manifest = drafts();
    let signed = sign(1, &manifest, b"");
    assert!(Package::read(&signed)?.binary.is_empty());
    for entry in [
        json!({"kind":"command"}),
        json!({"id":"style"}),
        json!({"id":"../other"}),
        json!({"title":"Line\nBreak"}),
        json!({"body":"{{constructor}}"}),
        json!({"body":"{{env.HOME}}"}),
        json!({"body":"Bearer fake-example-for-test"}),
        json!({"body":"x".repeat(8193)}),
        json!({"script":"run"}),
        json!({"grants":["run"]}),
        json!({"variables":["extra"]}),
        json!({"choices":{"extra":["value"]}}),
        json!({"choices":{"topic":[]}}),
        json!({"choices":{"topic":["Repeated","repeated"]}}),
        json!({"choices":{"topic":["unsafe\ntext"]}}),
        json!({"choices":{"topic":["Bearer example-secret-fixture"]}}),
        json!({"choices":{"topic":["x".repeat(81)]}}),
        json!({"choices":{"topic":[1,2]}}),
    ] {
        let mut changed = manifest.clone();
        changed["entries"][0]
            .as_object_mut()
            .unwrap()
            .extend(entry.as_object().unwrap().clone());
        assert!(Package::read(&sign(1, &changed, b"")).is_err());
    }
    let mut swapped: Value = serde_json::from_slice(&signed)?;
    manifest["entries"][0]["body"] = json!("Different {{topic}}");
    // The replacement must remain a valid template. Only the signature should fail here.
    Package::read(&sign(1, &manifest, b""))?;
    swapped["manifest"] = json!(STANDARD.encode(serde_json::to_vec(&manifest)?));
    assert!(Package::read(&serde_json::to_vec(&swapped)?).is_err());
    manifest["sha256"] = json!(package::digest(b"sample"));
    assert!(Package::read(&sign(1, &manifest, b"sample")).is_err());
    manifest["tools"] = json!([{"id":"titles","name":"Titles"}]);
    assert!(Package::read(&sign(1, &manifest, b"sample")).is_err());
    manifest["platform"] = json!(format!(
        "{}-{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    Package::read(&sign(1, &manifest, b"sample"))?;
    manifest["tools"][0]["id"] = json!("outline");
    assert!(Package::read(&sign(1, &manifest, b"sample")).is_err());
    Ok(())
}

impl Host for Connection {
    fn with<T>(&self, _: &Request, run: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        run(self)
    }
}

#[test]
fn project_defaults_require_signed_choices_and_identical_upgraded_templates() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("defaults.db");
    let db = Connection::open(&path)?;
    let raw = sign(1, &drafts(), b"");
    for project in ["a", "b"] {
        install(&db, project, &raw, &Package::read(&raw)?, None)?;
    }
    let save = |db: &Connection, value: &str| Request {
        entry: "outline".into(),
        values: BTreeMap::from([("topic".into(), value.into())]),
        ..request(db, "defaults")
    };
    assert!(change(&db, &save(&db, "Testing")).is_err());
    change(&db, &request(&db, "enable"))?;
    assert!(change(&db, &save(&db, "Other")).is_err());
    let old = save(&db, "Testing");
    change(&db, &old)?;
    assert!(change(&db, &old).is_err());
    drop(db);
    let db = Connection::open(&path)?;
    let view = |project: &str| -> Result<Value> { Ok(list(&db, project)?["items"][0].clone()) };
    let item = view("a")?;
    assert_eq!(item["entries"][0]["defaults"], json!({"topic":"Testing"}));
    assert_eq!(item["used"], 0);
    assert_eq!(item["grants"], json!([]));
    assert!(view("b")?["entries"][0]["defaults"].is_null());
    change(
        &db,
        &Request {
            entry: "outline".into(),
            ..request(&db, "defaults")
        },
    )?;
    assert!(view("a")?["entries"][0]["defaults"].is_null());
    change(&db, &save(&db, "Design"))?;
    let mut next = drafts();
    next["version"] = json!("2.0.0");
    let upgrade = |manifest: &Value| -> Result<()> {
        let raw = sign(1, manifest, b"");
        install(&db, "a", &raw, &Package::read(&raw)?, None)
    };
    upgrade(&next)?;
    assert_eq!(view("a")?["entries"][0]["defaults"]["topic"], "Design");
    assert_eq!(view("a")?["enabled"], false);
    next["version"] = json!("3.0.0");
    next["entries"][0]["body"] = json!("Replace {{topic}}.");
    upgrade(&next)?;
    assert!(view("a")?["entries"][0]["defaults"].is_null());
    Ok(())
}

#[test]
fn drafts_verify_signature_revision_and_scope_without_grants_or_usage() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let raw = sign(1, &drafts(), b"");
    install(&db, "a", &raw, &Package::read(&raw)?, None)?;
    let render = || Request {
        entry: "outline".into(),
        values: BTreeMap::from([("topic".into(), "{{literal}}".into())]),
        ..request(&db, "render")
    };
    assert!(dispatch(&db, render()).is_err());
    change(&db, &request(&db, "enable"))?;
    assert!(dispatch(&db, request(&db, "check")).is_err());
    assert!(change(&db, &request(&db, "grant")).is_err());
    let before = list(&db, "a")?;
    assert_eq!(
        before["items"][0]["entries"][0]["variables"],
        json!(["topic"])
    );
    let preview = || Request {
        entry: "outline".into(),
        ..request(&db, "preview")
    };
    assert_eq!(
        dispatch(&db, preview())?["body"],
        "Review {{topic}} and summarize {{topic}}."
    );
    assert_eq!(
        dispatch(&db, render())?["text"],
        "Review {{literal}} and summarize {{literal}}."
    );
    assert_eq!(
        dispatch(
            &db,
            Request {
                entry: "style".into(),
                values: BTreeMap::new(),
                ..render()
            }
        )?["text"],
        "Use plain text."
    );
    assert!(
        dispatch(
            &db,
            Request {
                project: "b".into(),
                ..render()
            }
        )
        .is_err()
    );
    assert!(
        dispatch(
            &db,
            Request {
                values: BTreeMap::new(),
                ..render()
            }
        )
        .is_err()
    );
    assert!(
        dispatch(
            &db,
            Request {
                entry: "style".into(),
                ..render()
            }
        )
        .is_err()
    );
    assert_eq!(before, list(&db, "a")?);
    db.execute(
        "UPDATE offline_extensions SET package=?",
        [sign(2, &drafts(), b"")],
    )?;
    assert!(dispatch(&db, preview()).is_err());
    assert!(dispatch(&db, render()).is_err());
    db.execute("UPDATE offline_extensions SET package=?", [&raw])?;
    let stale = render();
    let next = fixture(1, "2.0.0");
    install(&db, "a", &next, &Package::read(&next)?, None)?;
    assert!(dispatch(&db, stale).is_err());
    assert_eq!(list(&db, "a")?["items"][0]["entries"], json!([]));
    install(
        &db,
        "a",
        &raw,
        &Package::read(&raw)?,
        Some(&request(&db, "rollback")),
    )?;
    assert!(dispatch(&db, render()).is_err());
    change(&db, &request(&db, "enable"))?;
    dispatch(&db, render())?;
    change(&db, &request(&db, "disable"))?;
    assert!(dispatch(&db, render()).is_err());
    let removed = render();
    change(&db, &request(&db, "remove"))?;
    assert!(dispatch(&db, removed).is_err());
    Ok(())
}
#[test]
fn composer_index_omits_templates_settings_and_ungranted_tools() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let mut manifest = drafts();
    manifest["platform"] = json!(format!(
        "{}-{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    manifest["skill"] = json!("Private skill guide");
    manifest["tools"] =
        json!([{"id":"titles","name":"Check titles"},{"id":"omitted","name":"Hidden"}]);
    manifest["sha256"] = json!(package::digest(b"sample"));
    let raw = sign(1, &manifest, b"sample");
    install(&db, "a", &raw, &Package::read(&raw)?, None)?;
    let index = || {
        dispatch(
            &db,
            Request {
                composer: true,
                ..request(&db, "list")
            },
        )
    };
    assert_eq!(index()?["items"], json!([]));
    change(&db, &request(&db, "enable"))?;
    change(&db, &request(&db, "grant"))?;
    change(
        &db,
        &Request {
            entry: "outline".into(),
            values: BTreeMap::from([("topic".into(), "Design".into())]),
            ..request(&db, "defaults")
        },
    )?;
    let before = list(&db, "a")?;
    let scoped = index()?;
    let row = &scoped["items"][0];
    assert_eq!(row["tools"].as_array().unwrap().len(), 1);
    assert_eq!(row["tools"][0]["id"], "titles");
    assert_eq!(
        row["entries"][0],
        json!({"id":"outline","kind":"prompt","title":"Outline"})
    );
    for excluded in [
        "Design",
        "Private skill guide",
        "Hidden",
        "omitted",
        "{{topic}}",
    ] {
        assert!(!scoped.to_string().contains(excluded));
    }
    assert_eq!(before, list(&db, "a")?);
    change(&db, &request(&db, "revoke"))?;
    assert_eq!(index()?["items"][0]["tools"], json!([]));
    change(&db, &request(&db, "disable"))?;
    assert_eq!(index()?["items"], json!([]));
    Ok(())
}

#[cfg(windows)]
#[test]
fn worker_picker_rechecks_branch_role_permission_and_assignment_stamp() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    for (kind, id, fields) in [
        ("chats", "c", json!({"branch":"main"})),
        (
            "runs",
            "r",
            json!({"branch":"main","status":"working","permission":4,"editing":true,"revision":2,"objective":"private objective"}),
        ),
        (
            "tasks",
            "t",
            json!({"branch":"main","status":"working","number":2,"run":"r","revision":3,"role":"implementer","specialty":"private specialty"}),
        ),
    ] {
        let mut row = fields;
        row["id"] = json!(id);
        db.execute(
            "INSERT INTO records(collection,id,project,chat,body) VALUES(?,?,'a','c',?)",
            params![kind, id, row],
        )?;
    }
    let mut req = json!({"project":"a","permission":4,"op":"list","composer":true,
        "recipient":{"chat":"c","branch":"main","task":"t","write":true}});
    let view = dispatch(&db, serde_json::from_value(req.clone())?)?;
    let target = &view["worker"];
    assert_eq!(target["number"], 2);
    assert_eq!(target["role"], "implementer");
    assert_eq!(target.as_object().unwrap().len(), 3);
    assert!(!view.to_string().contains("private"));
    for (k, v) in [
        ("chat", json!("other")),
        ("branch", json!("other")),
        ("write", json!(false)),
    ] {
        let mut invalid = req.clone();
        invalid["recipient"][k] = v;
        assert!(dispatch(&db, serde_json::from_value(invalid)?).is_err());
    }
    let mut invalid = req.clone();
    invalid["permission"] = json!(5);
    assert!(dispatch(&db, serde_json::from_value(invalid)?).is_err());
    req["recipient"]["stamp"] = target["stamp"].clone();
    req["op"] = json!("render");
    req["composer"] = json!(false);
    let render: Request = serde_json::from_value(req)?;
    discovery::recipient(&db, &render)?;
    db.execute(
        "UPDATE records SET body=json_set(body,'$.revision',4) WHERE id='t'",
        [],
    )?;
    assert!(discovery::recipient(&db, &render).is_err());
    db.execute(
        "UPDATE records SET body=json_set(body,'$.revision',3,'$.role','critic') WHERE id='t'",
        [],
    )?;
    let list = Request {
        op: "list".into(),
        composer: true,
        ..render
    };
    assert!(dispatch(&db, list).is_err());
    Ok(())
}
fn request(db: &Connection, op: &str) -> Request {
    scoped_request(db, "a", op)
}
fn scoped_request(db: &Connection, project: &str, op: &str) -> Request {
    let digest = list(db, project).unwrap()["items"][0]["digest"]
        .as_str()
        .unwrap()
        .to_string();
    Request {
        op: op.into(),
        id: "sample".into(),
        project: project.into(),
        tool: "titles".into(),
        digest,
        limit: 1,
        ..Default::default()
    }
}
#[cfg(windows)]
#[test]
fn revoking_project_access_clears_extension_grants_even_after_retrust() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = crate::Harness::open(&dir.path().join("profile"))?;
    let folder = dir.path().join("project");
    std::fs::create_dir(&folder)?;
    let id = h
        .write(|tx| crate::projects::add(tx, folder.to_str().unwrap(), h.profile()))?
        .as_str()
        .unwrap()
        .to_owned();
    h.set_trust(&id, 1, true)?;
    let stale = h.write(|tx| {
        let db = &tx.0;
        let raw = fixture(1, "1.0.0");
        for project in [id.as_str(), "other"] {
            install(db, project, &raw, &Package::read(&raw)?, None)?;
            for op in ["enable", "grant", "limit", "call"] {
                change(db, &scoped_request(db, project, op))?;
            }
        }
        Ok(scoped_request(db, &id, "call"))
    })?;
    h.set_trust(&id, 2, false)?;
    h.set_trust(&id, 3, true)?;
    h.write(|tx| {
        let db = &tx.0;
        assert!(load(db, &stale).is_err());
        let request = |op| scoped_request(db, &id, op);
        let (_, state, _) = load(db, &request("call"))?;
        assert!(state.revoked && !state.enabled && state.grants.is_empty());
        assert_eq!((state.used, state.limit), (1, 1));
        let (_, other, _) = load(db, &scoped_request(db, "other", "call"))?;
        assert!(other.enabled && !other.revoked && other.grants.contains("titles"));
        change(db, &request("enable"))?;
        let (_, state, _) = load(db, &request("call"))?;
        assert!(state.enabled && !state.revoked && state.grants.is_empty());
        change(db, &request("grant"))?;
        crate::policy::invalidate(tx, &id, "Project restrictions changed.")?;
        assert_eq!(list(db, &id)?["items"][0]["revoked"], true);
        assert!(change(db, &request("grant")).is_err());
        Ok(())
    })
}
#[test]
fn manual_update_review_binds_signed_bytes_scope_and_one_use_approval() -> Result<()> {
    const P: &str = "review-fixture";
    let db = Connection::open_in_memory()?;
    let raw = fixture(1, "1.0.0");
    install(&db, P, &raw, &Package::read(&raw)?, None)?;
    for op in ["enable", "grant", "limit", "call"] {
        change(&db, &scoped_request(&db, P, op))?;
    }
    let before = list(&db, P)?;
    let check = |bytes: Vec<u8>, mode: &str| -> Result<Value> {
        let mut raw = bytes;
        let candidate = Package::inspect(&raw)?;
        let r = Request {
            permission: Some(2),
            ..scoped_request(&db, P, mode)
        };
        updates::compare(&db, &r, &candidate, &mut raw)?.context("no review")
    };
    let mut replacement = drafts();
    replacement["version"] = json!("2.0.0");
    let mut foreign = replacement.clone();
    foreign["api"] = json!(2);
    let mut wrong_os = replacement.clone();
    wrong_os["platform"] = json!("foreign-x64");
    wrong_os["tools"] = json!([{"id":"extra","name":"Extra"}]);
    wrong_os["sha256"] = json!(package::digest(b"sample"));
    for blocked in [
        fixture(2, "2.0.0"),
        fixture(1, "0.9.0"),
        fixture(1, "1.0.0+build"),
        sign(1, &foreign, b""),
        sign(1, &wrong_os, b"sample"),
    ] {
        let decision = check(blocked, "compare")?;
        assert!(decision["ticket"].is_null());
        assert!(!decision["blockers"].as_array().unwrap().is_empty());
    }
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let mut bundled = wrong_os;
    bundled["platform"] = json!(platform);
    let package = sign(1, &bundled, b"sample");
    let preview = check(package.clone(), "install")?;
    assert_eq!(preview["added"], json!(["extra"]));
    assert_eq!(preview["removed"], json!(["titles"]));
    assert_eq!(preview["grantsCleared"], json!(["titles"]));
    assert_eq!(preview["entriesChanged"], json!(["outline", "style"]));
    assert_eq!(before, list(&db, P)?);
    let mut apply = Request {
        permission: Some(2),
        ticket: preview["ticket"].as_str().unwrap().into(),
        ..scoped_request(&db, P, "update")
    };
    apply.permission = Some(3);
    assert!(updates::take(&apply).is_err());
    apply.permission = Some(2);
    apply.project = "another".into();
    assert!(updates::take(&apply).is_err());
    apply.project = P.into();
    assert_eq!(updates::take(&apply)?, package);
    assert!(updates::take(&apply).is_err());
    let body = sign(1, &replacement, b"");
    let review = check(body.clone(), "compare")?;
    assert_eq!(review["executableChanged"], true);
    apply.ticket = review["ticket"].as_str().unwrap().into();
    change(&db, &scoped_request(&db, P, "disable"))?;
    assert!(updates::take(&apply).is_err());
    let review = check(body.clone(), "compare")?;
    let update = Request {
        permission: Some(2),
        ticket: review["ticket"].as_str().unwrap().into(),
        ..scoped_request(&db, P, "update")
    };
    let bytes = updates::take(&update)?;
    install(&db, P, &bytes, &Package::read(&bytes)?, None)?;
    let result = list(&db, P)?;
    assert_eq!(result["items"][0]["previous"], "1.0.0");
    assert_eq!(result["items"][0]["enabled"], false);
    assert_eq!(result["items"][0]["grants"], json!([]));
    assert_eq!(result["items"][0]["limit"], 1);
    let backup: Vec<u8> = db.query_row(
        "SELECT previous FROM offline_extensions WHERE project=?",
        [P],
        |row| row.get(0),
    )?;
    assert_eq!(backup, raw);
    Ok(())
}
#[test]
fn disabled_health_checks_signed_text_and_rollback_without_invoking_any_tool() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let raw = fixture(1, "1.0.0");
    install(&db, "a", &raw, &Package::read(&raw)?, None)?;
    let initial = request(&db, "health");
    let inspect = || health::check(&db, &request(&db, "health"));
    assert_eq!(inspect()?["health"]["rollback"], "none");
    let mut draft = drafts();
    draft["version"] = json!("2.0.0");
    let text = sign(1, &draft, b"");
    install(&db, "a", &text, &Package::read(&text)?, None)?;
    assert!(health::check(&db, &initial).is_err());
    let before = list(&db, "a")?;
    let view = inspect()?;
    assert_eq!(view["health"]["current"], "verified");
    assert_eq!(view["health"]["rollback"], "verified");
    assert_eq!(view["health"]["platform"], "any");
    assert_eq!(view["items"], before["items"]);
    let r = request(&db, "health");
    let (m, _, signer) = load(&db, &r)?;
    health::require_current(&db, &r, &m, &signer)?;
    db.execute(
        "UPDATE offline_extensions SET previous=?",
        [fixture(2, "1.0.0")],
    )?;
    assert_eq!(inspect()?["health"]["rollback"], "invalid");
    db.execute("UPDATE offline_extensions SET previous=NULL", [])?;
    assert_eq!(inspect()?["health"]["rollback"], "missing");
    db.execute(
        "UPDATE offline_extensions SET package=?",
        [sign(2, &draft, b"")],
    )?;
    assert_eq!(inspect()?["health"]["current"], "invalid");
    assert!(health::require_current(&db, &r, &m, &signer).is_err());
    assert_eq!(list(&db, "a")?, before);
    Ok(())
}

#[test]
fn reset_clears_access_and_template_defaults_without_refilling_limits() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let raw = fixture(1, "1.0.0");
    install(&db, "a", &raw, &Package::read(&raw)?, None)?;
    let mut data = serde_json::to_value(Package::read(&raw)?.manifest)?;
    data["version"] = json!("2.0.0");
    data["entries"] = drafts()["entries"].clone();
    let mixed = sign(1, &data, b"sample");
    install(&db, "a", &mixed, &Package::read(&mixed)?, None)?;
    for op in ["enable", "grant", "limit", "toolLimit", "call"] {
        change(&db, &request(&db, op))?;
    }
    change(
        &db,
        &Request {
            entry: "outline".into(),
            values: BTreeMap::from([("topic".into(), "Testing".into())]),
            ..request(&db, "defaults")
        },
    )?;
    let reset = request(&db, "reset");
    change(&db, &reset)?;
    assert!(change(&db, &reset).is_err());
    let (_, stored, _) = load(&db, &request(&db, "health"))?;
    assert!(!stored.enabled && stored.grants.is_empty() && stored.defaults.is_empty());
    assert_eq!((stored.limit, stored.used), (1, 1));
    assert_eq!(stored.tool_limits["titles"], 1);
    assert_eq!(stored.tool_used["titles"], 1);
    assert_eq!(
        health::check(&db, &request(&db, "health"))?["health"]["rollback"],
        "verified"
    );
    Ok(())
}

#[test]
fn individual_tool_caps_share_the_project_allowance_without_changing_grants() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let mut data = serde_json::to_value(Package::read(&fixture(1, "1.0.0"))?.manifest)?;
    data["tools"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"length","name":"Count characters"}));
    let raw = sign(1, &data, b"sample");
    for p in ["a", "b"] {
        install(&db, p, &raw, &Package::read(&raw)?, None)?;
    }
    for (tool, limit) in [("missing", 1), ("titles", 0), ("titles", 101)] {
        let invalid = Request {
            tool: tool.into(),
            limit,
            ..request(&db, "toolLimit")
        };
        assert!(change(&db, &invalid).is_err());
    }
    change(&db, &request(&db, "toolLimit"))?;
    assert!(change(&db, &request(&db, "call")).is_err());
    assert_eq!(list(&db, "a")?["items"][0]["grants"], json!([]));
    change(
        &db,
        &Request {
            limit: 2,
            ..request(&db, "limit")
        },
    )?;
    change(&db, &request(&db, "enable"))?;
    change(&db, &request(&db, "grant"))?;
    let second = |op| Request {
        tool: "length".into(),
        ..request(&db, op)
    };
    change(&db, &second("grant"))?;
    let stale = request(&db, "call");
    change(&db, &stale)?;
    assert!(change(&db, &stale).is_err());
    // The approved call has already spent its reservation before any process
    // starts. A failed invocation cannot be repeated by refreshing or regranting.
    change(&db, &request(&db, "revoke"))?;
    change(&db, &request(&db, "grant"))?;
    assert!(change(&db, &request(&db, "call")).is_err());
    let tools = &list(&db, "a")?["items"][0]["tools"];
    assert_eq!(tools[0]["usage"], json!({"used":1,"limit":1,"remaining":0}));
    assert_eq!(
        tools[1]["usage"],
        json!({"used":0,"limit":null,"remaining":1})
    );
    assert_eq!(
        list(&db, "b")?["items"][0]["tools"][0]["usage"],
        json!({"used":0,"limit":null,"remaining":10})
    );
    change(&db, &second("call"))?;
    change(
        &db,
        &Request {
            limit: 0,
            ..request(&db, "clearToolLimit")
        },
    )?;
    let view = list(&db, "a")?;
    assert_eq!(
        view["items"][0]["tools"][0]["usage"],
        json!({"used":1,"limit":null,"remaining":0})
    );
    assert_eq!(view["items"][0]["used"], 2);
    assert!(change(&db, &request(&db, "call")).is_err());
    assert!(change(&db, &second("call")).is_err());
    Ok(())
}

#[test]
fn legacy_calls_stay_spent_and_only_a_new_utc_day_replenishes_both_limits() -> Result<()> {
    let mut state: State = serde_json::from_value(json!({
        "rev":"legacy","enabled":true,"grants":["titles"],"limit":10,"used":2,"day":31
    }))?;
    assert_eq!(state.usage(31), (2, 2));
    assert_eq!(state.tool_usage("titles", 31).remaining, 8);
    state.tool_limits.insert("titles".into(), 3);
    assert_eq!(state.tool_usage("titles", 31).remaining, 1);
    state.charge("titles", 31)?;
    assert_eq!(state.usage(31), (3, 2));
    assert_eq!(state.tool_usage("titles", 31).used, 1);
    assert!(state.charge("titles", 30).is_err());
    assert!(state.charge("titles", 31).is_err());
    assert_eq!(state.tool_usage("titles", 32).remaining, 3);
    assert_eq!(state.tool_usage("titles", 32).used, 0);
    state.charge("titles", 32)?;
    assert_eq!(state.usage(32), (1, 0));
    assert_eq!(state.tool_usage("titles", 32).remaining, 2);
    Ok(())
}

#[test]
fn package_permissions_and_rollback_survive_database_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("extensions.db");
    let previous = fixture(1, "1.0.0");
    let first_revision = {
        let db = Connection::open(&path)?;
        install(&db, "a", &previous, &Package::read(&previous)?, None)?;
        for op in ["enable", "grant", "limit", "toolLimit", "call"] {
            change(&db, &request(&db, op))?;
        }
        request(&db, "call")
    };
    {
        let db = Connection::open(&path)?;
        let (_, state, _) = load(&db, &first_revision)?;
        assert!(state.enabled && state.grants.contains("titles"));
        assert_eq!((state.limit, state.used), (1, 1));
        assert_eq!(list(&db, "b")?["items"], json!([]));
        let mut updated = drafts();
        updated["version"] = json!("2.0.0");
        let raw = sign(1, &updated, b"");
        install(&db, "a", &raw, &Package::read(&raw)?, None)?;
    }
    {
        let db = Connection::open(&path)?;
        assert!(load(&db, &first_revision).is_err());
        let rollback = request(&db, "rollback");
        let (manifest, state, _) = load(&db, &rollback)?;
        assert_eq!(manifest.entries.len(), 2);
        assert!(!state.enabled && state.grants.is_empty());
        assert_eq!((state.limit, state.used), (1, 1));
        let saved: Vec<u8> = db.query_row(
            "SELECT previous FROM offline_extensions WHERE project='a'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(saved, previous);
        install(&db, "a", &saved, &Package::read(&saved)?, Some(&rollback))?;
    }
    {
        let db = Connection::open(&path)?;
        let (manifest, state, _) = load(&db, &request(&db, "call"))?;
        assert_eq!(manifest.version, "1.0.0");
        assert!(!state.enabled && state.grants.is_empty());
        assert_eq!(state.tool_limits.get("titles"), Some(&1));
        assert_eq!(state.tool_used.get("titles"), Some(&1));
        change(&db, &request(&db, "remove"))?;
    }
    let db = Connection::open(&path)?;
    assert_eq!(list(&db, "a")?["items"], json!([]));
    install(&db, "a", &previous, &Package::read(&previous)?, None)?;
    let (_, state, _) = load(&db, &request(&db, "enable"))?;
    assert!(!state.enabled && state.grants.is_empty() && state.previous.is_none());
    assert!(state.defaults.is_empty() && state.tool_defaults.is_empty());
    assert_eq!(state.tool_limits.get("titles"), Some(&1));
    assert_eq!(state.tool_used.get("titles"), Some(&1));
    assert_eq!(state.tool_usage("titles", today()).remaining, 0);
    Ok(())
}
#[test]
fn pins_publisher_and_requires_fresh_grants_after_upgrade_rollback_or_reinstall() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let push = |key, version| {
        let raw = fixture(key, version);
        install(&db, "a", &raw, &Package::read(&raw)?, None)
    };
    push(1, "1.0.0")?;
    assert_eq!(list(&db, "b")?["items"], json!([]));
    assert!(change(&db, &request(&db, "call")).is_err());
    let stale = request(&db, "enable");
    change(&db, &stale)?;
    assert!(change(&db, &stale).is_err());
    for op in ["grant", "limit", "call"] {
        change(&db, &request(&db, op))?;
    }
    assert!(change(&db, &request(&db, "call")).is_err());
    assert!(push(2, "2.0.0").is_err());
    assert!(push(1, "0.9.9").is_err());
    push(1, "2.0.0")?;
    let v = list(&db, "a")?;
    let item = &v["items"][0];
    assert_eq!(item["enabled"], false);
    assert_eq!(item["previous"], "1.0.0");
    assert_eq!(item["used"], 1);
    let old = fixture(1, "1.0.0");
    install(
        &db,
        "a",
        &old,
        &Package::read(&old)?,
        Some(&request(&db, "rollback")),
    )?;
    assert_eq!(list(&db, "a")?["items"][0]["grants"], json!([]));
    change(&db, &request(&db, "remove"))?;
    assert_eq!(list(&db, "a")?["items"], json!([]));
    push(1, "1.0.0")?;
    assert_eq!(list(&db, "a")?["items"][0]["enabled"], false);
    for op in ["enable", "grant"] {
        change(&db, &request(&db, op))?;
    }
    assert!(change(&db, &request(&db, "call")).is_err());
    assert_eq!(list(&db, "a")?["items"][0]["used"], 1);
    Ok(())
}

#[test]
fn removal_preserves_only_scoped_daily_counts_and_tighter_caps_through_restart() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("extensions.db");
    let db = Connection::open(&path)?;
    let raw = fixture(1, "1.0.0");
    install(&db, "a", &raw, &Package::read(&raw)?, None)?;
    for op in ["enable", "grant", "toolLimit", "call", "remove"] {
        change(&db, &request(&db, op))?;
    }
    drop(db);
    let db = Connection::open(path)?;
    let other = fixture(2, "1.0.0");
    for project in ["a", "b"] {
        install(&db, project, &other, &Package::read(&other)?, None)?;
        let item = list(&db, project)?["items"][0].clone();
        assert_eq!(item["enabled"], false);
        assert_eq!(item["grants"], json!([]));
        assert!(item["previous"].is_null());
        for op in ["enable", "grant"] {
            change(&db, &scoped_request(&db, project, op))?;
        }
        assert_eq!(
            change(&db, &scoped_request(&db, project, "call")).is_ok(),
            project == "b"
        );
    }
    change(&db, &request(&db, "remove"))?;
    db.execute("UPDATE extension_daily_usage SET day=day-1", [])?;
    install(&db, "a", &raw, &Package::read(&raw)?, None)?;
    assert_eq!(list(&db, "a")?["items"][0]["used"], 0);
    assert_eq!(
        db.query_row("SELECT count(*) FROM extension_daily_usage", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    Ok(())
}
#[test]
fn edited_signature_server_metadata_and_extra_fields_are_rejected() -> Result<()> {
    let raw = fixture(1, "1.0.0");
    for field in ["server", "publicKey", "signature", "manifest", "url"] {
        let mut v: Value = serde_json::from_slice(&raw)?;
        v[field] = json!(STANDARD.encode(b"unexpected"));
        assert!(Package::read(&serde_json::to_vec(&v)?).is_err());
    }
    Ok(())
}
#[test]
fn connection_check_reports_only_the_verified_protocol_and_count() -> Result<()> {
    let manifest = Package::read(&fixture(1, "1.0.0"))?.manifest;
    let check = |protocol: &str, name: &str| {
        let (tx, rx) = std::sync::mpsc::channel();
        for message in [
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":protocol,"capabilities":{"tools":{}}}}),
            json!({"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":name,"inputSchema":protocol::schema(),"description":"untrusted"}]}}),
        ] {
            tx.send((false, message.to_string())).unwrap();
        }
        drop(tx);
        protocol::exchange(std::io::sink(), &rx, &manifest, None, &|| Ok(()))
    };
    assert_eq!(
        check("2025-11-25", "titles")?,
        json!({"verified":true,"count":1,"protocol":"2025-11-25"})
    );
    assert!(
        check("unknown", "titles")
            .unwrap_err()
            .to_string()
            .contains("negotiate")
    );
    assert!(
        check("2025-11-25", "unlisted")
            .unwrap_err()
            .to_string()
            .contains("missing")
    );
    Ok(())
}
#[test]
fn approved_review_app_negotiates_and_reads_only_the_pinned_resource() -> Result<()> {
    use std::sync::{Arc, Mutex};
    #[derive(Clone, Default)]
    struct Writer(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Writer {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let base = Package::read(&fixture(1, "1.0.0"))?.manifest;
    let mut signed = serde_json::to_value(&base)?;
    signed["tools"][0]["reviewApp"] = json!(true);
    let manifest = Package::read(&sign(1, &signed, b"sample"))?.manifest;
    let approved = include_str!("../../../src/addons/review-app.html");
    let uri = "ui://agent-harness/review-v1.html";
    let run = |enabled: bool, declared: &str, html: &str| -> Result<(Value, Vec<Value>)> {
        let (tx, rx) = std::sync::mpsc::channel();
        for message in [
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{},"resources":{}}}}),
            json!({"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"titles","inputSchema":protocol::schema(),"_meta":{"ui":{"resourceUri":declared}}}]}}),
            json!({"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"report"}]}}),
            json!({"jsonrpc":"2.0","id":4,"result":{"contents":[{"uri":uri,"mimeType":"text/html;profile=mcp-app","text":html}]}}),
        ] {
            tx.send((false, message.to_string()))?;
        }
        drop(tx);
        let writer = Writer::default();
        let value = protocol::exchange(
            writer.clone(),
            &rx,
            &manifest,
            Some(("titles", &json!({"text":"hello"}), enabled)),
            &|| Ok(()),
        )?;
        let messages = serde_json::Deserializer::from_slice(&writer.0.lock().unwrap())
            .into_iter::<Value>()
            .collect::<serde_json::Result<Vec<_>>>()?;
        Ok((value, messages))
    };
    let (view, sent) = run(true, uri, approved)?;
    assert_eq!(view, json!({"text":"report","reviewApp":true}));
    assert_eq!(
        sent[0]["params"]["capabilities"]["extensions"]["io.modelcontextprotocol/ui"]["mimeTypes"]
            [0],
        "text/html;profile=mcp-app"
    );
    assert_eq!(sent.len(), 5);
    assert_eq!(sent[3]["method"], "tools/call");
    assert_eq!(sent[4]["method"], "resources/read");
    assert_eq!(sent[4]["params"], json!({"uri":uri}));
    let (plain, sent) = run(false, uri, approved)?;
    assert_eq!(plain, json!({"text":"report"}));
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[0]["params"]["capabilities"], json!({}));
    for other in ["ui://different", "https://invalid.example/"] {
        let (fallback, sent) = run(true, other, approved)?;
        assert_eq!(fallback, plain);
        assert_eq!(sent.len(), 4);
    }
    assert_eq!(run(true, uri, &format!("{approved}x"))?.0, plain);
    let (_, rx) = std::sync::mpsc::channel();
    assert!(
        protocol::exchange(
            std::io::sink(),
            &rx,
            &base,
            Some(("titles", &json!({"text":"hello"}), true)),
            &|| Ok(())
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn signed_panels_validate_layout_resource_and_result_before_activation() -> Result<()> {
    let mut manifest = serde_json::to_value(Package::read(&fixture(1, "1.0.0"))?.manifest)?;
    let panel = json!({"version":1, "title":"Local comparison", "columns":["Name","Group","Count"], "filter":"Group",
    "views":[
        {"kind":"cards","label":"Catalog","heading":"Name","group":"Group","fields":["Count"]},
        {"kind":"totals","label":"By group","group":"Group","measure":"Count"},
        {"kind":"compare","label":"Compare","heading":"Name","fields":["Group","Count"]}
    ]});
    manifest["tools"][0]["panel"] = panel.clone();
    let read = |data: &Value| Package::read(&sign(1, data, b"sample"));
    assert!(read(&manifest).is_err());
    manifest["tools"][0]["reviewApp"] = json!(true);
    let package = read(&manifest)?;
    for (pointer, value) in [
        ("/version", json!(2)),
        ("/title", json!("a\nb")),
        ("/filter", json!("Missing")),
        ("/columns/2", json!("name")),
        ("/views", json!([])),
        ("/views/1/kind", json!("url")),
        ("/views/0/fields", json!(["Name", "Name"])),
        ("/views/0/fields/0", json!("Private")),
        ("/views/1/measure", json!("Other")),
        ("/views/2/label", json!("catalog")),
        (
            "/views/1",
            json!({"kind":"totals","label":"Count","group":"Group","actions":["run"]}),
        ),
    ] {
        let mut bad = manifest.clone();
        *bad["tools"][0]["panel"].pointer_mut(pointer).unwrap() = value;
        assert!(read(&bad).is_err(), "accepted {pointer}");
    }
    let uri = "ui://agent-harness/panels/titles.html";
    let html = include_str!("../../../src/addons/panel-app.html");
    let table = json!({"columns":panel["columns"],"rows":[["One","A",3],["Two","B",2]]});
    let call = |enabled: bool,
                declared: &str,
                resource: &str,
                body: &str,
                data: &Value|
     -> Result<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        for message in [
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{},"resources":{}}}}),
            json!({"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"titles","inputSchema":protocol::schema(),"_meta":{"ui":{"resourceUri":declared}}}]}}),
            json!({"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"report"}],"structuredContent":data,"_meta":{"agent-harness/panel":{"title":"ignored"}}}}),
            json!({"jsonrpc":"2.0","id":4,"result":{"contents":[{"uri":resource,"mimeType":"text/html;profile=mcp-app","text":body}]}}),
        ] {
            tx.send((false, message.to_string()))?;
        }
        drop(tx);
        protocol::exchange(
            std::io::sink(),
            &rx,
            &package.manifest,
            Some(("titles", &json!({"text":"hello"}), enabled)),
            &|| Ok(()),
        )
    };
    assert_eq!(
        call(true, uri, uri, html, &table)?,
        json!({"text":"report","table":table,"reviewApp":true,"panel":panel})
    );
    let other = "ui://agent-harness/panels/other.html";
    let mut wrong = table.clone();
    wrong["columns"][1] = json!("Other");
    let mut incompatible = table.clone();
    incompatible["rows"][1][2] = json!("2");
    for fallback in [
        call(false, uri, uri, html, &table)?,
        call(true, other, uri, html, &table)?,
        call(true, uri, other, html, &table)?,
        call(true, uri, uri, &format!("{html}x"), &table)?,
        call(
            true,
            uri,
            uri,
            include_str!("../../../src/addons/review-app.html"),
            &table,
        )?,
        call(true, uri, uri, html, &wrong)?,
        call(true, uri, uri, html, &incompatible)?,
        call(true, uri, uri, html, &Value::Null)?,
    ] {
        assert_eq!(fallback["text"], "report");
        assert!(fallback.get("reviewApp").is_none() && fallback.get("panel").is_none());
    }
    Ok(())
}

#[test]
fn mcp_rejects_unsolicited_requests_substitution_and_grant_revocation() -> Result<()> {
    let manifest = Package::read(&fixture(1, "1.0.0"))?.manifest;
    let run = |name: &str, id: u64, reply: Value, revoked: bool| -> Result<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        for message in [
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}),
            json!({"jsonrpc":"2.0","id":id,"result":{"tools":[{"name":name,"inputSchema":protocol::schema()}]}}),
            reply,
        ] {
            tx.send((false, message.to_string()))?
        }
        drop(tx);
        let n = std::cell::Cell::new(0);
        protocol::exchange(
            std::io::sink(),
            &rx,
            &manifest,
            Some(("titles", &json!({"text":"hello"}), false)),
            &|| {
                n.set(n.get() + 1);
                ensure!(!revoked || n.get() < 4, "permission changed");
                Ok(())
            },
        )
    };
    let reply =
        json!({"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"result"}]}});
    assert_eq!(run("titles", 2, reply.clone(), false)?["text"], "result");
    let mut embedded = reply.clone();
    embedded["result"]["content"].as_array_mut().unwrap().push(json!({
        "type":"resource","resource":{"uri":"ui://titles/summary","mimeType":"text/html;profile=mcp-app",
        "text":"<h2>Titles</h2><p>Valid</p>"}
    }));
    assert_eq!(
        run("titles", 2, embedded.clone(), false)?,
        json!({"text":"result","inline":{"blocks":[["h2","Titles"],["p","Valid"]]}})
    );
    assert!(run("titles", 2, embedded, true).is_err());
    let mut rich = reply.clone();
    let table = json!({"columns":["Name","Count"],"rows":[["Missing",2],["Completed",3]]});
    rich["result"]["structuredContent"] = table.clone();
    assert_eq!(run("titles", 2, rich.clone(), false)?["table"], table);
    for rejected in [
        json!({"columns":["Name","name"],"rows":[[1,2]]}),
        json!({"columns":["Name"],"rows":[["extra",1]]}),
        json!({"columns":["Name"],"rows":[[{"action":"approve"}]]}),
        json!({"columns":["Value"],"rows":[[9007199254740992_i64]]}),
        json!({"columns":["Value"],"rows":[["x".repeat(513)]]}),
        json!({"columns":["Value"],"rows":[["sample"]],"url":"external"}),
    ] {
        rich["result"]["structuredContent"] = rejected;
        let safe = run("titles", 2, rich.clone(), false)?;
        assert_eq!(safe, json!({"text":"result"}));
    }
    assert!(run("titles", 4, reply.clone(), false).is_err());
    assert!(run("unapproved", 2, reply.clone(), false).is_err());
    assert!(run("titles", 2, reply, true).is_err());
    assert!(
        run(
            "titles",
            2,
            json!({"jsonrpc":"2.0","id":3,"method":"sampling/createMessage"}),
            false
        )
        .is_err()
    );
    Ok(())
}
#[test]
#[ignore = "Requires the reviewed standalone test executable in an isolated test bundle"]
fn signed_stdio_example() -> Result<()> {
    use std::path::{Component, PathBuf};
    let override_dir = std::env::var_os("APPROVED_FIXTURE_DIR").map(PathBuf::from);
    let fixtures = if let Some(root) = &override_dir {
        ensure!(
            root.is_absolute() && !root.components().any(|part| part == Component::ParentDir),
            "Expected absolute fixture directory."
        );
        #[cfg(windows)]
        ensure!(
            matches!(root.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_))),
            "Use a local drive."
        );
        root.clone()
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.lab/mcp-example-test")
    };
    ensure!(
        std::fs::symlink_metadata(&fixtures)?.is_dir(),
        "Expected fixture directory."
    );
    let read = |name: &str| -> Result<Vec<u8>> {
        let path = fixtures.join(name);
        let info = std::fs::symlink_metadata(&path)?;
        ensure!(
            info.is_file() && info.len() <= 12 * 1024 * 1024,
            "Expected bounded regular fixture file."
        );
        Ok(std::fs::read(path)?)
    };
    let package = Package::read(&read("asset-names-bundle.ahplugin")?)?;
    ensure!(
        package.manifest.id == "asset-names"
            && package.manifest.sha256 == std::env::var("APPROVED_FIXTURE_SHA")?,
        "Unexpected fixture."
    );
    let raw = read("asset-names-drafts.ahplugin")?;
    let drafts = Package::read(&raw)?;
    ensure!(
        drafts.binary.is_empty() && drafts.manifest.id == "asset-drafts",
        "Unexpected text fixture."
    );
    let db = Connection::open_in_memory()?;
    install(&db, "a", &raw, &drafts, None)?;
    let id = drafts.manifest.id;
    change(
        &db,
        &Request {
            id: id.clone(),
            ..request(&db, "enable")
        },
    )?;
    let draft = dispatch(
        &db,
        Request {
            id,
            entry: "convention".into(),
            values: BTreeMap::from([
                ("category".into(), "icons".into()),
                ("prefix".into(), "ui".into()),
            ]),
            ..request(&db, "render")
        },
    )?;
    ensure!(
        draft["text"]
            .as_str()
            .is_some_and(|s| s.contains("for icons") && s.contains("prefix ui")),
        "Unfilled draft."
    );
    ensure!(
        list(&db, "a")?["items"][0]["entries"]
            == summary(&package.manifest, &State::default(), &package.signer)?["entries"],
        "Bundle entries differ."
    );
    let panel = package
        .manifest
        .tools
        .iter()
        .find(|tool| tool.id == "check_asset_names")
        .and_then(|tool| tool.panel.as_ref());
    ensure!(
        override_dir.is_none() || panel.is_some(),
        "Fixture must declare a signed panel."
    );
    let out = runner::run(
        &package.binary,
        &package.manifest,
        Some((
            "check_asset_names",
            &json!({"text":"Art/Icon.PNG\nart/icon.png\nOther/Jetty.png"}),
            panel.is_some(),
        )),
        &|| Ok(()),
    )?;
    ensure!(
        out["table"]["rows"][1][1] == 1,
        "Missing structured collision count."
    );
    if let Some(layout) = panel {
        ensure!(
            out["reviewApp"] == true && out["panel"] == json!(layout),
            "Missing signed panel."
        );
    }
    let text = out["text"].as_str().context("No report")?;
    ensure!(
        text.contains('1') && text.contains('2'),
        "Missing collision evidence."
    );
    Ok(())
}

#[path = "contribution_tests.rs"]
mod contribution_tests;
