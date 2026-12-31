//! No UI, subprocess, user files, network, model downloads or real inference.
use super::*;

#[test]
fn strict_local_configuration_only() {
    for bad in [
        json!({"op":"local","endpoint":"http://127.0.0.1"}),
        json!({"op":"configure","project":"sample","allowPrivate":true,"consent":true,"path":"unknown"}),
        json!({"op":"text","prompt":"sample"}),
        json!({"op":"probe","project":"sample","consent":true,"prompt":"foreign"}),
        json!({"op":"probe","project":"sample","consent":true,"lane":"remote"}),
        json!({"op":"check"}),
    ] {
        assert!(serde_json::from_value::<Request>(bad).is_err());
    }
    assert!(
        serde_json::from_value::<Request>(
            json!({"op":"configure","project":"sample","allowPrivate":false,"consent":true})
        )
        .is_ok()
    );
}
#[test]
fn command_has_no_prompt_or_remote_selector() -> Result<()> {
    let mut cmd = Command::new(ENGINE);
    stage::arguments(&mut cmd, "model.gguf", "input.bin", Input::Text("sample"));
    let args = cmd
        .get_args()
        .map(|v| v.to_str().unwrap())
        .collect::<Vec<_>>();
    for flag in [
        "--offline",
        "--binary-file",
        "--no-conversation",
        "--no-display-prompt",
        "--predict",
    ] {
        assert!(args.contains(&flag));
    }
    assert!(
        !args
            .iter()
            .any(|s| s.contains("://") || s.starts_with("--hf") || s.starts_with("--prompt"))
    );
    stage::validate_engine(&args.join(" "))?;
    assert!(args.windows(2).any(|pair| pair == ["--predict", "1024"]));
    let mut probe = Command::new(ENGINE);
    stage::arguments(&mut probe, "model.gguf", "input.bin", Input::Probe);
    let probe_args = probe
        .get_args()
        .map(|v| v.to_str().unwrap())
        .collect::<Vec<_>>();
    assert!(
        probe_args
            .windows(2)
            .any(|pair| pair == ["--predict", "16"])
    );
    assert!(probe_args.contains(&"--offline"));
    assert!(!probe_args.contains(&Input::Probe.body()));
    assert!(stage::validate_engine("old runtime").is_err());
    assert!(validate_prompt("password = 'test value'").is_err());
    assert!(validate_prompt(&"A".repeat(6145)).is_err());
    assert!(answer("\u{1b}command".into()).is_err());
    assert_eq!(answer("result [end of text]\n".into())?, "result");
    Ok(())
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn local_pins_project_consent_and_change_detection() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let engine = root.join(ENGINE);
    let model = root.join("fixture.gguf");
    let mut exe = vec![0; 64];
    if cfg!(windows) {
        exe[..2].copy_from_slice(b"MZ");
    } else {
        exe[..4].copy_from_slice(b"\x7fELF");
    }
    fs::write(&engine, &exe)?;
    let mut header = b"GGUF".to_vec();
    header.extend(3u32.to_le_bytes());
    header.extend(1u64.to_le_bytes());
    header.extend(1u64.to_le_bytes());
    fs::write(&model, &header)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for file in [&engine, &model] {
            fs::set_permissions(file, fs::Permissions::from_mode(0o600))?;
        }
    }
    let cfg = stage::configuration("demo".into(), false, engine.clone(), model.clone())?;
    let stop = AtomicBool::new(false);
    stage::verify(&cfg, &stop)?;
    assert!(stage::verify(&cfg, &AtomicBool::new(true)).is_err());
    assert_eq!(run(root, Request::Local {})?["configured"], false);
    save(root, &cfg)?;
    let local = run(root, Request::Local {})?;
    assert_eq!(local["configured"], true);
    assert_eq!(local["verified"], false);
    assert!(
        !local
            .to_string()
            .contains(&root.to_string_lossy().to_string())
    );
    assert!(permitted(root, "demo", false).is_ok());
    assert!(permitted(root, "demo", true).is_err());
    assert!(permitted(root, "other", false).is_err());
    assert!(run(root, Request::Disable { consent: false }).is_err());
    assert!(run(root, Request::Check { consent: false }).is_err());
    for (project, consent) in [("demo", false), ("foreign", true)] {
        assert!(
            probe(
                root,
                project,
                consent,
                |_, _| panic!("unexpected consent"),
                |_| panic!("unexpected execution")
            )
            .is_err()
        );
    }
    assert!(
        probe(
            root,
            "demo",
            true,
            |_, _| bail!("declined"),
            |_| panic!("unexpected execution")
        )
        .is_err()
    );
    for text in ["READY", "synthetic output"] {
        let reply = probe(
            root,
            "demo",
            true,
            |ok, message| {
                assert!(ok && message.contains(Input::Probe.body()));
                Ok(())
            },
            |current| {
                assert!(*current == cfg);
                Ok(text.into())
            },
        )?;
        assert_eq!(reply["probe"]["matched"], text == "READY");
        assert!(!reply.to_string().contains(text));
        assert_eq!(reply["allowPrivate"], false);
        assert!(run(root, Request::Local {})?["probe"].is_null());
    }
    header[8] = 2;
    fs::write(&model, &header)?;
    assert!(stage::verify(&cfg, &stop).is_err());
    header[8] = 1;
    fs::write(&model, &header)?;
    exe[15] = 1;
    fs::write(&engine, &exe)?;
    assert!(stage::verify(&cfg, &stop).is_err());
    Ok(())
}
