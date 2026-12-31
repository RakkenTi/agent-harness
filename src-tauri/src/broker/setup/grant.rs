use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    id: uuid::Uuid,
    issued: i64,
    desktop: u32,
    document: Value,
}

fn signed(raw: &[u8], key: &[u8; 32]) -> Result<MachinePolicy> {
    ensure!(
        !raw.is_empty() && raw.len() as u64 <= MAX_GRANT,
        "Choose a signed policy of at most 8 KB."
    );
    let document: Value = serde_json::from_slice(raw)?;
    ensure!(
        document.as_object().is_some_and(|obj| obj.len() == 2),
        "Unexpected policy fields."
    );
    let p = MachinePolicy::verify(raw, key)?;
    ensure!(p.helper || p.uac, "The policy has no authorized operation.");
    ensure!(
        !p.helper || p.trusted,
        "Untrusted projects cannot use the background helper."
    );
    ensure!(
        !p.runtime_granted || p.helper,
        "Interactive-only projects cannot receive automatic installation permission."
    );
    ensure!(
        !p.compatible_clients.is_empty()
            && !p.compatible_clients.contains(&p.client)
            && p.client != p.runtime_sha256,
        "The machine grant must distinguish the signed desktop and helper."
    );
    Ok(p)
}

pub(super) fn parse(raw: &[u8]) -> Result<MachinePolicy> {
    signed(
        raw,
        &key_bytes(TRUST_KEY.context("Missing machine policy root.")?)?,
    )
}

fn supersedes(next: &MachinePolicy, current: Option<&MachinePolicy>, at: i64) -> Result<()> {
    ensure!(next.expires > at, "The machine grant expired.");
    if let Some(current) = current {
        ensure!(
            next.account == current.account && next.version > current.version,
            "Choose a newer policy for the current Windows owner."
        );
    }
    Ok(())
}

pub(super) fn preflight(next: &MachinePolicy) -> Result<()> {
    native::idle_for_setup()?;
    let target = destination()?;
    let existing =
        if target.try_exists()? && projects::within(&target, "policy.json", false)?.try_exists()? {
            Some(verified_policy(&target)?)
        } else {
            None
        };
    supersedes(next, existing.as_ref(), now())
}

pub(super) fn request(raw: &[u8], p: &MachinePolicy) -> Result<()> {
    let req = Approval {
        id: uuid::Uuid::new_v4(),
        issued: now(),
        desktop: std::process::id(),
        document: serde_json::from_slice(raw)?,
    };
    native::apply_grant(&serde_json::to_vec(&req)?, &p.client)?;
    let dir = directory()?;
    let readback = fs::read(acl::file(&dir, "policy.json")?)?;
    ensure!(
        serde_json::from_slice::<Value>(&readback)? == req.document
            && acl::file(&dir, "Receipts")?
                .join(format!("{}.policy", req.id))
                .is_file(),
        "No matching activation receipt. Inspect the protected policy."
    );
    Ok(())
}

// Only the separate signed helper, already installed in Program Files, may
// enter this code. It accepts no user-specified destination or installer path.
pub(in crate::broker) fn activate(dir: &Path, encoded: &str) -> Result<()> {
    ensure!(encoded.len() <= 16384, "Oversized grant.");
    let req: Approval = serde_json::from_slice(&STANDARD.decode(encoded)?)?;
    let bytes = serde_json::to_vec(&req.document)?;
    let p = parse(&bytes)?;
    let actual = native::caller(std::process::id(), Transport::Uac)?;
    let desktop = native::caller(req.desktop, Transport::Uac)?;
    ensure!(
        p.client == actual.client
            && actual.sid == p.account
            && desktop.sid == p.account
            && p.compatible_clients.contains(&desktop.client),
        "Unexpected broker, account or authorizing desktop."
    );
    let lock = projects::within(dir, "setup.lock", false)?;
    let _exclusive = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(lock)?;
    preflight(&p)?;
    verify_components(dir, &p.client, &p.runtime_sha256)?;
    let _held = p.verify_root()?;
    let records = acl::file(dir, "Receipts")?;
    let path = projects::within(dir, "policy.json", false)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    acl::protected(temp.path())?;
    let standby = projects::within(dir, "disabled", false)?;
    if !standby.try_exists()? {
        fs::File::create_new(standby)?.sync_all()?;
    }
    preflight(&p)?;
    ensure!(
        req.id.get_version_num() == 4
            && req.issued <= now()
            && now().saturating_sub(req.issued) <= 90_000,
        "Invalid or expired policy approval."
    );
    let log = |ext: &str, state: &str| -> Result<()> {
        let target = projects::within(&records, &format!("{}.{ext}", req.id), false)?;
        let mut file = fs::File::create_new(target)?;
        file.write_all(&serde_json::to_vec(&json!({"id":req.id,"at":now(),"project":p.project,
            "version":p.version,"action":"Set machine grant","source":"Signed policy and Windows authorization",
            "outcome":state,"recovery":"Check current policy. The service remains disabled."}))?)?;
        file.sync_all()?;
        Ok(())
    };
    log("intent", "pending")?;
    temp.persist(&path)?.sync_all()?;
    let checked = verified_policy(dir)?;
    ensure!(
        checked.version == p.version && checked.project == p.project,
        "Failed policy readback."
    );
    log("policy", "completed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    #[test]
    fn active_policy_cannot_be_replayed_or_widened() -> Result<()> {
        let key = SigningKey::from_bytes(&[134; 32]);
        let public = key.verifying_key().to_bytes();
        let mut p = json!({"version":12,"permission":3,"protocol":PROTOCOL,"account":"S-1-5-21-31-32-33-1001",
            "project":"a".repeat(64),"project_root":"local","runtime_sha256":"b".repeat(64),
            "client":"c".repeat(64),"compatible_clients":["d".repeat(64)],"expires":5000,
            "trusted":true,"runtime_granted":true,"helper":true,"uac":true});
        let sign = |p: &Value| {
            let signature = key.sign(&serde_json::to_vec(p).unwrap());
            serde_json::to_vec(
                &json!({"signature":STANDARD.encode(signature.to_bytes()),"policy":p}),
            )
            .unwrap()
        };
        let prior = signed(&sign(&p), &public)?;
        assert!(supersedes(&prior, Some(&prior), 1000).is_err());
        let mut next = prior.clone();
        next.version += 1;
        supersedes(&next, Some(&prior), 1000)?;
        assert!(supersedes(&next, Some(&prior), 5000).is_err());
        next.account.push('0');
        assert!(supersedes(&next, Some(&prior), 1000).is_err());
        p["trusted"] = json!(false);
        assert!(signed(&sign(&p), &public).is_err());
        p["helper"] = json!(false);
        assert!(signed(&sign(&p), &public).is_err());
        p["runtime_granted"] = json!(false);
        signed(&sign(&p), &public)?;
        p["compatible_clients"] = json!([p["client"]]);
        assert!(signed(&sign(&p), &public).is_err());
        assert!(signed(&vec![0; MAX_GRANT as usize + 1], &public).is_err());
        Ok(())
    }
}
