//! Exercise real renames and process-reopen boundaries using an isolated profile.
use super::*;
use crate::projects;

struct Fixture {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    profile: PathBuf,
    project: String,
}

impl Fixture {
    fn new() -> Result<(Self, Harness)> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("project");
        let profile = tmp.path().join("profile");
        fs::create_dir(&repo)?;
        git(&repo, &["init", "-b", "main"])?;
        git(&repo, &["config", "core.autocrlf", "false"])?;
        fs::write(
            repo.join("notes.txt"),
            b"first\n2\n3\n4\n5\n6\n7\n8\n9\n10\nlast\n",
        )?;
        git(&repo, &["add", "notes.txt"])?;
        git(
            &repo,
            &[
                "-c",
                "user.name=Local",
                "-c",
                "user.email=lab@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "initial",
            ],
        )?;
        let h = Harness::open(&profile)?;
        let p = h.write(|tx| projects::add(tx, repo.to_str().unwrap(), h.profile()))?;
        let project = p.as_str().unwrap().to_owned();
        h.set_trust(&project, 1, true)?;
        let f = Self {
            _tmp: tmp,
            repo,
            profile,
            project,
        };
        fs::write(f.file(), INITIAL)?;
        Ok((f, h))
    }
    fn file(&self) -> PathBuf {
        self.repo.join("notes.txt")
    }
    fn review(&self, h: &Harness, op: &str, token: &str) -> Result<Value> {
        let mut r = ReviewRequest {
            path: "notes.txt".into(),
            source: "working".into(),
            op: op.into(),
            token: token.into(),
            ..Default::default()
        };
        if op == "restore" {
            let diff = self.review(h, "inspect", "")?;
            assert_eq!(diff["hunks"].as_array().unwrap().len(), 2);
            r.digest = s(&diff, "digest").into();
            r.hunk = Some(0);
        }
        h.review(&self.project, r)
    }
    fn points(&self, h: &Harness) -> Result<Vec<Value>> {
        let summary = self.review(h, "summary", "")?;
        Ok(summary["restores"]
            .as_array()
            .context("Restore action missing after reopen")?
            .clone())
    }
    fn reopen(&self, h: Harness) -> Result<Harness> {
        drop(h);
        Harness::open(&self.profile)
    }
}
const INITIAL: &[u8] = b"changed\n2\n3\n4\n5\n6\n7\n8\n9\n10\nkept edit\n";
const AFTER: &[u8] = b"first\n2\n3\n4\n5\n6\n7\n8\n9\n10\nkept edit\n";

#[test]
fn manual_restore_and_undo_survive_reopen() -> Result<()> {
    let (f, h) = Fixture::new()?;
    let result = f.review(&h, "restore", "")?;
    let h = f.reopen(h)?;
    assert_eq!(fs::read(f.file())?, AFTER);
    let points = f.points(&h)?;
    assert_eq!(points.len(), 1);
    assert_eq!(points[0]["token"], result["id"]);
    assert_eq!(points[0]["status"], "saved");
    f.review(&h, "undoRestore", s(&points[0], "token"))?;
    let h = f.reopen(h)?;
    assert_eq!(fs::read(f.file())?, INITIAL);
    assert!(f.points(&h)?.is_empty());
    Ok(())
}

#[test]
fn interrupted_manual_transfers_reconcile_at_every_boundary() -> Result<()> {
    for undo in [false, true] {
        for phase in ["renamed", "replaced", "recording"] {
            for later in [false, true] {
                let (f, h) = Fixture::new()?;
                let point = if undo {
                    f.review(&h, "restore", "")?
                } else {
                    Value::Null
                };
                transaction::INTERRUPT_REVIEW.set(Some(phase));
                let err = f
                    .review(
                        &h,
                        if undo { "undoRestore" } else { "restore" },
                        s(&point, "id"),
                    )
                    .unwrap_err();
                assert!(format!("{err:#}").contains("interrupted review"), "{err:#}");
                assert_eq!(f.file().exists(), phase != "renamed");
                if later {
                    fs::write(f.file(), b"later user save")?;
                }
                let h = f.reopen(h)?;
                let expected = if later {
                    b"later user save".as_slice()
                } else if undo {
                    INITIAL
                } else {
                    AFTER
                };
                assert_eq!(fs::read(f.file())?, expected, "{phase}, undo={undo}");
                let again = f.reopen(h)?;
                assert_eq!(fs::read(f.file())?, expected);
                let actions = f.points(&again)?;
                if later {
                    assert_eq!(actions[0]["status"], "preserved");
                    assert!(
                        f.review(&again, "undoRestore", s(&actions[0], "token"))
                            .is_err()
                    );
                    assert_eq!(fs::read(f.file())?, expected);
                } else if !undo {
                    assert_eq!(actions[0]["status"], "saved");
                    f.review(&again, "undoRestore", s(&actions[0], "token"))?;
                    assert_eq!(fs::read(f.file())?, INITIAL);
                } else {
                    assert!(actions.is_empty());
                }
                println!(
                    "Restoration phase {phase}, undo {undo}, newer save {later}, verified after two reopens"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn manual_recovery_requires_verified_copies_and_current_permission() -> Result<()> {
    let (f, h) = Fixture::new()?;
    transaction::INTERRUPT_REVIEW.set(Some("renamed"));
    assert!(f.review(&h, "restore", "").is_err());
    let point = f.points(&h)?.remove(0);
    let token = s(&point, "token");
    let backup = f
        .profile
        .join("recovery")
        .join(&f.project)
        .join(token)
        .join("after");
    assert_eq!(fs::read(&backup)?, AFTER);
    fs::write(&backup, b"corrupt")?;
    let h = f.reopen(h)?;
    assert_eq!(f.points(&h)?[0]["status"], "restoring");
    assert!(h.write(|tx| require_clear(tx, &f.project)).is_err());
    assert!(crate::update::idle::persisted(&*h.db()?)?.is_some());
    assert!(f.review(&h, "retryRestore", token).is_err());
    assert!(!f.file().exists());
    fs::write(&backup, AFTER)?;
    h.set_trust(&f.project, 2, false)?;
    let h = f.reopen(h)?;
    assert!(!f.file().exists());
    assert!(f.review(&h, "retryRestore", token).is_err());
    h.set_trust(&f.project, 3, true)?;
    let h = f.reopen(h)?;
    assert_eq!(f.points(&h)?[0]["status"], "restoring");
    assert!(!f.file().exists());
    f.review(&h, "retryRestore", token)?;
    assert_eq!(fs::read(f.file())?, AFTER);
    assert_eq!(f.points(&h)?[0]["status"], "saved");
    h.write(|tx| require_clear(tx, &f.project))?;
    assert!(crate::update::idle::persisted(&*h.db()?)?.is_none());
    f.review(&h, "undoRestore", token)?;
    assert_eq!(fs::read(f.file())?, INITIAL);
    Ok(())
}

impl Fixture {
    fn saved_copy(&self, token: &str, name: &str) -> Result<Vec<u8>> {
        Ok(fs::read(
            self.profile
                .join("recovery")
                .join(&self.project)
                .join(token)
                .join(name),
        )?)
    }

    fn stage(&self) -> Result<String> {
        git(&self.repo, &["ls-files", "--stage"])
    }

    fn advance(&self) -> Result<()> {
        git(
            &self.repo,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=lab@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                "Move HEAD without changing the reviewed file",
            ],
        )?;
        Ok(())
    }
}

#[test]
fn working_review_is_bound_to_the_branch_and_head() -> Result<()> {
    for different_branch in [true, false] {
        let (f, h) = Fixture::new()?;
        let inspected = f.review(&h, "inspect", "")?;
        let index = f.stage()?;
        if different_branch {
            git(&f.repo, &["checkout", "-b", "another"])?;
        } else {
            f.advance()?;
        }
        let result = h.review(
            &f.project,
            ReviewRequest {
                path: "notes.txt".into(),
                source: "working".into(),
                op: "restore".into(),
                digest: s(&inspected, "digest").into(),
                hunk: Some(0),
                ..Default::default()
            },
        );
        assert!(
            result.is_err(),
            "Applied a stale review to a different checkout"
        );
        assert_ne!(inspected["digest"], f.review(&h, "inspect", "")?["digest"]);
        assert_eq!(fs::read(f.file())?, INITIAL);
        assert_eq!(f.stage()?, index);
        assert!(f.points(&h)?.is_empty());
        f.review(&h, "restore", "")?;
        assert_eq!(fs::read(f.file())?, AFTER);
    }
    Ok(())
}

#[test]
fn saved_undo_never_moves_between_checkouts() -> Result<()> {
    for change in ["branch", "commit", "both", "detached", "index"] {
        let (f, h) = Fixture::new()?;
        let restored = f.review(&h, "restore", "")?;
        let token = s(&restored, "id");
        match change {
            "branch" => {
                git(&f.repo, &["checkout", "-b", "other"])?;
            }
            "commit" => f.advance()?,
            "both" => {
                git(&f.repo, &["checkout", "-b", "other"])?;
                f.advance()?;
            }
            "detached" => {
                git(&f.repo, &["checkout", "--detach"])?;
            }
            "index" => {
                git(&f.repo, &["add", "notes.txt"])?;
            }
            _ => unreachable!(),
        }
        let index = f.stage()?;
        let h = f.reopen(h)?;
        let result = f.review(&h, "undoRestore", token);
        assert!(result.is_err(), "Undo crossed a {change} change");
        assert!(f.points(&h)?.iter().all(|p| p["status"] != "saved"));
        assert_eq!(fs::read(f.file())?, AFTER);
        assert_eq!(f.stage()?, index);
        assert_eq!(f.saved_copy(token, "before")?, INITIAL);
        assert_eq!(f.saved_copy(token, "after")?, AFTER);
        if change == "branch" || change == "both" || change == "detached" {
            git(&f.repo, &["checkout", "main"])?;
            let h = f.reopen(h)?;
            assert_eq!(f.points(&h)?[0]["token"], token);
            f.review(&h, "undoRestore", token)?;
            assert_eq!(fs::read(f.file())?, INITIAL);
            assert_eq!(f.stage()?, index);
        }
    }
    Ok(())
}

#[test]
fn manual_restore_leaves_a_busy_index_and_unrelated_staging_intact() -> Result<()> {
    let (f, h) = Fixture::new()?;
    fs::write(f.repo.join("other.txt"), b"unrelated staged change\n")?;
    git(&f.repo, &["add", "other.txt"])?;
    let index = transaction::index_path(&f.repo)?;
    let staged = fs::read(&index)?;
    let lock = index.with_extension("lock");
    fs::write(&lock, b"other operation")?;
    assert!(f.review(&h, "restore", "").is_err());
    assert_eq!(fs::read(f.file())?, INITIAL);
    assert_eq!(fs::read(&lock)?, b"other operation");
    assert_eq!(fs::read(&index)?, staged);
    assert!(f.points(&h)?.is_empty());
    fs::remove_file(&lock)?;
    let token = f.review(&h, "restore", "")?;
    assert!(!lock.exists());
    assert_eq!(fs::read(&index)?, staged);
    f.review(&h, "undoRestore", s(&token, "id"))?;
    assert!(!lock.exists());
    assert_eq!(fs::read(f.file())?, INITIAL);
    assert_eq!(fs::read(&index)?, staged);
    Ok(())
}

#[test]
fn interrupted_manual_recovery_waits_for_the_reviewed_checkout() -> Result<()> {
    for undo in [false, true] {
        let (f, h) = Fixture::new()?;
        let saved = if undo {
            f.review(&h, "restore", "")?
        } else {
            Value::Null
        };
        transaction::INTERRUPT_REVIEW.set(Some("renamed"));
        assert!(
            f.review(
                &h,
                if undo { "undoRestore" } else { "restore" },
                s(&saved, "id")
            )
            .is_err()
        );
        let token = s(&f.points(&h)?[0], "token").to_owned();
        let index = f.stage()?;
        assert!(!f.file().exists());
        git(&f.repo, &["checkout", "-b", "hold"])?;
        assert!(!f.file().exists());
        let h = f.reopen(h)?;
        assert!(!f.file().exists(), "Recovered into a different branch");
        assert_eq!(f.points(&h)?[0]["status"], "checkout");
        assert_eq!(f.points(&h)?[0]["revision"]["ref"], "refs/heads/main");
        assert!(f.review(&h, "retryRestore", &token).is_err());
        assert!(h.write(|tx| require_clear(tx, &f.project)).is_err());
        let h = f.reopen(h)?;
        assert!(!f.file().exists());
        assert_eq!(f.stage()?, index);
        assert_eq!(f.saved_copy(&token, "before")?, INITIAL);
        assert_eq!(f.saved_copy(&token, "after")?, AFTER);
        git(&f.repo, &["checkout", "main"])?;
        let h = f.reopen(h)?;
        assert_eq!(fs::read(f.file())?, if undo { INITIAL } else { AFTER });
        assert_eq!(f.stage()?, index);
        h.write(|tx| require_clear(tx, &f.project))?;
    }
    Ok(())
}

#[test]
fn restore_and_undo_preserve_saves_from_delete_shared_writers() -> Result<()> {
    use std::{io::Write, os::windows::fs::OpenOptionsExt};
    for undo in [false, true] {
        let (f, h) = Fixture::new()?;
        let prior = if undo {
            f.review(&h, "restore", "")?
        } else {
            Value::Null
        };
        let mut writer = fs::File::options()
            .write(true)
            .share_mode(7)
            .open(f.file())?;
        let result = f.review(
            &h,
            if undo { "undoRestore" } else { "restore" },
            s(&prior, "id"),
        );
        writer.set_len(0)?;
        writer.write_all(b"new editor save")?;
        writer.sync_all()?;
        drop(writer);
        assert_eq!(
            fs::read(f.file())?,
            b"new editor save",
            "Lost a manual-review save"
        );
        assert!(result.is_err());
        let _h = f.reopen(h)?;
        assert_eq!(fs::read(f.file())?, b"new editor save");
    }
    Ok(())
}

#[test]
fn reopened_restore_retains_a_backup_with_a_delete_shared_writer() -> Result<()> {
    use std::{io::Write, os::windows::fs::OpenOptionsExt};
    let (f, h) = Fixture::new()?;
    transaction::INTERRUPT_REVIEW.set(Some("replaced"));
    f.review(&h, "restore", "").unwrap_err();
    let backup = fs::read_dir(&f.repo)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|s| s == "backup"))
        .context("No moved original")?;
    let mut writer = fs::File::options()
        .append(true)
        .share_mode(7)
        .open(&backup)?;
    let h = f.reopen(h)?;
    writer.write_all(b"retained later save")?;
    writer.sync_all()?;
    drop(writer);
    let _h = f.reopen(h)?;
    assert!(
        backup.exists(),
        "The outstanding editor's file was discarded"
    );
    assert!(fs::read(&backup)?.ends_with(b"retained later save"));
    assert_eq!(fs::read(f.file())?, AFTER);
    Ok(())
}
