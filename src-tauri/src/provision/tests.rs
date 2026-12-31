use super::*;
use crate::feed::Artifact;
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use std::{
    io::{Cursor, Write},
    path::Path,
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn package(folder: &Path, entries: &[(&str, &[u8])]) -> Result<Tool> {
    let mut out = ZipWriter::new(Cursor::new(vec![]));
    for (name, bytes) in entries {
        out.start_file(
            *name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )?;
        out.write_all(bytes)?;
    }
    let archive = out.finish()?.into_inner();
    fs::write(folder.join("test.zip"), &archive)?;
    Ok(Tool {
        vc14_minimum: None,
        name: "python".into(),
        version: "3.14.5".into(),
        executable: "bin/python.exe".into(),
        artifact: Artifact {
            size: archive.len() as u64,
            sha256: hash(&archive),
            file: "test.zip".into(),
        },
    })
}
fn publish(source: &Path, tool: &Tool) -> Result<Feed> {
    let key = SigningKey::from_bytes(&[21; 32]);
    let catalog = json!({"series":1,"product":crate::identity::PRODUCT,"arch":std::env::consts::ARCH,"platform":"windows",
        "sequence":90,"issued":now()-1000,"expires":now()+3600000,"release":null,"tools":[tool]});
    let signature = STANDARD.encode(key.sign(&serde_json::to_vec(&catalog)?).to_bytes());
    fs::write(
        source.join("catalog.json"),
        serde_json::to_vec(&json!({"catalog":catalog,"signature":signature}))?,
    )?;
    Feed::local(source, key.verifying_key().to_bytes())
}
#[test]
fn rejects_unsafe_archive_before_writing_and_detects_modified_tree() -> Result<()> {
    let t = tempfile::tempdir()?;
    let content = t.path().join("empty");
    fs::create_dir(&content)?;
    let path = t.path().join("test.zip");
    for name in [
        "../outside",
        "C:/outside",
        "other:stream.exe",
        "BIN/Python.exe",
        "bin/aux.dll",
        "bin\\other.exe",
        "abc.",
    ] {
        let item = package(t.path(), &[("bin/python.exe", b"one"), (name, b"never")])?;
        assert!(
            archive::package(&item, &path, &content, true).is_err(),
            "{name}"
        );
        assert_eq!(content.read_dir()?.count(), 0);
    }
    let item = package(
        t.path(),
        &[("bin/python.exe", b"one"), ("bin/dependency.dll", b"two")],
    )?;
    let exe = archive::package(&item, &path, &content, true)?;
    archive::package(&item, &path, &content, false)?;
    let extra = exe.with_file_name("extra.dll");
    fs::write(&extra, b"injected")?;
    assert!(archive::package(&item, &path, &content, false).is_err());
    fs::remove_file(extra)?;
    fs::write(exe.with_file_name("dependency.dll"), b"bad")?;
    assert!(archive::package(&item, &path, &content, false).is_err());
    Ok(())
}
#[test]
fn tool_installation_is_explicit_for_untrusted_and_permission_bound() -> Result<()> {
    let p = tempfile::tempdir()?;
    let repo = tempfile::tempdir()?;
    let h = Harness::open(p.path())?;
    let project = h
        .write(|tx| projects::add(tx, repo.path().to_str().unwrap(), h.profile()))?
        .as_str()
        .unwrap()
        .to_owned();
    let mut grant = Grant {
        project: project.clone(),
        permission: 1,
        task: None,
        update: false,
        interactive: false,
    };
    let allowed = |grant: &Grant| h.write(|tx| grant.check(tx)).is_ok();
    assert!(!allowed(&grant));
    grant.interactive = true;
    assert!(allowed(&grant));
    h.set_trust(&project, 1, true)?;
    assert!(!allowed(&grant));
    grant.permission = 2;
    grant.interactive = false;
    assert!(allowed(&grant));
    grant.update = true;
    assert!(!allowed(&grant));
    h.write(|tx| {
        let mut p = tx.get("projects", &project)?;
        p["autoTools"] = json!(false);
        p["toolUpdates"] = json!(true);
        tx.put("projects", &p)
    })?;
    assert!(allowed(&grant));
    grant.update = false;
    assert!(!allowed(&grant));
    grant.interactive = true;
    assert!(allowed(&grant));
    grant.task = Some("worker".into());
    h.write(|tx| {
        tx.put(
            "tasks",
            &json!({"id":"worker","status":"working","project":project,"denied":["installLocal"]}),
        )
    })?;
    assert!(!allowed(&grant));
    Ok(())
}
#[test]
fn signed_isolated_package_runs_its_real_version_probe_and_reopens_offline() -> Result<()> {
    let t = tempfile::tempdir()?;
    let profile = tempfile::tempdir()?;
    let exe = process::installed("python")
        .context("This live test needs a local Windows Python installation.")?;
    let version = runtime::probe("python", &exe, true)?;
    let dir = exe.parent().unwrap();
    let mut entries = vec![("bin/python.exe".to_owned(), fs::read(&exe)?)];
    for f in dir.read_dir()? {
        let path = f?.path();
        let name = path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        if (name.starts_with("python3") || name.starts_with("vcruntime")) && name.ends_with(".dll")
        {
            entries.push((format!("bin/{name}"), fs::read(&path)?));
        }
    }
    let mut tool = package(
        t.path(),
        &entries
            .iter()
            .map(|(k, b)| (k.as_str(), b.as_slice()))
            .collect::<Vec<_>>(),
    )?;
    tool.version = version;
    let feed = publish(t.path(), &tool)?;
    let h = Harness::open(profile.path())?;
    let project = s(&h.snapshot()?["projects"][0], "id").to_owned();
    let mut grant = Grant {
        project: project.clone(),
        task: None,
        permission: 1,
        interactive: false,
        update: false,
    };
    let doc = feed.fetch(&h)?;
    assert!(h.install(&feed, &grant, &tool, &doc).is_err());
    assert!(!h.profile().join("Tools").exists());
    grant.interactive = true;
    let portable = h.install(&feed, &grant, &tool, &doc)?;
    assert!(portable.starts_with(h.profile()));
    assert_eq!(runtime::probe("python", &portable, true)?, tool.version);
    assert_eq!(h.install(&feed, &grant, &tool, &doc)?, portable);
    let global = process::find("python");
    {
        let _scope =
            runtime::Scope::enter(BTreeMap::from([("python".to_owned(), portable.clone())]));
        assert_eq!(process::find("python").as_ref(), Some(&portable));
        assert_eq!(
            std::thread::spawn(|| process::find("python"))
                .join()
                .unwrap(),
            global
        );
    }
    assert_eq!(process::find("python"), global);
    let row = h.tool_records(&project)?.pop().unwrap();
    assert!(h.installed_tool(&feed, "another", "python", &row).is_err());
    drop(h);
    drop(t);
    let h = Harness::open(profile.path())?;
    assert_eq!(h.installed_tool(&feed, &project, "python", &row)?, portable);
    fs::write(portable.with_file_name("added.dll"), b"unexpected")?;
    assert!(h.installed_tool(&feed, &project, "python", &row).is_err());
    Ok(())
}
