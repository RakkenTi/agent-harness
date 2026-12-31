use super::*;
use crate::{Harness, plan::Assignment};
use serde_json::json;
use std::{collections::HashSet, fs};
struct Lab {
    _dir: tempfile::TempDir,
    h: Harness,
    run: Value,
    source: Value,
    other: Value,
}

fn lab() -> Result<Lab> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("fixture");
    fs::create_dir_all(repo.join("docs"))?;
    fs::write(
        repo.join("docs/origin.md"),
        "Ship arrivals\nUse the list in index.md.\n",
    )?;
    let h = Harness::open(&dir.path().join("workspace"))?;
    let p = h.write(|tx| crate::projects::add(tx, repo.to_str().unwrap(), h.profile()))?;
    h.set_trust(p.as_str().unwrap(), 1, true)?;
    let run = json!({"id":"voyage","chat":"records","branch":"main","project":p,"permission":2,"revision":1,"mode":"swarm","count":2,
        "editing":true,"objective":"Update docs/origin.md and docs/index.md for the ferry. Also check docs/weather.md.","status":"working","options":{}});
    let mut tasks = h.write(|tx| {
        tx.put("runs", &run)?;
        let assignments = ["origin", "weather"].map(|name| Assignment {
            objective: format!("Document {name}"),
            specialty: "Docs".into(),
            outputs: vec![],
            paths: vec![format!("docs/{name}.md")],
            checks: vec![],
            after: vec![],
        });
        plan::build(tx, &run, &assignments, None)?;
        plan::for_run(tx, &run)
    })?;
    let mut source = tasks.remove(0);
    source["status"] = json!("working");
    source["attempt"] = json!(id());
    h.write(|tx| tx.put("tasks", &source))?;
    Ok(Lab {
        _dir: dir,
        h,
        run,
        source,
        other: tasks.remove(0),
    })
}
fn request(paths: &[&str]) -> Request {
    Request {
        question: "Which index entry accompanies the new ferry description?".to_owned(),
        paths: paths.iter().map(|v| v.to_string()).collect(),
    }
}
fn advice() -> Advice {
    Advice {
        recommend: true,
        reason: "The existing origin document refers readers to this named index.".into(),
        evidence: vec![Evidence {
            path: "docs/origin.md".into(),
            line: 2,
        }],
    }
}
#[test]
fn request_reopens_only_its_dependencies_then_adds_one_verified_named_file() -> Result<()> {
    let f = lab()?;
    let advisor =
        f.h.write(|tx| ask(tx, &f.source, &request(&["docs/index.md"])))?;
    assert_eq!(advisor["resolvedMode"], "standard");
    assert_eq!(advisor["role"], "advisor");
    assert!(plan::paths(&advisor).is_empty());
    let before = f.h.write(|tx| tx.get("tasks", s(&f.source, "id")))?;
    assert_eq!(before["dependencies"][0], advisor["id"]);
    assert_eq!(before["status"], "redirecting");
    assert_eq!(before["paths"], f.source["paths"]);
    let refs = source_evidence(&f)?;
    f.h.write(|tx| answer(tx, &advisor, &advice(), &refs))?;
    let after = f.h.write(|tx| tx.get("tasks", s(&f.source, "id")))?;
    assert_eq!(after["paths"], json!(["docs/origin.md", "docs/index.md"]));
    let snapshot = f.h.snapshot()?;
    assert_eq!(snapshot["inbox"].as_array().unwrap().len(), 1);
    assert_eq!(f.other, f.h.write(|tx| tx.get("tasks", s(&f.other, "id")))?);
    assert_eq!(f.h.write(|tx| tx.get("runs", "voyage"))?["revision"], 2);
    assert!(
        snapshot["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["role"] == "verification")
            .all(|t| t["revision"] == 2)
    );
    assert!(f.h.write(|tx| ask(tx, &advisor, &request(&[]))).is_err());
    assert!(
        f.h.write(|tx| ask(tx, &after, &request(&["docs/index.md"])))
            .is_err()
    );
    Ok(())
}
#[test]
fn forbidden_and_stale_requests_cannot_expand_ownership() -> Result<()> {
    for path in [
        "docs/weather.md",
        "../../escape",
        "AGENTS.md",
        ".ssh/key",
        "docs",
        "docs/secret.ps1",
        "unrelated/other.rs",
    ] {
        let f = lab()?;
        assert!(
            f.h.write(|tx| ask(tx, &f.source, &request(&[path])))
                .is_err(),
            "{path}"
        );
    }
    let f = lab()?;
    let a =
        f.h.write(|tx| ask(tx, &f.source, &request(&["docs/index.md"])))?;
    let refs = source_evidence(&f)?;
    f.h.write(|tx| {
        plan::invalidate(
            tx,
            &f.run,
            &HashSet::from([s(&f.source, "id").to_owned()]),
            "New user instruction",
        )?;
        answer(tx, &a, &advice(), &refs)
    })?;
    assert_eq!(
        f.h.write(|tx| tx.get("tasks", s(&f.source, "id")))?["paths"],
        f.source["paths"]
    );
    Ok(())
}
#[test]
fn assistance_stays_read_only_and_binds_real_file_evidence() -> Result<()> {
    let f = lab()?;
    let advisor = f.h.write(|tx| ask(tx, &f.source, &request(&[])))?;
    let repo = Path::new(s(&f.h.project(s(&f.run, "project"))?, "root")).to_owned();
    let mut msg = advice();
    msg.recommend = false;
    assert!(evidence(&repo, &msg)?.references.contains("docs/origin.md"));
    msg.evidence[0].line = 99;
    assert!(evidence(&repo, &msg).is_err());
    msg.evidence[0].path = "../other".to_owned();
    assert!(evidence(&repo, &msg).is_err());
    msg.evidence.clear();
    assert!(evidence(&repo, &msg).is_err());
    assert!(f.h.write(|tx| ask(tx, &advisor, &request(&[]))).is_err());
    assert_eq!(advisor["paths"], json!([]));
    Ok(())
}
#[test]
fn unrelated_lines_and_explicit_limits_do_not_grant_scope() -> Result<()> {
    let f = lab()?;
    let a =
        f.h.write(|tx| ask(tx, &f.source, &request(&["docs/not-related.md"])))?;
    let refs = source_evidence(&f)?;
    f.h.write(|tx| answer(tx, &a, &advice(), &refs))?;
    let after = f.h.write(|tx| tx.get("tasks", s(&f.source, "id")))?;
    assert_eq!(after["paths"], f.source["paths"]);
    assert!(
        f.h.snapshot()?["inbox"][0]["text"]
            .as_str()
            .unwrap()
            .contains("does not link")
    );
    let f = lab()?;
    f.h.write(|tx| {
        let mut r = f.run.clone();
        r["options"]["paths"] = f.source["paths"].clone();
        tx.put("runs", &r)
    })?;
    assert!(
        f.h.write(|tx| ask(tx, &f.source, &request(&["docs/index.md"])))
            .is_err()
    );
    Ok(())
}
fn source_evidence(f: &Lab) -> Result<Sources> {
    let p = f.h.project(s(&f.run, "project"))?;
    evidence(Path::new(s(&p, "root")), &advice())
}
