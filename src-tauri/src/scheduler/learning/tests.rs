use super::*;
use crate::integration::{baseline, collect, git, isolate};
use crate::plan::Assignment;
#[test]
fn repeated_guidance_preserves_existing_bytes_and_respects_scope() {
    let original = "# User guidance\r\n\r\nKeep these instructions.\r\n";
    let combined = append(original, POINTER);
    assert!(combined.starts_with(original));
    assert!(!combined.replace("\r\n", "").contains('\n'));
    assert!(restricted("Change only the shader."));
    assert!(restricted("Don't edit this file."));
    assert!(restricted("No documentation changes."));
    assert!(!restricted("Fix the grid layout."));
}
#[test]
fn real_node_check_proposes_public_guidance_then_reruns_without_touching_main() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("project");
    fs::create_dir(&repo)?;
    git(&repo, &["init", "-b", "main"])?;
    git(&repo, &["config", "user.name", "Fixture"])?;
    git(&repo, &["config", "user.email", "qa@example.invalid"])?;
    git(&repo, &["config", "core.autocrlf", "false"])?;
    fs::write(repo.join("package.json"), "{}")?;
    fs::write(repo.join("value.cjs"), "module.exports = 41\n")?;
    fs::write(
        repo.join("value.test.cjs"),
        "const test = require('node:test')\ntest('fixture',()=>{ console.log('private-output-8137'); require('node:assert/strict').equal(require('./value.cjs'),42) })\n",
    )?;
    let original = "# Maintainer notes\n\nPreserve the grid rows.\n";
    fs::write(repo.join(RULES), original)?;
    git(&repo, &["add", "."])?;
    git(&repo, &["commit", "-m", "Example project"])?;
    let h = Harness::open(&dir.path().join("workspace"))?;
    let p = h.write(|tx| projects::add(tx, repo.to_str().unwrap(), h.profile()))?;
    h.set_trust(p.as_str().unwrap(), 1, true)?;
    let objective = "Correct the ledger value for private-chat-5649.";
    h.apply(serde_json::from_value(
        json!({"id":id(),"project":p,"chat":"ledger","branch":"main","expected":0,
        "action":{"kind":"send","text":objective,"options":{"mode":"solo","access":"write"}}}),
    )?)?;
    let claim = |role: &str| -> Result<Job> {
        let job = h
            .write(|tx| queue::claim(tx, 0))?
            .context("Expected a scheduled task.")?;
        assert_eq!(job.task["role"], role);
        Ok(job)
    };
    let planner = claim("planner")?;
    let item = Assignment {
        objective: objective.into(),
        paths: vec!["value.cjs".into()],
        specialty: "Code".into(),
        outputs: vec![],
        checks: vec![],
        after: vec![],
    };
    h.finish(
        &planner,
        Ok(json!({"text":json!({"tasks":[item]}).to_string()})),
    )?;
    let implementer = claim("implementer")?;
    let mut work = isolate(
        &repo,
        &dir.path().join("worktrees"),
        "source",
        &baseline(&repo)?,
        &["value.cjs".into()],
    )?;
    fs::write(work.path.join("value.cjs"), "module.exports = 42\n")?;
    let patch = collect(&mut work)?;
    h.finish(
        &implementer,
        Ok(json!({"text":"Simulated implementation","patch":patch})),
    )?;
    let check = claim("verification")?;
    let data = h.verify_candidate(&check)?;
    let c: Candidate = serde_json::from_value(data["candidate"].clone())?;
    assert_eq!(c.touched.len(), 3, "{:?}", c.touched);
    let rules = source(&c.path, RULES)?;
    let guide = source(&c.path, GUIDE)?;
    assert!(rules.starts_with(original) && rules.contains(GUIDE));
    assert!(guide.contains("node --test"));
    assert!(!format!("{rules}{guide}").contains("private-"));
    assert_eq!(source(&repo, RULES)?, original);
    assert!(!repo.join(GUIDE).exists());
    assert_eq!(source(&repo, "value.cjs")?, "module.exports = 41\n");
    let public = h.snapshot()?;
    let records = public["evidence"].as_array().unwrap();
    assert!(
        records
            .iter()
            .any(|e| e["kind"] == "runtime" && e["status"] == "stale" && e["tree"] != c.tree)
    );
    assert!(
        records
            .iter()
            .any(|e| e["kind"] == "runtime" && e["status"] == "passed" && e["tree"] == c.tree)
    );
    assert!(public["memory"].as_array().unwrap().is_empty());
    let mut landed = c.clone();
    landed.touched = vec!["value.cjs".into()];
    assert!(documentation(&landed, &[1])?.is_empty());
    h.finish(&check, Ok(data))?;
    assert_eq!(claim("critic")?.task["status"], "working");
    // Exercise only the post-acceptance memory transaction with an
    // injected receipt. This test never integrates into the working tree.
    h.write(|tx| {
        let mut accepted = check.run.clone();
        accepted["commit"] = json!("mock-accepted");
        remember(tx, &accepted, &c)
    })?;
    let memory = h.snapshot()?["memory"][0].clone();
    assert_eq!(memory["project"], p);
    assert_eq!(memory["layer"], "project");
    assert_eq!(memory["provenance"], "Harness verification");
    assert_eq!(memory["source"], GUIDE);
    assert!(s(&memory, "text").contains("node --test"));
    Ok(())
}
