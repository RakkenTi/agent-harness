use super::*;
use crate::providers::{self, Evidence};
use std::{
    os::unix::fs::symlink,
    sync::{Barrier, Mutex},
};

fn setup_quota(f: &Fixture, order: &[&str]) -> Result<()> {
    let mut config = providers::settings(&f.db.db, json!({"op":"get"}))?;
    let p = &mut config["policy"];
    p["enabled"] = json!(true);
    p["order"] = json!(order);
    p["allowPrivate"] = json!(order);
    for field in ["jobMicros", "dayMicros", "monthMicros"] {
        p[field] = json!(100)
    }
    providers::settings(&f.db.db, json!({"op":"save","expected":0,"policy":p}))?;
    Ok(())
}

#[test]
fn quota_checkpoint_survives_restart_honors_verified_reset_and_keeps_sibling() -> Result<()> {
    let mut f = Fixture::open()?;
    setup_quota(&f, &["native"])?;
    let mut batch = f.db.plan_batch(
        &f.chat,
        vec![f.task("first.txt", None)?, f.task("second.txt", None)?],
    )?;
    let wait =
        json!({"kind":"subscription","lane":"native","since":100,"resetAt":500,"revision":1});
    f.db.checkpoint(
        &mut batch,
        None,
        vec![None, None],
        vec![Some("Plan exhausted".into()), None],
        vec![Some(wait), None],
    )?;
    let mut done = batch.changes[1].clone();
    done.after.text = Some("new completed sibling".into());
    f.db.retain(&f.chat, &batch.key, 1, &done)?;
    drop(f.db);
    let profile = f.tmp.path().join("profile");
    f.db = Desk::open(&profile)?;
    let saved = f.db.recovery_view(&f.chat)?;
    assert_eq!(saved["assignments"][0]["quota"]["automatic"], true);
    assert_eq!(saved["assignments"][0]["quota"]["resetAt"], 500);
    assert_eq!(saved["assignments"][1]["retained"], true);
    assert!(saved["assignments"][1]["quota"].is_null());
    let digest = saved["digest"].as_str().unwrap();
    assert!(
        f.db.held_folder(&profile, &batch.project, &f.chat, digest)?
            .1
    );
    assert!(
        f.db.held_folder(&profile, "other", &f.chat, digest)
            .is_err()
    );
    let check = |e: &[Evidence], at| {
        f.db.quota_status(&batch.project, &f.chat, digest, false, e, at)
    };
    let allowance = |time| Evidence::subscription("native", time, true, vec!["text".into()]);
    assert_eq!(check(&[], 600)?["workers"][0]["verified"], false);
    assert_eq!(
        check(&[allowance(450)], 490)?["workers"][0]["verified"],
        false
    );
    assert_eq!(
        check(&[allowance(450)], 600)?["workers"][0]["verified"],
        false
    );
    let ready = check(&[allowance(550)], 600)?;
    assert_eq!(ready["workers"][0]["verified"], true);
    assert_eq!(ready["workers"].as_array().unwrap().len(), 1);
    assert!(!ready.to_string().contains("new completed sibling"));
    assert!(
        f.db.quota_status(&batch.project, &f.chat, "wrong", true, &[], 600)
            .is_err()
    );
    assert_eq!(f.db.recovery_view(&f.chat)?, saved);
    let settings = providers::settings(&f.db.db, json!({"op":"get"}))?;
    assert_eq!(settings["recent"], json!([]));
    let mut policy = settings["policy"].clone();
    policy["resumeAllowance"] = json!(false);
    providers::settings(&f.db.db, json!({"op":"save","expected":1,"policy":policy}))?;
    let changed = check(&[allowance(550)], 600)?;
    assert_eq!(changed["workers"][0]["policyChanged"], true);
    assert_eq!(changed["workers"][0]["automatic"], false);
    assert_eq!(changed["workers"][0]["verified"], false);
    assert!(!f.root.join("second.txt").exists());
    Ok(())
}

#[test]
fn quota_dispatch_race_retains_progress_and_needs_same_pool_for_explicit_refill() -> Result<()> {
    let f = Fixture::open()?;
    setup_quota(&f, &["deepseek-api"])?;
    let mut batch = f.db.plan_batch(
        &f.chat,
        vec![f.task("first.txt", None)?, f.task("second.txt", None)?],
    )?;
    f.db.begin_recovery(&mut batch, None, vec![None, None], vec![None, None])?;
    let mut done = batch.changes[0].clone();
    done.after.text = Some("new saved sibling".into());
    f.db.retain(&f.chat, &batch.key, 0, &done)?;
    let wait = json!({"kind":"credits","lane":"deepseek-api","since":100,"revision":1,"pool":"hidden_pool","balance":5});
    assert!(
        f.db.hold_worker(&f.chat, &batch.key, 0, "Wrong".into(), wait.clone())
            .is_err()
    );
    f.db.hold_worker(&f.chat, &batch.key, 1, "Waiting for coverage".into(), wait)?;
    let view = f.db.recovery_view(&f.chat)?;
    assert_eq!(view["assignments"][0]["retained"], true);
    assert_eq!(view["assignments"][1]["quota"]["automatic"], false);
    assert!(!view.to_string().contains("hidden_pool"));
    let digest = view["digest"].as_str().unwrap();
    let check = |manual, e: Evidence| -> Result<bool> {
        let result =
            f.db.quota_status(&batch.project, &f.chat, digest, manual, &[e], 220)?;
        assert!(!result.to_string().contains("hidden_pool"));
        Ok(result["workers"][0]["verified"] == true)
    };
    let mut e = Evidence {
        pool: "hidden_pool".into(),
        ceiling_micros: Some(25),
        coverage_enforced: true,
        balance_micros: Some(30),
        ..Evidence::subscription("deepseek-api", 200, true, vec!["text".into()])
    };
    assert!(!check(false, e.clone())?);
    assert!(check(true, e.clone())?);
    e.pool = "other_pool".into();
    assert!(!check(true, e.clone())?);
    e.pool = "hidden_pool".into();
    e.balance_micros = None;
    assert!(!check(true, e)?);
    assert_eq!(
        providers::settings(&f.db.db, json!({"op":"get"}))?["recent"],
        json!([])
    );
    assert!(!f.root.join("second.txt").exists());
    Ok(())
}

struct Fixture {
    tmp: tempfile::TempDir,
    root: std::path::PathBuf,
    chat: String,
    db: Desk,
}
impl Fixture {
    fn open() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let profile = tmp.path().join("profile");
        let root = tmp.path().join("sample");
        fs::create_dir(&root)?;
        fs::write(root.join("first.txt"), "original\n")?;
        let (path, identity) = runner::folder(&root, &profile)?;
        let mut db = Desk::open(&profile)?;
        let chat = db.register(&path, &identity)?;
        Ok(Self {
            tmp,
            root,
            db,
            chat,
        })
    }
    fn task(&self, path: &str, text: Option<&str>) -> Result<Assignment> {
        let (_, _, baseline) = self.db.baseline(&self.chat, path)?;
        Ok(Assignment {
            provider: None,
            path: path.into(),
            baseline,
            content: text.map(String::from),
            instruction: if text.is_none() {
                "Write a revision".into()
            } else {
                String::new()
            },
            contains: "new".into(),
        })
    }
    fn plan(&self) -> Result<Batch> {
        let mut b = self.db.plan_batch(
            &self.chat,
            vec![
                self.task("first.txt", Some("new text\n"))?,
                self.task("added.json", Some(r#"{"new":1}"#))?,
            ],
        )?;
        b.stage(&AtomicBool::new(false), |_, _, _| {
            panic!("No CLI for local changes")
        })?;
        self.db.record_batch(&b)?;
        Ok(b)
    }
}

#[test]
fn review_checks_only_approved_files_and_rechecks_after_external_saves() -> Result<()> {
    let f = Fixture::open()?;
    let b = f.plan()?;
    let digest = b.digest()?;
    let other = f.db.new_chat(&b.project, "Other chat")?;
    assert!(f.db.verify_review(&other, &digest, "ready").is_err());
    assert!(f.db.verify_review(&f.chat, &digest, "applied").is_err());
    assert!(f.db.verify_review(&f.chat, "wrong", "ready").is_err());
    let before = f.db.verify_review(&f.chat, &digest, "ready")?;
    assert_eq!(before["files"][0]["disk"], "original");
    assert_eq!(before["files"][1]["format"], "JSON syntax");
    assert!(!f.root.join("added.json").exists());
    let path = f.root.join("first.txt");
    fs::write(&path, "Private external revision")?;
    assert!(f.db.integrate(&f.chat, &digest, "ready", "apply").is_err());
    let stale = f.db.verify_review(&f.chat, &digest, "ready")?;
    assert!(stale["files"][0]["conflict"].is_string());
    assert!(stale["files"][0]["disk"].is_null());
    assert!(!stale.to_string().contains("Private external revision"));
    assert!(!f.root.join("added.json").exists());
    fs::write(&path, "original\n")?;
    f.db.integrate(&f.chat, &digest, "ready", "apply")?;
    assert_eq!(
        f.db.verify_review(&f.chat, &digest, "applied")?["files"][0]["disk"],
        "replacement"
    );
    fs::write(&path, "Private external revision")?;
    assert!(f.db.verify_review(&f.chat, &digest, "applied")?["files"][0]["conflict"].is_string());
    assert!(f.db.integrate(&f.chat, &digest, "applied", "undo").is_err());
    assert_eq!(fs::read_to_string(path)?, "Private external revision");
    assert!(f.root.join("added.json").exists());
    Ok(())
}

#[test]
fn review_checks_format_rules_and_compares_only_matching_manifest_pairs() -> Result<()> {
    let f = Fixture::open()?;
    for (path, body) in [
        ("data.jsonl", "\"new\"\n{}not-json"),
        ("sample.ndjson", "\"new\"\n\n{}"),
        ("example.webmanifest", "[\"new\"]"),
        ("package.json", r#"{"name":"new","scripts":{"test":true}}"#),
        ("package.json", r#"{"dependencies":{"new":2}}"#),
    ] {
        let task = f.task(path, Some(body))?;
        assert!(f.db.plan_batch(&f.chat, vec![task]).is_err(), "{path}");
    }
    let mut batch = f.db.plan_batch(
        &f.chat,
        vec![
            f.task("data.JSONL", Some("\"new\"\r\n{}\r\n"))?,
            f.task(
                "package.json",
                Some(r#"{"name":"new","scripts":{"test":"never-run"}}"#),
            )?,
            f.task(
                "package-lock.json",
                Some(r#"{"name":"new","packages":{"":{"name":"old"}}}"#),
            )?,
        ],
    )?;
    batch.stage(&AtomicBool::new(false), |_, _, _| {
        panic!("Local check called worker")
    })?;
    f.db.record_batch(&batch)?;
    let report = f.db.verify_review(&f.chat, &batch.digest()?, "ready")?;
    assert_eq!(report["files"][0]["format"], "One JSON value per line");
    assert!(
        report["files"][1]["advice"]
            .as_str()
            .unwrap()
            .contains("disagree")
    );
    assert!(!report.to_string().contains("never-run"));
    assert!(!f.root.join("package.json").exists());
    Ok(())
}

#[test]
fn review_identifies_partial_application_and_refuses_replaced_parent() -> Result<()> {
    let f = Fixture::open()?;
    let b = f.plan()?;
    let digest = b.digest()?;
    f.db.transition(&digest, "ready", "applying")?;
    b.slots()?[0].apply(&b.changes[0].before, &b.changes[0].after, &b.scratch(0)?)?;
    let report = f.db.verify_review(&f.chat, &digest, "applying")?;
    assert_eq!(report["files"][0]["disk"], "replacement");
    assert_eq!(report["files"][1]["disk"], "original");
    fs::rename(&f.root, f.tmp.path().join("moved"))?;
    fs::create_dir(&f.root)?;
    let report = f.db.verify_review(&f.chat, &digest, "applying")?;
    assert!(
        report["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["conflict"].is_string())
    );
    assert!(
        f.db.integrate(&f.chat, &digest, "applying", "apply")
            .is_err()
    );
    assert!(
        f.db.integrate(&f.chat, &digest, "applying", "undo")
            .is_err()
    );
    assert!(fs::read_dir(&f.root)?.next().is_none());
    Ok(())
}

#[test]
fn approved_batch_survives_restart_and_only_exact_bytes_are_undone() -> Result<()> {
    let mut f = Fixture::open()?;
    let b = f.plan()?;
    let digest = b.digest()?;
    let first = f.root.join("first.txt");
    let added = f.root.join("added.json");
    assert_eq!(fs::read_to_string(&first)?, "original\n");
    assert!(!added.exists());
    let wrong = f.db.new_chat(&b.project, "Another chat")?;
    assert!(f.db.snapshot(Some(&wrong), None)?["edits"]["digest"].is_null());
    assert_eq!(
        f.db.snapshot(Some(&wrong), None)?["edits"]["changes"],
        json!([])
    );
    assert!(f.db.integrate(&wrong, &digest, "ready", "apply").is_err());
    assert!(f.db.integrate(&f.chat, "wrong", "ready", "apply").is_err());
    fs::write(&added, "unrelated")?;
    assert!(f.db.integrate(&f.chat, &digest, "ready", "apply").is_err());
    assert_eq!(fs::read_to_string(&first)?, "original\n");
    fs::remove_file(&added)?;
    f.db.integrate(&f.chat, &digest, "ready", "apply")?;
    assert_eq!(fs::read_to_string(&first)?, "new text\n");
    assert_eq!(fs::read_to_string(&added)?, r#"{"new":1}"#);
    assert!(f.db.integrate(&f.chat, &digest, "ready", "apply").is_err());
    drop(f.db);
    f.db = Desk::open(&f.tmp.path().join("profile"))?;
    assert_eq!(
        f.db.snapshot(Some(&f.chat), None)?["edits"]["status"],
        "applied"
    );
    fs::write(&first, "later user changes")?;
    assert!(f.db.integrate(&f.chat, &digest, "applied", "undo").is_err());
    assert!(added.exists());
    fs::write(&first, "new text\n")?;
    f.db.integrate(&f.chat, &digest, "applied", "undo")?;
    assert_eq!(fs::read_to_string(&first)?, "original\n");
    assert!(!added.exists());
    assert!(f.db.current(&b.project)?.is_none());
    Ok(())
}

#[test]
fn interrupted_apply_can_finish_or_restore_without_a_retry_worker() -> Result<()> {
    for op in ["apply", "undo"] {
        let f = Fixture::open()?;
        let b = f.plan()?;
        let digest = b.digest()?;
        f.db.transition(&digest, "ready", "applying")?;
        b.slots()?[0].apply(&b.changes[0].before, &b.changes[0].after, &b.scratch(0)?)?;
        drop(f.db);
        let db = Desk::open(&f.tmp.path().join("profile"))?;
        assert_eq!(db.edit_view(&b.project, &f.chat)?["status"], "applying");
        db.integrate(&f.chat, &digest, "applying", op)?;
        assert_eq!(f.root.join("added.json").exists(), op == "apply");
        assert_eq!(
            fs::read_to_string(f.root.join("first.txt"))?,
            if op == "apply" {
                "new text\n"
            } else {
                "original\n"
            }
        );
    }
    Ok(())
}

#[test]
fn bounded_workers_run_in_disjoint_snapshots_and_stop_before_application() -> Result<()> {
    let f = Fixture::open()?;
    let barrier = Barrier::new(3);
    let dirs = Mutex::new(HashSet::new());
    let mut b = f.db.plan_batch(
        &f.chat,
        vec![
            f.task("first.txt", None)?,
            f.task("second.txt", None)?,
            f.task("third.txt", None)?,
        ],
    )?;
    b.stage(&AtomicBool::new(false), |_, dir, prompt| {
        barrier.wait();
        assert!(dirs.lock().unwrap().insert(dir.to_path_buf()));
        assert!(!dir.starts_with(&f.root));
        assert_eq!(
            dir.join("original.txt").exists(),
            prompt.contains("first.txt")
        );
        Ok(r#"{"content":"new proposal"}"#.into())
    })?;
    assert!(dirs.lock().unwrap().iter().all(|p| !p.exists()));
    assert!(!f.root.join("second.txt").exists());
    assert!(
        b.stage(&AtomicBool::new(true), |_, _, _| panic!("cancelled"))
            .is_err()
    );
    assert!(
        b.stage(&AtomicBool::new(false), |_, _, _| Ok(
            r#"{"content":"missing required phrase"}"#.into()
        ))
        .is_err()
    );
    assert!(f.db.current(&b.project)?.is_none());
    Ok(())
}

#[test]
fn changes_reject_paths_credentials_duplicates_and_invalid_files() -> Result<()> {
    let f = Fixture::open()?;
    let original = f.root.join("first.txt");
    symlink(&original, f.root.join("linked.txt"))?;
    symlink(f.tmp.path(), f.root.join("nested"))?;
    for path in [
        "../secret",
        "/absolute",
        "nested/hidden",
        "linked.txt",
        ".git/config",
        ".env",
        "key.pem",
        "x//y",
    ] {
        assert!(f.db.file(&f.chat, path).is_err(), "{path}");
    }
    fs::write(
        f.root.join("notes.txt"),
        "password = 'sensitive fixture value'",
    )?;
    assert!(f.db.file(&f.chat, "notes.txt").is_err());
    for text in [
        "",
        "new\n<<<<<<< HEAD",
        "new\0bad",
        "new password = 'sensitive fixture value'",
    ] {
        assert!(
            f.db.plan_batch(&f.chat, vec![f.task("first.txt", Some(text))?])
                .is_err()
        );
    }
    assert!(
        f.db.plan_batch(&f.chat, vec![f.task("example.json", Some("new"))?])
            .is_err()
    );
    for n in [2, 4] {
        let tasks = (0..n)
            .map(|_| f.task("first.txt", None))
            .collect::<Result<Vec<_>>>()?;
        assert!(f.db.plan_batch(&f.chat, tasks).is_err());
    }
    let old = f.task("first.txt", None)?;
    fs::write(&original, "changed")?;
    assert!(f.db.plan_batch(&f.chat, vec![old]).is_err());
    fs::hard_link(&original, f.root.join("other.txt"))?;
    assert!(f.db.file(&f.chat, "first.txt").is_err());
    Ok(())
}

#[test]
fn group_mismatch_with_identical_text_and_mode_blocks_apply_and_undo() -> Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    for (state, action, mode) in [("ready", "apply", 0o640), ("applied", "undo", 0o660)] {
        let f = Fixture::open()?;
        let path = f.root.join("first.txt");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        let mut batch = f.plan()?;
        let digest = batch.digest()?;
        if action == "undo" {
            f.db.integrate(&f.chat, &digest, "ready", "apply")?;
        }
        let meta = fs::metadata(&path)?;
        let text = fs::read(&path)?;
        assert_eq!(meta.mode() & 0o777, mode);
        // Model a journal from a different group without chown privileges.
        // Keep its checksum valid to exercise file preflight, not corruption.
        let change = &mut batch.changes[0];
        change.before.access.gid = meta.gid() ^ 1;
        change.after.access.gid = change.before.access.gid;
        let other = batch.digest()?;
        f.db.db.execute(
            "UPDATE edit_batches SET body=?,digest=? WHERE digest=?",
            params![serde_json::to_string(&batch)?, other, digest],
        )?;
        f.db.reviewed(&f.chat, &other, state, action)?;
        assert!(f.db.integrate(&f.chat, &other, state, action).is_err());
        assert_eq!(fs::metadata(&path)?.ino(), meta.ino());
        assert_eq!(fs::metadata(&path)?.gid(), meta.gid());
        assert_eq!(fs::read(&path)?, text);
        assert_eq!(f.root.join("added.json").exists(), action == "undo");
        assert_eq!(f.db.current(&batch.project)?.unwrap().1, state);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn extended_attributes_and_acls_block_apply_and_undo_without_losing_metadata() -> Result<()> {
    use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
    // Valid Linux POSIX ACL with a named user. Keep the mode identical so
    // a check of permission bits alone would miss the access policy change.
    let mut acl = 2u32.to_le_bytes().to_vec();
    for (tag, perm, id) in [
        (1u16, 6u16, u32::MAX),
        (2, 4, unsafe { libc::geteuid() }),
        (4, 4, u32::MAX),
        (16, 4, u32::MAX),
        (32, 4, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(perm.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    for (name, value) in [
        (c"user.review", b"fixture".as_slice()),
        (c"system.posix_acl_access", acl.as_slice()),
    ] {
        for undo in [false, true] {
            let f = Fixture::open()?;
            let path = f.root.join("first.txt");
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
            let b = f.plan()?;
            let digest = b.digest()?;
            if undo {
                f.db.integrate(&f.chat, &digest, "ready", "apply")?;
            }
            let file = fs::File::open(&path)?;
            let fd = file.as_raw_fd();
            let original = fs::read(&path)?;
            let mode = file.metadata()?.mode();
            let rc = unsafe {
                libc::fsetxattr(fd, name.as_ptr(), value.as_ptr().cast(), value.len(), 0)
            };
            if rc != 0 {
                return Err(std::io::Error::last_os_error())
                    .context("Cannot set the fixture attribute");
            }
            assert_eq!(file.metadata()?.mode(), mode);
            assert!(f.db.file(&f.chat, "first.txt").is_err());
            let (state, action) = if undo {
                ("applied", "undo")
            } else {
                ("ready", "apply")
            };
            assert!(f.db.integrate(&f.chat, &digest, state, action).is_err());
            assert_eq!(fs::metadata(&path)?.ino(), file.metadata()?.ino());
            assert_eq!(fs::read(&path)?, original);
            assert_eq!(f.root.join("added.json").exists(), undo);
            let mut data = vec![0u8; value.len()];
            let n =
                unsafe { libc::fgetxattr(fd, name.as_ptr(), data.as_mut_ptr().cast(), data.len()) };
            assert_eq!(n, value.len() as isize);
            assert_eq!(data, value);
        }
    }
    Ok(())
}

#[test]
fn quota_hold_never_masks_a_real_sibling_failure() -> Result<()> {
    let f = Fixture::open()?;
    let mut batch = f.db.plan_batch(
        &f.chat,
        vec![f.task("first.txt", None)?, f.task("second.txt", None)?],
    )?;
    let err = batch
        .stage_with(
            &AtomicBool::new(false),
            &[Some("Waiting".into()), None],
            |slot, _, _| {
                assert_eq!(slot, 1);
                anyhow::bail!("Sibling interrupted.")
            },
            |_, _| panic!("Nothing to save"),
            |_, _| {},
        )
        .unwrap_err();
    assert!(!err.is::<Held>());
    assert!(err.to_string().contains("Assignment 2 failed"));
    Ok(())
}

#[test]
fn failed_worker_does_not_cancel_siblings_and_retry_skips_retained_proposals() -> Result<()> {
    let mut f = Fixture::open()?;
    let mut batch = f.db.plan_batch(
        &f.chat,
        vec![f.task("first.txt", None)?, f.task("other.txt", None)?],
    )?;
    let lane = crate::providers::Selection {
        revision: 1,
        team: None,
        order: Some(vec![]),
    };
    f.db.begin_recovery(
        &mut batch,
        None,
        vec![Some(lane.clone()), None],
        vec![Some("Worker held".into()), None],
    )?;
    let previous = f.db.recovery_view(&f.chat)?;
    let key = batch.key.clone();
    let cancelled = AtomicBool::new(false);
    let desk = Mutex::new(f.db);
    let result = batch.stage_with(
        &cancelled,
        &[Some("Plan held".into()), None],
        |slot, _, _| {
            assert_eq!(slot, 1, "Never stage a paused worker");
            std::thread::sleep(std::time::Duration::from_millis(25));
            Ok(json!({"content":"new sibling"}).to_string())
        },
        |slot, change| desk.lock().unwrap().retain(&f.chat, &key, slot, change),
        |_, _| {},
    );
    assert!(result.unwrap_err().is::<Held>());
    assert!(!cancelled.load(Ordering::Acquire));
    drop(desk);
    f.db = Desk::open(&f.tmp.path().join("profile"))?;
    let pending = f.db.snapshot(Some(&f.chat), None)?["recovery"].clone();
    let rows = &pending["assignments"];
    assert_eq!(rows[0]["provider"], json!(lane));
    assert_eq!(rows[0]["hold"], "Worker held");
    assert_eq!(rows[1]["retained"], true);
    assert_eq!(rows[1]["content"], "new sibling");
    let wrong = f.db.new_chat(&batch.project, "Other")?;
    assert!(f.db.recovery_view(&wrong)?.is_null());
    let digest = pending["digest"].as_str().unwrap();
    assert!(f.db.clear_recovery(&wrong, digest).is_err());
    assert!(
        f.db.clear_recovery(&f.chat, previous["digest"].as_str().unwrap())
            .is_err()
    );
    let tasks = || {
        (0..2)
            .map(|i| Assignment {
                path: rows[i]["path"].as_str().unwrap().into(),
                baseline: rows[i]["baseline"].as_str().unwrap().into(),
                provider: None,
                content: rows[i]["content"].as_str().map(str::to_owned),
                instruction: if i == 0 {
                    "Try a shorter text.".into()
                } else {
                    String::new()
                },
                contains: "new".into(),
            })
            .collect()
    };
    fs::write(f.root.join("other.txt"), "external")?;
    assert!(f.db.plan_batch(&f.chat, tasks()).is_err());
    fs::remove_file(f.root.join("other.txt"))?;
    let mut retry = f.db.plan_batch(&f.chat, tasks())?;
    assert!(
        f.db.begin_recovery(&mut retry, None, vec![None, None], vec![None, None])
            .is_err()
    );
    f.db.begin_recovery(&mut retry, Some(digest), vec![None, None], vec![None, None])?;
    assert!(retry.changes[1].retained.is_some());
    retry.stage(&AtomicBool::new(false), |i, _, _| {
        assert_eq!(i, 0, "must not repeat completed work");
        Ok(json!({"content":"new first"}).to_string())
    })?;
    assert!(!f.root.join("other.txt").exists());
    f.db.record_batch(&retry)?;
    assert!(f.db.recovery_view(&f.chat)?.is_null());
    f.db.integrate(&f.chat, &retry.digest()?, "ready", "apply")?;
    assert_eq!(fs::read_to_string(f.root.join("other.txt"))?, "new sibling");
    f.db.integrate(&f.chat, &retry.digest()?, "applied", "undo")?;
    assert!(!f.root.join("other.txt").exists());
    assert_eq!(fs::read_to_string(f.root.join("first.txt"))?, "original\n");
    Ok(())
}

#[test]
fn eight_assignments_obey_the_concurrency_limit_preserve_order_and_stop() -> Result<()> {
    use std::sync::atomic::AtomicUsize;
    let f = Fixture::open()?;
    let tasks = |count| {
        (0..count)
            .map(|i| f.task(&format!("task{i}.txt"), None))
            .collect::<Result<Vec<_>>>()
    };
    assert!(f.db.plan_batch(&f.chat, tasks(9)?).is_err());
    let mut b = f.db.plan_batch(&f.chat, tasks(8)?)?;
    assert_eq!(b.parallel(), 3);
    assert!(
        !serde_json::to_value(&b)?
            .as_object()
            .unwrap()
            .contains_key("parallel")
    );
    assert!(b.set_parallel(Some(0)).is_err());
    assert!(b.set_parallel(Some(9)).is_err());
    b.set_parallel(Some(2))?;
    let active = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let calls = AtomicUsize::new(0);
    let pair = Barrier::new(2);
    b.stage(&AtomicBool::new(false), |slot, _, _| {
        calls.fetch_add(1, Ordering::SeqCst);
        peak.fetch_max(active.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        if slot < 2 {
            pair.wait();
        }
        if slot == 0 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        active.fetch_sub(1, Ordering::SeqCst);
        Ok(json!({"content":format!("new {slot}")}).to_string())
    })?;
    assert_eq!(peak.load(Ordering::SeqCst), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    for (i, c) in b.changes.iter().enumerate() {
        assert_eq!(c.after.text, Some(format!("new {i}")));
    }
    b.set_parallel(Some(1))?;
    let stop = AtomicBool::new(false);
    assert!(
        b.stage(&stop, |slot, _, _| {
            assert_eq!(slot, 0);
            stop.store(true, Ordering::Release);
            Ok(json!({"content":"new"}).to_string())
        })
        .is_err()
    );
    assert!(f.db.current(&b.project)?.is_none());
    Ok(())
}
