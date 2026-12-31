use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;
use sha2::{Digest, Sha256};
use agent_workspace::broker::*;

#[test]
fn restricted_broker_binds_provenance_caller_revision_scope_and_once_only_execution()
-> anyhow::Result<()> {
    let secret = SigningKey::from_bytes(&Sha256::digest(uuid::Uuid::new_v4().as_bytes()).into());
    let pubkey = secret.verifying_key();
    let machine = tempfile::tempdir()?;
    let client = "f".repeat(64);
    let project = "e".repeat(64);
    let sha = "a".repeat(64);
    let user = "S-1-5-21-123-456-789-1111";
    let data = json!({"version":7,"protocol":1,"expires":500000,"account":user,"project":project,"client":client,"permission":8,"runtime_sha256":sha,"helper":true,"runtime_granted":true,"uac":true,"trusted":true});
    let signature = STANDARD.encode(secret.sign(&serde_json::to_vec(&data)?).to_bytes());
    let signed = serde_json::to_vec(&json!({"policy":data,"signature":signature}))?;
    let policy = MachinePolicy::verify(&signed, pubkey.as_bytes())?;
    let wrong =
        serde_json::to_vec(&json!({"policy":data,"signature":STANDARD.encode(vec![0;64])}))?;
    assert!(MachinePolicy::verify(&wrong, pubkey.as_bytes()).is_err());
    let request = Ticket::install(&policy, 1000);
    assert!(serde_json::from_value::<Ticket>(json!({"op":"shell","command":"whoami"})).is_err());
    let check = |req: &Ticket, sid: &str, client_hash: &str, at: i64, verified: bool| {
        policy.authorize(
            machine.path(),
            req,
            &Caller {
                sid: sid.into(),
                client: client_hash.into(),
                via: Transport::Service,
            },
            at,
            &sha,
            verified,
        )
    };
    assert!(check(&request, "S-1-5-18", &client, 1400, true).is_err());
    assert!(check(&request, user, "wrong", 1400, true).is_err());
    assert!(check(&request, user, &client, 151000, true).is_err());
    assert!(check(&request, user, &client, 1001, false).is_err());
    let mut changed = request.clone();
    changed.project = "d".repeat(64);
    assert!(check(&changed, user, &client, 1400, true).is_err());
    changed = request.clone();
    changed.permission = 9;
    assert!(check(&changed, user, &client, 1400, true).is_err());
    assert!(
        policy
            .authorize(
                machine.path(),
                &request,
                &Caller {
                    sid: user.into(),
                    client: client.clone(),
                    via: Transport::Service
                },
                1400,
                "mismatch",
                true
            )
            .is_err()
    );
    assert!(check(&request, user, &client, 1400, true).is_ok());
    assert!(check(&request, user, &client, 1401, true).is_err());
    Ok(())
}
