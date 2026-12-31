mod applicability;
pub(crate) mod assets;
mod runner;
pub(crate) mod runtime;
use crate::{
    integration::{self, Candidate},
    process, secrets,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs};

#[cfg(test)]
mod tests;

/// Only a completed check with concrete contrary evidence can dispatch a repair.
/// An absent report, unavailable runner or inconclusive capture keeps its own hold.
#[derive(Debug)]
pub(crate) struct Defect(String);
impl std::error::Error for Defect {}
impl std::fmt::Display for Defect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
pub(crate) fn defect(message: &str) -> anyhow::Error {
    Defect(secrets::redact(message).chars().take(4500).collect()).into()
}
fn classify_failure(runner: &str, raw: &str) -> anyhow::Error {
    let lower = raw.to_ascii_lowercase();
    let incident = [
        "permission denied",
        "access is denied",
        "eperm",
        "eacces",
        "enospc",
        "not enough space",
        "missing dependency",
        "cannot find module",
        "module not found",
        "modulenotfounderror",
        "connection refused",
        "timed out",
        "network is unreachable",
        "unavailable",
        "could not resolve",
        "could not download",
        "failed to download",
        "no space left",
        "os error 5",
    ]
    .iter()
    .any(|s| lower.contains(s));
    let count = |marker: &str| {
        lower.lines().any(|line| {
            line.rsplit_once(marker).is_some_and(|(_, count)| {
                count
                    .trim_start()
                    .starts_with(['1', '2', '3', '4', '5', '6', '7', '8', '9'])
            })
        })
    };
    let failed = match runner {
        "node" => {
            count("fail ") && (lower.contains("assertionerror") || lower.contains("err_assertion"))
        }
        "python" => count("failed (failures=") && lower.contains("assertionerror"),
        "cargo" => lower.contains("test result: failed.") && lower.contains("panicked at"),
        _ => false,
    };
    let safe = secrets::redact(raw);
    let summary = if safe.chars().count() > 4100 {
        let intro = safe.chars().take(900).collect::<String>();
        let tail = safe
            .chars()
            .rev()
            .take(3100)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        format!("{intro}\n…\n{tail}")
    } else {
        safe
    };
    if failed && !incident {
        return defect(&format!("{runner} reported failing assertions. {summary}"));
    }
    anyhow::anyhow!(
        "{runner} exited without a reliable pass. Inspect the check before retrying. {summary}"
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Asset {
    Image,
    Model,
    Sound,
    Motion,
    Material,
}
pub(crate) fn asset(path: &str) -> Option<Asset> {
    let (_, suffix) = path.rsplit_once('.')?;
    output_format(&suffix.to_ascii_lowercase())
}
// Canonical file types are also valid output names in a coded assignment.
pub(crate) fn output_format(suffix: &str) -> Option<Asset> {
    Some(match suffix {
        "obj" | "gltf" | "glb" | "fbx" | "blend" | "dae" | "stl" | "ply" | "usd" | "usdz" => {
            Asset::Model
        }
        "png" | "svg" | "jpeg" | "jpg" | "webp" | "tga" | "ico" | "aseprite" | "bmp" | "tiff"
        | "exr" | "psd" => Asset::Image,
        "gdshader" | "material" | "glsl" | "shader" | "hlsl" | "wgsl" => Asset::Material,
        "anim" | "gif" | "mp4" | "mov" | "avi" | "webm" | "mkv" | "apng" | "m4v" | "mpeg"
        | "mpg" | "ogv" | "wmv" | "flv" => Asset::Motion,
        "wav" | "aiff" | "aif" | "ogg" | "mp3" | "flac" | "opus" | "m4a" | "aac" => Asset::Sound,
        _ => return None,
    })
}

pub fn required(paths: &[String], objective: &str, explicit: &[String]) -> Vec<String> {
    applicability::for_project(paths, objective, explicit, false)
}

pub fn media(kind: &str) -> bool {
    matches!(
        kind,
        "hitbox" | "visual" | "motion" | "audio" | "audiovisual" | "multiplayer" | "performance" | "blend-geometry"
    )
}
fn supported(observed: &str) -> bool {
    let observations = observed.to_ascii_lowercase();
    ![
        "could not verify",
        "not tested",
        "not verified",
        "unable to",
        "missing evidence",
        "cannot verify",
        "unavailable",
    ]
    .iter()
    .any(|v| observations.contains(v))
}

pub fn decide(
    required: &[String],
    evidence: &[Value],
    review: &Value,
    revision: i64,
    tree: &str,
    fingerprint: &str,
    authors: &[String],
) -> Result<()> {
    ensure!(
        !required.is_empty() && !fingerprint.is_empty() && integration::is_sha(tree),
        "Missing acceptance scope."
    );
    ensure!(
        review["tree"] == tree && review["revision"] == revision && review["verdict"] == "accept",
        "Missing or stale independent acceptance."
    );
    let critic = s(review, "critic");
    ensure!(
        !critic.is_empty() && !authors.iter().any(|v| v == critic),
        "Creator cannot approve their own work."
    );
    ensure!(
        review["issues"]
            .as_array()
            .is_some_and(|issues| issues.is_empty())
            && s(review, "observations").trim().len() >= 20,
        "Review findings are unresolved or lack evidence."
    );
    ensure!(
        supported(s(review, "observations")),
        "Review contradicts its verdict."
    );
    for k in required {
        ensure!(
            review["checks"]
                .as_array()
                .is_some_and(|v| v.iter().any(|x| x == k)),
            "Critic missed {k}."
        );
        let relevant = evidence
            .iter()
            .filter(|row| {
                row["kind"] == *k
                    && row["revision"] == revision
                    && row["tree"] == tree
                    && row["fingerprint"] == fingerprint
                    && row["status"] != "stale"
            })
            .collect::<Vec<_>>();
        ensure!(!relevant.is_empty(), "{k} needs current evidence.");
        for e in relevant {
            ensure!(
                e["status"] == "passed"
                    && yes(e, "accessible")
                    && s(e, "observed").trim().len() >= 14
                    && !s(e, "environment").is_empty(),
                "{k} is missing, failed or contradictory."
            );
            if media(k) {
                ensure!(
                    e["artifacts"].as_array().is_some_and(|v| !v.is_empty()),
                    "Missing {k} capture."
                );
            }
        }
    }
    Ok(())
}
pub fn fingerprint(candidate: &Candidate) -> Result<String> {
    let deps = candidate
        .patches
        .iter()
        .map(|patch| (&patch.digest, &patch.base.sha))
        .collect::<Vec<_>>();
    Ok(hash(serde_json::to_vec(&json!([
        candidate.tree,
        candidate.base.instructions,
        candidate.base.sha,
        deps,
        env!("CARGO_PKG_VERSION"),
        "appcontainer-runtimes-3",
        std::env::consts::ARCH
    ]))?))
}
// A worker can retire a deliverable, not a cross-worker quality gate.
// Capture the independent checks for both possible project types up front.
// The candidate decides which profile applies, including on older runs.
pub(crate) fn run_checks(objective: &str) -> Value {
    let independent = |game| {
        applicability::for_project(&[], objective, &[], game)
            .into_iter()
            .filter(|k| matches!(k.as_str(), "multiplayer" | "performance" | "hitbox"))
            .collect::<Vec<_>>()
    };
    json!({"game":independent(true),"standalone":independent(false),
        "synchronized":applicability::linked_timing(objective)})
}

pub fn requirements(run: &Value, candidate: &Candidate) -> Vec<String> {
    requirements_for(run, candidate, &[])
}

// Keep ordinary production evidence unless the user requested only the
// removal of one named file. A planner cannot waive a required export.
fn removal_request(text: &str, path: &str, selected: bool) -> bool {
    let (text, _) = text
        .split_once("\n\nProject boundaries for this objective\n")
        .unwrap_or((text, ""));
    let input = integration::path_key(text.trim());
    let path = integration::path_key(path);
    let mut names = vec![regex::escape(&path)];
    if selected {
        names.push(regex::escape(path.rsplit('/').next().unwrap_or(&path)));
        names.push(
            match asset(&path) {
                Some(Asset::Image) => r"(?:image|icon|sprite|graphic|svg|texture)",
                Some(Asset::Sound) => r"(?:sound|audio|clip|sfx)",
                Some(Asset::Model) => r"(?:model|mesh)",
                Some(Asset::Motion) => r"(?:animation|video)",
                _ => return false,
            }
            .to_owned(),
        );
    }
    let rule = format!(
        r#"^(?:please\s+)?(?:delete|remove)\s+(?:only\s+)?(?:the\s+)?(?:(?:old|obsolete|unused|outdated)\s+)?(?:(?:image|icon|sound|svg|audio|sprite|model|animation|file|asset)\s+)*["'`]?(?:{})["'`]?(?:\s+file)?(?:\s+from\s+the\s+project)?(?:[.,]?\s+(?:with\s+no\s+replacement|without\s+(?:(?:a\s+)?replacement|replacing\s+it)|no\s+replacement))?\.?$"#,
        names.join("|")
    );
    regex::Regex::new(&rule).is_ok_and(|pattern| pattern.is_match(&input))
}

fn removal_only(run: &Value, c: &Candidate, owners: &[&Value], checks: &[String]) -> bool {
    let [path] = c.touched.as_slice() else {
        return false;
    };
    if !matches!(
        asset(path),
        Some(Asset::Image | Asset::Model | Asset::Motion | Asset::Sound)
    ) || owners.len() > 1
        || checks.iter().any(|key| media(key.trim()))
        || run["corrections"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    {
        return false;
    }
    let exact = |value: &Value| matches!(crate::plan::paths(value).as_slice(),[p] if integration::path_key(p)==integration::path_key(path));
    if !removal_request(s(run, "objective"), path, exact(&run["options"])) {
        return false;
    }
    owners.iter().all(|job| {
        let objective = s(job, "objective");
        exact(job)
            && removal_request(objective, path, true)
            && job["outputs"].as_array().is_none_or(Vec::is_empty)
            && crate::execution::active_assignment(job, run)
                .criteria
                .iter()
                .all(|criterion| {
                    *criterion == objective
                        || matches!(
                            criterion.trim(),
                            "ownership" | "diff" | "runtime" | "parser" | "asset-removal"
                        )
                })
    })
}

fn inspect_removal(c: &Candidate, permitted: &dyn Fn() -> Result<()>) -> Result<String> {
    use std::io::Read;
    let [path] = c.touched.as_slice() else {
        bail!("Confirm the exact asset being removed.")
    };
    let file = crate::projects::within(&c.path, path, false)?;
    ensure!(
        matches!(fs::symlink_metadata(file),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
        "The requested asset still exists."
    );
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .context("Missing asset name.")?;
    let encoded = |bytes: Vec<u8>| {
        bytes
            .iter()
            .map(|x| format!(r"\x{x:02x}"))
            .collect::<String>()
    };
    let pattern = regex::bytes::Regex::new(&format!(
        r"(?i-u:{}|{}|{})",
        encoded(name.as_bytes().to_vec()),
        encoded(name.encode_utf16().flat_map(u16::to_le_bytes).collect()),
        encoded(name.encode_utf16().flat_map(u16::to_be_bytes).collect())
    ))?;
    // The staged tree is the one being reviewed. Scan literal references in
    // bounded blocks, including Windows text and names crossing a read boundary.
    let mut count = 0;
    let mut buffer = vec![0u8; 65536 + name.len() * 2];
    for entry in integration::tracked(&c.path)? {
        permitted()?;
        ensure!(
            integration::path_key(&entry) != integration::path_key(path),
            "The asset is still tracked."
        );
        let mut source = fs::File::open(crate::projects::within(&c.path, &entry, true)?)?;
        let mut kept = 0;
        let mut read = 0;
        loop {
            let size = source.read(&mut buffer[kept..])?;
            if size == 0 {
                break;
            }
            let end = kept + size;
            ensure!(
                !pattern.is_match(&buffer[..end]),
                "A tracked file still refers to the removed asset. Resolve the reference before integration."
            );
            kept = end.min(name.len() * 2);
            buffer.copy_within(end - kept..end, 0);
            read += size;
            if read >= 4 * 1024 * 1024 {
                permitted()?;
                read = 0;
            }
        }
        count += 1;
    }
    Ok(format!(
        "Verified asset absence from checkout and index. No literal filename references in {count} remaining tracked files."
    ))
}

// The objective editor accepts prose as well as built-in check names. Keep
// the authorized input unchanged for planning and for runs reopened on disk.
// Other entry points continue to fail closed on unknown check identifiers.
pub(crate) fn criteria(run: &Value) -> (Vec<String>, Vec<String>) {
    run["options"]["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .partition(|name| {
            let key = name.as_str();
            run["origin"] != "proactive"
                || media(key)
                || runtime::tool(key).is_some()
                || runtime::unavailable(key).is_some()
                || matches!(
                    key,
                    "diff"
                        | "ownership"
                        | "runtime"
                        | "parser"
                        | "writing-tests"
                        | "exact-bytes"
                        | "asset-removal"
                )
        })
}

pub(crate) fn check_criteria(run: &Value, review: &Value, candidate: &Candidate) -> Result<()> {
    let (_, lines) = criteria(run);
    if lines.is_empty() {
        return Ok(());
    }
    let items = review["criterionReviews"]
        .as_array()
        .filter(|items| items.len() == lines.len())
        .context("Review each written acceptance criterion against the changed files.")?;
    for (index, (line, item)) in lines.iter().zip(items).enumerate() {
        let observed = s(item, "observed").trim();
        ensure!(
            item["criterion"] == *line
                && item["passed"] == true
                && candidate.touched.iter().any(|path| item["path"] == *path)
                && observed.len() >= 16
                && observed != line
                && supported(observed),
            "Acceptance criterion {} lacks a positive independent finding on this change.",
            index + 1
        );
    }
    Ok(())
}

pub(crate) fn requirements_for(run: &Value, candidate: &Candidate, tasks: &[Value]) -> Vec<String> {
    let (mut checks, _) = criteria(run);
    if run["writerChange"].is_string() {
        checks.push("writing-tests".into());
    }
    if yes(run, "numbered") {
        checks.push("exact-bytes".into());
    }
    let game = candidate.path.join("project.godot").is_file();
    // Explicit assignments are a historical plan once there are real
    // implementation rows. A replacement must not also verify the old plan.
    let mut owners = tasks
        .iter()
        .filter(|t| t["role"] == "implementer")
        .collect::<Vec<_>>();
    if owners.is_empty() {
        owners.extend(
            run["activeAssignments"]
                .as_array()
                .or_else(|| run["options"]["assignments"].as_array())
                .into_iter()
                .flatten(),
        );
    }
    let active = owners
        .iter()
        .map(|job| crate::execution::active_assignment(job, run))
        .collect::<Vec<_>>();
    let original = s(run, "objective");
    let profile = if game { "game" } else { "standalone" };
    // Older receipts treated an encoded frame rate as a game benchmark.
    // Re-evaluate only that inference on standalone video exports.
    let video_rate = !game
        && candidate
            .touched
            .iter()
            .any(|p| asset(p) == Some(Asset::Motion))
        && applicability::export_rate(original);
    checks.extend(
        run["runChecks"][profile]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|k| media(k) && !(video_rate && *k == "performance"))
            .map(str::to_owned),
    );
    if !game && removal_only(run, candidate, &owners, &checks) {
        let mut result = applicability::for_project(&[], "", &checks, false)
            .into_iter()
            .collect::<BTreeSet<_>>();
        result.insert("asset-removal".into());
        crate::plugins::requirements(run, &mut result);
        runtime::expand(&candidate.path, &candidate.touched, &mut result);
        return result.into_iter().collect();
    }
    // Touched files and explicit checks always apply. Only inferred media
    // requested from an owner who was redirected can be superseded. Active
    // owners below can independently require the same medium again.
    let mut result = applicability::for_project(&candidate.touched, "", &checks, game)
        .into_iter()
        .collect::<BTreeSet<_>>();
    let mut requested = applicability::for_project(&candidate.touched, original, &[], game)
        .into_iter()
        .collect::<BTreeSet<_>>();
    for (job, _) in owners.iter().zip(&active).filter(|(_, a)| a.replaced) {
        let initial = if job["initialAssignment"].is_object() {
            &job["initialAssignment"]
        } else {
            *job
        };
        let prior = crate::execution::active_assignment(initial, &Value::Null);
        let retired = prior
            .media()
            .checks()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for check in applicability::for_project(&[], &prior.brief, &retired, game) {
            if matches!(
                check.as_str(),
                "visual" | "motion" | "audio" | "audiovisual"
            ) {
                requested.remove(&check);
                requested.remove("audiovisual");
            }
        }
    }
    result.extend(requested);
    let timed = yes(&run["runChecks"], "synchronized")
        || applicability::linked_timing(original)
        || active
            .iter()
            .flat_map(|a| a.additions.iter())
            .any(|c| applicability::linked_timing(c));
    let mut related = false;
    let assignments = owners.len();
    for (job, work) in owners.into_iter().zip(active) {
        let paths = crate::plan::paths(job);
        let mut exact = work
            .criteria
            .iter()
            .copied()
            .filter(|k| media(k) || matches!(*k, "runtime" | "parser" | "writing-tests"))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        exact.extend(work.media().checks().into_iter().map(str::to_owned));
        // Permission to edit an old export is not an obligation to produce it
        // after the user narrowed the task. Real changed assets always count.
        let actual = if work.replaced {
            candidate
                .touched
                .iter()
                .filter(|path| {
                    paths
                        .iter()
                        .any(|scope| crate::integration::matches_path(scope, path))
                })
                .cloned()
                .collect()
        } else {
            paths.clone()
        };
        let mut local = applicability::for_project(&actual, &work.brief, &exact, game);
        for change in work.additions {
            local.extend(applicability::for_project(&actual, change, &[], game));
        }
        // Standalone inspections scan the combined tree. Require a changed
        // export owned by each producer before accepting that shared evidence.
        if !game {
            let owned = |kind| {
                candidate.touched.iter().any(|actual| {
                    asset(actual) == Some(kind)
                        // A deletion is a touched path but leaves nothing to inspect.
                        && candidate.path.join(actual).is_file()
                        && paths
                            .iter()
                            .any(|scope| crate::integration::matches_path(scope, actual))
                })
            };
            if local.iter().any(|kind| kind == "motion") {
                if !owned(Asset::Motion) {
                    result.insert("motion-export".into());
                }
            } else if local.iter().any(|kind| kind == "visual")
                && !owned(Asset::Image)
                && !owned(Asset::Model)
            {
                result.insert("visual-export".into());
            }
            if local.iter().any(|kind| kind == "audio") && !owned(Asset::Sound) {
                result.insert("audio-export".into());
            }
        }
        related |= local.iter().any(|k| k == "audiovisual");
        result.extend(local);
    }
    // A still icon and an independent sound do not share an event clock.
    // Keep synchrony for a linked assignment, a timed cue or an explicit check.
    let coupled = related || checks.iter().any(|k| k.trim() == "audiovisual") || timed;
    if assignments > 0 && !coupled && !game {
        result.remove("audiovisual");
    }
    if coupled && result.contains("visual") && result.contains("audio") {
        result.insert("audiovisual".into());
    }
    runtime::expand(&candidate.path, &candidate.touched, &mut result);
    if !game && assets::mixed_blender(candidate){ result.insert("blend-geometry".into()); }
    crate::plugins::requirements(run, &mut result);
    result.into_iter().collect()
}
pub(crate) fn inspect(
    c: &Candidate,
    run: &Value,
    key: &str,
    permitted: &dyn Fn() -> Result<()>,
) -> Result<String> {
    if let Some(reason) = runtime::unavailable(key) {
        bail!("{reason}");
    }
    match key {
        "blender-source" => {
            let name = runtime::companion(&c.path, &c.touched)
                .context("Review the changed generator and its project tests.")?;
            runner::companion(&c.path, &name, permitted)
        }
        "asset-removal" => inspect_removal(c, permitted),
        crate::plugins::PORTABLE => crate::plugins::verify_paths(run, &c.touched),
        "ownership" => {
            let all = c
                .patches
                .iter()
                .flat_map(|p| p.touched.iter())
                .collect::<BTreeSet<_>>();
            ensure!(
                all.len() == c.touched.len() && c.touched.iter().all(|p| all.contains(p)),
                "Touched inventory changed."
            );
            Ok(format!(
                "Review inventory matches {} assigned paths across {} patches.",
                all.len(),
                c.patches.len()
            ))
        }
        "diff" => {
            integration::validate(c, &c.tree)?;
            Ok(format!(
                "git diff --cached --check and candidate inventory passed on {}.",
                c.tree
            ))
        }
        "exact-bytes" if yes(run, "numbered") => {
            let size = n(run, "count");
            ensure!(
                size > 0 && c.touched.len() == size as usize,
                "Unexpected number of output files."
            );
            for i in 1..=size {
                let path = format!("docs/temp/{i}.txt");
                ensure!(c.touched.contains(&path), "Missing numbered output {path}.");
                if fs::read(c.path.join(&path))? != i.to_string().as_bytes() {
                    return Err(defect(&format!("Expected only the digits {i} in {path}.")));
                }
            }
            Ok(format!(
                "Compared {size} numbered files byte for byte. Each contains only its assigned digits."
            ))
        }
        key if runtime::tool(key).is_some() || key == "parser" => {
            runner::check(&c.path, key, permitted).map(|s| secrets::redact(&s))
        }
        _ => bail!(
            "Attach current {key} evidence for the tested build. A headless success is insufficient."
        ),
    }
}
