//! Configured builds can carry their exact, reviewed companion files across a
//! launcher-only update. Never include a directory by glob or embed source paths.
use sha2::{Digest, Sha256};
use std::{env, fs, path::Path};

fn read(path: &Path, pin: &str, limit: u64) -> Vec<u8> {
    println!("cargo:rerun-if-changed={}", path.display());
    let meta = fs::symlink_metadata(path).expect("Missing companion");
    assert!(meta.is_file() && meta.len() <= limit);
    let data = fs::read(path).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&data)),
        pin,
        "Companion digest changed"
    );
    data
}

pub fn embed(out: &Path) {
    let mut source = String::new();
    println!("cargo:rerun-if-env-changed=HARNESS_DESKTOP_COMPANION_DIR");
    for (kind, variable) in [
        ("Workspace", "HARNESS_DESKTOP_WORKSPACE_MANIFEST"),
        ("Tools", "HARNESS_DESKTOP_TOOLS_MANIFEST"),
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
        source.push_str(&format!("static {}: Payload = &[\n", kind.to_uppercase()));
        if let Some(base) = env::var_os("HARNESS_DESKTOP_COMPANION_DIR") {
            assert!(
                Path::new(&base).is_absolute()
                    && env::var_os("CARGO_FEATURE_BROKER_PAYLOAD").is_none()
                    && env::var_os("CARGO_FEATURE_REHEARSAL").is_none()
                    && env::var_os("CARGO_FEATURE_CUSTOM_PROTOCOL").is_some()
                    && env::var("PROFILE").as_deref() == Ok("release")
                    && env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
            );
            let pin = env::var(variable).expect("Provide both companion identities");
            assert!(pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit()));
            let dir = Path::new(&base).join(format!("{kind}-{}", &pin[..16]));
            let manifest = read(&dir.join("contents.json"), &pin, 65536);
            let info: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
            let files = info["files"].as_object().expect("Missing file list");
            assert!((1..=128).contains(&files.len()) && !files.contains_key("contents.json"));
            let mut left = 8 * 1024 * 1024;
            for (i, (name, data)) in std::iter::once(("contents.json", manifest))
                .chain(files.iter().map(|(name, digest)| {
                    assert!(name.split('/').all(|part| !part.is_empty()
                        && !matches!(part, "." | "..")
                        && !part.contains(['\\', ':', '\0'])));
                    (
                        name.as_str(),
                        read(&dir.join(name), digest.as_str().unwrap(), 1024 * 1024),
                    )
                }))
                .enumerate()
            {
                if i > 0 {
                    assert!(data.len() <= left);
                    left -= data.len();
                }
                let file = format!("bundle-{kind}-{i}");
                fs::write(out.join(&file), data).unwrap();
                source.push_str(&format!(
                    "({name:?},include_bytes!(concat!(env!(\"OUT_DIR\"),\"/{file}\"))),\n"
                ));
            }
        }
        source.push_str("];\n");
    }
    fs::write(out.join("companion_data.rs"), source).unwrap();
}
