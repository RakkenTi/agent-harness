use super::*;

const PROJECT: &str = "typed-fixture";
fn typed() -> Result<Value> {
    let mut m = serde_json::to_value(Package::read(&fixture(1, "1.0.0"))?.manifest)?;
    m["tools"][0]["description"] = json!("Review plain titles in a chosen style.");
    m["tools"][0]["inputs"] = json!([
        {"id":"title","label":"Title","control":{"kind":"text","bytes":48}},
        {"id":"style","label":"Style","control":{"kind":"choice","options":["Long","Brief"]}},
        {"id":"copies","label":"Copies","control":{"kind":"integer","minimum":1,"maximum":3}},
        {"id":"numbered","label":"Numbered","control":{"kind":"boolean"}}
    ]);
    Ok(m)
}
fn args() -> Value {
    json!({"title":"A","style":"Brief","copies":2,"numbered":false})
}

#[test]
#[ignore = "Requires an explicitly approved synthetic typed server and its signed test package"]
fn signed_typed_stdio_example() -> Result<()> {
    use std::io::Read;
    let file = std::path::PathBuf::from(
        std::env::var_os("APPROVED_TYPED_FIXTURE").context("Missing typed fixture path.")?,
    );
    ensure!(
        file.is_absolute()
            && file
                .file_name()
                .is_some_and(|v| v == "typed-example.ahplugin"),
        "Expected a local synthetic typed fixture."
    );
    let mut raw = Vec::new();
    crate::local_model::open_local(&file)?
        .take(12 * 1024 * 1024 + 1)
        .read_to_end(&mut raw)?;
    let package = Package::read(&raw)?;
    let manifest = &package.manifest;
    ensure!(
        manifest.id == "typed-example"
            && manifest.sha256 == std::env::var("APPROVED_TYPED_SERVER_SHA")?
            && manifest.tools.len() == 1
            && manifest.tools[0].id == "titles"
            && manifest.tools[0].review_app,
        "Wrong typed server or package."
    );
    let layout = manifest.tools[0]
        .panel
        .as_ref()
        .context("Missing signed panel.")?;
    let db = Connection::open_in_memory()?;
    install(&db, PROJECT, &raw, &package, None)?;
    let request = |op| Request {
        id: manifest.id.clone(),
        ..scoped_request(&db, PROJECT, op)
    };
    change(&db, &request("enable"))?;
    assert!(dispatch(&db, request("toolForm")).is_err());
    change(&db, &request("grant"))?;
    change(
        &db,
        &Request {
            values: BTreeMap::from([("style".into(), "Brief".into())]),
            ..request("toolDefaults")
        },
    )?;
    let form = dispatch(&db, request("toolForm"))?;
    ensure!(
        form["inputs"].as_array().is_some_and(|v| v.len() == 4)
            && form["defaults"]["style"] == "Brief"
    );
    let mut r = Request {
        review_app: true,
        arguments: Some(json!({
            "title":"North","style":form["defaults"]["style"],"copies":2,"numbered":false
        })),
        ..request("call")
    };
    let arguments = manifest.tools[0].arguments(&r)?;
    r.digest = change(&db, &r)?;
    let out = runner::run(
        &package.binary,
        manifest,
        Some(("titles", &arguments, true)),
        &|| {
            let (_, state, _) = load(&db, &r)?;
            ensure!(state.enabled && state.grants.contains(&r.tool));
            Ok(())
        },
    )?;
    assert_eq!(
        out["table"],
        json!({"columns":["Title","Copy","Numbered"],"rows":[["North",1,false],["North",2,false]]})
    );
    assert_eq!(out["text"], "Prepared 2 title cards.");
    assert_eq!(out["panel"], json!(layout));
    assert_eq!(out["reviewApp"], true);
    assert_eq!(list(&db, PROJECT)?["items"][0]["used"], 1);
    change(&db, &request("revoke"))?;
    assert!(dispatch(&db, request("toolForm")).is_err());
    Ok(())
}
fn read(m: &Value) -> Result<Package> {
    Package::read(&sign(1, m, b"sample"))
}
#[test]
fn typed_tools_reject_unsupported_fields_forged_inputs_and_plaintext_settings() -> Result<()> {
    let m = typed()?;
    let manifest = read(&m)?.manifest;
    let tool = &manifest.tools[0];
    for (path, value) in [
        ("/0/id", json!("__proto__")),
        ("/1/id", json!("TITLE")),
        ("/2/label", json!("API key")),
        ("/0/control/bytes", json!(0)),
        ("/2/control/maximum", json!(-1)),
        ("/3/control", json!({"kind":"file"})),
        ("/3/control", json!({"kind":"boolean","default":true})),
        ("/1/control/options", json!(["Brief", "brief"])),
    ] {
        let mut bad = m.clone();
        *bad["tools"][0]["inputs"].pointer_mut(path).unwrap() = value;
        assert!(read(&bad).is_err(), "accepted {path}");
    }
    tool.verify_arguments(&args())?;
    for (key, value) in [
        ("title", json!("é".repeat(25))),
        ("title", json!("password = \"fake-test-value\"")),
        ("style", json!("Custom")),
        ("numbered", json!("false")),
        ("copies", json!(4)),
        ("copies", json!(1.25)),
        ("extra", json!(true)),
    ] {
        let mut bad = args();
        bad[key] = value;
        assert!(tool.verify_arguments(&bad).is_err(), "accepted {key}");
    }
    assert!(
        tool.arguments(&Request {
            arguments: Some(args()),
            text: "ambiguous".into(),
            ..Default::default()
        })
        .is_err()
    );
    assert!(!tool.accepts_choices(&BTreeMap::from([("title".into(), "free".into())])));
    Ok(())
}

#[test]
fn signed_tool_forms_are_selected_on_demand_and_options_are_project_bound() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("sample.sqlite");
    let db = Connection::open(&path)?;
    let mut m = typed()?;
    let put = |db: &Connection, project: &str, m: &Value| -> Result<()> {
        install(db, project, &sign(1, m, b"sample"), &read(m)?, None)?;
        change(db, &scoped_request(db, project, "enable"))?;
        assert!(dispatch(db, scoped_request(db, project, "toolForm")).is_err());
        change(db, &scoped_request(db, project, "grant"))?;
        Ok(())
    };
    put(&db, PROJECT, &m)?;
    put(&db, "typed-other", &m)?;
    let stale = scoped_request(&db, PROJECT, "toolForm");
    let defaults = |key: &str, value: &str| Request {
        values: BTreeMap::from([(key.to_string(), value.to_string())]),
        ..scoped_request(&db, PROJECT, "toolDefaults")
    };
    assert!(change(&db, &defaults("title", "Private")).is_err());
    assert!(change(&db, &defaults("style", "Other")).is_err());
    change(&db, &defaults("style", "Brief"))?;
    assert!(dispatch(&db, stale).is_err());
    drop(db);
    let db = Connection::open(&path)?;
    let form = |project| dispatch(&db, scoped_request(&db, project, "toolForm"));
    assert_eq!(form(PROJECT)?["defaults"]["style"], "Brief");
    assert!(form("typed-other")?["defaults"].is_null());
    let index = dispatch(
        &db,
        Request {
            composer: true,
            ..scoped_request(&db, PROJECT, "list")
        },
    )?;
    assert_eq!(index["items"][0]["tools"][0]["fieldCount"], 4);
    assert_eq!(index["items"][0]["used"], 0);
    assert!(!index.to_string().contains("Brief"));
    m["version"] = json!("2.0.0");
    put(&db, PROJECT, &m)?;
    assert_eq!(form(PROJECT)?["defaults"]["style"], "Brief");
    m["version"] = json!("3.0.0");
    m["tools"][0]["inputs"][1]["label"] = json!("Output style");
    put(&db, PROJECT, &m)?;
    assert!(form(PROJECT)?["defaults"].is_null());
    change(
        &db,
        &Request {
            values: BTreeMap::from([("style".into(), "Long".into())]),
            ..scoped_request(&db, PROJECT, "toolDefaults")
        },
    )?;
    change(&db, &scoped_request(&db, PROJECT, "reset"))?;
    assert!(form(PROJECT).is_err());
    assert!(
        load(&db, &scoped_request(&db, PROJECT, "health"))?
            .1
            .tool_defaults
            .is_empty()
    );
    Ok(())
}

#[test]
fn only_signed_schema_and_typed_values_reach_mcp_call() -> Result<()> {
    use std::sync::{Arc, Mutex};
    #[derive(Default, Clone)]
    struct Writer(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Writer {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let m = read(&typed()?)?.manifest;
    let schema = json!({"type":"object","properties":{
        "title":{"type":"string"},"style":{"type":"string","enum":["Long","Brief"]},
        "copies":{"type":"integer","minimum":1,"maximum":3},"numbered":{"type":"boolean"}},
        "required":["title","style","copies","numbered"],"additionalProperties":false});
    let run = |schema: Value, input: Value| -> Result<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        for message in [
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}),
            json!({"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"titles","inputSchema":schema}]}}),
            json!({"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"Done"}]}}),
        ] {
            tx.send((false, message.to_string()))?;
        }
        let writer = Writer::default();
        protocol::exchange(
            writer.clone(),
            &rx,
            &m,
            Some(("titles", &input, false)),
            &|| Ok(()),
        )?;
        let messages = serde_json::Deserializer::from_slice(&writer.0.lock().unwrap())
            .into_iter::<Value>()
            .collect::<serde_json::Result<Vec<_>>>()?;
        Ok(messages[3]["params"].clone())
    };
    assert_eq!(
        run(schema.clone(), args())?,
        json!({"name":"titles","arguments":args()})
    );
    assert!(run(schema, json!({"text":"missing form"})).is_err());
    assert!(run(protocol::schema(), args()).is_err());
    Ok(())
}
