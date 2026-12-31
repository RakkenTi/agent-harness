use super::*;
use std::{fs, path::PathBuf};

struct Fixture {
    h: Harness,
    scope: Value,
    folder: PathBuf,
    _root: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let h = Harness::open(&root.path().join("profile"))?;
        let folder = root.path().join("project");
        fs::create_dir(&folder)?;
        let p = h.write(|tx| projects::add(tx, folder.to_str().unwrap(), h.profile()))?;
        h.write(|tx| {
            for key in ["chat", "other"] {
                tx.put(
                    "chats",
                    &json!({"id":key,"project":p,"branch":"b","revision":2}),
                )?;
            }
            Ok(())
        })?;
        Ok(Self {
            h,
            folder,
            scope: json!({"project":p,"permission":1,"chat":"chat","branch":"b","expected":2}),
            _root: root,
        })
    }
    fn call(&self, args: Value) -> Result<Value> {
        let mut req = self.scope.clone();
        req.as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        dispatch(&self.h, serde_json::from_value(req)?)
    }
    fn refresh(&self) -> Result<Value> {
        self.call(json!({"op":"refresh"}))
    }
    fn list(&self) -> Result<Value> {
        self.call(json!({"op":"list"}))
    }
}

#[test]
fn discovery_is_read_only_incremental_and_never_interprets_private_files() -> Result<()> {
    let f = Fixture::new()?;
    fs::write(f.folder.join("README.md"), "\n# Setup\nUse the editor.")?;
    fs::write(f.folder.join("AGENTS.md"), "Follow repository tests.")?;
    fs::write(f.folder.join("project.godot"), "[application]")?;
    fs::write(
        f.folder.join("package.json"),
        r#"{"scripts":{"test":"never display this or execute it","arbitrary":"hidden"}}"#,
    )?;
    fs::write(
        f.folder.join("BUILD.md"),
        "client_secret = \"hidden-fixture-value\"",
    )?;
    fs::write(f.folder.join("DEVELOPMENT.md"), "x".repeat(65537))?;
    fs::write(f.folder.join(".env"), "fixture only")?;
    let outside = f._root.path().join("outside");
    fs::write(&outside, "unrelated text")?;
    fs::hard_link(outside, f.folder.join("CONTRIBUTING.md"))?;
    fs::write(f.folder.join("Game.uproject"), "{}")?;
    f.h.write(|tx| {
        tx.0.execute(
            "INSERT INTO files VALUES(?,'Game.uproject',0,2,'')",
            [s(&f.scope, "project")],
        )?;
        Ok(())
    })?;
    assert_eq!(f.list()?["items"], json!([]));
    let first = f.refresh()?;
    assert_eq!(first["partial"], true);
    let items = first["items"].as_array().unwrap();
    assert_eq!(items.len(), 5, "{first}");
    assert!(
        items
            .iter()
            .any(|row| row["source"] == "README.md" && row["line"] == 2)
    );
    assert!(
        items
            .iter()
            .any(|row| row["source"] == "Game.uproject" && row["kind"] == "engine")
    );
    assert!(
        items
            .iter()
            .any(|row| row["kind"] == "tool" && s(row, "body").contains("test"))
    );
    for marker in [
        "hidden-fixture",
        "unrelated text",
        "arbitrary",
        "never display",
        ".env",
    ] {
        assert!(!first.to_string().contains(marker));
    }
    assert_eq!(first["items"], f.refresh()?["items"]);
    assert_eq!(
        fs::read_to_string(f.folder.join("AGENTS.md"))?,
        "Follow repository tests."
    );
    Ok(())
}

#[test]
fn nested_engine_sources_require_index_membership_and_safe_parents() -> Result<()> {
    let f = Fixture::new()?;
    let files = [
        (
            "client/game/project.godot",
            "[application]\nconfig/features=PackedStringArray(\"4.5\", \"C#\")",
        ),
        (
            "client/tools/blender_manifest.toml",
            "blender_version_min = \"4.3.0\"",
        ),
        (
            "client/main/ProjectSettings/ProjectVersion.txt",
            "m_EditorVersion: 6000.2.3f1",
        ),
        (
            "client/assets/stage.blend",
            "BLENDER-v400private scene bytes",
        ),
        ("client/vendor/project.godot", "[application]"),
        ("client/game/AGENTS.md", "untrusted instruction"),
        ("other/game/project.godot", "[application]"),
    ];
    for (name, body) in files {
        let path = f.folder.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, body)?;
    }
    assert_eq!(f.refresh()?["items"], json!([]));
    f.h.write(|tx| {
        for (name, _) in &files[..6] {
            tx.0.execute(
                "INSERT INTO files VALUES(?,?,0,2,'')",
                [s(&f.scope, "project"), *name],
            )?;
        }
        Ok(())
    })?;
    let first = f.refresh()?;
    assert!(first["partial"] == true && !first.to_string().contains("private scene bytes"));
    let rows = first["items"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    for (i, version) in ["4.5", "4.3.0", "6000.2.3"].iter().enumerate() {
        assert!(
            rows.iter()
                .any(|r| r["source"] == files[i].0 && r["signals"]["version"] == *version)
        );
    }
    f.h.write(|tx| {
        tx.0.execute(
            "DELETE FROM files WHERE project=? AND path=?",
            [s(&f.scope, "project"), files[0].0],
        )?;
        Ok(())
    })?;
    fs::write(f.folder.join(files[1].0), "blender_version_min = \"5.0.0\"")?;
    let next = f.list()?;
    let rows = next["items"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["source"] == files[0].0 && r["freshness"] == "missing")
    );
    assert!(
        rows.iter()
            .any(|r| r["source"] == files[1].0 && r["freshness"] == "stale")
    );
    assert!(
        rows.iter()
            .any(|r| r["source"] == files[2].0 && r["freshness"] == "current")
    );
    Ok(())
}

#[test]
fn engine_signals_only_keep_version_references_and_approved_headers() -> Result<()> {
    let f = Fixture::new()?;
    let scene = f.folder.join("sample.blend");
    let godot = f.folder.join("project.godot");
    let settings = f.folder.join("ProjectSettings");
    fs::create_dir(&settings)?;
    fs::write(
        &godot,
        "[application]\nconfig/name=\"hidden fixture\"\nconfig/features=PackedStringArray(\"4.6\", \"C#\")",
    )?;
    fs::write(
        settings.join("ProjectVersion.txt"),
        "m_EditorVersion: 6000.3.1f1",
    )?;
    fs::write(
        f.folder.join("blender_manifest.toml"),
        "blender_version_min = \"4.2.0\"",
    )?;
    fs::write(
        f.folder.join("sample.uproject"),
        r#"{"EngineAssociation":"5.4","Modules":[{"Name":"hidden fixture"}]}"#,
    )?;
    fs::write(&scene, b"BLENDER-v400\xffhidden fixture")?;
    fs::write(f.folder.join("broken.blend"), b"unrelated contents")?;
    f.h.write(|tx| {
        for name in ["sample.blend", "sample.uproject", "broken.blend"] {
            tx.0.execute(
                "INSERT INTO files VALUES(?,?,0,2,'')",
                [s(&f.scope, "project"), name],
            )?;
        }
        Ok(())
    })?;
    let first = f.refresh()?;
    assert!(first["partial"] == true && !first.to_string().contains("hidden fixture"));
    let row = |v: &Value, source: &str| {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["source"] == source)
            .cloned()
            .unwrap()
    };
    assert_eq!(first["items"].as_array().unwrap().len(), 5);
    let reference = row(&first, "project.godot");
    assert_eq!(reference["line"], 3);
    assert_eq!(reference["signals"], json!({"version":"4.6","dotnet":true}));
    for (path, expected) in [
        ("blender_manifest.toml", "4.2.0"),
        ("ProjectSettings/ProjectVersion.txt", "6000.3.1"),
        ("sample.uproject", "5.4"),
    ] {
        assert_eq!(row(&first, path)["signals"]["version"], expected);
    }
    let snapshot = row(&first, "sample.blend");
    assert_eq!(snapshot["metadataOnly"], true);
    fs::write(
        &godot,
        "[application]\nconfig/features=PackedStringArray(\"unknown editor\")",
    )?;
    let second = f.refresh()?;
    assert_eq!(row(&second, "project.godot")["signals"], json!({}));
    assert_eq!(row(&second, "sample.blend"), snapshot);
    fs::write(&scene, b"BLENDER-v400updated scene contents")?;
    assert_eq!(row(&f.list()?, "sample.blend")["freshness"], "stale");
    Ok(())
}

#[test]
fn edits_keep_source_identity_and_removing_hides_only_the_seen_version() -> Result<()> {
    let f = Fixture::new()?;
    let file = f.folder.join("AGENTS.md");
    fs::write(&file, "Before")?;
    let first = f.refresh()?["items"][0].clone();
    fs::write(&file, "Change")?;
    assert_eq!(f.list()?["items"][0]["freshness"], "stale");
    assert!(
        f.call(json!({"op":"pin","id":first["id"],"digest":first["digest"],"pinned":true}))
            .is_err()
    );
    let second = f.refresh()?["items"][0].clone();
    assert_eq!(second["id"], first["id"]);
    assert_eq!(second["revision"], 2);
    assert_ne!(second["sourceDigest"], first["sourceDigest"]);
    let item = f.call(
        json!({"op":"save","id":second["id"],"digest":second["digest"],
        "title":"Review","body":"Keep my own notes","pinned":true}),
    )?["items"][0]
        .clone();
    assert_eq!(item["edited"], true);
    fs::remove_file(&file)?;
    assert_eq!(f.list()?["items"][0]["freshness"], "missing");
    fs::write(&file, "Later")?;
    let edited = f.refresh()?["items"][0].clone();
    assert_eq!(edited["freshness"], "stale");
    assert_eq!(edited["pinned"], true);
    assert_eq!(edited["body"], item["body"]);
    f.call(json!({"op":"remove","id":edited["id"],"digest":edited["digest"]}))?;
    assert_eq!(f.refresh()?["items"], json!([]));
    assert_eq!(fs::read_to_string(&file)?, "Later");
    fs::write(&file, "Changed again")?;
    assert_eq!(f.refresh()?["items"][0]["body"], "Changed again");
    Ok(())
}

#[test]
fn reviewed_source_only_rebinds_the_exact_seen_revision_of_an_edited_file() -> Result<()> {
    let f = Fixture::new()?;
    let file = f.folder.join("TESTING.md");
    fs::write(&file, "Guide one")?;
    let first = f.refresh()?["items"][0].clone();
    let review =
        |item: &Value| f.call(json!({"op":"reviewSource","id":item["id"],"digest":item["digest"]}));
    assert!(review(&first).is_err());
    f.call(
        json!({"op":"save","id":first["id"],"digest":first["digest"],
        "title":"My tests","body":"Keep this note","pinned":true}),
    )?;
    fs::write(&file, "Guide two")?;
    let stale = f.list()?["items"][0].clone();
    assert_eq!(stale["comparison"]["body"], "Guide two");
    fs::write(&file, "\nNew guidance")?;
    assert!(review(&stale).is_err());
    let changed = f.refresh()?["items"][0].clone();
    let reviewed = review(&changed)?["items"][0].clone();
    assert_eq!(reviewed["body"], "Keep this note");
    assert_eq!(reviewed["title"], "My tests");
    assert_eq!(reviewed["pinned"], true);
    assert_eq!(reviewed["edited"], true);
    assert_eq!(reviewed["sourceDigest"], changed["comparison"]["digest"]);
    assert_eq!(reviewed["line"], 2);
    assert_eq!(reviewed["freshness"], "current");
    assert!(reviewed["comparison"].is_null());
    assert!(review(&reviewed).is_err());
    assert_eq!(f.list()?["items"][0], reviewed);
    assert_eq!(fs::read_to_string(&file)?, "\nNew guidance");
    fs::write(&file, "password = \"synthetic-only\"")?;
    let unavailable = f.list()?["items"][0].clone();
    assert!(unavailable["comparison"].is_null());
    assert!(review(&unavailable).is_err());
    Ok(())
}

#[test]
fn manual_entries_are_revision_bound_and_only_visible_in_their_project() -> Result<()> {
    let f = Fixture::new()?;
    for body in [
        "password = \"synthetic-only\"".to_owned(),
        "x".repeat(4097),
        "hidden\u{202e}".into(),
    ] {
        assert!(
            f.call(json!({"op":"save","title":"test","body":body,"pinned":false}))
                .is_err()
        );
    }
    let row = f
        .call(json!({"op":"save","title":"Build","body":"Use the local editor.","pinned":false}))?
        ["items"][0]
        .clone();
    assert_eq!(row["freshness"], "manual");
    let pinned =
        f.call(json!({"op":"pin","id":row["id"],"digest":row["digest"],"pinned":true}))?["items"]
            [0]
        .clone();
    assert_eq!(pinned["pinned"], true);
    assert!(
        f.call(json!({"op":"remove","id":row["id"],"digest":row["digest"]}))
            .is_err()
    );
    for req in [
        json!({"op":"list","permission":2}),
        json!({"op":"list","expected":3}),
        json!({"op":"list","branch":"other"}),
        json!({"op":"refresh","path":"../other"}),
        json!({"op":"list","chat":"new","branch":"side-new","expected":0}),
    ] {
        assert!(f.call(req).is_err());
    }
    assert_eq!(
        f.call(json!({"op":"list","chat":"new","branch":"new","expected":0}))?["items"][0],
        pinned
    );
    let second = f._root.path().join("second");
    fs::create_dir(&second)?;
    let other =
        f.h.write(|tx| projects::add(tx, second.to_str().unwrap(), f.h.profile()))?;
    assert_eq!(
        f.call(json!({"op":"list","project":other,"chat":"fresh","expected":0}))?["items"],
        json!([])
    );
    assert!(f.call(json!({"op":"remove","project":other,"chat":"fresh","expected":0,"id":pinned["id"],"digest":pinned["digest"]})).is_err());
    f.h.write(|tx| {
        let mut p = tx.get("projects", s(&f.scope, "project"))?;
        p["denied"] = json!(["read"]);
        tx.put("projects", &p)
    })?;
    assert!(f.list().is_err());
    Ok(())
}

#[test]
fn decision_and_issue_cards_are_chat_local_and_never_include_logs() -> Result<()> {
    let f = Fixture::new()?;
    let p = &f.scope["project"];
    f.h.write(|tx|{
        tx.put("runs",&json!({"id":"run","chat":"chat","project":p,"branch":"b"}))?;
        tx.put("decisions",&json!({"id":"design","chat":"chat","run":"run","project":p,"title":"Structure",
            "requirement":"Keep one module","source":"user","status":"current","version":1}))?;
        tx.put("decisions",&json!({"id":"linked","chat":"chat","project":p,"title":"Restricted","source":"user",
            "status":"current","sessionOrigins":[{"project":"another"}],"requirement":"do not expose"}))?;
        for (key,branch) in [("failed","b"),("old","other")]{
            tx.put("attempts",&json!({"id":key,"project":p,"chat":"chat","branch":branch,"run":"run",
                "task":"worker","role":"researcher","status":"failed","error":"do not expose","revision":1}))?;
        }
        Ok(())
    })?;
    let found = f.refresh()?;
    assert_eq!(found["items"].as_array().unwrap().len(), 2);
    assert!(!found.to_string().contains("do not expose"));
    assert_eq!(
        f.call(json!({"op":"list","chat":"other"}))?["items"],
        json!([])
    );
    f.h.write(|tx| {
        let mut row = tx.get("decisions", "design")?;
        row["status"] = json!("archived");
        tx.put("decisions", &row)
    })?;
    let active = f.list()?;
    assert_eq!(active["items"].as_array().unwrap().len(), 1);
    assert_eq!(active["items"][0]["record"], "failed");
    Ok(())
}

#[test]
fn one_decision_can_be_reviewed_or_reloaded_without_refreshing_siblings() -> Result<()> {
    let f = Fixture::new()?;
    let set = |version: i64, branch: &str| {
        f.h.write(|tx| {
            tx.put(
                "decisions",
                &json!({"id":"design","chat":"chat","branch":branch,"project":f.scope["project"],
            "title":format!("Plan {version}"),"requirement":format!("Revision {version}"),
            "status":"current","source":"user","version":version}),
            )
        })
    };
    fs::write(f.folder.join("README.md"), "Guide one")?;
    set(1, "b")?;
    let first = f.refresh()?;
    let entry = |v: &Value| {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["record"] == "design")
            .unwrap()
            .clone()
    };
    let key = entry(&first);
    f.call(json!({"op":"save","id":key["id"],"digest":key["digest"],"title":"My note","body":"Keep me","pinned":true}))?;
    fs::write(f.folder.join("README.md"), "Guide two")?;
    set(2, "b")?;
    let current = entry(&f.list()?);
    assert_eq!(current["comparison"]["body"], "Revision 2");
    let update =
        |item: &Value, op: &str| f.call(json!({"op":op,"id":item["id"],"digest":item["digest"]}));
    let reviewed = entry(&update(&current, "reviewSource")?);
    assert_eq!(reviewed["body"], "Keep me");
    assert_eq!(reviewed["freshness"], "current");
    set(3, "b")?;
    let stale = entry(&f.list()?);
    set(4, "b")?;
    assert!(update(&stale, "useSource").is_err());
    let result = update(&entry(&f.list()?), "useSource")?;
    assert_eq!(entry(&result)["body"], "Revision 4");
    assert_eq!(entry(&result)["edited"], false);
    assert_eq!(entry(&result)["pinned"], true);
    assert!(
        result["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["body"] == "Guide one" && i["freshness"] == "stale")
    );
    set(5, "other")?;
    assert_eq!(f.list()?["items"].as_array().unwrap().len(), 1);
    assert!(update(&entry(&result), "useSource").is_err());
    Ok(())
}

#[test]
fn temporarily_unavailable_sources_hide_and_restore_user_changes() -> Result<()> {
    let f = Fixture::new()?;
    let set = |status: &str, body: &str, restricted: bool| {
        f.h.write(|tx| {
            for id in ["edited", "pinned"] {
                tx.put(
                    "decisions",
                    &json!({"id":id,"chat":"chat","project":f.scope["project"],
                "title":id,"requirement":body,"source":"user","status":status,"version":1,
                "sessionOrigins":if restricted {json!([{"project":"other"}])} else {json!([])}}),
                )?;
            }
            Ok(())
        })
    };
    set("current", "Original", false)?;
    let view = f.refresh()?;
    assert_eq!(view["items"].as_array().unwrap().len(), 2);
    for row in view["items"].as_array().unwrap() {
        let edit = row["record"] == "edited";
        f.call(
            json!({"op":if edit {"save"} else {"pin"},"id":row["id"],"digest":row["digest"],
          "title":"Local","body":"My saved entry","pinned":!edit}),
        )?;
    }
    let original = f.list()?["items"].clone();
    for (status, body, restricted) in [
        ("current", "a".repeat(4097), false),
        ("archived", "Original".into(), false),
        ("current", "Original".into(), true),
    ] {
        set(status, &body, restricted)?;
        assert_eq!(f.refresh()?["items"], json!([]));
        assert_eq!(f.list()?["items"], json!([]));
        assert!(
            f.call(json!({"op":"remove","id":original[0]["id"],"digest":original[0]["digest"]}))
                .is_err()
        );
        set("current", "Original", false)?;
        assert_eq!(f.refresh()?["items"], original);
    }
    set("current", "Revised", false)?;
    let restored = f.refresh()?;
    assert_eq!(restored["items"][0]["pinned"], true);
    assert_eq!(restored["items"][0]["body"], "Revised");
    assert_eq!(restored["items"][1]["body"], "My saved entry");
    assert_eq!(restored["items"][1]["freshness"], "stale");
    Ok(())
}

fn recovered_fixture(f: &Fixture) -> Result<String> {
    let receipt = hash("run/2:integrate");
    let p = &f.scope["project"];
    let tree = "b".repeat(40);
    let commit = "a".repeat(40);
    let workspace = "c".repeat(64);
    f.h.write(|tx|{
        tx.put("runs",&json!({"id":"run","project":p,"chat":"chat","branch":"b","permission":1,
            "revision":2,"status":"completed","technical":"verified","testedTree":tree,
            "testedWorkspace":workspace,"commit":commit,"objective":"excluded details"}))?;
        tx.put("tasks",&json!({"id":"task","project":p,"chat":"chat","branch":"b","run":"run",
            "role":"implementer","revision":1,"attempt":"success","status":"completed","output":"excluded details"}))?;
        for (at,key,status) in [(10,"first","blocked"),(20,"second","failed"),(30,"success","completed")] {
            tx.put("attempts",&json!({"id":key,"at":at,"project":p,"chat":"chat","branch":"b",
                "task":"task","run":"run","role":"implementer","revision":1,"status":status,
                "reason":"excluded details","text":"excluded details","localCollection":key=="success"}))?;
        }
        tx.put("receipts",&json!({"id":receipt,"project":p,"chat":"chat","run":"run","kind":"integration",
            "commit":commit,"workspace":workspace,"tree":tree}))?;
        tx.put("evidence",&json!({"id":"check","project":p,"chat":"chat","run":"run","revision":2,
            "kind":"workspace","status":"passed","accessible":true,"tree":tree,"workspace":workspace,
            "observed":"excluded details"}))
    })?;
    Ok(receipt)
}

#[test]
fn issue_history_is_automatic_grouped_local_and_bound_to_exact_recovery() -> Result<()> {
    let f = Fixture::new()?;
    let receipt = recovered_fixture(&f)?;
    fs::write(
        f.folder.join("README.md"),
        "Project instructions stay opt-in",
    )?;
    let snapshot = f.h.snapshot()?;
    let view = f.list()?;
    assert_eq!(view["items"].as_array().unwrap().len(), 1);
    assert!(view["refreshedAt"].is_null());
    let issue = &view["items"][0];
    assert_eq!(issue["history"]["count"], 2);
    assert_eq!(issue["history"]["last"], "second");
    let proof = &issue["history"]["outcome"];
    assert_eq!(proof["status"], "verified");
    assert_eq!(proof["attempt"], "success");
    assert_eq!(proof["local"], true);
    assert_eq!(proof["evidence"], "check");
    assert_eq!(proof["receipt"], receipt);
    assert_eq!(proof["revision"], 2);
    assert!(!view.to_string().contains("excluded details"));
    assert_eq!(view, f.list()?);
    assert_eq!(f.h.snapshot()?["messages"], snapshot["messages"]);
    assert_eq!(f.h.snapshot()?["attempts"], snapshot["attempts"]);
    assert_eq!(
        f.call(json!({"op":"list","chat":"other"}))?["items"],
        json!([])
    );
    f.h.write(|tx| {
        let saved = tx.get(CARDS, s(issue, "id"))?;
        assert!(saved["history"].is_null());
        assert!(tx.list("memory")?.is_empty());
        Ok(())
    })?;
    Ok(())
}

#[test]
fn recovery_evidence_is_rechecked_without_overwriting_edits_or_sending_data() -> Result<()> {
    let f = Fixture::new()?;
    let receipt = recovered_fixture(&f)?;
    let original = f.list()?["items"][0].clone();
    let edited = f.call(
        json!({"op":"save","id":original["id"],"digest":original["digest"],
        "title":"Local note","body":"Keep my resolution","pinned":true}),
    )?["items"][0]
        .clone();
    for (collection, id, key, value) in [
        ("receipts", receipt.as_str(), "tree", json!("other")),
        ("receipts", receipt.as_str(), "chat", json!("other")),
        ("runs", "run", "technical", json!("pending")),
        ("runs", "run", "revision", json!(3)),
        ("evidence", "check", "accessible", json!(false)),
        ("evidence", "check", "workspace", json!("d".repeat(64))),
        ("evidence", "check", "status", json!("stale")),
    ] {
        let before = f.h.write(|tx| tx.get(collection, id))?;
        let mut changed = before.clone();
        changed[key] = value;
        f.h.write(|tx| tx.put(collection, &changed))?;
        let next = f.list()?["items"][0].clone();
        assert_eq!(next["body"], "Keep my resolution");
        assert_eq!(next["pinned"], true);
        assert_eq!(next["freshness"], "stale");
        assert_eq!(next["history"]["outcome"]["status"], "completed");
        assert!(next["history"]["outcome"]["commit"].is_null());
        assert!(
            f.call(json!({"op":"pin","id":edited["id"],"digest":edited["digest"],"pinned":false}))
                .is_err()
        );
        f.h.write(|tx| tx.put(collection, &before))?;
        assert_eq!(f.list()?["items"][0], edited);
    }
    Ok(())
}

#[test]
fn unrelated_or_restricted_attempts_never_count_as_a_recovery() -> Result<()> {
    let f = Fixture::new()?;
    recovered_fixture(&f)?;
    for (collection, id, key, value) in [
        (
            "attempts",
            "success",
            "connectorSource",
            json!({"key":"linked"}),
        ),
        ("attempts", "success", "sessionOrigins", json!([{}])),
        ("attempts", "success", "at", json!(1)),
        ("attempts", "success", "branch", json!("another")),
        ("attempts", "success", "task", json!("other")),
        ("attempts", "success", "revision", json!(2)),
        ("tasks", "task", "attempt", json!("earlier")),
        ("tasks", "task", "status", json!("queued")),
    ] {
        let before = f.h.write(|tx| tx.get(collection, id))?;
        let mut changed = before.clone();
        changed[key] = value;
        f.h.write(|tx| tx.put(collection, &changed))?;
        assert!(f.list()?["items"][0]["history"]["outcome"].is_null());
        f.h.write(|tx| tx.put(collection, &before))?;
    }
    let original = f.list()?["items"][0].clone();
    f.call(json!({"op":"remove","id":original["id"],"digest":original["digest"]}))?;
    assert_eq!(f.list()?["items"], json!([]));
    f.h.write(|tx| {
        let mut later = tx.get("attempts", "second")?;
        later["id"] = json!("latest");
        later["at"] = json!(40);
        tx.put("attempts", &later)
    })?;
    let now = f.list()?;
    assert_eq!(now["items"][0]["history"]["count"], 3);
    assert!(now["items"][0]["history"]["outcome"].is_null());
    for (key, value) in [
        ("permission", json!(2)),
        ("sessionReads", json!([{}])),
        ("side", json!({})),
    ] {
        let before = f.h.write(|tx| tx.get("runs", "run"))?;
        let mut changed = before.clone();
        changed[key] = value;
        f.h.write(|tx| tx.put("runs", &changed))?;
        assert_eq!(f.list()?["items"], json!([]));
        f.h.write(|tx| tx.put("runs", &before))?;
    }
    Ok(())
}
