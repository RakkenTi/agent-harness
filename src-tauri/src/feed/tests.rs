use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::Value;

fn signed(key: &SigningKey, payload: &Value) -> Vec<u8> {
    let bytes = serde_json::to_vec(payload).unwrap();
    let signature = STANDARD.encode(key.sign(&bytes).to_bytes());
    serde_json::to_vec(&json!({"catalog":payload,"signature":signature})).unwrap()
}
fn release(data: &[u8]) -> Value {
    json!({"series":1,"product":PRODUCT,"platform":"windows","arch":std::env::consts::ARCH,
        "issued":now()-5000,"expires":now()+86400000,"sequence":11,"tools":[],
        "release":{"version":"1.1.0","minimum":"1.0.0","schema":SCHEMA,"protocol":broker::PROTOCOL,
          "notes":"Improved workspace restoration.","artifact":{"file":"Harness-1.1.exe","sha256":hash(data),"size":data.len()}}})
}
#[test]
fn rejects_wrong_origin_and_invalid_signed_catalogs() -> Result<()> {
    for source in [
        "http://src.example/pkg/",
        "file:///d:/tmp/",
        "https://someone@src.example/",
        "https://src.example/pkg?q=1",
        "https://src.example/#id",
    ] {
        assert!(http::endpoint(source).is_err());
    }
    let url = http::endpoint("https://src.example/distribution/")?;
    let key = SigningKey::from_bytes(&[39; 32]);
    let feed = Feed {
        source: Source::Https(url),
        root: key.verifying_key().to_bytes(),
    };
    let base = release(b"fixture");
    let at = now();
    let validate = |v: &Value| feed.verify(signed(&key, v), Some(at));
    let receipt = validate(&base)?;
    for other in [
        "dev.agentharness.workspace",
        "dev.agentharness.universal.rehearsal",
        "dev.agentharness.desktop",
        "dev.agentharness.universal",
    ] {
        if other == PRODUCT {
            continue;
        }
        let mut foreign = base.clone();
        foreign["product"] = json!(other);
        assert!(
            validate(&foreign).is_err(),
            "Reject a signed update for {other}."
        );
    }
    let mut changed: Value = serde_json::from_slice(&receipt.document)?;
    changed["catalog"]["release"]["version"] = json!("5.2.3");
    assert!(
        feed.verify(serde_json::to_vec(&changed)?, Some(at))
            .is_err()
    );
    assert!(
        feed.verify(signed(&SigningKey::from_bytes(&[11; 32]), &base), Some(at))
            .is_err()
    );
    let mut r = receipt.catalog.release.unwrap();
    r.plugin_api = Some(crate::plugins::API + 1);
    assert!(r.upgrade_from("1.0.0").is_err());
    r.plugin_api = None;
    assert!(r.upgrade_from("1.0.0")?);
    assert!(!r.upgrade_from("1.1.0")?);
    for v in ["0.8.0", "1.1.1", "1.0.0+untrusted"] {
        assert!(r.upgrade_from(v).is_err());
    }
    r.schema += 1;
    assert!(r.upgrade_from("1.0.0").is_err());
    r.schema -= 1;
    r.protocol += 1;
    assert!(r.upgrade_from("1.0.0").is_err());
    for (field, value) in [
        ("product", json!("other")),
        ("platform", json!("macos")),
        ("arch", json!("wrong")),
        ("issued", json!(at + 70000)),
        ("expires", json!(at - 1)),
        ("sequence", json!(-1)),
        ("root", json!("project")),
    ] {
        let mut bad = base.clone();
        bad[field] = value;
        assert!(validate(&bad).is_err(), "{field}");
    }
    for name in [
        "../tool.exe",
        "C:tool.exe",
        "https://another/file.exe",
        "aux.exe",
        "upgrade.exe.txt",
    ] {
        let mut bad = base.clone();
        bad["release"]["artifact"]["file"] = json!(name);
        assert!(validate(&bad).is_err());
    }
    Ok(())
}
#[test]
fn signed_sequence_survives_restart_and_incomplete_or_changed_bytes_never_activate() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let stage = tempfile::tempdir()?;
    let profile = tempfile::tempdir()?;
    let key = SigningKey::from_bytes(&[75; 32]);
    let feed = Feed::local(dir.path(), key.verifying_key().to_bytes())?;
    let source = dir.path().join("catalog.json");
    let data = b"tiny local test file";
    let h = Harness::open(profile.path())?;
    let mut next = release(data);
    let other = dir.path().join("catalog-experimental.json");
    fs::write(&other, signed(&key, &next))?;
    assert!(feed.fetch_channel(&h, Channel::Experimental).is_err());
    let mut experimental = next.clone();
    experimental["channel"] = json!("experimental");
    experimental["sequence"] = json!(800);
    fs::write(&other, signed(&key, &experimental))?;
    fs::write(&source, signed(&key, &experimental))?;
    assert!(feed.fetch(&h).is_err());
    let receipt = feed.fetch_channel(&h, Channel::Experimental)?;
    h.write(|tx| feed.current(tx, &receipt))?;
    fs::write(&source, signed(&key, &next))?;
    let r = feed.fetch(&h)?.catalog.release.unwrap();
    let pkg = dir.path().join(&r.artifact.file);
    for body in [&data[0..10], &[1u8; 20], &[3u8; 21]] {
        fs::write(&pkg, body)?;
        assert!(feed.download(&r.artifact, stage.path(), 0).is_err());
        assert_eq!(stage.path().read_dir()?.count(), 0);
    }
    fs::write(&pkg, data)?;
    assert!(feed.download(&r.artifact, stage.path(), u64::MAX).is_err());
    let file = feed.download(&r.artifact, stage.path(), 0)?;
    assert_eq!(fs::read(file.path())?, data);
    drop(file);
    drop(h);
    let h = Harness::open(profile.path())?;
    feed.fetch(&h)?;
    next["release"]["notes"] = json!("Conflicting build");
    for sequence in [11, 10, 12] {
        next["sequence"] = json!(sequence);
        fs::write(&source, signed(&key, &next))?;
        assert_eq!(feed.fetch(&h).is_ok(), sequence == 12);
    }
    Ok(())
}

#[test]
fn personal_source_is_fixed_offline_and_requires_signed_local_bytes() -> Result<()> {
    let local = tempfile::tempdir()?;
    let profile = tempfile::tempdir()?;
    let h = Harness::open(profile.path())?;
    let key = SigningKey::from_bytes(&[64; 32]);
    let feed = Feed::private(local.path(), key.verifying_key().to_bytes())?;
    let root = local.path().join(PRODUCT).join("Signed updates");
    let catalog = root.join("catalog.json");
    let next = release(b"isolated candidate");
    let document = signed(&key, &next);
    assert!(feed.fetch(&h).is_err(), "No local source is configured yet");
    assert!(!root.exists(), "Checking cannot create the source");
    feed.verify(document.clone(), None)?;
    std::fs::create_dir_all(&root)?;
    fs::write(&catalog, serde_json::to_vec(&next)?)?;
    assert!(
        feed.fetch(&h).is_err(),
        "A local catalog still needs a valid signature"
    );
    fs::write(&catalog, &document)?;
    let receipt = feed.fetch(&h)?;
    h.write(|tx| feed.current(tx, &receipt))?;
    let artifact = &receipt.catalog.release.unwrap().artifact;
    assert!(feed.download(artifact, profile.path(), 0).is_err());
    fs::write(root.join(&artifact.file), b"isolated candidate")?;
    assert_eq!(
        fs::read(feed.download(artifact, profile.path(), 0)?.path())?,
        b"isolated candidate"
    );
    assert!(feed.stream("../catalog.json").is_err());
    assert!(feed.stream(r"nested\catalog.json").is_err());
    assert!(feed.stream("catalog.json:stream").is_err());
    assert!(feed.stream("CON").is_err());
    let offline = local.path().join("Stored elsewhere");
    fs::rename(&root, &offline)?;
    assert!(feed.fetch(&h).is_err());
    feed.verify(document, None)?;
    fs::rename(offline, root)?;
    feed.fetch(&h)?;
    Ok(())
}

#[test]
fn transition_needs_a_signed_source_and_an_independently_pinned_next_series() -> Result<()> {
    let key = SigningKey::from_bytes(&[31; 32]);
    let feed = Feed {
        source: Source::Https(http::endpoint("https://src.example/releases/")?),
        root: key.verifying_key().to_bytes(),
    };
    let mut payload = release(b"next executable");
    let source = hash(b"current executable");
    payload["release"]["version"] = json!("1.0.0");
    payload["release"]["minimum"] = json!("1.0.8");
    payload["release"]["transition"] = json!({"series":1,"source_sha256":source});
    // A normal build cannot opt itself into a reset from a signed feed alone.
    assert!(feed.verify(signed(&key, &payload), Some(now())).is_err());
    let mut r: Release = serde_json::from_value(payload["release"].clone())?;
    let pin = format!("1@1.0.0@{}", r.artifact.sha256);
    let bridge = Some((0, pin.as_str(), source.as_str()));
    assert!(r.compatible("1.0.8", bridge)?);
    for from in ["1.0.7", "1.0.9", "1.0.0"] {
        assert!(r.compatible(from, bridge).is_err());
    }
    assert!(r.compatible("1.0.8", None).is_err());
    assert!(r.compatible("1.0.8", Some((0, &pin, "other"))).is_err());
    assert!(r.compatible("1.0.8", Some((1, &pin, &source))).is_err());
    assert!(r.compatible("1.0.8", Some((0, "wrong", &source))).is_err());
    r.artifact.sha256 = hash(b"other");
    assert!(r.compatible("1.0.8", bridge).is_err());
    r.transition = None;
    assert!(r.compatible("1.0.8", bridge).is_err());
    Ok(())
}

#[test]
fn signed_normal_catalogs_and_counters_belong_to_one_series() -> Result<()> {
    let key = SigningKey::from_bytes(&[34; 32]);
    let root = key.verifying_key().to_bytes();
    let feed = Feed {
        source: Source::Https(http::endpoint("https://src.example/updates/")?),
        root,
    };
    let mut catalog = release(b"example");
    catalog.as_object_mut().unwrap().remove("series");
    assert!(feed.verify(signed(&key, &catalog), Some(now())).is_err());
    catalog["series"] = json!(0);
    assert!(feed.verify(signed(&key, &catalog), Some(now())).is_err());
    catalog["series"] = json!(series()?);
    assert!(feed.verify(signed(&key, &catalog), Some(now())).is_ok());
    catalog["series"] = json!(1u32.wrapping_add(series()?));
    assert!(feed.verify(signed(&key, &catalog), Some(now())).is_err());
    assert_eq!(Channel::Stable.series_key(root, 0), hash(root));
    assert_ne!(
        Channel::Stable.series_key(root, 0),
        Channel::Stable.series_key(root, 1)
    );
    assert_ne!(
        Channel::Experimental.series_key(root, 1),
        Channel::Stable.series_key(root, 1)
    );
    Ok(())
}
