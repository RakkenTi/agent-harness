use super::*;

fn prepare(db: &Connection, project: &str) -> Result<()> {
    let raw = fixture(1, "1.0.0");
    install(db, project, &raw, &Package::read(&raw)?, None)?;
    for op in ["enable", "grant", "call"] {
        change(db, &scoped_request(db, project, op))?;
    }
    Ok(())
}

#[test]
fn quarantine_persists_and_requires_separate_recovery_and_grants() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let path = workspace.path().join("synthetic.sqlite");
    let db = Connection::open(&path)?;
    prepare(&db, "lifecycle_alpha")?;
    prepare(&db, "lifecycle_beta")?;
    let check = scoped_request(&db, "lifecycle_alpha", "check");
    assert!(!lifecycle::record(&db, &check, false)?);
    assert!(!lifecycle::record(&db, &check, true)?);
    for index in 1..=3 {
        assert_eq!(lifecycle::record(&db, &check, false)?, index == 3);
    }
    assert!(load(&db, &check).is_err());
    drop(db);
    let db = Connection::open(&path)?;
    let item = list(&db, "lifecycle_alpha")?["items"][0].clone();
    assert_eq!(item["runtime"]["failures"], 3);
    assert_eq!(item["quarantined"], true);
    assert_eq!(item["enabled"], false);
    assert_eq!(item["grants"], json!([]));
    assert_eq!(item["used"], 1);
    assert_eq!(list(&db, "lifecycle_beta")?["items"][0]["enabled"], true);
    for op in [
        "grant", "enable", "call", "check", "preview", "render", "propose",
    ] {
        assert!(load(&db, &scoped_request(&db, "lifecycle_alpha", op)).is_err());
    }
    change(&db, &scoped_request(&db, "lifecycle_alpha", "reset"))?;
    assert!(change(&db, &scoped_request(&db, "lifecycle_alpha", "enable")).is_err());
    let recovery = scoped_request(&db, "lifecycle_alpha", "recover");
    let (m, _, signer) = load(&db, &recovery)?;
    health::require_current(&db, &recovery, &m, &signer)?;
    change(&db, &recovery)?;
    let recovered = list(&db, "lifecycle_alpha")?["items"][0].clone();
    assert_eq!(recovered["quarantined"], false);
    assert_eq!(recovered["runtime"]["quarantines"], 1);
    assert_eq!(recovered["used"], 1);
    assert_eq!(recovered["enabled"], false);
    change(&db, &scoped_request(&db, "lifecycle_alpha", "enable"))?;
    assert!(change(&db, &scoped_request(&db, "lifecycle_alpha", "call")).is_err());
    Ok(())
}

#[test]
fn project_safe_mode_blocks_and_invalidates_without_resetting_usage() -> Result<()> {
    let db = Connection::open_in_memory()?;
    prepare(&db, "lifecycle_alpha")?;
    prepare(&db, "lifecycle_beta")?;
    let old = scoped_request(&db, "lifecycle_alpha", "call");
    let paused = dispatch(&db, scoped_request(&db, "lifecycle_alpha", "pause"))?;
    assert_eq!(paused["safeMode"], true);
    assert!(load(&db, &old).is_err());
    assert!(change(&db, &scoped_request(&db, "lifecycle_alpha", "call")).is_err());
    let index = discovery::view(
        &db,
        &Request {
            composer: true,
            ..scoped_request(&db, "lifecycle_alpha", "list")
        },
    )?;
    assert_eq!(index["items"], json!([]));
    assert_eq!(list(&db, "lifecycle_beta")?["safeMode"], false);
    assert!(load(&db, &scoped_request(&db, "lifecycle_beta", "call")).is_ok());
    change(&db, &scoped_request(&db, "lifecycle_alpha", "revoke"))?;
    let resumed = lifecycle::safe_mode(&db, "lifecycle_alpha", false)?;
    assert!(load(&db, &old).is_err());
    assert_eq!(resumed["items"][0]["grants"], json!([]));
    assert_eq!(resumed["items"][0]["used"], 1);
    Ok(())
}

#[test]
fn cancel_matches_project_permission_and_operation_and_drains_without_replay() -> Result<()> {
    let db = Connection::open_in_memory()?;
    prepare(&db, "lifecycle_alpha")?;
    prepare(&db, "lifecycle_beta")?;
    let op = uuid::Uuid::new_v4().to_string();
    let control = || Request {
        operation: op.clone(),
        permission: Some(4),
        ..scoped_request(&db, "lifecycle_alpha", "cancel")
    };
    let session = lifecycle::Session::begin(&control())?;
    let index = |project: &str| {
        dispatch(
            &db,
            Request {
                permission: Some(4),
                ..scoped_request(&db, project, "list")
            },
        )
    };
    assert_eq!(index("lifecycle_alpha")?["active"]["operation"], op);
    assert!(index("lifecycle_beta")?.get("active").is_none());
    for wrong in [
        Request {
            project: "lifecycle_beta".into(),
            ..control()
        },
        Request {
            id: "other".into(),
            ..control()
        },
        Request {
            permission: Some(7),
            ..control()
        },
        Request {
            operation: uuid::Uuid::new_v4().to_string(),
            ..control()
        },
    ] {
        assert!(dispatch(&db, wrong).is_err());
    }
    session.check()?;
    assert!(lifecycle::Session::begin(&control()).is_err());
    assert_eq!(dispatch(&db, control())?["stopping"], true);
    assert!(session.check().is_err());
    drop(session);
    assert!(dispatch(&db, control()).is_err());
    assert!(index("lifecycle_alpha")?.get("active").is_none());
    let item = list(&db, "lifecycle_alpha")?["items"][0].clone();
    assert_eq!(item["runtime"]["failures"], 0);
    assert_eq!(item["used"], 1);
    Ok(())
}

#[test]
fn installation_lock_drains_per_project_and_leaves_other_work_available() -> Result<()> {
    let active = lifecycle::Operation::begin("scoped-lock-fixture")?;
    assert!(lifecycle::Operation::begin("scoped-lock-fixture").is_err());
    let _other = lifecycle::Operation::begin("other-lock-fixture")?;
    drop(active);
    let _reopened = lifecycle::Operation::begin("scoped-lock-fixture")?;
    Ok(())
}
