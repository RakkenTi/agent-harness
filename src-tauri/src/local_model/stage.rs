use super::*;

const MODEL_LIMIT: u64 = 8 * 1024 * 1024 * 1024;
const BINARY_LIMIT: u64 = 512 * 1024 * 1024;
const CHANGED: &str = "The local model or runtime changed. Review and configure it again.";

fn digest(
    path: &Path,
    engine: bool,
    stop: &AtomicBool,
    destination: Option<&Path>,
) -> Result<String> {
    ensure!(safe_path(path), INVALID);
    if engine {
        ensure!(path.file_name().is_some_and(|n| n == ENGINE), INVALID);
    } else {
        label(path)?;
    }
    let mut input = platform::open(path)?;
    let len = input.metadata()?.len();
    ensure!(
        (24..=if engine { BINARY_LIMIT } else { MODEL_LIMIT }).contains(&len),
        INVALID
    );
    let mut out = destination.map(|path| File::create_new(path)).transpose()?;
    let mut sha = Sha256::new();
    let start = Instant::now();
    let mut remaining = len;
    let mut buf = vec![0; 256 * 1024];
    while remaining > 0 {
        ensure!(
            !stop.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(180),
            STOPPED
        );
        let n = buf.len().min(remaining as usize);
        input.read_exact(&mut buf[..n])?;
        if remaining == len {
            if engine {
                ensure!(
                    buf.starts_with(if cfg!(windows) {
                        b"MZ".as_slice()
                    } else {
                        b"\x7fELF".as_slice()
                    }),
                    INVALID
                );
            } else {
                ensure!(
                    buf.starts_with(b"GGUF")
                        && matches!(u32::from_le_bytes(buf[4..8].try_into()?), 2 | 3)
                        && u64::from_le_bytes(buf[8..16].try_into()?) > 0
                        && u64::from_le_bytes(buf[16..24].try_into()?) > 0,
                    INVALID
                );
            }
        }
        sha.update(&buf[..n]);
        if let Some(ref mut target) = out {
            target.write_all(&buf[..n])?;
        }
        remaining -= n as u64;
    }
    ensure!(input.read(&mut buf[..1])? == 0, CHANGED);
    if let Some(target) = out {
        target.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            target.set_permissions(fs::Permissions::from_mode(if engine {
                0o500
            } else {
                0o400
            }))?;
        }
    }
    Ok(format!("{:x}", sha.finalize()))
}
pub(super) fn configuration(
    project: String,
    allow_private: bool,
    engine: PathBuf,
    model: PathBuf,
) -> Result<Config> {
    ensure!(project_id(&project), DENIED);
    let stop = AtomicBool::new(false);
    let engine = Pinned {
        sha256: digest(&engine, true, &stop, None)?,
        path: engine,
    };
    let model = Pinned {
        sha256: digest(&model, false, &stop, None)?,
        path: model,
    };
    Ok(Config {
        project,
        allow_private,
        engine,
        model,
    })
}
pub(super) fn verify(cfg: &Config, stop: &AtomicBool) -> Result<()> {
    for (asset, engine) in [(&cfg.engine, true), (&cfg.model, false)] {
        ensure!(
            digest(&asset.path, engine, stop, None)? == asset.sha256,
            CHANGED
        );
    }
    Ok(())
}

/// Concurrent requests for the same approved pair may share only the
/// read-only bundle. The final owner drops both files and the sandbox.
/// Each request has its own prompt and never reuses previous chat state.
pub(super) struct Stage {
    root: PathBuf,
    config: Config,
    _files: Vec<File>,
    pub bundle: TempDir,
    pub sandbox: platform::Sandbox,
    pub busy: Mutex<()>,
}

pub(super) fn acquire(root: &Path, cfg: &Config, stop: &AtomicBool) -> Result<Arc<Stage>> {
    let mut cache = ACTIVE.lock().map_err(|_| anyhow::anyhow!(BUSY))?;
    if let Some(current) = cache.as_ref().and_then(Weak::upgrade) {
        ensure!(current.root == root && current.config == *cfg, BUSY);
        verify(cfg, stop)?;
        return Ok(current);
    }
    let bundle = tempfile::tempdir_in(root)?;
    let sandbox = platform::sandbox(&bundle)?;
    let mut files = vec![];
    for (asset, name, engine) in [
        (&cfg.engine, ENGINE, true),
        (&cfg.model, "model.gguf", false),
    ] {
        let target = bundle.path().join(name);
        ensure!(
            digest(&asset.path, engine, stop, Some(&target))? == asset.sha256,
            CHANGED
        );
        files.push(platform::open(&target)?);
    }
    let item = Arc::new(Stage {
        root: root.into(),
        config: cfg.clone(),
        _files: files,
        bundle,
        sandbox,
        busy: Mutex::new(()),
    });
    *cache = Some(Arc::downgrade(&item));
    Ok(item)
}

// https://github.com/ggml-org/llama.cpp/blob/master/tools/completion/README.md
pub(super) fn arguments(command: &mut Command, model: &str, prompt: &str, input: Input<'_>) {
    command.args([
        "--offline",
        "--model",
        model,
        "--binary-file",
        prompt,
        "--no-escape",
        "--no-conversation",
        "--no-display-prompt",
        "--threads",
        "2",
        "--threads-batch",
        "2",
        "--ctx-size",
        "8192",
        "--predict",
        match input {
            Input::Probe => "16",
            Input::Text(_) => "1024",
        },
        "--device",
        "none",
        "--gpu-layers",
        "0",
        "--log-colors",
        "off",
        "--verbosity",
        "0",
    ]);
}
pub(super) fn validate_engine(help: &str) -> Result<()> {
    ensure!(
        [
            "--offline",
            "--binary-file",
            "--no-conversation",
            "--no-display-prompt",
            "--predict"
        ]
        .iter()
        .all(|flag| help.contains(flag)),
        "Select a current standalone llama-completion build supporting offline mode."
    );
    Ok(())
}
pub(super) fn prompt_file(dir: &Path, prompt: &str) -> Result<PathBuf> {
    let path = dir.join("input.bin");
    let mut file = File::create_new(&path)?;
    file.write_all(prompt.as_bytes())?;
    Ok(path)
}
