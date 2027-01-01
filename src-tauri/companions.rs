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

fn plain(dir: &Path) {
    let meta = fs::symlink_metadata(dir).expect("Missing kit directory");
    assert!(meta.is_dir(), "Expected an ordinary kit directory");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        assert_eq!(
            meta.file_attributes() & 0x400,
            0,
            "Redirected kit directory"
        );
    }
}

fn selected(files: &serde_json::Map<String, serde_json::Value>, kind: &str, os: &str) {
    if kind == "Tools" {
        let mut required = vec![
            "desktop.pyw",
            "editor-setup/editor_setup.py",
            "voice-studio/voice_window.py",
            "voice-studio/elevenlabs.py",
            "meshy-prototypes/mesh_window.py",
            "meshy-prototypes/adapter.py",
            "handoff/handoff_window.py",
            "handoff/handoff.py",
        ];
        match os {
            "windows" => required.push("agent-tools.exe"),
            "macos" => required.push("agent-tools"),
            "linux" => {}
            _ => panic!("Unsupported companion host"),
        }
        assert_eq!(files.len(), required.len());
        assert!(required.iter().all(|name| files.contains_key(*name)));
    } else {
        for name in [
            "index.html",
            "studio/index.html",
            "wiki/index.html",
            "voice-studio/index.html",
            "meshy-prototypes/index.html",
            "blender-live/agent_scene_bridge.zip",
            "godot-live/agent_scene.zip",
        ] {
            assert!(files.contains_key(name), "Missing public tool entry");
        }
    }
}

pub fn embed(out: &Path) {
    // A project adapter is always an explicit local import. Only the two
    // public manifests can be used as inputs to a desktop image.
    for key in [
        "HARNESS_DESKTOP_ADAPTER_FILE",
        "HARNESS_DESKTOP_ADAPTER_SHA256",
        "HARNESS_DESKTOP_TOOL_HOST",
        "HARNESS_DESKTOP_TOOL_HOST_SHA256",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
        assert!(
            env::var_os(key).is_none(),
            "Remove the legacy local build overrides"
        );
    }
    println!("cargo:rerun-if-env-changed=HARNESS_DESKTOP_COMPANION_DIR");
    let base = env::var_os("HARNESS_DESKTOP_COMPANION_DIR").map(std::path::PathBuf::from);
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let pins = base.as_ref().map(|dir| {
        assert!(
            dir.is_absolute()
                && env::var_os("CARGO_FEATURE_BROKER_PAYLOAD").is_none()
                && env::var_os("CARGO_FEATURE_REHEARSAL").is_none()
        );
        plain(dir);
        let f = dir.join("pins.json");
        println!("cargo:rerun-if-changed={}", f.display());
        let meta = fs::symlink_metadata(&f).unwrap();
        assert!(meta.is_file() && meta.len() <= 512);
        let pins: serde_json::Value = serde_json::from_slice(&fs::read(f).unwrap()).unwrap();
        assert_eq!(pins.as_object().unwrap().len(), 2);
        pins
    });
    let mut source = String::new();
    for kind in ["Workspace", "Tools"] {
        let upper = kind.to_uppercase();
        source.push_str(&format!("static {upper}: Payload = &[\n"));
        if let (Some(base), Some(pins)) = (&base, &pins) {
            let pin = pins[kind.to_lowercase()].as_str().unwrap();
            assert!(pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit()));
            println!("cargo:rustc-env=HARNESS_DESKTOP_{upper}_MANIFEST={pin}");
            let dir = base.join(format!("{kind}-{}", &pin[..16]));
            plain(&dir);
            let manifest = read(&dir.join("contents.json"), pin, 65536);
            let info: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
            assert_eq!(
                info["format"],
                if kind == "Tools" {
                    "desktop-kit/1"
                } else {
                    "creative-kit/1"
                }
            );
            let files = info["files"].as_object().expect("Missing file list");
            assert!((1..=128).contains(&files.len()) && !files.contains_key("contents.json"));
            selected(files, kind, &os);
            let mut left = if kind == "Tools" { 56 } else { 8 } * 1024 * 1024 + 65536;
            for (i, name) in std::iter::once("contents.json")
                .chain(files.keys().map(String::as_str))
                .enumerate()
            {
                assert!(name.split('/').all(|part| {
                    !part.is_empty()
                        && !matches!(part, "." | "..")
                        && part
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"_.- ".contains(&c))
                }));
                let p = dir.join(name);
                for parent in p.ancestors().skip(1).take_while(|a| *a != dir) {
                    plain(parent);
                }
                let limit = if kind == "Tools" && matches!(name, "agent-tools" | "agent-tools.exe")
                {
                    48 * 1024 * 1024
                } else {
                    1024 * 1024
                };
                let data = if i == 0 {
                    manifest.clone()
                } else {
                    read(&p, files[name].as_str().unwrap(), limit)
                };
                assert!(!data.is_empty() && data.len() <= left);
                left -= data.len();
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
