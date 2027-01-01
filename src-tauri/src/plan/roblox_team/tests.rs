use super::*;
use crate::{Harness, plan, scheduler};
use std::fs;

fn fixture() -> Result<(tempfile::TempDir, Harness, String)> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("studio");
    fs::create_dir(&repo)?;
    fs::write(repo.join("Preview.server.luau"), "-- fixture")?;
    let h = Harness::open(&dir.path().join("workspace"))?;
    let pid = h.write(|tx| crate::projects::add(tx, repo.to_str().unwrap(), h.profile()))?;
    let pid = pid.as_str().unwrap().to_owned();
    h.set_trust(&pid, 1, true)?;
    assert_eq!(h.project(&pid)?["kind"], "Roblox");
    Ok((dir, h, pid))
}

fn options() -> Value {
    json!({"robloxTeam":true, "mode":"swarm", "count":8, "access":"read",
        "route":"queue", "strategy":"economy", "permission":2})
}

fn submit(h: &Harness, pid: &str, text: &str, options: &Value) -> Result<Value> {
    h.apply(serde_json::from_value(json!({
        "id":id(), "project":pid, "chat":"request", "branch":"new", "expected":0,
        "action":{"kind":"send", "text":text, "options":options}
    }))?)
}

#[test]
fn seven_reviews_feed_one_lead_and_share_one_economy_slot() -> Result<()> {
    let (_dir, h, pid) = fixture()?;
    let mut opts = options();
    opts["access"] = json!("write");
    let text = "Read only — audit existing files for mistakes.";
    let preview = routing::preview(text, &serde_json::from_value(opts.clone())?, 1)?;
    assert_eq!(preview["count"], SIZE);
    assert_eq!(preview["editing"], false);
    let receipt = submit(&h, &pid, text, &opts)?;
    h.write(|tx| {
        let run = tx.get("runs", s(&receipt, "run"))?;
        assert_eq!(run["options"]["access"], "read");
        assert_eq!(run["editing"], false);
        assert_eq!(run["routingReason"], preview["reason"]);
        let tasks = plan::for_run(tx, &run)?;
        assert_eq!(tasks.len(), SIZE);
        let lead = tasks.iter().find(|t| t["role"] == "lead").unwrap();
        assert_eq!(lead["specialty"], "Lead");
        let deps = lead["dependencies"].as_array().unwrap();
        assert_eq!(deps.len(), SIZE - 1);
        for spec in &TEAM[1..] {
            let task = tasks.iter().find(|t| t["specialty"] == spec.name).unwrap();
            assert_eq!(task["role"], "researcher");
            assert!(deps.contains(&task["id"]));
            assert_eq!(task["resources"]["slots"], 1);
            assert_eq!(task["paths"], json!([]));
            let mut prompt = String::new();
            guide(&mut prompt, &run, task);
            assert!(prompt.contains(&spec.focus));
        }
        assert!(scheduler::test_admission(tx)?);
        assert!(!scheduler::test_admission(tx)?);
        assert_eq!(tx.list("attempts")?.len(), 1);
        let mut global = tx.get("settings", "global")?;
        global["pluginSafeMode"] = json!(true);
        tx.put("settings", &global)?;
        assert!(plan::require_worker(tx, &tx.get("projects", &pid)?, &run, lead).is_err());
        Ok(())
    })
}

#[test]
fn stale_access_disabled_plugin_and_conflicting_selections_create_no_work() -> Result<()> {
    let (_dir, h, pid) = fixture()?;
    for (key, value) in [
        ("permission", json!(1)),
        ("permission", Value::Null),
        ("route", json!("steer")),
        ("mode", json!("auto")),
        ("count", json!(7)),
        ("paths", json!(["preview.luau"])),
        ("textResearch", json!(true)),
        ("workerModes", json!({"8":"persistent"})),
    ] {
        let mut opts = options();
        opts[key] = value;
        assert!(
            submit(&h, &pid, "Review the place", &opts).is_err(),
            "{key}"
        );
    }
    for text in [
        "/compact",
        "Inspect the UI. No additional agents.",
        "Use 3 workers to review the server",
    ] {
        assert!(submit(&h, &pid, text, &options()).is_err(), "{text}");
    }
    let baseline = h.project(&pid)?;
    for (key, value) in [
        ("plugins", json!({"roblox":false})),
        ("kind", json!("Folder")),
        ("trusted", json!(false)),
        ("personal", json!(true)),
        ("denied", json!(["read"])),
    ] {
        let mut project = baseline.clone();
        project[key] = value;
        h.write(|tx| tx.put("projects", &project))?;
        assert!(
            submit(&h, &pid, "Review the place", &options()).is_err(),
            "{key}"
        );
    }
    h.write(|tx| {
        tx.put("projects", &baseline)?;
        for collection in ["runs", "tasks", "attempts", "messages"] {
            assert!(tx.list(collection)?.is_empty(), "{collection}");
        }
        Ok(())
    })?;
    let ordinary = submit(
        &h,
        &pid,
        "Review the place",
        &json!({"access":"read","mode":"solo"}),
    )?;
    h.write(|tx| {
        let run = tx.get("runs", s(&ordinary, "run"))?;
        assert!(!active(&run));
        assert_eq!(plan::for_run(tx, &run)?[0]["role"], "assistant");
        Ok(())
    })
}

#[test]
fn lead_plans_only_owned_specialties_and_keeps_review_gates() -> Result<()> {
    let (_dir, h, pid) = fixture()?;
    let mut opts = options();
    opts["access"] = json!("write");
    opts["reviewRoutes"] = json!(true);
    let reply = submit(&h, &pid, "Fix the server and update the client.", &opts)?;
    h.write(|tx| {
        let run = tx.get("runs", s(&reply, "run"))?;
        assert_eq!(run["editing"], true);
        let tasks = plan::for_run(tx, &run)?;
        assert_eq!(tasks.len(), 1);
        let planner = &tasks[0];
        assert_eq!(planner["role"], "planner");
        assert_eq!(planner["specialty"], "Lead");
        let mut prompt = String::new();
        guide(&mut prompt, &run, planner);
        for spec in TEAM.iter() {
            assert!(prompt.contains(&spec.focus));
        }
        let work = |name: &str, path: &str| Assignment {
            specialty: name.into(),
            paths: vec![path.into()],
            objective: format!("Update {path}"),
            checks: vec![],
            outputs: vec![],
            after: vec![],
        };
        for (name, path) in [
            ("Lead", "Other.luau"),
            ("Other", "Other.luau"),
            ("Server", "Other.luau"),
            ("Client", "Preview.server.luau"),
        ] {
            let jobs = [work("Server", "Preview.server.luau"), work(name, path)];
            assert!(plan::build(tx, &run, &jobs, Some(planner)).is_err());
        }
        let jobs = [
            work("Server", "Preview.server.luau"),
            work("Client", "Preview.client.luau"),
        ];
        plan::build(tx, &run, &jobs, Some(planner))?;
        let built = plan::for_run(tx, &run)?;
        for role in ["verification", "critic", "coordinator"] {
            assert_eq!(built.iter().filter(|t| t["role"] == role).count(), 1);
        }
        for item in &jobs {
            let editor = built
                .iter()
                .find(|t| t["specialty"] == item.specialty)
                .unwrap();
            assert_eq!(editor["role"], "implementer");
            assert_eq!(editor["paths"], json!(item.paths));
            assert_eq!(editor["dependencies"], json!([planner["id"]]));
            assert!(yes(editor, "routeReview"));
        }
        Ok(())
    })
}
