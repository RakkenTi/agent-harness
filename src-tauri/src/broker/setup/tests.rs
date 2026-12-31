use super::*;
use ed25519_dalek::{Signer, SigningKey};
#[test]
fn setup_manifest_ties_exact_files_to_architecture_product_and_protocol() -> Result<()> {
    let bytes = b"Non-executable package fixture";
    let key = SigningKey::from_bytes(&[145; 32]);
    let public = key.verifying_key().to_bytes();
    let good = json!({"product":uuid::Uuid::new_v4().braced().to_string().to_uppercase(),
        "version":env!("CARGO_PKG_VERSION"),"platform":"windows","arch":"x86_64","protocol":PROTOCOL,
        "msi":hash(bytes),"bytes":bytes.len(),"broker":"a".repeat(64),"runtime":"c".repeat(64)});
    let sign = |v: &Value| {
        let signature = key.sign(&serde_json::to_vec(v).unwrap());
        serde_json::to_vec(&json!({"machine":v,"signature":STANDARD.encode(signature.to_bytes())}))
            .unwrap()
    };
    let blob = sign(&good);
    let m = Manifest::verify(&blob, &public, bytes)?;
    assert!(Manifest::verify(&blob, &public, b"Another package").is_err());
    assert!(Manifest::verify(&blob, &[42; 32], bytes).is_err());
    for (name, value) in [
        ("platform", json!("other")),
        ("version", json!("0.1.0")),
        ("protocol", json!(2)),
        ("arch", json!("x86")),
        ("product", json!("arbitrary")),
        ("broker", good["runtime"].clone()),
        ("extra", json!("path")),
    ] {
        let mut changed = good.clone();
        changed[name] = value;
        assert!(Manifest::verify(&sign(&changed), &public, bytes).is_err());
    }
    let tmp = tempfile::tempdir()?;
    let selected = tmp.path().join("granted");
    fs::create_dir(&selected)?;
    let root = projects::canonical_root(&selected)?
        .to_string_lossy()
        .to_string();
    let folder_id = projects::identity::identify(Path::new(&root))?.1;
    let project = json!({"root":root,"trusted":true,"permission":5,"folderId":folder_id});
    let desktop = Caller {
        client: "b".repeat(64),
        via: Transport::Uac,
        sid: "S-1-5-21-1-2-3-1004".to_owned(),
    };
    let p = MachinePolicy {
        version: 1,
        permission: 5,
        account: desktop.sid.clone(),
        project: folder_id,
        client: m.broker.clone(),
        runtime_sha256: m.runtime.clone(),
        compatible_clients: vec![desktop.client.clone()],
        project_root: Some(root),
        helper: true,
        uac: true,
        trusted: true,
        runtime_granted: false,
        protocol: PROTOCOL,
        expires: i64::MAX,
    };
    m.accepts(&p, &desktop, &project)?;
    for key in ["trusted", "root", "permission", "folderId"] {
        let mut changed = project.clone();
        changed[key] = json!(if key == "root" {
            "elsewhere"
        } else {
            "different"
        });
        assert!(m.accepts(&p, &desktop, &changed).is_err());
    }
    let mut grant = p.clone();
    grant.compatible_clients.clear();
    assert!(m.accepts(&grant, &desktop, &project).is_err());
    grant = p.clone();
    grant.runtime_sha256 = "d".repeat(64);
    assert!(m.accepts(&grant, &desktop, &project).is_err());
    grant = p.clone();
    grant.account.push('0');
    assert!(m.accepts(&grant, &desktop, &project).is_err());
    grant = p.clone();
    grant.client = desktop.client.clone();
    assert!(m.accepts(&grant, &desktop, &project).is_err());
    // Neither a replayed signed grant nor the original path string can
    // authorize a replacement directory, even with all other records intact.
    let moved = tmp.path().join("moved");
    fs::rename(&selected, &moved)?;
    fs::create_dir(&selected)?;
    assert!(p.verify_root().is_err());
    assert!(m.accepts(&p, &desktop, &project).is_err());
    fs::rename(&selected, tmp.path().join("different project"))?;
    fs::rename(&moved, &selected)?;
    m.accepts(&p, &desktop, &project)?;
    Ok(())
}

#[test]
fn ordinary_test_build_has_no_machine_installer() {
    assert!(!bundled());
    assert!(Manifest::bundled().is_err());
}
