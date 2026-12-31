use super::{CaptureRequest, runner};
use crate::{Harness, process, projects, store::*};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

pub fn settings(source: &Path, required: &[String]) -> Result<CaptureRequest> {
    let mut request = CaptureRequest::default();
    let path = projects::within(source, "extension.verification.json", false)?;
    if path.exists() {
        ensure!(
            path.metadata()?.len() <= 16384,
            "Verification configuration is too large."
        );
        request = serde_json::from_slice(&fs::read(path)?)?;
    }
    let needs = |name: &str| required.iter().any(|s| s == name);
    request.second =
        needs("visual") || needs("motion") || needs("multiplayer") || needs("audiovisual");
    request.record =
        needs("motion") || needs("audio") || needs("audiovisual") || needs("multiplayer");
    request.multiplayer = needs("multiplayer");
    request.performance = needs("performance");
    request.live = false;
    request.writing_suite = needs("writing-tests");
    request.min_fps = request.min_fps.max(30);
    request.validate(source)?;
    Ok(request)
}

fn visible(metrics: &Value) -> Result<()> {
    let list = metrics["screens"]
        .as_array()
        .context("Screenshots missing.")?;
    ensure!(
        list.len() >= 4
            && list
                .iter()
                .all(|i| n(&i["pixels"], "range") >= 18 && i["artifact"].is_string()),
        "Flat capture or missing frames. Inspect the scene and its contrast."
    );
    Ok(())
}
fn sound(metrics: &Value) -> Result<()> {
    let audio = &metrics["audio"];
    ensure!(
        metrics["sound"].is_string()
            && n(audio, "peak") > 128
            && n(audio, "clipped") * 1000 < n(audio, "count")
            && audio["onsetMs"].is_i64(),
        "Missing, silent or clipped sound. Inspect the decoded waveform."
    );
    Ok(())
}
pub fn assess(record: &Value, kind: &str) -> Result<String> {
    ensure!(
        record["status"] == "captured",
        "A complete game capture is required."
    );
    let report = &record["report"];
    let runs = report["seats"].as_array().context("No game instances.")?;
    if kind == "performance" && yes(&report["benchmark"], "deferred") {
        return Err(super::Deferred(s(&report["benchmark"], "reason").to_owned()).into());
    }
    let active = runs
        .iter()
        .filter(|seat| !yes(seat, "performance"))
        .collect::<Vec<_>>();
    ensure!(
        !active.is_empty()
            && report["artifacts"]
                .as_array()
                .is_some_and(|a| !a.is_empty()),
        "No usable capture."
    );
    let resolutions = active
        .iter()
        .map(|s| s["resolution"].to_string())
        .collect::<BTreeSet<_>>();
    if matches!(kind, "visual" | "motion" | "multiplayer" | "audiovisual") {
        ensure!(resolutions.len() >= 2, "Check at least two resolutions.");
    }
    if kind == "multiplayer" {
        let host = active
            .iter()
            .find(|v| v["seat"] == "host")
            .context("Host missing.")?;
        let guest = active
            .iter()
            .find(|v| v["seat"] == "guest")
            .context("Guest missing.")?;
        ensure!(
            n(host, "process") > 0
                && n(guest, "process") > 0
                && n(host, "process") != n(guest, "process")
                && [host, guest].iter().all(|v| {
                    let proof = &v["metrics"]["assertions"];
                    n(v, "packets") == 2
                        && yes(proof, "remote")
                        && yes(proof, "peerAction")
                        && yes(proof, "peerAcknowledged")
                        && n(proof, "peerFrame") >= 10
                }),
            "Both seats must consume an actual peer action. A connected socket alone is insufficient."
        );
    }
    let mut details = vec![];
    for seat in runs {
        ensure!(
            seat["driver"] == "Windows" && n(seat, "drawn") > 0,
            "No active Windows display."
        );
        let m = &seat["metrics"];
        let assertions = &m["assertions"];
        let failures = assertions["failures"]
            .as_array()
            .context("Scene assertions did not report their result.")?;
        if !failures.is_empty() {
            return Err(crate::verification::defect(&format!(
                "Scene assertions failed. {}",
                assertions["failures"]
            )));
        }
        if yes(seat, "performance") != (kind == "performance") {
            continue;
        }
        let evidence = match kind {
            "parser" => json!({"engine":seat["engine"],"import":"clean","drawn":seat["drawn"]}),
            "writing-tests" => {
                let list = m["focused"]
                    .as_array()
                    .context("No focused writing tests.")?;
                let recipe = crate::extensions::current()
                    .and_then(|p| p.game.as_ref())
                    .context("Required scenario provider unavailable.")?;
                let mut wanted = recipe.scenarios.clone();
                wanted.extend([
                    format!("{}-host", recipe.paired),
                    format!("{}-guest", recipe.paired),
                ]);
                ensure!(
                    wanted
                        .iter()
                        .all(|name| list.iter().any(|row| row["name"] == *name
                            && n(row, "passed") > 0
                            && row["artifact"].is_string())),
                    "One or more required writing scenes did not report a pass."
                );
                json!({"scenarios":wanted,"passes":list.iter().map(|v|n(v,"passed")).sum::<i64>()})
            }
            "runtime" if yes(&record["request"], "writingSuite") => {
                ensure!(
                    m["focused"].as_array().is_some_and(|a| a.len() == 5),
                    "Focused writing tests were not completed."
                );
                json!({"focused":5,"physics":seat["physics"]})
            }
            "runtime" => {
                ensure!(
                    assertions["checks"]
                        .as_object()
                        .is_some_and(|m| !m.is_empty()),
                    "Add focused runtime assertions in agent_probe(frame)."
                );
                json!({"checks":assertions["checks"],"physics":seat["physics"],"input":seat["input"]})
            }
            "visual" => {
                visible(m)?;
                json!({"frames":m["screens"].as_array().unwrap().iter().map(|v|json!([v["frame"],v["pixels"]["range"]])).collect::<Vec<_>>(),"unit":"frame and luminance range"})
            }
            "motion" => {
                visible(m)?;
                ensure!(
                    m["movie"].is_string() && n(&m["motion"], "changed") >= 2,
                    "The decoded movie shows insufficient motion."
                );
                json!({"motion":m["motion"],"hitFrames":assertions["hitFrames"]})
            }
            "hitbox" => {
                ensure!(
                    n(&assertions["checks"], "hitbox") >= 3
                        && assertions["hitFrames"]
                            .as_array()
                            .is_some_and(|a| !a.is_empty()),
                    "No frame-specific hitbox assertions."
                );
                json!({"hitFrames":assertions["hitFrames"]})
            }
            "audio" => {
                sound(m)?;
                m["audio"].clone()
            }
            "audiovisual" => {
                visible(m)?;
                sound(m)?;
                ensure!(
                    m["movie"].is_string()
                        && m["sync"]["offsetMs"]
                            .as_i64()
                            .is_some_and(|n| n.abs() <= 100)
                        && n(&m["sync"], "durationErrorMs") < 70,
                    "A timed impact and audio onset must agree within 100 ms, with aligned stream lengths. {}",
                    m["sync"]
                );
                m["sync"].clone()
            }
            "multiplayer" => {
                visible(m)?;
                json!({"peerPackets":seat["packets"],"confirmedInput":assertions["remote"],"peerFrame":assertions["peerFrame"],"acknowledged":assertions["peerAcknowledged"]})
            }
            "performance" => {
                if yes(seat, "contended") {
                    continue;
                }
                ensure!(seat["contended"] == false, "Missing benchmark status.");
                super::headroom::validate(&seat["load"])?;
                let min = n(&record["request"], "minFps").max(10);
                ensure!(
                    n(&m["timing"], "count") >= 180
                        && (1..=1_000_000 / min).contains(&n(&m["timing"], "p95Micros")),
                    "Frame budget exceeded or insufficient samples. {}",
                    m["timing"]
                );
                m["timing"].clone()
            }
            _ => bail!("No game check for {kind}."),
        };
        details.push(format!(
            "{} {} · {evidence}",
            s(seat, "seat"),
            seat["resolution"]
        ));
    }
    ensure!(!details.is_empty(), "Required {kind} pass did not run.");
    Ok(format!("Active Godot {kind} · {}", details.join(" / ")))
}

impl Harness {
    pub fn validate_capture(&self, project: &str, key: &str, source: &Path) -> Result<Value> {
        let current = self.require(project, crate::policy::Operation::GameTest, false)?;
        let item = self.write(|tx| tx.get("captures", key))?;
        ensure!(
            item["project"] == project && item["status"] == "captured",
            "No complete game capture in this project."
        );
        let r: CaptureRequest = serde_json::from_value(item["request"].clone())?;
        let _scope = self.tool_scope(project, None, &["godot"])?;
        let exe = process::find("godot").context("Game engine unavailable.")?;
        let expected = runner::fingerprint(
            &runner::dependencies(source)?,
            &r,
            &exe,
            crate::extensions::game(&current),
        )?;
        ensure!(
            item["report"]["fingerprint"] == expected,
            "Game dependencies or runtime changed. Capture the revised build."
        );
        let objects = item["report"]["artifacts"]
            .as_array()
            .context("Capture missing.")?;
        ensure!(!objects.is_empty(), "No media in capture.");
        for artifact in objects {
            self.object(
                project,
                artifact.as_str().context("Malformed evidence link.")?,
            )?;
        }
        Ok(item)
    }
}
