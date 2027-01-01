use super::*;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

pub(super) fn fixture(
    run: impl FnOnce(&Desk, &Profile<'_>, &[Kit<'_>; 2]) -> Result<()>,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    let hash = |b: &[u8]| format!("{:x}", Sha256::digest(b));
    let page = b"offline test page";
    let script = b"test fixture, never executed";
    let pages = serde_json::to_vec(
        &json!({"files":{"index.html":hash(page),"studio/index.html":hash(page)}}),
    )?;
    let tools = serde_json::to_vec(&json!({"files":{"desktop.pyw":hash(script)}}))?;
    let page_pin = hash(&pages);
    let tool_pin = hash(&tools);
    let kits = [
        Kit {
            prefix: "Workspace",
            entry: "index.html",
            pin: &page_pin,
            files: &[
                ("contents.json", &pages),
                ("index.html", page),
                ("studio/index.html", page),
            ],
        },
        Kit {
            prefix: "Tools",
            entry: "desktop.pyw",
            pin: &tool_pin,
            files: &[("contents.json", &tools), ("desktop.pyw", script)],
        },
    ];
    for kit in &kits {
        kit.validate()?;
    }
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let desk = Desk::open(&root)?;
    let base = Profile::checked(&root, &desk)?;
    run(&desk, &base, &kits)
}

#[test]
fn startup_honors_disablement_removal_and_missing_files_after_first_use() -> Result<()> {
    fixture(|desk, base, kits| {
        let startup = || provision(desk, base, kits, "1.0.2");
        preference(desk, Some(true))?;
        assert!(!startup()?);
        assert_eq!(states(base, kits)?, [Status::Missing; 2]);
        preference(desk, Some(false))?;
        assert!(startup()?);
        assert_eq!(states(base, kits)?, [Status::Ready; 2]);
        assert!(!startup()?);
        let apply = |action| change(base, kits, action, |value| preference(desk, value));
        apply(Action::Remove)?;
        assert!(!startup()?);
        assert_eq!(states(base, kits)?, [Status::Removed; 2]);
        apply(Action::Reinstate)?;
        assert!(preference(desk, None)?);
        apply(Action::Enable)?;
        fs::rename(kits[1].root(base), base.path.join("set-aside"))?;
        assert!(!startup()?);
        assert_eq!(states(base, kits)?, [Status::Ready, Status::Missing]);
        assert!(kits::restore(base, kits, false)?);
        Ok(())
    })
}

#[test]
fn upgrade_checks_the_previous_pair_and_leaves_rollback_files_intact() -> Result<()> {
    use sha2::{Digest, Sha256};
    fixture(|desk, base, kits| {
        kits::restore(base, kits, false)?;
        assert!(!provision(desk, base, kits, "1.0.2")?);
        let script = b"replacement fixture";
        let manifest = serde_json::to_vec(
            &json!({"files":{"desktop.pyw":format!("{:x}", Sha256::digest(script))}}),
        )?;
        let pin = format!("{:x}", Sha256::digest(&manifest));
        let next = [
            Kit { ..kits[0] },
            Kit {
                pin: &pin,
                files: &[("contents.json", &manifest), ("desktop.pyw", script)],
                ..kits[1]
            },
        ];
        next[1].validate()?;
        assert!(!provision(desk, base, &next, "1.0.1")?);
        assert!(!provision(desk, base, &next, "1.0.2")?);
        let upgrade = || provision(desk, base, &next, "1.0.3");
        let notes = kits[1].root(base).join("local");
        fs::write(&notes, b"keep")?;
        assert!(upgrade().is_err());
        assert_eq!(fs::read(&notes)?, b"keep");
        fs::remove_file(&notes)?;
        kits[1].relocate(base, true)?;
        assert!(upgrade().is_err());
        kits[1].relocate(base, false)?;
        assert_eq!(next[1].status(base)?, Status::Missing);
        assert!(upgrade()?);
        assert_eq!(states(base, kits)?, [Status::Ready; 2]);
        assert_eq!(states(base, &next)?, [Status::Ready; 2]);
        assert!(!upgrade()?);
        assert!(kits[0].verify_previous(base, "../../unsafe").is_err());
        Ok(())
    })
}

#[test]
fn settings_lifecycle_is_reversible_and_never_grants_launch_on_repair() -> Result<()> {
    fixture(|desk, base, kits| {
        let apply = |action| change(base, kits, action, |value| preference(desk, value));
        assert!(kits::restore(base, kits, true)?);
        assert_eq!(states(base, kits)?, [Status::Missing; 2]);
        assert!(apply(Action::Enable).is_err());
        assert!(kits::restore(base, kits, false)?);
        assert!(!kits::restore(base, kits, false)?);
        assert_eq!(apply(Action::Inspect)?["disabled"], false);
        let launch = Launch::Browser(Some(WorkspaceTarget::Studio));
        assert!(prepare(base, kits, launch, false).is_ok());
        assert!(
            prepare(
                base,
                kits,
                Launch::Browser(Some(WorkspaceTarget::Wiki)),
                false
            )
            .is_err()
        );
        assert_eq!(apply(Action::Disable)?["disabled"], true);
        assert!(prepare(base, kits, launch, preference(desk, None)?).is_err());
        assert_eq!(apply(Action::Enable)?["disabled"], false);
        assert_eq!(apply(Action::Remove)?["disabled"], true);
        assert_eq!(states(base, kits)?, [Status::Removed; 2]);
        assert!(!kits::restore(base, kits, true)? && kits::restore(base, kits, false).is_err());
        assert!(apply(Action::Enable).is_err());
        assert_eq!(apply(Action::Reinstate)?["disabled"], true);
        assert_eq!(states(base, kits)?, [Status::Ready; 2]);
        // One rename completed before a previous shutdown.
        kits[0].relocate(base, true)?;
        assert_eq!(apply(Action::Reinstate)?["disabled"], true);
        assert_eq!(states(base, kits)?, [Status::Ready; 2]);
        Ok(())
    })
}

#[test]
fn preference_survives_reopen_and_profile_replacement_is_rejected() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let parent = temp.path().canonicalize()?;
    let root = parent.join("profile");
    {
        let desk = Desk::open(&root)?;
        assert!(preference(&desk, Some(true))?);
    }
    let desk = Desk::open(&root)?;
    assert!(preference(&desk, None)?);
    fs::rename(&root, parent.join("saved"))?;
    fs::create_dir(&root)?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    fs::write(root.join("desktop.lock"), b"")?;
    assert!(Profile::checked(&root, &desk).is_err());
    Ok(())
}

#[test]
fn changed_files_extra_data_or_permission_loss_block_both_kits() -> Result<()> {
    fixture(|desk, base, kits| {
        kits::restore(base, kits, false)?;
        let tools = kits[1].root(base);
        let page = kits[0].root(base).join("index.html");
        let script = tools.join("desktop.pyw");
        let launch = Launch::Browser(Some(WorkspaceTarget::Studio));
        fs::set_permissions(&script, fs::Permissions::from_mode(0o644))?;
        assert!(prepare(base, kits, launch, false).is_err());
        fs::set_permissions(&script, fs::Permissions::from_mode(0o600))?;
        fs::hard_link(&page, base.path.join("other"))?;
        assert_eq!(kits[0].status(base)?, Status::Changed);
        fs::remove_file(base.path.join("other"))?;
        fs::write(tools.join("user-notes"), b"preserve")?;
        assert!(change(base, kits, Action::Remove, |v| preference(desk, v)).is_err());
        assert_eq!(fs::read(tools.join("user-notes"))?, b"preserve");
        fs::rename(kits[0].root(base), base.path.join("saved"))?;
        assert!(kits::restore(base, kits, false).is_err());
        assert!(!kits[0].root(base).exists());
        fs::remove_file(tools.join("user-notes"))?;
        fs::write(&script, b"modified")?;
        assert!(kits::restore(base, kits, false).is_err());
        assert_eq!(fs::read(&script)?, b"modified");
        fs::remove_file(&script)?;
        symlink(base.path.join("saved/index.html"), &script)?;
        assert_eq!(kits[1].status(base)?, Status::Changed);
        assert!(kits::restore(base, kits, false).is_err());
        Ok(())
    })
}

#[test]
fn conflicting_or_redirected_destinations_are_preserved() -> Result<()> {
    fixture(|_, base, kits| {
        kits::restore(base, kits, false)?;
        let workspace = kits[0].root(base);
        let other = base
            .path
            .join(format!("Inactive-Workspace-{}", &kits[0].pin[..16]));
        fs::create_dir(&other)?;
        assert!(kits[0].relocate(base, true).is_err());
        assert_eq!(kits[0].status(base)?, Status::Conflict);
        assert!(workspace.is_dir() && other.is_dir());
        fs::remove_dir(&other)?;
        fs::rename(&workspace, &other)?;
        symlink(&other, &workspace)?;
        assert!(kits::restore(base, kits, false).is_err());
        assert!(workspace.is_symlink() && other.join("index.html").is_file());
        Ok(())
    })
}

#[test]
fn bundled_six_routes_are_prepared_without_running_editors_or_network() -> Result<()> {
    if WORKSPACE.is_empty() && TOOLS.is_empty() {
        assert!(bundled().is_err());
        return Ok(());
    }
    let kits = bundled().map_err(anyhow::Error::msg)?;
    let temp = tempfile::tempdir()?;
    let path = temp.path().canonicalize()?;
    let desk = Desk::open(&path)?;
    let base = Profile::checked(&path, &desk)?;
    startup(&path, &desk);
    assert_eq!(states(&base, &kits)?, [Status::Ready; 2]);
    assert!(crate::tool_runtime::available(&path));
    for target in [
        ToolTarget::Blender,
        ToolTarget::Godot,
        ToolTarget::Voice,
        ToolTarget::Mesh,
    ] {
        let command = prepare(&base, &kits, Launch::Tool(Some(target)), false)?;
        assert_eq!(
            command.get_current_dir(),
            Some(kits[1].root(&base).as_path())
        );
        assert!(Path::new(command.get_program()).is_absolute());
    }
    for target in [WorkspaceTarget::Studio, WorkspaceTarget::Wiki] {
        let route = Launch::Browser(Some(target));
        let command = prepare(&base, &kits, route, false)?;
        let destination = command.get_args().last().unwrap().to_string_lossy();
        assert!(destination.starts_with("file:///") && destination.ends_with(route.route().1));
    }
    assert!(serde_json::from_str::<ToolTarget>("\"../other\"").is_err());
    assert!(serde_json::from_str::<WorkspaceTarget>("\"https://example.org\"").is_err());
    Ok(())
}
