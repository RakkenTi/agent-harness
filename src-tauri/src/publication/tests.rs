use super::*;
use crate::{Action, Request, integration::Candidate, verification};
use std::{fs, path::PathBuf};

struct Setup {
    _temp: tempfile::TempDir,
    repo: PathBuf,
    profile: PathBuf,
    dest: PathBuf,
    p: String,
}
fn fixture() -> Result<(Setup, Harness)> {
    let temp = tempfile::tempdir()?;
    let repo = temp.path().join("Game");
    let profile = temp.path().join("Private profile");
    let dest = temp.path().join("Isolated test destination");
    fs::create_dir_all(repo.join("docs"))?;
    fs::create_dir(&dest)?;
    git(&repo, &["init", "-b", "main"])?;
    git(&repo, &["config", "user.name", "Test Lab"])?;
    git(&repo, &["config", "user.email", "release@example.invalid"])?;
    git(&repo, &["config", "commit.gpgsign", "false"])?;
    git(&repo, &["commit", "--allow-empty", "-m", "initial"])?;
    let h = Harness::open(&profile)?;
    let p = h
        .write(|tx| projects::add(tx, repo.to_str().unwrap(), h.profile()))?
        .as_str()
        .unwrap()
        .to_owned();
    h.set_trust(&p, 1, true)?;
    Ok((
        Setup {
            _temp: temp,
            repo,
            profile,
            dest,
            p,
        },
        h,
    ))
}
impl Setup {
    fn plan(&self, h: &Harness, key: &str) -> Result<Milestone> {
        let r = json!({"id":key,"project":self.p,"chat":"work","branch":"conversation-branch","editing":true,"revision":1,"permission":2,"status":"queued","technical":"pending","user":"pending","objective":key,"at":now(),"options":{},"publication":"none","writing":"provisional"});
        h.write(|tx| tx.put("runs", &r))?;
        Ok(Milestone {
            run: key.to_owned(),
            revision: 1,
        })
    }
    fn spec(&self, work: Milestone, refinement: Option<Milestone>) -> Proposal {
        Proposal {
            milestones: vec![work],
            refinement,
            folder: self.dest.to_str().unwrap().to_owned(),
            artifact: "docs/release.txt".into(),
            target: "folder".into(),
        }
    }
    fn change(&self, key: &str, op: &str) -> Request {
        Request {
            id: id(),
            project: self.p.clone(),
            chat: "request".into(),
            branch: "scope".into(),
            expected: 0,
            action: Action::Publication {
                change: Change {
                    entry: key.into(),
                    op: op.into(),
                },
            },
        }
    }
    fn authorize(&self, h: &Harness, spec: Proposal) -> Result<String> {
        let preview = h.preview_release(&self.p, spec)?;
        let key = s(&preview, "id");
        let req = self.change(key, "authorize");
        assert!(h.apply(req.clone()).is_err());
        let approved = h.apply_checked(req.clone(), true)?;
        assert_eq!(approved, h.apply_checked(req, true)?);
        assert!(
            h.apply_checked(self.change(key, "authorize"), true)
                .is_err()
        );
        Ok(key.to_owned())
    }
    // Real branch and bytes. The accepted review and evidence are fixtures,
    // exercising the delivery gate without invoking a provider.
    fn accept(&self, h: &Harness, tag: &Milestone, body: &str) -> Result<String> {
        let base = integration::baseline(&self.repo)?;
        fs::write(self.repo.join("docs/release.txt"), body)?;
        git(&self.repo, &["add", "docs/release.txt"])?;
        git(&self.repo, &["commit", "-m", &tag.run])?;
        let sha = git(&self.repo, &["rev-parse", "HEAD"])?.trim().to_owned();
        let tree = git(&self.repo, &["rev-parse", "HEAD^{tree}"])?
            .trim()
            .to_owned();
        let candidate = Candidate {
            base,
            path: self.repo.clone(),
            folder: self.repo.clone(),
            tree: tree.clone(),
            touched: vec!["docs/release.txt".into()],
            patches: vec![],
        };
        let fp = verification::fingerprint(&candidate)?;
        let workspace = hash(format!("local fixture {sha}"));
        let evidence = format!("workspace-{}", tag.run);
        h.write(|tx|{
            let mut r=tx.get("runs",&tag.run)?;
            r["testedWorkspace"]=json!(workspace);r["technical"]=json!("verified");r["commit"]=json!(sha);r["testedTree"]=json!(tree);
            r["status"]=json!("completed");r["user"]=json!("not_required");
            tx.put("runs",&r)?;
            let checks=verification::requirements(&r,&candidate);
            let review=json!({"id":format!("review-{}",tag.run),"status":"current","project":self.p,"chat":"work","run":tag.run,"verdict":"accept","critic":"inspector","worker":"inspector","checks":checks,"revision":1,"tree":tree,"issues":[],"observations":"Reviewed the exact contents of the selected report."});
            tx.put("reviews",&review)?;
            for role in ["implementer","verification","critic","coordinator"]{
                tx.put("tasks",&json!({"id":id(),"run":tag.run,"project":self.p,"chat":"work","status":"completed","role":role,"worker":if role=="critic"{"inspector"}else{"author"},"review":review,"candidate":candidate}))?;
            }
            for kind in checks{
                tx.put("evidence",&json!({"id":id(),"kind":kind,"project":self.p,"chat":"work","run":tag.run,"revision":1,"tree":tree,"status":"passed","fingerprint":fp,"accessible":true,"observed":"Confirmed local fixture contents.","environment":"test"}))?;
            }
            tx.put("evidence",&json!({"id":evidence,"kind":"workspace","workspace":workspace,"project":self.p,"chat":"work","run":tag.run,"revision":1,"tree":tree,"status":"passed","fingerprint":fp,"accessible":true,"observed":"Checked test checkout.","environment":"test"}))?;
            tx.put("approvals",&json!({"id":format!("accepted-{}",tag.run),"workspace":workspace,"evidence":[evidence],"operation":"integrate","review":review["id"],"source":"coordinator","project":self.p,"chat":"work","run":tag.run,"revision":1,"tree":tree,"status":"accepted","fingerprint":fp}))?;
            tx.put("receipts",&json!({"id":hash(format!("{}/1:integrate",tag.run)),"kind":"integration","workspace":workspace,"project":self.p,"chat":"work","run":tag.run,"commit":sha,"tree":tree,"previous":candidate.base.sha}))
        })?;
        Ok(sha)
    }
    fn none(&self) {
        assert_eq!(self.dest.read_dir().unwrap().count(), 0);
    }
}
#[test]
fn authorized_pair_waits_and_publishes_only_the_refined_bytes_once() -> Result<()> {
    let (f, h) = fixture()?;
    let first = f.plan(&h, "initial")?;
    let last = f.plan(&h, "refine")?;
    let spec = f.spec(first.clone(), Some(last.clone()));
    assert!(
        h.preview_release(&f.p, f.spec(first.clone(), Some(first.clone())))
            .is_err()
    );
    let key = f.authorize(&h, spec.clone())?;
    f.accept(&h, &first, "unrefined")?;
    h.publication_pass(now())?;
    f.none();
    drop(h);
    let h = Harness::open(&f.profile)?;
    let commit = f.accept(&h, &last, "final")?;
    // A concurrent working edit is never substituted for the accepted commit.
    fs::write(f.repo.join("docs/release.txt"), "local draft")?;
    h.publication_pass(now())?;
    let row = h.write(|tx| tx.get("releases", &key))?;
    assert_eq!(row["status"], "delivered", "{}", row["reason"]);
    let target = f.dest.join(format!("{}-release.txt", &commit[..16]));
    assert_eq!(fs::read_to_string(&target)?, "final");
    assert_eq!(
        fs::read_to_string(f.repo.join("docs/release.txt"))?,
        "local draft"
    );
    assert_eq!(
        h.write(|tx| tx.get("approvals", s(&row, "approval")))?["status"],
        "consumed"
    );
    assert!(h.apply(f.change(&key, "recheck")).is_err());
    let quote = h.preview_release(&f.p, spec)?;
    assert!(
        h.apply_checked(f.change(s(&quote, "id"), "authorize"), true)
            .is_err()
    );
    h.publication_pass(now() + 1_000_000)?;
    assert_eq!(f.dest.read_dir()?.count(), 1);
    let snap = h.snapshot()?;
    assert!(
        snap["runs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["publication"] == "published" && r["writing"] == "provisional")
    );
    assert!(
        !snap["effects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "announce")
    );
    Ok(())
}
#[test]
fn interrupted_destination_is_reconciled_before_another_copy() -> Result<()> {
    let (f, h) = fixture()?;
    let work = f.plan(&h, "release")?;
    let sha = f.accept(&h, &work, "one approved result")?;
    let key = f.authorize(&h, f.spec(work, None))?;
    let row = h.write(|tx| {
        let mut r = tx.get("releases", &key)?;
        r["status"] = json!("checking");
        r["attempt"] = json!(id());
        tx.put("releases", &r)?;
        Ok(r)
    })?;
    let ready = check::ready(&h, &row)?;
    folder::publish(&h, &ready)?;
    let target = f.dest.join(format!("{}-release.txt", &sha[..16]));
    let stamp = target.metadata()?.modified()?;
    drop(h);
    let h = Harness::open(&f.profile)?;
    assert_eq!(
        h.write(|tx| tx.get("releases", &key))?["status"],
        "reconciling"
    );
    h.publication_pass(now())?;
    assert_eq!(
        h.write(|tx| tx.get("releases", &key))?["status"],
        "delivered"
    );
    assert_eq!(target.metadata()?.modified()?, stamp);
    assert_eq!(f.dest.read_dir()?.count(), 1);
    Ok(())
}
#[test]
fn no_implicit_publication_on_stale_review_changed_destination_or_unrelated_commit() -> Result<()> {
    let (f, h) = fixture()?;
    let work = f.plan(&h, "story")?;
    let sha = f.accept(&h, &work, "one")?;
    let spec = f.spec(work, None);
    h.publication_pass(now())?;
    f.none();
    let key = f.authorize(&h, spec)?;
    h.write(|tx| {
        let mut review = tx.get("reviews", "review-story")?;
        review["status"] = json!("stale");
        tx.put("reviews", &review)
    })?;
    h.publication_pass(now())?;
    f.none();
    let r = h.write(|tx| tx.get("releases", &key))?;
    assert!(s(&r, "reason").contains("review"));
    h.write(|tx| {
        let mut review = tx.get("reviews", "review-story")?;
        review["status"] = json!("current");
        tx.put("reviews", &review)
    })?;
    let saved = f.dest.with_file_name("kept destination");
    fs::rename(&f.dest, &saved)?;
    fs::create_dir(&f.dest)?;
    h.apply(f.change(&key, "recheck"))?;
    h.publication_pass(now())?;
    f.none();
    assert!(
        h.write(|tx| tx.get("releases", &key))?["reason"]
            .as_str()
            .unwrap()
            .contains("folder")
    );
    git(
        &f.repo,
        &["commit", "--allow-empty", "-m", "not authorized"],
    )?;
    h.apply(f.change(&key, "recheck"))?;
    h.publication_pass(now())?;
    f.none();
    assert!(
        h.write(|tx| tx.get("releases", &key))?["reason"]
            .as_str()
            .unwrap()
            .contains("outside")
    );
    assert_ne!(sha, git(&f.repo, &["rev-parse", "HEAD"])?.trim());
    h.apply(f.change(&key, "cancel"))?;
    h.publication_pass(now() + 99999999)?;
    f.none();
    Ok(())
}
#[test]
fn rejected_inputs_and_revoked_permission_never_publish() -> Result<()> {
    let (f, h) = fixture()?;
    let work = f.plan(&h, "scope")?;
    let spec = f.spec(work.clone(), None);
    for artifact in ["../private", ".env", "secret.pem", ".git/config", "-x"] {
        let mut invalid = spec.clone();
        invalid.artifact = artifact.into();
        assert!(h.preview_release(&f.p, invalid).is_err());
    }
    let mut unsafe_spec = spec.clone();
    unsafe_spec.folder = f.repo.to_str().unwrap().into();
    assert!(h.preview_release(&f.p, unsafe_spec).is_err());
    assert!(paired::prepare(&h, &h.project(&f.p)?, &spec).is_err());
    let key = f.authorize(&h, spec)?;
    f.accept(&h, &work, "permitted before change")?;
    h.set_trust(&f.p, 2, false)?;
    h.publication_pass(now())?;
    f.none();
    assert_eq!(h.write(|tx| tx.get("releases", &key))?["status"], "blocked");
    Ok(())
}

#[test]
fn reconcile_a_crash_between_history_commit_and_final_receipt() -> Result<()> {
    let (f, h) = fixture()?;
    let base = integration::baseline(&f.repo)?;
    let lab = h.profile().join("isolated");
    fs::create_dir_all(&lab)?;
    let mut work =
        integration::isolate(&f.repo, &lab, &id(), &base, &["docs/proof.json".to_owned()])?;
    fs::create_dir_all(work.path.join("docs"))?;
    fs::write(work.path.join("docs/proof.json"), b"verified")?;
    let patch = integration::collect(&mut work)?;
    let candidate = integration::prepare(&f.repo, &lab, &id(), &[patch])?;
    let version = "20261228-120000";
    let (provider, adapter) = paired::Provider::fixture()?;
    let target = s(&adapter, "target");
    let mut row =
        json!({"digest":"scope","commit":base.sha,"transfer":{"sha":base.sha,"version":version}});
    let bound = json!({"branch":base.branch,"adapter":adapter});
    let receipt = integration::integrate_recorded(
        &candidate,
        "Record fixture",
        &candidate.tree,
        |receipt, digest| {
            row["stamp"] = json!({"receipt":receipt,"digest":digest,"folder":candidate.folder,"scope":"scope","proof":{"confirmed":true,
            "target":target,"version":version,"connector":{"version":version,"done":true,"counts":{"items":1,"drafts":0}},"channels":[
                {"version":version,"status":"completed","build":21,"channel":"windows","upload":71},
                {"version":version,"status":"completed","build":31,"channel":"linux","upload":72}
            ]}});
            Ok(())
        },
    )?;
    let result = paired::reconcile(&f.repo, &bound, &row, &provider)?.unwrap();
    assert_eq!(result["historyCommit"], receipt.commit);
    assert_eq!(
        paired::reconcile(&f.repo, &bound, &row, &provider)?.unwrap(),
        result
    );
    let mut changed = bound.clone();
    changed["adapter"]["provider"] = json!(hash("changed"));
    assert!(paired::reconcile(&f.repo, &changed, &row, &provider).is_err());
    let mut missing = row.clone();
    missing["stamp"]["proof"]["connector"]["counts"] = Value::Null;
    assert!(paired::reconcile(&f.repo, &bound, &missing, &provider).is_err());
    let mut altered = row.clone();
    altered["stamp"]["proof"]["channels"][0]["upload"] = json!(45);
    assert!(paired::reconcile(&f.repo, &bound, &altered, &provider).is_err());
    row["stamp"]["digest"] = json!("other");
    assert!(paired::reconcile(&f.repo, &bound, &row, &provider).is_err());
    assert_eq!(git(&f.repo, &["rev-list", "--count", "HEAD"])?.trim(), "2");
    f.none();
    Ok(())
}

#[test]
fn a_new_assignment_check_cannot_be_lost_at_publication() -> Result<()> {
    let (f, h) = fixture()?;
    let work = f.plan(&h, "map")?;
    f.accept(&h, &work, "text fixture")?;
    let key = f.authorize(&h, f.spec(work.clone(), None))?;
    h.write(|tx| {
        let mut job = crate::plan::for_run(tx, &tx.get("runs", &work.run)?)?
            .into_iter()
            .find(|t| t["role"] == "implementer")
            .unwrap();
        job["criteria"] = json!(["visual"]);
        tx.put("tasks", &job)
    })?;
    h.publication_pass(now())?;
    let result = h.write(|tx| tx.get("releases", &key))?;
    assert!(s(&result, "reason").contains("visual"), "{result}");
    f.none();
    Ok(())
}

#[test]
fn require_matching_workspace_proof_even_with_a_current_commit_and_critic() -> Result<()> {
    let (f, h) = fixture()?;
    let work = f.plan(&h, "map")?;
    f.accept(&h, &work, "text fixture")?;
    let key = f.authorize(&h, f.spec(work.clone(), None))?;
    let receipt = hash(format!("{}/1:integrate", work.run));
    let original = h.write(|tx| tx.get("receipts", &receipt))?;
    for damage in ["missing", "different", "stale", "unapproved"] {
        h.write(|tx| {
            let mut record = original.clone();
            let mut evidence = tx.get("evidence", "workspace-map")?;
            let mut approval = tx.get("approvals", "accepted-map")?;
            match damage {
                "missing" => record["workspace"] = Value::Null,
                "different" => record["workspace"] = json!(hash("different workspace")),
                "stale" => evidence["status"] = json!("stale"),
                _ => {
                    evidence["status"] = json!("passed");
                    approval["evidence"] = json!([]);
                }
            }
            tx.put("receipts", &record)?;
            tx.put("evidence", &evidence)?;
            tx.put("approvals", &approval)
        })?;
        if damage != "missing" {
            h.apply(f.change(&key, "recheck"))?;
        }
        h.publication_pass(now())?;
        let result = h.write(|tx| tx.get("releases", &key))?;
        assert!(
            s(&result, "reason")
                .to_ascii_lowercase()
                .contains("workspace"),
            "{damage} {result}"
        );
        f.none();
    }
    Ok(())
}
