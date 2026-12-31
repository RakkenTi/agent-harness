//! Use the same runners on the reviewed tree and the exact composite checkout.
use super::*;
use std::collections::BTreeMap;

pub(super) struct Results {
    pub ordinary: BTreeMap<String, Result<String>>,
    pub capture: Option<Result<Value>>,
    pub assets: BTreeMap<String, Result<verification::assets::Observation>>,
    pub reused_assets: BTreeMap<String, String>,
}

// An exact tree fingerprint covers the inventory and bytes, not the live
// interpreter, Git installation or project plug-in. Recheck those tools.
pub(super) fn static_receipt(key: &str) -> bool {
    matches!(key, "ownership" | "exact-bytes")
}

#[test]
fn ordinary_reuse_excludes_tool_backed_and_unknown_checks() {
    assert!(static_receipt("ownership"));
    assert!(static_receipt("exact-bytes"));
    for key in ["diff", "runtime-python", "runtime-node", "runtime-cargo", "parser",
                "blender-source", "asset-removal", "workspace", "future-check"] {
        assert!(!static_receipt(key), "{key}");
    }
}

pub(super) fn game_check(key: &str) -> bool {
    verification::media(key) || matches!(key, "parser" | "runtime" | "writing-tests")
}

impl Harness {
    pub(super) fn execute_checks(
        &self,
        j: &Job,
        c: &Candidate,
        required: &[String],
        current: &[Value],
    ) -> Result<Results> {
        let pid = s(&j.project, "id");
        let runtime = required
            .iter()
            .filter_map(|name| verification::runtime::tool(name))
            .collect::<Vec<_>>();
        let game = c.path.join("project.godot").is_file()
            && required
                .iter()
                .any(|name| game_check(name) && (name != "runtime" || runtime.is_empty()));
        let rollup = !game && !runtime.is_empty() && required.iter().any(|k| k == "runtime");
        let standalone = !game && required.iter().any(|k| verification::media(k));
        let asset_runtime = standalone
            && runtime.is_empty()
            && verification::assets::media_only(c)
            && required.iter().any(|k| k == "runtime");
        let permitted = || self.check_execution(j);
        if game
            || standalone
            || required
                .iter()
                .any(|k| matches!(k.as_str(), "runtime" | "parser"))
        {
            permitted()?;
        }
        let mut tools = runtime.clone();
        if required.iter().any(|k| k == "blender-source") && !tools.contains(&"python") {
            tools.push("python");
        }
        let _runner = self.tool_scope(pid, Some(&j.task), &tools)?;
        let check_game = || -> Result<Value> {
            permitted()?;
            let request = crate::game::checks::settings(&c.path, required)?;
            let cached = current
                .iter()
                .find_map(|e| e["capture"].as_str())
                .and_then(|key| self.validate_capture(pid, key, &c.path).ok())
                .filter(|row| row["request"] == json!(request) && row["run"] == j.run["id"]);
            if let Some(record) = &cached
                && !(request.performance && yes(&record["report"]["benchmark"], "deferred"))
            {
                return Ok(record.clone());
            }
            let scope = crate::game::CapturePlan {
                request: &request,
                previous: cached.as_ref(),
            };
            self.capture_at(pid, &id(), &c.path, scope, s(&j.run, "id"), &permitted)
        };
        let (ordinary, capture) = std::thread::scope(|scope| {
            let game_thread = game.then(|| scope.spawn(check_game));
            let ordinary = required
                .iter()
                .filter(|key| !game || !game_check(key))
                .filter(|key| !standalone || !verification::media(key))
                .filter(|key| !(asset_runtime || rollup) || *key != "runtime")
                .filter(|k| !static_receipt(k) || !current.iter().any(|e| e["kind"] == **k))
                .map(|key| {
                    let outcome = self
                        .progress(j, Progress::Poll)
                        .and_then(|_| verification::inspect(c, &j.run, key, &permitted));
                    (key.clone(), outcome)
                })
                .collect::<std::collections::BTreeMap<_, _>>();
            let record = game_thread.map(|t| {
                t.join().unwrap_or_else(|_| {
                    Err(anyhow::anyhow!(
                        "Game capture stopped. Recheck the renderer."
                    ))
                })
            });
            (ordinary, record)
        });
        let mut assets: BTreeMap<String, Result<verification::assets::Observation>> = BTreeMap::new();
        let mut reused_assets = BTreeMap::new();
        let mut ordinary = ordinary;
        if rollup {
            let summary = runtime
                .iter()
                .map(|tool| {
                    let key = format!("runtime-{tool}");
                    match ordinary.get(&key) {
                        Some(Ok(report)) => Ok(report.as_str()),
                        Some(Err(e)) if e.is::<verification::Defect>() => {
                            Err(verification::defect(&e.to_string()))
                        }
                        Some(Err(e)) => Err(anyhow::anyhow!("{e:#}")),
                        None => current
                            .iter()
                            .find(|e| e["kind"] == key)
                            .map(|e| s(e, "observed"))
                            .context("Missing runtime result."),
                    }
                })
                .collect::<Result<Vec<_>>>()
                .map(|items| items.join(" "));
            ordinary.insert("runtime".into(), summary);
        }
        if standalone {
            let use_frames =
                verification::assets::motion_visual(c) && required.iter().any(|k| k == "motion");
            for key in required.iter().filter(|k| verification::media(k)) {
                if use_frames && key == "visual" {
                    continue;
                }
                // A synchronized export has already passed the full motion
                // decoder. Reuse these frames without weakening the reverse check.
                if key == "motion" && let Some(Ok(proof)) = assets.get("audiovisual") {
                    assets.insert(key.clone(), Ok(proof.clone()));
                    continue;
                }
                // Only reuse an exact candidate receipt after rechecking the
                // object bytes, readers, environment and all source digests.
                let reusable = current.iter().find(|e| {
                    e["kind"] == *key
                        && e["assetProof"].is_object()
                        && self.validate_asset(&j.run, c, e).is_ok()
                });
                let answer = if let Some(receipt) = reusable {
                    reused_assets.insert(key.clone(), s(receipt, "id").to_owned());
                    self.progress(j,Progress::Activity("Reused verified media".into(),format!("{key} · Same tree, revision, input and reader fingerprints. Preview objects rechecked.")))?;
                    serde_json::from_value(receipt["assetProof"].clone()).map_err(Into::into)
                } else {
                    self.prove_asset(&j.task, c, key, &permitted)
                };
                assets.insert(key.clone(), answer);
            }
            if use_frames && required.iter().any(|k| k == "visual") {
                if let Some(source) = reused_assets.get("motion").cloned() {
                    reused_assets.insert("visual".to_owned(), source);
                }
                let frames = assets["motion"]
                    .as_ref()
                    .cloned()
                    .map_err(|e| anyhow::anyhow!("{e:#}"));
                assets.insert("visual".into(), frames);
            }
            if asset_runtime {
                let complete = !assets.is_empty() && assets.values().all(Result::is_ok);
                let result = if complete {
                    Ok("Standalone asset runtime checks passed for every required display and decoder.".to_string())
                } else {
                    Err(anyhow::anyhow!(
                        "Asset loading or decoding incomplete. Resolve the missing measurements."
                    ))
                };
                ordinary.insert("runtime".into(), result);
            }
        }
        Ok(Results {
            ordinary,
            capture,
            assets,
            reused_assets,
        })
    }
}
