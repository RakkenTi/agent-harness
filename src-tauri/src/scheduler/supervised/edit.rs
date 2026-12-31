//! One author, verifier, independent critic and coordinator share one live
//! reservation. The ticket exists only between successive local stages.
use super::*;
use crate::{
    hub::Edit,
    policy::{Operation, Policy},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

type Key = (PathBuf, String);
static WAITING: LazyLock<Mutex<HashMap<Key, (supervisor::Assignment, Instant)>>> =
    LazyLock::new(Mutex::default);
const ROLES: [&str; 4] = ["implementer", "verification", "critic", "coordinator"];

pub(crate) fn validate_hub_edit(tx: &Tx, p: &Value, scope: &Edit) -> Result<()> {
    ensure!(
        p["id"] == scope.project
            && yes(p, "trusted")
            && !yes(p, "personal")
            && yes(p, "git")
            && (1..=64).contains(&scope.paths.len()),
        "Choose a trusted Git project and 1–64 exact local file names."
    );
    let root = Path::new(s(p, "root"));
    let _pin = crate::projects::identity::pin(p)?;
    let policy = Policy::load(tx, p, None)?;
    policy.require(Operation::IsolatedEdit, false)?;
    policy.require(Operation::Integrate, true)?;
    for (index, path) in scope.paths.iter().enumerate() {
        ensure!(
            path.len() <= 200
                && path.is_ascii()
                && !path.contains('\\')
                && path.split('/').all(|part| !part.starts_with('.'))
                && !scope.paths[..index]
                    .iter()
                    .any(|other| crate::integration::overlap(path, other)),
            "Choose separate, non-hidden relative files with forward slashes."
        );
        let file = crate::projects::within(root, path, false)?;
        ensure!(
            !file.try_exists()? || file.is_file(),
            "Hub editing is limited to exact files."
        );
    }
    ensure!(
        !tx.scoped("runs", s(p, "id"), None)?
            .iter()
            .any(|r| yes(r, "editing") && crate::intent::active(s(r, "status"))),
        "Finish or cancel other edits in this project before reserving it."
    );
    Ok(())
}

pub(super) fn bind(tx: &Tx, run: &mut Value, tasks: &[Value]) -> Result<()> {
    ensure!(
        tasks.len() == ROLES.len() && run["waitRun"].is_null() && run["hubSession"].is_null(),
        RESET
    );
    let marker = &run["options"]["hub"];
    ensure!(
        !tx.list("runs")?.iter().any(|r| r["id"] != run["id"]
            && r["options"]["hub"]["work"] == marker["work"]
            && r["options"]["hub"]["fence"] == marker["fence"]),
        "This edit claim already has an attempt. Inspect the retained output before reoffering."
    );
    let mut stages = json!({});
    let mut prior = json!([]);
    for role in ROLES {
        let task = tasks
            .iter()
            .find(|t| plan::role(t) == role)
            .context(RESET)?;
        ensure!(task["dependencies"] == prior, RESET);
        stages[role] = task["id"].clone();
        prior = json!([task["id"]]);
    }
    run["hubSession"] = json!(*SESSION);
    run["hubStages"] = stages;
    let link = link(run)?.context(RESET)?;
    eligible(
        tx,
        run,
        tasks
            .iter()
            .find(|t| plan::role(t) == "implementer")
            .context(RESET)?,
        &link,
    )?;
    tx.put("runs", run)
}

pub(super) fn eligible(tx: &Tx, run: &Value, task: &Value, link: &Link) -> Result<()> {
    let edit = link.edit.as_ref().context(RESET)?;
    let role = plan::role(task);
    ensure!(
        yes(run, "editing")
            && run["options"]["access"] == "write"
            && ROLES.contains(&role)
            && run["hubStages"][role] == task["id"]
            && run["project"] == edit.project
            && run["options"]["paths"] == json!(edit.paths)
            && task["objective"] == run["objective"]
            && n(run, "revision") == 1
            && n(task, "revision") == 1
            && n(task, "attempts") == 0
            && (role != "implementer" || plan::paths(task) == edit.paths),
        RESET
    );
    link.require(tx.1)?;
    if role != "implementer" {
        supervisor::check_running(&link.work, link.fence, tx.1)?;
    }
    Ok(())
}

pub(in crate::scheduler) fn scope(run: &Value, paths: &[String]) -> Result<()> {
    if let Some(link) = link(run)? {
        let edit = link.edit.context(RESET)?;
        ensure!(
            !paths.is_empty() && paths.iter().all(|path| edit.paths.contains(path)),
            "The candidate touches a file outside the approved Hub edit. Retain it for inspection."
        );
    }
    Ok(())
}

pub(in crate::scheduler) fn renew(root: &Path, run: &Value) -> Result<()> {
    if let Some(link) = link(run)? {
        ensure!(link.edit.is_some(), RESET);
        supervisor::confirm_edit(root, &link.work, link.fence)?;
    }
    Ok(())
}

pub(super) fn perform(
    h: &Harness,
    j: &Job,
    link: &Link,
    start: impl FnOnce(&Path, &str, u64, Arc<AtomicBool>) -> Result<supervisor::Assignment>,
    perform: impl FnOnce(&Job) -> Result<Value>,
) -> Result<Value> {
    let key = (h.profile().to_owned(), s(&j.run, "id").to_owned());
    let role = plan::role(&j.task);
    let assignment = if role == "implementer" {
        start(
            h.profile(),
            &link.work,
            link.fence,
            Arc::new(AtomicBool::new(false)),
        )?
    } else {
        WAITING
            .lock()
            .ok()
            .context(RESET)?
            .remove(&key)
            .context(RESET)?
            .0
    };
    assignment.check()?;
    let result = perform(j);
    let (usage, active, committed) = h.write(|tx| {
        let run = tx.get("runs", &key.1)?;
        let total = tx
            .scoped("attempts", s(&run, "project"), Some(s(&run, "chat")))?
            .iter()
            .filter(|a| a["run"] == run["id"])
            .map(|a| a["usage"]["total_tokens"].as_u64().unwrap_or(0))
            .fold(0u64, u64::saturating_add);
        Ok((
            total,
            j.check(tx).is_ok(),
            run["commit"].is_string() && run["technical"] == "verified",
        ))
    })?;
    assignment.tokens(usage)?;
    if !active || assignment.check().is_err() {
        let _ = assignment.finish(supervisor::Outcome::Stopped);
        ensure!(
            !committed,
            "The verified local commit exists, but Hub ownership changed. Reconcile the local receipt before any transfer."
        );
        anyhow::bail!(RESET);
    }
    if result.is_err() {
        let _ = assignment.finish(supervisor::Outcome::Failed);
        return result;
    }
    if role == "coordinator" {
        ensure!(
            committed,
            "No verified local commit. Review retained work before reoffering."
        );
        assignment
            .finish(supervisor::Outcome::Review)
            .context("Local commit retained. Confirm Hub status before any transfer or retry.")?;
    } else {
        let mut parked = WAITING.lock().ok().context(RESET)?;
        ensure!(!parked.contains_key(&key), RESET);
        parked.insert(key, (assignment, Instant::now()));
    }
    result
}

pub(in crate::scheduler) fn reap(h: &Harness, shutdown: bool) -> Result<()> {
    let keys = WAITING
        .lock()
        .ok()
        .context(RESET)?
        .keys()
        .filter(|(p, _)| p == h.profile())
        .cloned()
        .collect::<Vec<_>>();
    for key in keys {
        let keep = !shutdown
            && h.write(|tx| {
                let run = tx.get("runs", &key.1)?;
                let project = tx.get("projects", s(&run, "project"))?;
                Ok(
                    matches!(s(&run, "status"), "working" | "verifying" | "queued")
                        && n(&run, "revision") == 1
                        && project["permission"] == run["permission"],
                )
            })?;
        let mut waiting = WAITING.lock().ok().context(RESET)?;
        if keep
            && waiting
                .get(&key)
                .is_some_and(|(a, t)| t.elapsed() < Duration::from_secs(90) && a.check().is_ok())
        {
            continue;
        }
        if let Some((assignment, _)) = waiting.remove(&key) {
            drop(waiting);
            // Never hold the scheduler or profile lock across a status post.
            if !shutdown {
                let _ = std::thread::Builder::new()
                    .name("hub-release".into())
                    .spawn(move || {
                        let _ = assignment.finish(supervisor::Outcome::Stopped);
                    });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn exclusive_edit_requires_local_consent_and_one_matching_live_claim() -> Result<()> {
    use crate::{Request, hub::supervisor::fixture};
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("sample");
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join("title.txt"), "before\n")?;
    crate::integration::ensure_edit_base(&root)?;
    let h = Harness::open(&tmp.path().join("test"))?;
    let project = h.write(|tx| crate::projects::add(tx, root.to_str().unwrap(), h.profile()))?;
    h.set_trust(project.as_str().unwrap(), 1, true)?;
    let work = uuid::Uuid::new_v4().simple().to_string();
    let request = |alias: &str, path: &str| -> Result<Request> {
        Ok(serde_json::from_value(
            json!({"id":"msg","chat":"test","branch":"branch","expected":0,
            "project":project,"action":{"kind":"send","text":"Edit title.txt.",
            "options":{"mode":"solo","access":"write","route":"queue","permission":2,
            "hub":{"work":work,"fence":3,"edit":{"alias":alias,"project":project,"paths":[path]}}}}}),
        )?)
    };
    h.write(|tx| {
        let p = tx.get("projects", project.as_str().unwrap())?;
        let mut scope = Edit {
            project: project.as_str().unwrap().into(),
            alias: "draft".into(),
            paths: (0..64).map(|n| format!("file{n}.txt")).collect(),
        };
        validate_hub_edit(tx, &p, &scope)?;
        scope.paths.push("extra.txt".into());
        assert!(validate_hub_edit(tx, &p, &scope).is_err());
        Ok(())
    })?;
    fixture::grant(h.profile(), &work);
    assert!(
        h.apply_checked(request("draft", "title.txt")?, true)
            .is_err()
    );
    fixture::grant_edit(h.profile(), &work, "draft");
    assert!(
        h.apply_checked(request("draft", "title.txt")?, false)
            .is_err()
    );
    assert!(
        h.apply_checked(request("other", "title.txt")?, true)
            .is_err()
    );
    assert!(
        h.apply_checked(request("draft", "../outside")?, true)
            .is_err()
    );
    let receipt = h.apply_checked(request("draft", "title.txt")?, true)?;
    let j = h
        .write(|tx| queue::claim(tx, 0))?
        .context("Expected a scoped editing job")?;
    assert_eq!(j.run["id"], receipt["run"]);
    assert_eq!(plan::role(&j.task), "implementer");
    assert_eq!(j.run["hubStages"].as_object().unwrap().len(), 4);
    assert!(scope(&j.run, &["title.txt".into()]).is_ok());
    assert!(scope(&j.run, &["title.txt".into(), "other.txt".into()]).is_err());
    let bound = link(&j.run)?.unwrap();
    let (send, rx) = std::sync::mpsc::channel();
    let result = perform(
        &h,
        &j,
        &bound,
        |root, key, fence, stop| fixture::start(root, key, fence, stop, send),
        |job| {
            h.progress(job, Progress::Poll)?;
            Ok(json!({}))
        },
    )?;
    h.finish(&j, Ok(result))?;
    // Simulate worker results only. Use the real scheduler, lease and stage
    // transition checks, then cancel before the coordinator may commit.
    for role in ["verification", "critic", "coordinator"] {
        reap(&h, false)?;
        assert!(supervisor::in_use(h.profile(), &work));
        assert!(rx.try_recv().is_err());
        let job = h
            .write(|tx| queue::claim(tx, 0))?
            .context("Expected next supervised stage")?;
        assert_eq!(plan::role(&job.task), role);
        let result = perform(
            &h,
            &job,
            &bound,
            |_, _, _, _| panic!("Reused lease must not start twice"),
            |active| {
                h.progress(active, Progress::Poll)?;
                if role == "coordinator" {
                    supervisor::cancel(h.profile(), &work, 3)?;
                    assert!(h.write(|tx| active.check(tx)).is_err());
                }
                Ok(json!({"text":"Synthetic result"}))
            },
        );
        if role == "coordinator" {
            assert!(result.is_err());
            h.finish(&job, result)?;
        } else {
            h.finish(&job, Ok(result?))?;
        }
    }
    assert_eq!(rx.recv_timeout(Duration::from_secs(2))?, "stopped");
    assert_eq!(std::fs::read_to_string(root.join("title.txt"))?, "before\n");
    Ok(())
}
