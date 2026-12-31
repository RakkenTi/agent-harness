//! Prevent common credential material from entering a worker patch or an
//! outgoing Git history. Never return the matching bytes to the caller.
use super::*;
use crate::secrets;
use std::io::{BufRead, BufReader, Read};

pub(super) fn file(root: &Path, relative: &str) -> Result<()> {
    validate_relative(relative)?;
    ensure!(
        !secrets::confidential_file(relative),
        "This resembles a credential file. Remove it from the proposed changes before retrying."
    );
    let path = within(root, relative, false)?;
    if path.is_file() {
        secrets::inspect(fs::File::open(path)?)
            .with_context(|| format!("Check {} before staging.", secrets::redact(relative)))?;
    }
    Ok(())
}

fn inspect_objects(mut source: impl BufRead, ids: &[&str]) -> Result<()> {
    for id in ids {
        let mut header = String::new();
        source.by_ref().take(160).read_line(&mut header)?;
        let mut parts = header.split_whitespace();
        ensure!(
            header.ends_with('\n') && parts.next() == Some(*id),
            "The Git object stream changed. Nothing was sent."
        );
        let kind = parts.next().context("Missing object type.")?;
        let size=parts.next().context("Some outbound objects are unavailable. Fetch the required history and verify locally.")?.parse::<u64>()?;
        ensure!(
            parts.next().is_none() && matches!(kind, "commit" | "tag" | "blob" | "tree"),
            "Unexpected Git object."
        );
        let mut body = source.by_ref().take(size);
        if kind == "tree" {
            // Filenames are checked separately with Git's NUL-delimited log.
            std::io::copy(&mut body, &mut std::io::sink())?;
        } else if kind == "blob" && size <= 4096 {
            let mut bytes = Vec::with_capacity(size as usize);
            body.read_to_end(&mut bytes)?;
            secrets::inspect(bytes.as_slice())
                .with_context(|| format!("Check outgoing blob {} before pushing.", &id[..12]))?;
            ensure!(
                !bytes.starts_with(b"version https://git-lfs.github.com/spec/")
                    && !bytes.starts_with(b"version https://hawser.github.com/spec/"),
                "Git LFS pointer in outgoing history. Automatic pushes do not run transfer hooks. Use your repository's approved transfer tools and then reconcile the remote receipt."
            );
        } else {
            secrets::inspect(&mut body)
                .with_context(|| format!("Check outgoing {kind} {} before pushing.", &id[..12]))?;
        }
        ensure!(
            body.limit() == 0,
            "Incomplete outbound data. Nothing was sent."
        );
        let mut separator = [0];
        source.read_exact(&mut separator)?;
        ensure!(separator[0] == b'\n', "Invalid object boundary.");
    }
    ensure!(
        source.fill_buf()?.is_empty(),
        "Unexpected extra object data."
    );
    Ok(())
}

pub(super) fn outgoing(repo: &Path, tip: &str, commit: &str) -> Result<String> {
    ensure!(
        is_sha(commit) && (tip.is_empty() || is_sha(tip)),
        "Invalid outgoing revision."
    );
    let range = if tip.is_empty() {
        commit.to_string()
    } else {
        format!("{tip}..{commit}")
    };
    let query = |args: &[&str]| -> Result<String> {
        let mut cmd = command(repo, args)?;
        cmd.env("GIT_NO_REPLACE_OBJECTS", "1");
        process::output(&mut cmd, 120)
            .context("Unable to check the complete outgoing history. Nothing was sent.")
    };
    let names = query(&[
        "log",
        "--format=",
        "--name-only",
        "-z",
        "--no-renames",
        "--diff-filter=ACMRT",
        "--diff-merges=first-parent",
        &range,
        "--",
    ])?;
    ensure!(
        !names
            .split('\0')
            .any(|name| secrets::confidential_file(name.trim_start_matches(['\r', '\n']))),
        "The outgoing history contains a likely private credential file. Inspect your local commits. No branch history was changed."
    );
    let objects = query(&["rev-list", "--objects", "--no-object-names", &range, "--"])?;
    let ids = objects.lines().collect::<Vec<_>>();
    ensure!(
        !ids.is_empty() && ids.iter().all(|id| is_sha(id)),
        "Could not identify every outbound object."
    );
    let mut cmd = command(repo, &["cat-file", "--batch"])?;
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1");
    let null = fs::File::create("NUL")?;
    let (receive, input) = std::io::pipe()?;
    let (output, send) = std::io::pipe()?;
    let child = process::Child::redirected(&cmd, &receive, &send, &null)?;
    drop((receive, send));
    std::thread::scope(|scope| -> Result<()> {
        let references = &ids;
        let send = scope.spawn(move || -> std::io::Result<()> {
            let mut buffer = std::io::BufWriter::new(input);
            for id in references {
                writeln!(buffer, "{id}")?;
            }
            buffer.flush()
        });
        let (done, answer) = std::sync::mpsc::sync_channel(1);
        scope.spawn(move || {
            let _ = done.send(inspect_objects(BufReader::new(output), references));
        });
        let result = answer
            .recv_timeout(Duration::from_secs(300))
            .context("Outbound inspection did not complete. Nothing was sent.")
            .and_then(|result| result);
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait();
        let sent = send.join();
        result?;
        sent.map_err(|_| anyhow::anyhow!("Object enumeration interrupted."))??;
        ensure!(
            status?.success(),
            "Git could not read the entire outbound history. Nothing was sent."
        );
        Ok(())
    })?;
    Ok(objects)
}
