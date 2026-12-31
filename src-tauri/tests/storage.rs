use anyhow::Result;
use serde_json::Value;
use std::{fs, path::Path};
use agent_workspace::{
    Harness,
    storage::{CLASSES, StoragePolicy},
};
use tempfile::tempdir;
fn get<'a>(rows: &'a Value, key: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|r| r["category"] == key)
        .unwrap()
}
fn pending(rows: &Value, key: &str) -> bool {
    !get(rows, key)["pending"].as_array().unwrap().is_empty()
}
fn read_item(h: &Harness, p: &str, a: &Value) -> Result<Vec<u8>> {
    Ok(fs::read(h.object(p, a["id"].as_str().unwrap())?)?)
}
fn create(dir: &Path) -> Result<(Harness, String)> {
    let h = Harness::open(&dir.join("profile"))?;
    let p = h.snapshot()?["projects"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    Ok((h, p))
}
#[test]
fn disconnect_reconnect_low_space_tamper_and_restart() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let drive = root.join("archive on second drive");
    fs::create_dir(&drive)?;
    let (h, p) = create(root)?;
    let input = root.join("user draft.txt");
    fs::write(&input, b"first revision")?;
    let a = h.retain_file(&p, "verification", "original.txt", &input, true, "proof")?;
    let key = a["id"].as_str().unwrap();
    let source = h.object(&p, key)?;
    let report = h.storage_configure(
        "global",
        "verification",
        Some(&drive),
        StoragePolicy {
            reserve: 10_485_760,
            ..Default::default()
        },
    )?;
    assert!(pending(&report, "verification"));
    assert!(h.storage_path(&p, "verification", 1).is_err());
    assert_eq!(h.object(&p, key)?, source);
    assert_eq!(fs::read(&source)?, b"first revision");
    let offline = root.join("disconnected");
    fs::rename(&drive, &offline)?;
    drop(h);
    let h = Harness::open(&root.join("profile"))?;
    let report = h.storage_configure(
        "global",
        "verification",
        None,
        StoragePolicy {
            reserve: 1,
            version: 1,
            ..Default::default()
        },
    )?;
    assert!(pending(&report, "verification"));
    assert!(get(&report, "verification")["available"].is_null());
    assert!(!drive.exists());
    assert_eq!(h.maintain_storage()?, 0);
    assert!(source.exists());
    fs::rename(&offline, &drive)?;
    let dest = h
        .storage_path(&p, "verification", 14)?
        .join(a["digest"].as_str().unwrap());
    fs::write(&dest, b"unrelated collision")?;
    assert_eq!(h.maintain_storage()?, 0);
    assert!(pending(&h.storage_report(&p)?, "verification"));
    assert_eq!(fs::read(&dest)?, b"unrelated collision");
    assert!(source.exists());
    fs::rename(&dest, root.join("collision preserved.txt"))?;
    assert_eq!(h.maintain_storage()?, 0);
    assert!(!pending(&h.storage_report(&p)?, "verification"));
    assert!(!source.exists());
    assert_eq!(h.object(&p, key)?, dest);
    assert_eq!(read_item(&h, &p, &a)?, b"first revision");
    assert_eq!(fs::read(&input)?, b"first revision");
    fs::rename(&drive, &offline)?;
    fs::create_dir(&drive)?;
    assert!(
        h.storage_path(&p, "verification", 1).is_err(),
        "wrong replacement volume accepted"
    );
    Ok(())
}
#[test]
fn dedupe_preserve_pins_deliverables_and_independent_overrides() -> Result<()> {
    let temp = tempdir()?;
    let (h, p) = create(temp.path())?;
    let personal = temp.path().join("custom media");
    fs::create_dir(&personal)?;
    let shared = temp.path().join("global media");
    fs::create_dir(&shared)?;
    h.storage_configure(
        "global",
        "raw",
        Some(&shared),
        StoragePolicy {
            reserve: 1,
            ..Default::default()
        },
    )?;
    h.storage_configure(
        &p,
        "raw",
        Some(&personal),
        StoragePolicy {
            reserve: 1,
            ..Default::default()
        },
    )?;
    assert!(
        h.storage_configure(
            &p,
            "raw",
            Some(&shared),
            StoragePolicy {
                reserve: 1,
                ..Default::default()
            }
        )
        .is_err()
    );
    let report = h.storage_report(&p)?;
    assert_eq!(report.as_array().unwrap().len(), CLASSES.len());
    let src = temp.path().join("original");
    fs::write(&src, b"keep all bytes")?;
    let a = h.retain_file(&p, "raw", "a.wav", &src, true, "sample")?;
    let b = h.retain_file(&p, "raw", "b.wav", &src, false, "sample")?;
    let c = h.retain_file(&p, "deliverables", "final.wav", &src, false, "output")?;
    let path = h.object(&p, a["id"].as_str().unwrap())?;
    assert!(path.starts_with(personal.canonicalize()?));
    assert_eq!(path, h.object(&p, b["id"].as_str().unwrap())?);
    assert_eq!(get(&h.storage_report("global")?, "raw")["bytes"], 14);
    h.storage_configure("global", "deliverables", None, StoragePolicy::default())?;
    assert_eq!(h.maintain_storage()?, 0);
    h.storage_configure(
        &p,
        "raw",
        None,
        StoragePolicy {
            version: 1,
            inherit: true,
            ..Default::default()
        },
    )?;
    assert!(
        h.object(&p, b["id"].as_str().unwrap())?
            .starts_with(shared.canonicalize()?)
    );
    h.pin_file(&p, a["id"].as_str().unwrap(), false)?;
    assert_eq!(h.maintain_storage()?, 14);
    assert!(read_item(&h, &p, &b).is_err());
    assert_eq!(read_item(&h, &p, &c)?, fs::read(&src)?);
    assert!(h.storage_path(&p, "../escape", 0).is_err());
    Ok(())
}
