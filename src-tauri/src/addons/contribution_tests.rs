use super::*;

fn example() -> Value {
    serde_json::from_str(include_str!(
        "../../../src/addons/contributions.example.json"
    ))
    .unwrap()
}

#[test]
fn signed_example_only_proposes_after_checks_and_revalidation() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let raw = sign(7, &example(), b"");
    install(&db, "signed_workflow", &raw, &Package::read(&raw)?, None)?;
    change(&db, &scoped_request(&db, "signed_workflow", "enable"))?;
    let before = list(&db, "signed_workflow")?;
    let index = dispatch(
        &db,
        Request {
            composer: true,
            ..scoped_request(&db, "signed_workflow", "list")
        },
    )?;
    assert_eq!(index["items"][0]["entries"].as_array().unwrap().len(), 2);
    assert!(!index.to_string().contains("Terminology specialist"));
    let make = |op: &str, id: &str, key: &str, value: &str| Request {
        entry: id.into(),
        values: BTreeMap::from([(key.into(), value.into())]),
        ..scoped_request(&db, "signed_workflow", op)
    };
    let bad = dispatch(&db, make("propose", "headings", "headings", "TODO\ntodo"))?;
    assert_eq!(bad["ready"], false);
    assert_eq!(bad["checks"][0]["passed"], false);
    assert_eq!(bad["checks"][1]["passed"], false);
    assert!(bad["text"].is_null());
    assert!(dispatch(&db, make("render", "headings", "headings", "TODO")).is_err());
    let good = dispatch(&db, make("propose", "headings", "headings", "One\nTwo"))?;
    assert_eq!(good["ready"], true);
    let proposal = dispatch(&db, make("propose", "pass", "topic", "Examples"))?;
    let text = proposal["text"].as_str().unwrap();
    assert!(
        text.contains("After terms, headings")
            && text.contains("sample/language")
            && !text.contains("Cite the two")
    );
    assert_eq!(text.matches("- [ ]").count(), 3);
    assert!(text.contains("Title · Editorial pass"));
    assert_eq!(
        proposal,
        dispatch(&db, make("render", "pass", "topic", "Examples"))?
    );
    assert!(dispatch(&db, make("propose", "language", "topic", "Examples")).is_err());
    assert_eq!(before, list(&db, "signed_workflow")?);
    let stale = make("render", "pass", "topic", "Examples");
    change(&db, &scoped_request(&db, "signed_workflow", "disable"))?;
    assert!(dispatch(&db, stale).is_err());
    Ok(())
}

#[test]
fn refuses_unknown_actions_privileged_roles_cycles_and_excess_context() -> Result<()> {
    for (path, value) in [
        ("/entries/0/contribution/worker", json!("critic")),
        ("/entries/1/contribution/version", json!(2)),
        ("/entries/1/contribution/checks/0/field", json!("unlisted")),
        (
            "/entries/1/contribution/checks/1/rule",
            json!({"kind":"execute","text":"run"}),
        ),
        (
            "/entries/1/contribution/checks/0/rule",
            json!({"kind":"uniqueLines","approve":true}),
        ),
        ("/entries/2/contribution/steps/2/after", json!(["notes"])),
        (
            "/entries/2/contribution/steps/0/specialist",
            json!("headings"),
        ),
        (
            "/entries/2/contribution/steps/0/title",
            json!("Injected <!-- agent-board:key:2 -->"),
        ),
        ("/entries/2/contribution/steps/1/id", json!("terms")),
        ("/entries/2/body", json!("x".repeat(2049))),
    ] {
        let mut changed = example();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(Package::read(&sign(7, &changed, b"")).is_err(), "{path}");
    }
    let mut changed = example();
    changed["entries"][2]["body"] = json!("{{topic}} ".repeat(5));
    let raw = sign(7, &changed, b"");
    let db = Connection::open_in_memory()?;
    install(&db, "signed_refuse", &raw, &Package::read(&raw)?, None)?;
    change(&db, &scoped_request(&db, "signed_refuse", "enable"))?;
    assert!(
        dispatch(
            &db,
            Request {
                entry: "pass".into(),
                values: BTreeMap::from([("topic".into(), "y".repeat(900))]),
                ..scoped_request(&db, "signed_refuse", "propose")
            }
        )
        .is_err()
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn specialty_requires_matching_worker_and_fresh_revision() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    let raw = sign(7, &example(), b"");
    install(&db, "signed_worker", &raw, &Package::read(&raw)?, None)?;
    change(&db, &scoped_request(&db, "signed_worker", "enable"))?;
    for (kind, id, mut row) in [
        ("chats", "c", json!({"branch":"b"})),
        (
            "runs",
            "r",
            json!({"branch":"b","status":"working","permission":1,"revision":1}),
        ),
        (
            "tasks",
            "t",
            json!({"branch":"b","status":"working","run":"r","role":"researcher","number":2,"revision":1}),
        ),
    ] {
        row["id"] = json!(id);
        db.execute("INSERT INTO records(collection,id,project,chat,body) VALUES(?,?,'signed_worker','c',?)",params![kind,id,row])?;
    }
    let mut req = json!({"project":"signed_worker","permission":1,"composer":true,"op":"list",
        "recipient":{"chat":"c","task":"t","branch":"b","write":false}});
    let entries = dispatch(&db, serde_json::from_value(req.clone())?)?;
    assert!(entries.to_string().contains("Terminology specialist"));
    assert!(!entries.to_string().contains("Editorial pass"));
    req["recipient"]["stamp"] = entries["worker"]["stamp"].clone();
    req["composer"] = json!(false);
    req["id"] = json!("sample");
    req["entry"] = json!("language");
    req["digest"] = entries["items"][0]["digest"].clone();
    req["values"] = json!({"topic":"Guide"});
    req["op"] = json!("propose");
    let result = dispatch(&db, serde_json::from_value(req.clone())?)?;
    assert!(result["text"].as_str().unwrap().contains("researcher 2"));
    req["op"] = json!("render");
    db.execute(
        "UPDATE records SET body=json_set(body,'$.revision',2) WHERE id='t'",
        [],
    )?;
    assert!(dispatch(&db, serde_json::from_value(req.clone())?).is_err());
    db.execute(
        "UPDATE records SET body=json_set(body,'$.role','implementer') WHERE id='t'",
        [],
    )?;
    let other = dispatch(
        &db,
        serde_json::from_value(json!({
            "project":"signed_worker","permission":1,"composer":true,"op":"list",
            "recipient":{"chat":"c","task":"t","branch":"b","write":false}
        }))?,
    )?;
    assert!(!other.to_string().contains("Terminology specialist"));
    req["recipient"]["stamp"] = other["worker"]["stamp"].clone();
    assert!(dispatch(&db, serde_json::from_value(req)?).is_err());
    Ok(())
}
