//! A busy device invalidates the timing pass. Keep the complete media and
//! create a new receipt for fresh timing instead of mutating earlier evidence.
use super::*;

#[derive(Debug)]
pub(crate) struct Deferred(pub String);
impl std::error::Error for Deferred {}
impl std::fmt::Display for Deferred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Benchmark deferred. {}. Waiting for stable resource levels.",
            self.0
        )
    }
}
pub(super) fn preserve(prior: &Value, measured: &mut Value) -> Result<()> {
    let report = &prior["report"];
    ensure!(
        yes(&report["benchmark"], "deferred"),
        "Only a deferred benchmark can be retried."
    );
    ensure!(
        report["fingerprint"].is_string() && report["fingerprint"] == measured["fingerprint"],
        "The game, request or engine changed. Record a fresh capture."
    );
    let mut seats = report["seats"]
        .as_array()
        .context("No saved seats.")?
        .iter()
        .filter(|s| s["performance"] == false)
        .cloned()
        .collect::<Vec<_>>();
    let original = seats.first().context("Missing original media.")?;
    let timing = measured["seats"]
        .as_array()
        .context("Missing timing report.")?;
    ensure!(
        timing.iter().all(|v| yes(v, "performance")
            && ["engine", "driver", "gpu", "renderer"]
                .iter()
                .all(|key| v[*key].is_string() && v[*key] == original[*key])),
        "Rendering environment changed. Record this version again."
    );
    ensure!(
        !timing.is_empty() || yes(&measured["benchmark"], "deferred"),
        "No new timing result."
    );
    let mut artifacts = vec![];
    for seat in &seats {
        let links = seat["artifacts"]
            .as_array()
            .context("Missing original media links.")?;
        ensure!(
            !links.is_empty()
                && links.iter().all(|k| k.is_string()
                    && report["artifacts"]
                        .as_array()
                        .is_some_and(|saved| saved.contains(k))),
            "Original media links changed."
        );
        artifacts.extend_from_slice(links);
    }
    artifacts.extend_from_slice(
        measured["artifacts"]
            .as_array()
            .context("Missing timing evidence links.")?,
    );
    seats.extend_from_slice(timing);
    measured["artifacts"] = json!(artifacts);
    measured["seats"] = json!(seats);
    measured["timingSource"] = prior["id"].clone();
    Ok(())
}

impl Harness {
    pub fn retry_timing(&self, project: &str, key: &str, previous: &str) -> Result<Value> {
        valid_id(previous)?;
        let p = self.require(project, Operation::GameTest, false)?;
        let source = Path::new(s(&p, "root"));
        let prior = self.validate_capture(project, previous, source)?;
        let request: CaptureRequest = serde_json::from_value(prior["request"].clone())?;
        ensure!(
            prior["run"] == "" && !request.live,
            "Use the original verification task or start a fresh scene."
        );
        self.capture_at(
            project,
            key,
            source,
            CapturePlan {
                request: &request,
                previous: Some(&prior),
            },
            "",
            &|| Ok(()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn later_timing_reuses_only_matching_media_and_keeps_old_rejections() -> Result<()> {
        let media = json!({"engine":"4.8","gpu":"adapter","renderer":"Forward+","driver":"Windows","performance":false,"artifacts":["frame","clip"]});
        let mut fresh = media.clone();
        fresh["performance"] = json!(true);
        fresh["artifacts"] = json!(["new"]);
        let mut rejected = fresh.clone();
        rejected["contended"] = json!(true);
        rejected["artifacts"] = json!(["old"]);
        let prior = json!({"id":"first","report":{"benchmark":{"deferred":true},"fingerprint":"same","seats":[media,rejected],"artifacts":["frame","clip","old"]}});
        let retry = json!({"fingerprint":"same","benchmark":{"deferred":false},"seats":[fresh],"artifacts":["new"]});
        let mut merged = retry.clone();
        preserve(&prior, &mut merged)?;
        assert_eq!(merged["timingSource"], "first");
        assert_eq!(merged["seats"], json!([media, fresh]));
        assert_eq!(merged["artifacts"], json!(["frame", "clip", "new"]));
        assert_eq!(prior["report"]["seats"][1]["artifacts"], json!(["old"]));
        let mut changed = retry.clone();
        changed["seats"][0]["gpu"] = json!("different");
        assert!(preserve(&prior, &mut changed).is_err());
        let mut changed = retry.clone();
        changed["fingerprint"] = json!("new engine");
        assert!(preserve(&prior, &mut changed).is_err());
        let mut changed = prior.clone();
        changed["report"]["benchmark"]["deferred"] = json!(false);
        assert!(preserve(&changed, &mut retry.clone()).is_err());
        let mut deferred =
            json!({"fingerprint":"same","benchmark":{"deferred":true},"seats":[],"artifacts":[]});
        preserve(&prior, &mut deferred)?;
        assert_eq!(deferred["artifacts"], json!(["frame", "clip"]));
        assert!(yes(&deferred["benchmark"], "deferred"));
        Ok(())
    }
}
