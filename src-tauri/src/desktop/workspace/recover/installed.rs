//! Prepare bundled tools after successful startup. The private receipt keeps a
//! later startup from silently undoing deletions. Only the app supplies bytes.
use super::*;
use crate::store::{Tx, hash};
use semver::Version;

// An internal collection, excluded from renderer snapshots and event replay.
const COLLECTION: &str = "companionInstall";
const ID: &str = "creative";

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Installation {
    id: String,
    version: String,
    location: String,
    workspace: String,
    tools: String,
}

fn binding(profile: &Path, base: &Path) -> Result<String> {
    Ok(hash(serde_json::to_vec(&(profile, location(base)?))?))
}

pub(super) fn forget(tx: &Tx<'_>) -> Result<()> {
    tx.remove(COLLECTION, ID)
}

// Called only after verifying both kits under CHANGE. A repair while disabled
// leaves the hold in place and never enrolls a profile in automatic installation.
pub(super) fn remember(h: &Harness, base: &Path, kits: &[Kit<'_>; 2], version: &str) -> Result<()> {
    h.write(|tx| record(tx, base, kits, version))
}

pub(super) fn record(tx: &Tx<'_>, base: &Path, kits: &[Kit<'_>; 2], version: &str) -> Result<()> {
    if held(&tx.get("settings", "global")?) {
        return forget(tx);
    }
    let record = serde_json::to_value(Installation {
        id: ID.to_owned(),
        version: version.to_owned(),
        location: binding(tx.1, base)?,
        workspace: kits[0].pin.to_owned(),
        tools: kits[1].pin.to_owned(),
    })?;
    tx.put(COLLECTION, &record)
}

pub(super) fn migrate(
    h: &Harness,
    base: &Path,
    kits: &[Kit<'_>; 2],
    version: &str,
) -> Result<bool> {
    let (blocked, record) = h.write(|tx| {
        let settings = tx.get("settings", "global")?;
        let blocked = held(&settings)
            || ["pluginSafeMode", "maintenancePending"]
                .iter()
                .any(|key| settings.get(*key).is_some_and(|v| v != false));
        Ok((blocked, tx.find(COLLECTION, ID)?))
    })?;
    if blocked {
        return Ok(false);
    }
    let Some(raw) = record else {
        // New and legacy profiles get the same preflight as an explicit repair.
        // Enroll an intact pair too, so its later removal stays visible.
        let changed = recover(base, kits, false)?;
        remember(h, base, kits, version)?;
        return Ok(changed);
    };
    let old: Installation = serde_json::from_value(raw)?;
    let prior = [old.workspace.as_str(), old.tools.as_str()];
    if old.id != ID
        || prior == [kits[0].pin, kits[1].pin]
        || old.location != binding(h.profile(), base)?
        || Version::parse(version)? <= Version::parse(&old.version)?
    {
        return Ok(false);
    }

    let base = location(base)?;
    let _dir = lock_directory(&base)?;
    let mut previous = Vec::new();
    for (kit, pin) in kits.iter().zip(prior) {
        let old = Kit { pin, ..*kit };
        // Validate the full digest before deriving a path. Reject even a
        // dangling inactive entry. Hold the old files through installation.
        let (_, inactive) = old.paths(&base)?;
        ensure!(
            matches!(inactive.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        );
        previous.extend(bundle(&base, pin, old.prefix, old.entry)?.1);
    }

    // Both old folders remain available for rollback. Recovery preflights the
    // entire new pair and only publishes missing, verified, versioned folders.
    let changed = recover(&base, kits, false)?;
    remember(h, &base, kits, version)?;
    Ok(changed)
}

/// Run after startup health has committed. Failure must leave the main app
/// usable and the existing manual installation and recovery controls available.
pub(crate) fn carry_forward(h: &Harness) {
    if WORKSPACE.is_empty() || TOOLS.is_empty() || crate::update::check_id().is_some() {
        return;
    }
    let Ok(_permit) = ipc(h, false) else { return };
    let Ok(_lock) = guard() else { return };
    if let Ok(exe) = std::env::current_exe()
        && let Some(base) = exe.parent()
    {
        let _ = migrate(h, base, &bundled(), crate::feed::installed());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn with_kits(test: impl FnOnce([Kit<'_>; 2], [Kit<'_>; 2]) -> Result<()>) -> Result<()> {
        let manifest =
            |bytes: &[u8]| serde_json::to_vec(&serde_json::json!({"files":{"item":hash(bytes)}}));
        let (a, b) = (manifest(b"old")?, manifest(b"new")?);
        let (old, new) = (hash(&a), hash(&b));
        let initial: [(&str, &[u8]); 2] = [("contents.json", &a), ("item", b"old")];
        let next: [(&str, &[u8]); 2] = [("contents.json", &b), ("item", b"new")];
        let names = ["Workspace", "Tools"];
        test(
            names.map(|prefix| Kit {
                prefix,
                entry: "item",
                pin: &old,
                files: &initial,
            }),
            names.map(|prefix| Kit {
                prefix,
                entry: "item",
                pin: &new,
                files: &next,
            }),
        )
    }

    #[test]
    fn offline_install_requires_exclusive_ownership_and_preserves_the_workspace() -> Result<()> {
        with_kits(|old, _| {
            let (root, app) = (tempdir()?, tempdir()?);
            let (profile, base) = (root.path(), app.path());
            assert!(offline::install(profile, base, &old).is_err());
            let db = profile.join("workspace.sqlite");
            assert!(!db.exists());
            let h = Harness::open(profile)?;
            h.write(|tx| {
                let project = tx.list("projects")?[0]["id"].clone();
                tx.put("chats", &serde_json::json!({"id":"saved","project":project,"name":"Keep"}))?;
                tx.put("messages", &serde_json::json!({"id":"note","project":project,"chat":"saved","body":"Keep"}))
            })?;
            let original = h.snapshot()?;
            assert!(offline::install(profile, base, &old).is_err());
            drop(h);
            fs::create_dir_all(profile.join("Updates"))?;
            let maintenance = File::create(profile.join("Updates/maintenance.lock"))?;
            maintenance.try_lock()?;
            assert!(offline::install(profile, base, &old).is_err());
            drop(maintenance);
            assert_eq!(old[0].status(base)?, Status::Missing);
            offline::install(profile, base, &old)?;
            // A separate installer may also have supplied both exact folders.
            let h = Harness::open(profile)?;
            h.write(forget)?;
            drop(h);
            offline::install(profile, base, &old)?;
            let h = Harness::open(profile)?;
            assert_eq!(h.snapshot()?, original);
            let record = h.write(|tx| tx.get(COLLECTION, ID))?;
            assert_eq!(record["location"], binding(h.profile(), base)?);
            assert_eq!(record["tools"], old[1].pin);
            assert_eq!(record["workspace"], old[0].pin);
            assert_eq!(
                h.write(|tx| Ok(tx
                    .0
                    .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?))?,
                "ok"
            );
            Ok(())
        })
    }

    #[test]
    fn offline_install_refuses_disabled_pending_and_inactive_profiles() -> Result<()> {
        with_kits(|old, _| {
            let (root, app) = (tempdir()?, tempdir()?);
            let (profile, base) = (root.path(), app.path());
            let h = Harness::open(profile)?;
            disabled(&h, Some(true)).unwrap();
            drop(h);
            assert!(offline::install(profile, base, &old).is_err());
            let h = Harness::open(profile)?;
            assert!(disabled(&h, None).unwrap());
            disabled(&h, Some(false)).unwrap();
            let pending = |h: &Harness, value| {
                h.write(|tx| {
                    let mut settings = tx.get("settings", "global")?;
                    settings["maintenancePending"] = serde_json::Value::Bool(value);
                    tx.put("settings", &settings)
                })
            };
            pending(&h, true)?;
            drop(h);
            assert!(offline::install(profile, base, &old).is_err());
            let h = Harness::open(profile)?;
            pending(&h, false)?;
            drop(h);
            old[1].install(base)?;
            old[1].relocate(base, true)?;
            assert!(offline::install(profile, base, &old).is_err());
            assert_eq!(old[0].status(base)?, Status::Missing);
            assert_eq!(old[1].status(base)?, Status::Removed);
            let h = Harness::open(profile)?;
            assert!(h.write(|tx| tx.find(COLLECTION, ID))?.is_none());
            Ok(())
        })
    }

    #[test]
    fn startup_prepares_both_kits_once_and_advances_only_the_changed_kits() -> Result<()> {
        with_kits(|old, next| {
            let profile = tempdir()?;
            let dir = tempdir()?;
            let base = dir.path();
            let h = Harness::open(profile.path())?;
            let snapshot = h.snapshot()?;
            assert!(migrate(&h, base, &old, "1.0.2")?);
            for kit in old {
                assert_eq!(kit.status(base)?, Status::Ready);
            }
            assert_eq!(h.snapshot()?, snapshot);
            drop(h);
            let h = Harness::open(profile.path())?;
            assert!(!migrate(&h, base, &next, "1.0.2")?);
            assert!(!migrate(&h, base, &next, "1.0.1")?);
            let tools_only = [old[0], next[1]];
            assert!(migrate(&h, base, &tools_only, "1.0.3")?);
            assert_eq!(next[0].status(base)?, Status::Missing);
            assert_eq!(old[1].status(base)?, Status::Ready);
            assert!(!migrate(&h, base, &tools_only, "1.0.3")?);
            assert!(migrate(&h, base, &next, "1.0.4")?);
            for kit in old.into_iter().chain(next) {
                assert_eq!(kit.status(base)?, Status::Ready);
            }
            Ok(())
        })
    }

    #[test]
    fn startup_respects_holds_conflicts_and_missing_files_after_enrollment() -> Result<()> {
        with_kits(|old, next| {
            let (profile, dir) = (tempdir()?, tempdir()?);
            let base = dir.path();
            let h = Harness::open(profile.path())?;
            for key in [
                "pluginSafeMode",
                "maintenancePending",
                "bundledToolsDisabled",
            ] {
                for value in [true, false] {
                    h.write(|tx| {
                        let mut global = tx.get("settings", "global")?;
                        global[key] = serde_json::json!(value);
                        tx.put("settings", &global)
                    })?;
                    if value {
                        assert!(!migrate(&h, base, &old, "1.0.2")?);
                        assert_eq!(old[0].status(base)?, Status::Missing);
                        assert!(h.write(|tx| tx.find(COLLECTION, ID))?.is_none());
                    }
                }
            }
            old[1].install(base)?;
            let notes = old[1].folder(base)?.join("notes");
            fs::write(&notes, b"keep")?;
            assert!(migrate(&h, base, &old, "1.0.2").is_err());
            assert_eq!(fs::read(&notes)?, b"keep");
            assert_eq!(old[0].status(base)?, Status::Missing);
            fs::remove_file(notes)?;
            old[0].install(base)?;
            assert!(!migrate(&h, base, &old, "1.0.2")?);
            assert!(h.write(|tx| tx.find(COLLECTION, ID))?.is_some());
            fs::rename(old[1].folder(base)?, base.join("set-aside"))?;
            assert!(!migrate(&h, base, &old, "1.0.3")?);
            assert!(migrate(&h, base, &next, "1.0.3").is_err());
            assert_eq!(old[1].status(base)?, Status::Missing);
            assert_eq!(next[1].status(base)?, Status::Missing);
            Ok(())
        })
    }

    #[test]
    fn interrupted_pair_finishes_only_from_the_original_profile() -> Result<()> {
        with_kits(|old, next| {
            let (first, second, app) = (tempdir()?, tempdir()?, tempdir()?);
            let base = app.path();
            let h = Harness::open(first.path())?;
            recover(base, &old, false)?;
            remember(&h, base, &old, "1.0.2")?;
            let record = h.write(|tx| tx.get(COLLECTION, ID))?;
            let other = Harness::open(second.path())?;
            other.write(|tx| tx.put(COLLECTION, &record))?;
            assert!(!migrate(&other, base, &next, "1.0.3")?);
            next[0].install(base)?;
            assert_eq!(next[1].status(base)?, Status::Missing);
            assert!(migrate(&h, base, &next, "1.0.3")?);
            assert_eq!(next[1].status(base)?, Status::Ready);
            assert_eq!(h.write(|tx| tx.get(COLLECTION, ID))?["version"], "1.0.3");
            Ok(())
        })
    }

    #[test]
    fn disabled_or_removed_tools_cannot_be_reactivated_by_an_update() -> Result<()> {
        with_kits(|old, next| {
            let profile = tempdir()?;
            let dir = tempdir()?;
            let base = dir.path();
            let h = Harness::open(profile.path())?;
            recover(base, &old, false)?;
            remember(&h, base, &old, "1.0.2")?;
            let record = h.write(|tx| tx.get(COLLECTION, ID))?;
            let run = |action| {
                change(base, &old, action, |set| {
                    disabled(&h, set).map_err(anyhow::Error::msg)
                })
            };
            run(Action::Disable)?;
            assert!(h.write(|tx| tx.find(COLLECTION, ID))?.is_none());
            h.write(|tx| tx.put(COLLECTION, &record))?;
            assert!(!migrate(&h, base, &next, "1.0.3")?);
            assert!(disabled(&h, None).unwrap());
            run(Action::Enable)?;
            remember(&h, base, &old, "1.0.2")?;
            run(Action::Remove)?;
            assert!(h.write(|tx| tx.find(COLLECTION, ID))?.is_none());
            assert!(!migrate(&h, base, &next, "1.0.3")?);
            assert_eq!(old[0].status(base)?, Status::Removed);
            run(Action::Reinstate)?;
            assert!(!migrate(&h, base, &next, "1.0.3")?);
            assert!(disabled(&h, None).unwrap());
            assert_eq!(next[1].status(base)?, Status::Missing);
            Ok(())
        })
    }

    #[test]
    fn carry_forward_refuses_bad_records_and_preserves_changed_or_inactive_folders() -> Result<()> {
        with_kits(|old, next| {
            let profile = tempdir()?;
            let dir = tempdir()?;
            let base = dir.path();
            let h = Harness::open(profile.path())?;
            recover(base, &old, false)?;
            remember(&h, base, &old, "1.0.2")?;
            let other = tempdir()?;
            recover(other.path(), &old, false)?;
            assert!(!migrate(&h, other.path(), &next, "1.0.3")?);
            let mut bad = h.write(|tx| tx.get(COLLECTION, ID))?;
            bad["tools"] = serde_json::json!("../invalid");
            h.write(|tx| tx.put(COLLECTION, &bad))?;
            assert!(migrate(&h, base, &next, "1.0.3").is_err());
            remember(&h, base, &old, "1.0.2")?;
            old[1].relocate(base, true)?;
            assert!(migrate(&h, base, &next, "1.0.3").is_err());
            old[1].relocate(base, false)?;
            let notes = old[1].folder(base)?.join("notes.txt");
            fs::write(&notes, b"local")?;
            assert!(migrate(&h, base, &next, "1.0.3").is_err());
            assert_eq!(fs::read(&notes)?, b"local");
            fs::remove_file(notes)?;
            let target = next[1].folder(base)?;
            fs::create_dir(&target)?;
            fs::write(target.join("keep"), b"local")?;
            assert!(migrate(&h, base, &next, "1.0.3").is_err());
            assert_eq!(fs::read(target.join("keep"))?, b"local");
            assert_eq!(next[0].status(base)?, Status::Missing);
            Ok(())
        })
    }
}
