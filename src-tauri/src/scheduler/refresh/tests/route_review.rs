use super::*;

fn send(f: &Lab, project: &Value, planner: bool, review: bool) -> Result<Value> {
    let assignments = json!([
        {"objective":"Add a timing rule","paths":["rules.txt"]},
        {"objective":"Document the rule","paths":["guide.md"]}
    ]);
    let mut options = json!({"mode":"swarm","count":2,"access":"write","route":"queue"});
    if review {
        options["reviewRoutes"] = json!(true);
    }
    if !planner {
        options["assignments"] = assignments.clone();
    }
    let receipt = f.h.apply(serde_json::from_value(json!({
        "id":id(),"project":project,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Add a timing rule and write the guide.","options":options}
    }))?)?;
    if planner {
        let job = f.claim("planner")?;
        f.h.finish(
            &job,
            Ok(json!({"text":json!({"tasks":assignments}).to_string()})),
        )?;
    }
    Ok(receipt["run"].clone())
}

fn action(f: &Lab, project: &Value, action: Value) -> Result<Value> {
    f.h.apply(serde_json::from_value(json!({
        "id":id(),"project":project,"chat":"fixture","branch":"primary","expected":1,"action":action
    }))?)
}

fn preview(f: &Lab, project: &Value, run: &Value) -> Result<Vec<Value>> {
    let revision = f.h.write(|tx| Ok(tx.get("runs", run.as_str().unwrap())?["revision"].clone()))?;
    let page = crate::provider_host::settings(
        f.h.profile(),
        &*f.h.db()?,
        json!({
            "op":"editPreview","project":project,"chat":"fixture","branch":"primary","run":run,"revision":revision
        }),
    )?;
    Ok(page["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["stamp"].is_string())
        .map(|row| json!({"task":row["task"],"stamp":row["stamp"]}))
        .collect())
}

#[test]
fn both_planning_paths_hold_on_restart_and_release_only_explicitly_reviewed_workers() -> Result<()>
{
    for planner in [false, true] {
        let (f, p) = Lab::project()?;
        let run = send(&f, &p, planner, true)?;
        let f = mixed::reopen(f)?;
        let tasks = f.h.write(|tx| {
            let row = tx.get("runs", run.as_str().unwrap())?;
            assert_eq!(row["status"], "paused");
            plan::for_run(tx, &row)
        })?;
        let first = tasks.iter().find(|t| t["role"] == "implementer").unwrap();
        let verification = tasks.iter().find(|t| t["role"] == "verification").unwrap();
        assert!(
            action(
                &f,
                &p,
                json!({"kind":"control","run":run,"command":"resume"})
            )
            .is_err()
        );
        action(
            &f,
            &p,
            json!({"kind":"control","run":run,"task":verification["id"],"command":"pause"}),
        )?;
        let reviews = preview(&f, &p, &run)?;
        assert_eq!(reviews.len(), 3);
        assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
        let selected = reviews.iter().find(|r| r["task"] == first["id"]).unwrap();
        let one = json!({"kind":"resumeRoutes","run":run,"reviews":[selected]});
        action(&f, &p, one.clone())?;
        assert!(action(&f, &p, one).is_err());
        let job = f.claim("implementer")?;
        assert_eq!(job.task["id"], first["id"]);
        let remaining = preview(&f, &p, &run)?;
        assert_eq!(remaining.len(), 2);
        action(
            &f,
            &p,
            json!({"kind":"resumeRoutes","run":run,"reviews":remaining}),
        )?;
        f.h.write(|tx| {
            assert_eq!(tx.get("tasks", s(verification, "id"))?["status"], "paused");
            assert_eq!(tx.get("tasks", s(first, "id"))?["status"], "working");
            for receipt in &remaining {
                assert_eq!(tx.get("tasks", s(receipt, "task"))?["status"], "queued");
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn changed_worker_policy_and_permission_invalidate_review_without_partial_release() -> Result<()> {
    let (f, p) = Lab::project()?;
    let run = send(&f, &p, false, true)?;
    let mut reviews = preview(&f, &p, &run)?;
    let changed = reviews.remove(0);
    let task = f.h.write(|tx| tx.get("tasks", s(&changed, "task")))?;
    assert_eq!(task["role"], "implementer");
    action(
        &f,
        &p,
        json!({"kind":"setMode","task":task["id"],"revision":task["revision"],"mode":"persistent"}),
    )?;
    reviews.push(changed);
    let release = |reviews: &[Value]| {
        action(
            &f,
            &p,
            json!({"kind":"resumeRoutes","run":run,"reviews":reviews}),
        )
    };
    assert!(release(&reviews).is_err());
    let fresh = preview(&f, &p, &run)?;
    assert_eq!(fresh.len(), 3);
    assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
    f.h.write(|tx| {
        let policy = crate::providers::settings(&tx.0, json!({"op":"get"}))?["policy"].clone();
        crate::providers::settings(&tx.0, json!({"op":"save","expected":0,"policy":policy}))?;
        Ok(())
    })?;
    assert!(release(&fresh).is_err());
    assert!(preview(&f, &p, &run)?.is_empty());
    let (other, p2) = Lab::project()?;
    let run2 = send(&other, &p2, false, true)?;
    let fresh = preview(&other, &p2, &run2)?;
    assert_eq!(fresh.len(), 3);
    other.h.set_trust(p2.as_str().unwrap(), 2, false)?;
    assert!(
        action(
            &other,
            &p2,
            json!({"kind":"resumeRoutes","run":run2,"reviews":fresh})
        )
        .is_err()
    );
    assert!(preview(&other, &p2, &run2).is_err());
    Ok(())
}

#[test]
fn route_review_notifies_once_per_plan_and_drops_resolved_alerts() -> Result<()> {
    for planner in [true, false] {
        let (f, p) = Lab::project()?;
        f.h.write(|tx| {
            let mut g = tx.get("settings", "global")?;
            g["notify"] = json!(true);
            g["environment"] = json!({"alerts":["routes"]});
            tx.put("settings", &g)
        })?;
        let run = send(&f, &p, planner, true)?;
        f.h.write(|tx| {
            let r = tx.get("runs", run.as_str().unwrap())?;
            crate::background::notify(tx, &r)?;
            let notifications = tx.list("notifications")?;
            assert_eq!(notifications.len(), 1);
            assert_eq!(notifications[0]["kind"], "routes");
            assert!(!notifications[0].to_string().contains("rules.txt"));
            Ok(())
        })?;
        let reviews = preview(&f, &p, &run)?;
        action(&f, &p, json!({"kind":"resumeRoutes","run":run,"reviews":reviews}))?;
        f.h.write(|tx| {
            let sample = crate::background::host::Sample {at:now()+10000, ..Default::default()};
            assert!(crate::background::alerts(tx, &sample)?.is_none());
            assert_eq!(tx.list("notifications")?[0]["status"], "superseded");
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn delayed_assignment_change_requires_new_review_before_first_lease() -> Result<()> {
    let (f, p) = Lab::project()?;
    let run = send(&f, &p, false, true)?;
    let original = preview(&f, &p, &run)?.remove(0);
    let resume = |row: &Value| action(&f, &p, json!({"kind":"resumeRoutes","run":run,"reviews":[row]}));
    resume(&original)?;
    let key = s(&original, "task");
    f.h.write(|tx| {
        let mut task = tx.get("tasks", key)?;
        task["paths"] = json!(["different.txt"]);
        tx.put("tasks", &task)?;
        assert!(queue::claim(tx, 0)?.is_none());
        let held = tx.get("tasks", key)?;
        assert_eq!(held["routeReview"], true);
        assert_eq!(held["attempts"], 0);
        assert!(tx.list("attempts")?.is_empty());
        Ok(())
    })?;
    assert!(resume(&original).is_err());
    let fresh = preview(&f, &p, &run)?;
    resume(fresh.iter().find(|r| r["task"] == key).unwrap())?;
    assert_eq!(f.claim("implementer")?.task["paths"], json!(["different.txt"]));
    Ok(())
}

#[test]
fn omitted_option_keeps_ordinary_edit_dispatch_automatic() -> Result<()> {
    let (f, p) = Lab::project()?;
    let run = send(&f, &p, false, false)?;
    assert!(preview(&f, &p, &run)?.is_empty());
    f.claim("implementer")?;
    Ok(())
}
