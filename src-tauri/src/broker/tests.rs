use super::*;

fn fixture() -> (MachinePolicy, Caller) {
    let account = "S-1-5-21-123-456-789-1101".to_owned();
    let client = "1".repeat(64);
    let p = MachinePolicy {
        version: 9,
        protocol: PROTOCOL,
        expires: 180000,
        account: account.clone(),
        project: "c".repeat(64),
        client: client.clone(),
        permission: 3,
        runtime_sha256: "2".repeat(64),
        helper: true,
        uac: true,
        trusted: true,
        runtime_granted: true,
        project_root: None,
        compatible_clients: vec!["f".repeat(64)],
    };
    (
        p,
        Caller {
            sid: account,
            client,
            via: Transport::Uac,
        },
    )
}
#[test]
fn management_requires_unique_action_bound_uac_intent_and_signed_policy() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (mut p, mut caller) = fixture();
    let t = Ticket::issue(&p, AdminTask::Install, 1000);
    let apply = |p: &MachinePolicy, c: &Caller, a: AdminTask, at: i64| {
        p.authorize_management(temp.path(), &t, c, a, at)
    };
    assert!(apply(&p, &caller, AdminTask::Repair, 1200).is_err());
    assert!(apply(&p, &caller, AdminTask::RuntimeUac, 1200).is_err());
    assert!(apply(&p, &caller, AdminTask::Install, 200_000).is_err());
    caller.via = Transport::Service;
    assert!(apply(&p, &caller, AdminTask::Install, 1200).is_err());
    caller.via = Transport::Uac;
    p.helper = false;
    assert!(apply(&p, &caller, AdminTask::Install, 1200).is_err());
    assert_eq!(fs::read_dir(temp.path())?.count(), 0);
    p.helper = true;
    caller.client = "f".repeat(64);
    apply(&p, &caller, AdminTask::Install, 1200)?;
    assert!(apply(&p, &caller, AdminTask::Install, 1200).is_err());
    record(temp.path(), &t, &caller, &Ok(()))?;
    assert!(record(temp.path(), &t, &caller, &Ok(())).is_err());
    let r: Value =
        serde_json::from_slice(&fs::read(temp.path().join(format!("{}.receipt", t.id)))?)?;
    assert_eq!(r["action"], "install");
    assert_eq!(r["project"], p.project);
    assert!(r["account"].is_null());
    Ok(())
}

#[test]
fn expired_grants_only_allow_revocation_without_reenabling_work() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (mut p, caller) = fixture();
    p.trusted = false;
    p.helper = false;
    p.uac = false;
    for action in [
        AdminTask::Install,
        AdminTask::Repair,
        AdminTask::Disable,
        AdminTask::Uninstall,
    ] {
        let t = Ticket::issue(&p, action, 181000);
        let result = p.authorize_management(temp.path(), &t, &caller, action, 182000);
        assert_eq!(
            result.is_ok(),
            matches!(action, AdminTask::Disable | AdminTask::Uninstall)
        );
    }
    assert_eq!(fs::read_dir(temp.path())?.count(), 2);
    Ok(())
}

#[test]
fn installing_a_service_cannot_grant_a_runtime_or_bypass_interactive_denial() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (mut p, mut caller) = fixture();
    p.uac = false;
    let t = Ticket::issue(&p, AdminTask::Install, 1800);
    assert!(
        p.authorize(temp.path(), &t, &caller, 2000, &p.runtime_sha256, true)
            .is_err()
    );
    let prompt = Ticket::issue(&p, AdminTask::RuntimeUac, 1800);
    assert!(
        p.authorize(temp.path(), &prompt, &caller, 2000, &p.runtime_sha256, true)
            .is_err()
    );
    p.uac = true;
    p.trusted = false;
    caller.via = Transport::Service;
    assert!(
        p.authorize(
            temp.path(),
            &Ticket::install(&p, 1800),
            &caller,
            2000,
            &p.runtime_sha256,
            true
        )
        .is_err()
    );
    caller.via = Transport::Uac;
    p.authorize(temp.path(), &prompt, &caller, 2000, &p.runtime_sha256, true)?;
    Ok(())
}

#[test]
fn signed_project_identity_must_match_the_canonical_local_folder() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().canonicalize()?.to_str().unwrap().to_owned();
    let (mut policy, _) = fixture();
    assert!(policy.verify_root().is_err());
    policy.project_root = Some(path.clone());
    assert!(policy.verify_root().is_err());
    policy.project = hash(&path);
    assert!(
        policy.verify_root().is_err(),
        "A path-only policy must not be usable"
    );
    policy.project = projects::identity::identify(Path::new(&path))?.1;
    policy.verify_root()?;
    drop(root);
    assert!(policy.verify_root().is_err());
    Ok(())
}

#[test]
fn separate_signed_grant_is_required_for_unattended_runtime_install() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let (mut p, mut caller) = fixture();
    caller.via = Transport::Service;
    let request = Ticket::install(&p, 1000);
    p.runtime_granted = false;
    assert!(
        p.authorize(
            folder.path(),
            &request,
            &caller,
            1200,
            &p.runtime_sha256,
            true
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(folder.path())?.count(), 0);
    Ok(())
}
