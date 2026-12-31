//! A disposable check invoked by the actual worker shell. Host writes never
//! stand in for shell access. A result is diagnostic, not a permission grant.
use super::*;
use std::collections::BTreeMap;

const SCRIPT: &str = r#"
$ErrorActionPreference='Stop'
$area='checkout'
$clock=[Diagnostics.Stopwatch]::StartNew()
try {
    if ([IO.Path]::GetFullPath((Get-Location).ProviderPath) -ne $checkout) { throw 'checkout' }
    foreach ($tool in $cfg.tools) {
        $area=$tool.name
        $stream=[IO.File]::OpenRead($tool.path)
        try {
            if ($stream.ReadByte() -lt 0) { throw 'empty' }
        } finally { $stream.Dispose() }
    }
    foreach ($p in $targets) {
        $area=$p.name
        if ($clock.Elapsed.TotalSeconds -ge 30) { throw 'timeout' }
        $folder=$p.path
        if ($p.environment -and [Environment]::GetEnvironmentVariable($area) -ne $folder) { throw 'environment' }
        if (([IO.File]::GetAttributes($folder) -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'redirect' }
        $temp=[IO.Path]::Combine($folder, [IO.Path]::GetRandomFileName())
        $file=[IO.FileStream]::new($temp,[IO.FileMode]::CreateNew,[IO.FileAccess]::ReadWrite,
            [IO.FileShare]::None,512,[IO.FileOptions]::DeleteOnClose)
        try {
            $file.WriteByte(75)
            $file.Position=0
            if ($file.ReadByte() -ne 75) { throw 'readback' }
        } finally { $file.Dispose() }
    }
    [Console]::WriteLine($receipt)
} catch {
    [Console]::WriteLine(('media-check-failed '+$area))
    exit 1
}
"#;

pub(in crate::codex) struct Check {
    command: String,
    receipt: String,
    started: Option<(String, Instant)>,
    passed: bool,
    checked: usize,
    partial: bool,
    tools: Vec<(&'static str, inventory::Stamp)>,
    _script: fs::File,
    _pins: Vec<fs::File>,
}

impl Scratch {
    pub(in crate::codex) fn worker_check(
        &self,
        root: &Path,
        outputs: &[String],
        tools: &[(&'static str, inventory::Stamp)],
    ) -> Result<Option<Check>> {
        if outputs.is_empty() && tools.is_empty() {
            return Ok(None);
        }
        let root = crate::projects::canonical_root(root)?;
        let mut targets = Vec::new();
        let mut pins = Vec::new();
        let mut folders = BTreeMap::new();
        let mut pinned = std::collections::HashSet::new();
        let mut partial = outputs.is_empty() || outputs.len() >= 64;
        for path in outputs.iter().take(64) {
            let file = crate::projects::within(&root, path, false)?;
            if file.exists() {
                ensure!(
                    file.is_file() && !file.metadata()?.permissions().readonly(),
                    "An assigned media output is read-only or has become a folder. Check the retained checkout."
                );
            }
            let mut parent = file.parent().context("Missing media output directory")?;
            while !parent.exists() {
                partial = true;
                parent = parent.parent().context("Missing media output parent")?;
            }
            ensure!(
                parent.starts_with(&root) && parent.is_dir(),
                "Review the assigned output directory."
            );
            if folders.len() < 16 {
                folders.insert(parent.to_owned(), ());
            } else if !folders.contains_key(parent) {
                partial = true;
            }
        }
        let scratch = self._dir.path();
        ensure!(
            scratch.parent() == Some(root.as_path()),
            "Media scratch changed checkouts."
        );
        let mut checks = Vec::new();
        for (key, dir) in &self.env {
            let expected = match *key {
                "TEMP" | "TMP" | "TMPDIR" => scratch.join("tmp"),
                "BLENDER_USER_RESOURCES" => scratch.join("blender"),
                "BLENDER_USER_SCRIPTS" => scratch.join("blender").join("scripts"),
                "BLENDER_USER_DATAFILES" => scratch.join("blender").join("datafiles"),
                "BLENDER_USER_CACHE" => scratch.join("cache"),
                "BLENDER_USER_CONFIG" => scratch.join("blender").join("config"),
                "BLENDER_USER_EXTENSIONS" => scratch.join("blender").join("extensions"),
                _ => continue,
            };
            let canonical = crate::projects::canonical_root(Path::new(dir))?;
            ensure!(
                canonical == expected,
                "Media scratch moved outside the assigned folder."
            );
            checks.push((canonical, *key));
        }
        let mut checked = 0;
        checks.extend(folders.into_keys().map(|dir| (dir, "")));
        for (dir, env) in checks {
            // Deny directory replacement while the worker opens it. All
            // targets come from the assignment, never from a shell reply.
            let mut parents = dir
                .ancestors()
                .take_while(|p| p.starts_with(&root))
                .filter(|p| !pinned.contains(*p))
                .collect::<Vec<_>>();
            if env.is_empty() && pinned.len() + parents.len() > 128 {
                partial = true;
                continue;
            }
            // Acquire from the root down. Attributes-only handles allow
            // renaming a directory while a child command is running.
            while let Some(p) = parents.pop() {
                let held = fs::File::options()
                    .read(true)
                    .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(p)
                    .context(
                        "Cannot hold a media output directory. Check write access and file locks.",
                    )?;
                ensure!(
                    held.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
                        && p.canonicalize()? == p,
                    "The media output folder changed."
                );
                pinned.insert(p.to_owned());
                pins.push(held);
            }
            let label = if env.is_empty() {
                checked += 1;
                format!("output-{checked}")
            } else {
                env.to_owned()
            };
            targets.push(
                json!({"name":label,"environment":!env.is_empty(),"path":process::display(&dir)}),
            );
        }
        let parent = self
            ._dir
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .context("Missing scratch name")?;
        let command = format!(r".\{parent}\check.ps1");
        let receipt = format!("media-ready-{}", uuid::Uuid::new_v4().simple());
        // Encode JSON data only, so untrusted directory names never become
        // script literals or expressions. Keeping the
        // input as UTF-8 with a BOM also supports Windows PowerShell 5.1.
        let mut binaries = Vec::new();
        for (name, stamp) in tools {
            binaries.push(json!({"name":name,"path":stamp.checked_path()?}));
        }
        let config = json!({"checkout":process::display(&root),"targets":targets,
            "tools":binaries,"receipt":receipt});
        let data = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            config.to_string(),
        );
        let script = format!(
            "\u{feff}$cfg=ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{data}')))\n$checkout=$cfg.checkout\n$targets=$cfg.targets\n$receipt=$cfg.receipt\n{SCRIPT}"
        );
        let path = self._dir.path().join("check.ps1");
        fs::File::options()
            .write(true)
            .create_new(true)
            .open(&path)?
            .write_all(script.as_bytes())?;
        let held = fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)?;
        ensure!(
            held.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
                && fs::read(&path)? == script.as_bytes(),
            "Worker check changed before launch."
        );
        Ok(Some(Check {
            command,
            receipt,
            passed: false,
            started: None,
            checked,
            partial,
            tools: tools.to_vec(),
            _script: held,
            _pins: pins,
        }))
    }
}

impl Check {
    pub(in crate::codex) fn prompt(&self) -> String {
        format!(
            "\nIf PowerShell is supported, before production run this disposable media write and tool read check once in the checkout without arguments or policy changes: {}\nIf it reports failure, return BLOCKED with the diagnostic. Otherwise continue with normal folder, renderer and format verification even if the check is unavailable. Do not retry this check.\n",
            self.command
        )
    }
    fn matches(&self, cmd: &str) -> bool {
        let lower = cmd.trim().to_ascii_lowercase();
        let expected = self.command.to_ascii_lowercase();
        if lower == expected {
            return true;
        }
        for flag in [" -command ", " -c "] {
            if let Some((prefix, body)) = lower.split_once(flag) {
                let shell = prefix
                    .trim_end_matches(" -noninteractive")
                    .trim_end_matches(" -noprofile")
                    .trim_matches('"')
                    .rsplit(['\\', '/'])
                    .next()
                    .unwrap_or_default();
                return matches!(shell, "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe")
                    && body.trim().trim_matches(['"', '\'']) == expected;
            }
        }
        false
    }
    pub(in crate::codex) fn progress(
        &mut self,
        item: &Value,
        done: bool,
    ) -> Result<Option<String>> {
        if self.passed || item["type"] != "command_execution" {
            return Ok(None);
        }
        let command = s(item, "command");
        let output = s(item, "aggregated_output").trim();
        // A wrapper may defeat exact matching. Never grant a positive
        // receipt from a substring, but heed an explicit probe failure.
        if done
            && command.contains(&self.command)
            && let Some(location) = output.strip_prefix("media-check-failed ")
            && (matches!(
                location,
                "checkout"
                    | "TEMP"
                    | "TMP"
                    | "TMPDIR"
                    | "BLENDER_USER_CONFIG"
                    | "BLENDER_USER_EXTENSIONS"
                    | "BLENDER_USER_RESOURCES"
                    | "BLENDER_USER_SCRIPTS"
                    | "BLENDER_USER_DATAFILES"
                    | "BLENDER_USER_CACHE"
            ) || self.tools.iter().any(|(name, _)| *name == location)
                || location
                    .strip_prefix("output-")
                    .and_then(|n| n.parse::<usize>().ok())
                    .is_some_and(|n| (1..=self.checked).contains(&n)))
        {
            bail!(
                "Worker media setup failed at {location}. Check the assigned checkout, local disk space and temporary folder permissions before retrying."
            );
        }
        if !self.matches(command) {
            return Ok(None);
        }
        let key = s(item, "id");
        if !done {
            if self.started.is_none() && !key.is_empty() {
                self.started = Some((key.to_owned(), Instant::now()));
            }
            return Ok(None);
        }
        if item["status"] == "failed" || item["exit_code"].as_i64().is_some_and(|n| n != 0) {
            bail!(
                "Worker media setup failed. Inspect the shell diagnostic and folder permissions. Do not change security policy."
            );
        }
        if self
            .started
            .as_ref()
            .is_none_or(|(id, start)| id != key || start.elapsed() >= Duration::from_secs(30))
            || item["exit_code"] != 0
            || item["status"] != "completed"
            || output != self.receipt
        {
            return Ok(None);
        }
        for (_, stamp) in &self.tools {
            stamp.checked_path()?;
        }
        self.passed = true;
        self._pins.clear();
        Ok(Some(format!(
            "Worker shell confirmed read access to {} required tools and disposable writes in temporary storage, Blender folders and {} existing output folders. {}Renderer and format support require separate checks.",
            self.tools.len(),
            self.checked,
            if self.partial {
                "Output coverage is partial. "
            } else {
                ""
            }
        )))
    }
    pub(in crate::codex) fn receipt(&self) -> Value {
        if self.passed {
            json!({"writeReadback":true,"outputFolders":self.checked,"partial":self.partial,
                "readableTools":self.tools.iter().map(|(name,_)| *name).collect::<Vec<_>>()})
        } else {
            json!({"writeReadback":null,"status":"unconfirmed"})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(check: &Check) -> Value {
        json!({"type":"command_execution","id":"probe","command":format!(r#""C:\Tools\pwsh.exe" -Command "{}""#,check.command),
            "exit_code":0,"status":"completed","aggregated_output":format!("{}\r\n",check.receipt)})
    }
    #[test]
    fn worker_write_proof_needs_matching_call_attempt_output_and_success() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        fs::create_dir(root.join("frames"))?;
        fs::write(root.join("frames/1.png"), b"existing")?;
        let scratch = Scratch::create(root)?;
        assert!(scratch.worker_check(root, &[], &[])?.is_none());
        assert!(
            scratch
                .worker_check(root, &["../outside.png".into()], &[])
                .is_err()
        );
        let outputs = [
            "frames/1.png".to_string(),
            "frames/2.png".into(),
            "new/still.png".into(),
        ];
        let mut check = scratch.worker_check(root, &outputs, &[])?.unwrap();
        for dir in [
            root.join("frames"),
            scratch._dir.path().join("blender/config"),
        ] {
            assert!(fs::rename(&dir, dir.with_extension("moved")).is_err());
        }
        assert!(!check.prompt().contains(&check.receipt));
        assert_eq!(check.receipt()["status"], "unconfirmed");
        let cmd = item(&check);
        assert!(check.progress(&cmd, true)?.is_none());
        check.progress(&cmd, false)?;
        for (key, value) in [
            ("id", json!("other")),
            ("id", Value::Null),
            ("status", json!("unknown")),
            ("exit_code", Value::Null),
            (
                "command",
                json!(format!("{}; Get-Content a", check.command)),
            ),
            ("aggregated_output", json!("media-ready-different")),
        ] {
            let mut wrong = cmd.clone();
            wrong[key] = value;
            assert!(check.progress(&wrong, true)?.is_none());
            assert_eq!(check.receipt()["status"], "unconfirmed");
        }
        assert!(check.progress(&cmd, true)?.is_some());
        assert!(check.progress(&cmd, true)?.is_none());
        assert_eq!(
            check.receipt(),
            json!({"writeReadback":true,"outputFolders":2,"partial":true,"readableTools":[]})
        );
        assert_eq!(fs::read(root.join("frames/1.png"))?, b"existing");
        assert!(!root.join("new").exists());
        Ok(())
    }

    #[test]
    fn replacing_a_selected_tool_invalidates_worker_readback() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let tool = folder.path().join("probe.bin");
        fs::write(&tool, b"original")?;
        let (_, stamp) = inventory::identify(&tool).context("No tool identity")?;
        let scratch = Scratch::create(folder.path())?;
        let mut check = scratch
            .worker_check(folder.path(), &[], &[("ffprobe", stamp)])?
            .unwrap();
        let call = item(&check);
        check.progress(&call, false)?;
        fs::write(tool, b"replacement")?;
        assert!(check.progress(&call, true).is_err());
        assert_eq!(check.receipt()["status"], "unconfirmed");
        Ok(())
    }

    #[test]
    #[ignore = "requires local PowerShell and Blender, no provider or project"]
    fn installed_media_check_runs_in_a_disposable_shell() -> Result<()> {
        let shell = env::var_os("HARNESS_FIXTURE_SHELL").context("Select PowerShell")?;
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        fs::create_dir(root.join("frames"))?;
        let scratch = Scratch::create(root)?;
        let setup = inventory::preflight(root, true, true, false, "test", "offline")?;
        let mut check = scratch
            .worker_check(root, &["frames/a.blend".into()], &setup.required)?
            .unwrap();
        let mut call = json!({"type":"command_execution","id":"local","command":check.command});
        let command = check.command.clone();
        let run = |bad_cache: bool| {
            let mut cmd = process::hidden(&shell);
            cmd.current_dir(root)
                .args(["-NoProfile", "-NonInteractive", "-Command", &command]);
            for (key, value) in &scratch.env {
                cmd.env(key, value);
            }
            if bad_cache {
                cmd.env("BLENDER_USER_CACHE", root);
            }
            process::completed(&mut cmd, &[], 30)
        };
        let (status, output, _) = run(true)?;
        ensure!(
            !status.success() && output.trim() == "media-check-failed BLENDER_USER_CACHE",
            "The shell did not reject an incorrect cache folder."
        );
        check.progress(&call, false)?;
        let (status, output, diagnostic) = run(false)?;
        ensure!(
            status.success(),
            "Worker check failed: {output} {diagnostic}"
        );
        call["aggregated_output"] = json!(output);
        call["status"] = json!("completed");
        call["exit_code"] = json!(status.code());
        assert!(check.progress(&call, true)?.is_some());
        assert_eq!(check.receipt()["readableTools"], json!(["Blender"]));
        assert_eq!(fs::read_dir(root.join("frames"))?.count(), 0);
        drop(check);
        drop(scratch);
        assert_eq!(fs::read_dir(root)?.count(), 1);
        Ok(())
    }

    #[test]
    fn absent_or_late_shell_evidence_is_unknown_but_observed_failures_stop() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let scratch = Scratch::create(folder.path())?;
        let mut check = scratch
            .worker_check(folder.path(), &["art.png".into()], &[])?
            .unwrap();
        let inspect =
            json!({"type":"command_execution","id":"inspect","command":"pwsh -c Get-ChildItem"});
        assert!(check.progress(&inspect, false)?.is_none());
        assert!(check.progress(&inspect, true)?.is_none());
        let mut wrapped = item(&check);
        wrapped["command"] = json!(format!("wrapper {}", check.command));
        check.progress(&wrapped, false)?;
        assert!(check.progress(&wrapped, true)?.is_none());
        assert_eq!(
            check.receipt(),
            json!({"writeReadback":null,"status":"unconfirmed"})
        );
        check.progress(&item(&check), false)?;
        check.started.as_mut().unwrap().1 -= Duration::from_secs(31);
        assert!(check.progress(&item(&check), true)?.is_none());
        assert_eq!(check.receipt()["status"], "unconfirmed");
        for (key, value) in [
            ("status", json!("failed")),
            ("exit_code", json!(1)),
            ("aggregated_output", json!("media-check-failed TEMP")),
        ] {
            let mut failure = item(&check);
            failure[key] = value;
            assert!(check.progress(&failure, true).is_err());
        }
        wrapped["aggregated_output"] = json!("media-check-failed output-1");
        assert!(check.progress(&wrapped, true).is_err());
        Ok(())
    }
}
