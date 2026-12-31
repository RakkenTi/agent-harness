use serde_json::json;
use agent_workspace::Harness;
use agent_workspace::policy::*;

#[test]
fn authority_comes_from_the_user_and_denials_dominate() {
    let mut grant = Policy::default();
    assert_eq!(grant.decide(Operation::Read, false), Decision::Allow);
    assert_eq!(
        grant.decide(Operation::IsolatedEdit, false),
        Decision::Approval
    );
    assert_eq!(grant.decide(Operation::Terminal, false), Decision::Approval);
    assert_eq!(
        grant.decide(Operation::InstallMachine, false),
        Decision::Approval
    );
    grant.trusted = true;
    assert_eq!(
        grant.decide(Operation::IsolatedEdit, false),
        Decision::Allow
    );
    assert_eq!(
        grant.decide(Operation::InstallMachine, false),
        Decision::Helper
    );
    assert_eq!(grant.decide(Operation::Integrate, false), Decision::Verify);
    assert_eq!(grant.decide(Operation::Integrate, true), Decision::Allow);
    for op in [
        Operation::Publish,
        Operation::Irreversible,
        Operation::Announce,
    ] {
        assert_eq!(grant.decide(op, true), Decision::Approval);
    }
    for op in [
        Operation::ApproveWriting,
        Operation::ForcePush,
        Operation::ElevatedShell,
    ] {
        assert_eq!(grant.decide(op, true), Decision::Deny);
    }
    grant.denied.push(Operation::Terminal);
    assert_eq!(grant.decide(Operation::Terminal, true), Decision::Deny);
    grant.denied.push(Operation::Read);
    for op in [
        Operation::Read,
        Operation::Editor,
        Operation::IsolatedEdit,
        Operation::Integrate,
        Operation::Push,
        Operation::Terminal,
        Operation::GameTest,
        Operation::Publish,
        Operation::InstallLocal,
    ] {
        assert_eq!(grant.decide(op, true), Decision::Deny);
        assert!(
            grant
                .require(op, true)
                .unwrap_err()
                .to_string()
                .contains("Read")
        );
    }
}
#[test]
fn changing_trust_is_not_a_chat_command_and_revokes_all_outstanding_scopes() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let h = Harness::open(&tmp.path().join("user"))?;
    let sample = tmp.path().join("game");
    std::fs::create_dir(&sample)?;
    let base = h.snapshot()?["projects"][0]["id"].clone();
    let req = |action| {
        serde_json::from_value(
            json!({"id":uuid::Uuid::new_v4(),"project":base,"chat":"c","branch":"b","expected":0,"action":action}),
        )
    };
    assert!(req(json!({"kind":"trust","trusted":true})).is_err());
    let p = h.apply(req(json!({"kind":"addProject","root":sample}))?)?["project"]
        .as_str()
        .unwrap()
        .to_owned();
    let grant = h.set_trust(&p, 1, true)?;
    assert_eq!(grant["trusted"], true);
    assert!(h.set_trust(&p, 1, false).is_err());
    h.set_trust(&p, 2, false)?;
    assert!(!h.project(&p)?["trusted"].as_bool().unwrap());
    assert_eq!(h.snapshot()?["approvals"][0]["status"], "revoked");
    Ok(())
}
