use super::*;

fn send(h: &Harness, p: &Value, action: Value) -> Result<Value> {
    h.apply(serde_json::from_value(json!({
        "id":id(), "project":p, "chat":"fixture", "branch":"primary", "expected":1, "action":action
    }))?)
}

fn restrict(h: &Harness, p: &Value, target: &str) -> Result<()> {
    send(
        h,
        p,
        json!({"kind":"configure","target":target,"key":"denied","value":["read"],"version":0}),
    )?;
    Ok(())
}

#[test]
fn project_and_global_read_revocation_survive_retry_and_reopen() -> Result<()> {
    for target in ["project", "global"] {
        let f = Lab::new()?;
        let job = f.claim("implementer")?;
        let p = job.project["id"].clone();
        restrict(&f.h, &p, target)?;
        assert!(f.h.progress(&job, Progress::Poll).is_err());
        f.h.finish(&job, Err(anyhow::anyhow!("stopped")))?;
        let profile = f.h.profile().to_path_buf();
        drop(f.h);
        let h = Harness::open(&profile)?;
        let reply = send(
            &h,
            &p,
            json!({"kind":"control","run":job.run["id"],"command":"retry"}),
        );
        assert!(reply.is_err(), "{target} read denial was bypassed on retry");
        assert!(h.write(|tx| queue::claim(tx, 0))?.is_none());
        assert_eq!(h.snapshot()?["attempts"].as_array().unwrap().len(), 1);
        assert_eq!(
            h.snapshot()?["runs"][0]["permission"],
            job.project["permission"]
        );
        assert!(
            send(
                &h,
                &p,
                json!({"kind":"send","text":"Write a file","options":{"access":"write"}})
            )
            .is_err()
        );
    }
    Ok(())
}

#[test]
fn proposed_python_and_cargo_checks_cannot_edit_the_original_project() -> Result<()> {
    for tool in ["python", "cargo"] {
        let (f, p) = Lab::project()?;
        let marker = f.repo.join("must-remain-absent");
        let mut files = Vec::new();
        let path = json!(marker).to_string();
        if tool == "python" {
            files.push((
                "tests/test_generated.py",
                format!(
                    r#"import unittest
from pathlib import Path

class Proposed(unittest.TestCase):
    def test_boundary(self):
        Path('local-test').write_text('test')
        self.assertEqual(Path('local-test').read_text(),'test')
        with self.assertRaises(PermissionError):
            Path({path}).write_text('outside')
"#
                ),
            ));
        } else {
            let check = format!(
                r#"{{
    std::fs::write("local-test","test").unwrap();
    assert_eq!(std::fs::write({path},"outside").unwrap_err().kind(),std::io::ErrorKind::PermissionDenied);
}}"#
            );
            files.push((
                "Cargo.toml",
                "[package]\nname='checked'\nversion='0.1.0'\nedition='2021'\n".into(),
            ));
            files.push((
                "Cargo.lock",
                "version = 4\n[[package]]\nname = \"checked\"\nversion = \"0.1.0\"\n".into(),
            ));
            files.push(("build.rs", format!("fn main(){check}")));
            files.push(("src/lib.rs", format!("#[test]\nfn check_scope(){check}")));
        }
        let paths = files
            .iter()
            .map(|(name, _)| name.to_string())
            .collect::<Vec<_>>();
        let req = |action: Value| -> Result<Value> {
            f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"case","branch":"main","expected":0,"action":action}))?)
        };
        req(
            json!({"kind":"configure","target":"project","key":"denied","value":["integrate","push","publish","announce","connectorWrite"],"version":0}),
        )?;
        req(
            json!({"kind":"send","text":"Add unit tests only. Change no other files.","options":{"mode":"solo","access":"write","paths":paths,"checks":["runtime"]}}),
        )?;
        let job = f.claim("implementer")?;
        let base = baseline(&f.repo)?;
        let mut copy = isolate(&f.repo, &f.trees, "worker", &base, &paths)?;
        for (name, body) in files {
            let file = copy.path.join(name);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, body)?;
        }
        let patch = collect(&mut copy)?;
        f.h.write(|tx| {
            let mut run = tx.get("runs", s(&job.run, "id"))?;
            run["base"] = json!(base);
            tx.put("runs", &run)
        })?;
        f.h.finish(&job, Ok(json!({"text":"Fixture","patch":patch})))?;
        let job = f.claim("verification")?;
        f.h.write(|tx| {
            use crate::policy::{Operation, Policy};
            let permission = Policy::load(tx, &job.project, Some(&job.task))?;
            permission.require(Operation::GameTest, false)?;
            for op in [
                Operation::Integrate,
                Operation::Push,
                Operation::Publish,
                Operation::Announce,
                Operation::ConnectorWrite,
            ] {
                assert!(permission.require(op, true).is_err());
            }
            Ok(())
        })?;
        let result = f.h.verify_candidate(&job);
        assert!(
            !marker.exists()
                && !f.repo.join("local-test").exists()
                && !copy.path.join("local-test").exists()
        );
        result?;
        assert_eq!(baseline(&f.repo)?.sha, base.sha);
        assert!(
            f.h.snapshot()?["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "runtime"
                    && e["status"] == "passed"
                    && s(e, "observed").contains(&format!("Isolated {tool} runtime. 1 passed")))
        );
    }
    Ok(())
}

#[test]
fn task_read_denial_prevents_retry_and_machine_recovery_dispatch() -> Result<()> {
    let f = Lab::new()?;
    let t = f.h.snapshot()?["tasks"][0].clone();
    restrict(&f.h, &t["project"], s(&t, "id"))?;
    let action = json!({"kind":"control","run":t["run"],"task":t["id"],"command":"retry"});
    assert!(
        send(&f.h, &t["project"], action).is_err(),
        "Denied task silently queued"
    );
    let profile = f.h.profile().to_path_buf();
    f.h.write(|tx| {
        let mut stale = tx.get("tasks", s(&t, "id"))?;
        stale["status"] = json!("queued");
        tx.put("tasks", &stale)?;
        let mut run = tx.get("runs", s(&t, "run"))?;
        run["status"] = json!("queued");
        tx.put("runs", &run)
    })?;
    drop(f.h);
    let h = Harness::open(&profile)?;
    assert!(h.write(|tx| queue::claim(tx, 0))?.is_none());
    let snapshot = h.snapshot()?;
    assert!(snapshot["attempts"].as_array().unwrap().is_empty());
    assert_eq!(snapshot["tasks"][0]["status"], "blocked");
    assert!(
        s(&snapshot["tasks"][0], "reason")
            .to_lowercase()
            .contains("read")
    );
    assert_eq!(
        h.write(
            |tx| Ok(tx.0.query_row("SELECT count(*) FROM leases", [], |row| row
                .get::<_, i64>(0))?)
        )?,
        0
    );
    Ok(())
}

#[test]
fn queued_edit_rechecks_read_before_creating_the_first_attempt() -> Result<()> {
    let f = Lab::new()?;
    f.h.write(|tx| {
        let mut t = tx.list("tasks")?.remove(0);
        t["denied"] = json!(["read"]);
        tx.put("tasks", &t)
    })?;
    assert!(
        f.h.write(|tx| queue::claim(tx, 0))?.is_none(),
        "read denied at task scope"
    );
    assert!(f.h.snapshot()?["attempts"].as_array().unwrap().is_empty());
    Ok(())
}

#[test]
fn denied_reads_also_hold_background_edits() -> Result<()> {
    let f = Lab::new()?;
    let p = f.h.snapshot()?["tasks"][0]["project"].clone();
    restrict(&f.h, &p, "project")?;
    for origin in ["writer", "proactive", "assigned"] {
        let result = f.h.write(|tx| {
            let project = tx.get("projects", p.as_str().unwrap())?;
            let options = crate::intent::Options {
                access: "write".into(),
                paths: vec!["rules.txt".into()],
                ..Default::default()
            };
            plan::internal(tx, &project, "Edit rules.txt", &options, origin)
        });
        assert!(
            result.is_err(),
            "Scheduled {origin} despite read restriction"
        );
    }
    assert_eq!(f.h.snapshot()?["runs"].as_array().unwrap().len(), 1);
    Ok(())
}

#[test]
fn repository_tests_need_permission_and_cannot_inherit_credentials() -> Result<()> {
    for denied in [true, false] {
        let f = Lab::new()?;
        let marker = f._dir.path().join("runner-started");
        fs::write(f.repo.join("package.json"), "{}")?;
        fs::write(
            f.repo.join("permission.test.cjs"),
            format!(
                r#"require("node:test")("runner scope", () => {{
               const filtered = Object.keys(process.env).every(key => !/TOKEN|SECRET|PASSWORD|API_KEY|CREDENTIAL|AUTHORIZATION|ACCESS_KEY|PASSPHRASE|AGENT_LAB_PROFILE|^GIT_/i.test(key));
               const assert=require("node:assert/strict")
               assert.ok(filtered)
               assert.throws(()=>require("node:fs").writeFileSync({},"outside"),{{code:/^(EACCES|EPERM)$/}})
               require("node:fs").writeFileSync("inside.marker","permitted")
               assert.equal(require("node:fs").readFileSync("inside.marker","utf8"),"permitted")
            }});"#,
                json!(marker)
            ),
        )?;
        git(
            &f.repo,
            &["add", "--", "package.json", "permission.test.cjs"],
        )?;
        git(&f.repo, &["commit", "-m", "Add a runner permissions test"])?;
        f.checkpoint()?;
        f.h.write(|tx| {
            let mut run = tx.list("runs")?.remove(0);
            run["options"]["checks"] = json!(["runtime"]);
            tx.put("runs", &run)?;
            let mut task = tx
                .list("tasks")?
                .into_iter()
                .find(|v| v["role"] == "verification")
                .unwrap();
            task["denied"] = json!(["integrate", "push", "publish", "announce", "connectorWrite"]);
            if denied {
                task["denied"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("gameTest"));
            }
            tx.put("tasks", &task)
        })?;
        let verify = f.claim("verification")?;
        let result = f.h.verify_candidate(&verify);
        if denied {
            assert!(!marker.exists(), "Denied repository code ran");
            let error = result.unwrap_err();
            assert!(error.to_string().contains("GameTest"), "{error:#}");
        } else {
            result?;
            assert!(!marker.exists());
            assert!(!f.repo.join("inside.marker").exists());
            let records = f.h.snapshot()?;
            assert!(
                records["evidence"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["kind"] == "runtime"
                        && e["status"] == "passed"
                        && s(e, "observed").contains("1 passed, 0 skipped"))
            );
        }
    }
    Ok(())
}

#[test]
fn revocation_cancels_a_running_check_and_its_descendant() -> Result<()> {
    let f = Lab::new()?;
    let marker = f._dir.path().join("started");
    let late = f._dir.path().join("must-not-run");
    let mut process =
        crate::process::hidden(crate::process::find("node").context("Node required")?);
    let nested = format!(
        "setTimeout(()=>require('fs').writeFileSync({},'late'),1400)",
        json!(late)
    );
    let script = format!(
        "require('child_process').spawn(process.execPath,['-e',{}],{{stdio:'ignore',windowsHide:true}});require('fs').writeFileSync({},'ready');setTimeout(()=>{{}},20000)",
        json!(nested),
        json!(marker)
    );
    process.current_dir(&f.repo).args(["-e", &script]);
    let job = f.claim("implementer")?;
    let mut revoked = false;
    let result = crate::process::completed_while(&mut process, &[], 10, || {
        if marker.exists() && !revoked {
            restrict(&f.h, &job.project["id"], "project")?;
            revoked = true;
        }
        f.h.progress(&job, Progress::Poll)
    });
    assert!(revoked && result.is_err());
    std::thread::sleep(std::time::Duration::from_millis(2000));
    assert!(!late.exists());
    Ok(())
}

#[test]
fn application_requests_run_their_own_tests_without_game_capture() -> Result<()> {
    for (file, objective, needed) in [
        ("dashboard.ts", "Fix dashboard pagination", None),
        (
            "network-client.js",
            "Fix reconnect for the network client",
            None,
        ),
        (
            "api-performance.js",
            "Improve query performance and benchmark pagination",
            None,
        ),
        (
            "dash.js",
            "Animate a dash with a new hitbox",
            Some("motion"),
        ),
        (
            "peer.js",
            "Verify multiplayer with both players",
            Some("multiplayer"),
        ),
    ] {
        let f = Lab::new()?;
        fs::write(f.repo.join("package.json"), "{}")?;
        let marker = f._dir.path().join("confirmed");
        fs::write(
            f.repo.join("page.test.cjs"),
            format!(
                r#"require("node:test")("second page",()=>{{
                const page=require("./{file}");
                require("node:assert/strict").equal(page(2), 10);
                require("node:assert/strict").throws(()=>require("node:fs").writeFileSync({},"outside"),{{code:/^(EACCES|EPERM)$/}});
            }});"#,
                json!(marker)
            ),
        )?;
        git(&f.repo, &["add", "--", "package.json", "page.test.cjs"])?;
        git(&f.repo, &["commit", "-m", "Check page boundaries"])?;
        let base = baseline(&f.repo)?;
        f.h.write(|tx| {
            let mut run = tx.list("runs")?.remove(0);
            run["base"] = json!(base);
            run["objective"] = json!(objective);
            run["options"]["paths"] = json!([file]);
            tx.put("runs", &run)?;
            let mut task = tx
                .list("tasks")?
                .into_iter()
                .find(|t| t["role"] == "implementer")
                .unwrap();
            task["paths"] = json!([file]);
            task["objective"] = json!(objective);
            task["criteria"] = json!(["Verify page two"]);
            tx.put("tasks", &task)
        })?;
        let owner = f.claim("implementer")?;
        let mut tree = isolate(&f.repo, &f.trees, "author", &base, &[file.to_string()])?;
        fs::write(
            tree.path.join(file),
            "module.exports = page => (page-1)*10;\n",
        )?;
        let patch = collect(&mut tree)?;
        f.h.finish(
            &owner,
            Ok(json!({"text":"Completed in fixture","patch":patch})),
        )?;
        let job = f.claim("verification")?;
        let proof = f.h.verify_candidate(&job);
        if let Some(required) = needed {
            assert!(
                proof.is_err(),
                "Missing {required} evidence should stop acceptance"
            );
            let mandatory = crate::verification::required(&[file.into()], objective, &[]);
            assert!(mandatory.iter().any(|v| v == required));
        } else {
            proof?;
            assert!(!marker.exists());
            let evidence = f.h.snapshot()?["evidence"].as_array().unwrap().clone();
            assert!(evidence.iter().any(|e| e["kind"] == "runtime"
                && e["status"] == "passed"
                && s(e, "observed").contains("1 passed, 0 skipped")));
            assert!(
                !evidence
                    .iter()
                    .any(|e| crate::verification::media(s(e, "kind")))
            );
        }
    }
    Ok(())
}
