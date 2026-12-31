//! No user-side code or diagnostic output goes back to the workers. The
//! coordinator records the result against the checkout it proposes to install.
use super::*;

impl Harness {
    pub(super) fn check_combination(
        &self,
        j: &Job,
        c: &Candidate,
        stage: &integration::Prepared,
        required: &[String],
    ) -> Result<()> {
        let result = self.workspace_checks(j, c, stage, required);
        let observed=match &result{
            Ok(v)=>v.clone(),
            Err(_)=>"Combined workspace verification failed. Compare the preserved changes and the candidate before retrying.".to_owned()
        };
        self.write(|tx|{
            j.check(tx)?;
            for mut row in tx.scoped("evidence",s(&j.project,"id"),Some(s(&j.run,"chat")))?{
                if row["run"]==j.run["id"] && row["kind"]=="workspace" && row["status"]!="stale"{
                    row["status"]=json!("stale");
                    tx.put("evidence",&row)?;
                }
            }
            tx.put("evidence",&json!({"id":id(),"run":j.run["id"],"task":j.task["id"],
                "attempt":j.attempt["id"],"branch":j.run["branch"],
                "reuseReason":"The coordinator checks the final workspace before installing changes.",
                "project":j.project["id"],"chat":j.run["chat"],"tree":c.tree,"fingerprint":verification::fingerprint(c)?,"revision":j.run["revision"],"kind":"workspace","workspace":stage.workspace(),"status":if result.is_ok(){"passed"}else{"failed"},"accessible":result.is_ok(),"observed":observed,"environment":std::env::consts::OS,"at":now()}))
        })?;
        result
            .map(drop)
            .context("Combined working files failed verification. Nothing was installed")
    }

    fn workspace_checks(
        &self,
        j: &Job,
        c: &Candidate,
        stage: &integration::Prepared,
        required: &[String],
    ) -> Result<String> {
        self.progress(j, Progress::Poll)?;
        let Some(copy) = stage.preview(c)? else {
            return Ok("Every working file matches the tested checkout. Staged content is bound to the integration receipt.".into());
        };
        let combined = &copy.candidate;
        let mut expanded = required
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        // Keep every file in the workspace digest and repeat the permission,
        // candidate, evidence and index checks. A flat, independent export
        // gains no new runtime merely by sharing a folder with older assets.
        let independent = required.iter().any(|key| verification::media(key))
            && required.iter().all(|key| {
                matches!(
                    key.as_str(),
                    "visual"
                        | "motion"
                        | "audio"
                        | "audiovisual"
                        | "blend-geometry"
                        | "blender-source"
                        | "ownership"
                        | "diff"
                        | "runtime"
                )
            })
            && verification::assets::media_only(c)
            && verification::runtime::independent_additions(
                &c.path,
                &combined.path,
                &combined.touched,
                &copy.changed,
            )?;
        let mut affected = combined.touched.clone();
        if !independent {
            affected.extend(copy.changed.iter().cloned());
        }
        verification::runtime::expand(&combined.path, &affected, &mut expanded);
        if expanded.contains("blender-source") && !verification::assets::media_only(combined) {
            anyhow::bail!(
                "The destination adds a project dependency or test suite to a standalone Blender export. Inspect the project files in the selected folder before retrying."
            );
        }
        // Never let an uncommitted manifest silently swap out a required runner.
        if expanded.contains("runtime") {
            for marker in ["project.godot", "package.json", "Cargo.toml", "tests"] {
                ensure!(
                    c.path.join(marker).try_exists()? == combined.path.join(marker).try_exists()?,
                    "The applicable project runner changed. Reconcile the test configuration first."
                );
            }
        }
        let applicable = expanded
            .iter()
            .filter(|q| !matches!(q.as_str(), "ownership" | "diff"))
            .cloned()
            .collect::<Vec<_>>();
        let media = if independent {
            self.check_execution(j)?;
            let fingerprint = verification::fingerprint(c)?;
            self.write(|tx| {
                j.check(tx)?;
                Ok(tx
                    .scoped("evidence", s(&j.project, "id"), Some(s(&j.run, "chat")))?
                    .into_iter()
                    .filter(|e| {
                        verification::media(s(e, "kind"))
                            && e["assetProof"].is_object()
                            && e["run"] == j.run["id"]
                            && e["revision"] == j.run["revision"]
                            && e["tree"] == c.tree
                            && e["fingerprint"] == fingerprint
                            && e["status"] == "passed"
                            && yes(e, "accessible")
                    })
                    .collect::<Vec<_>>())
            })?
        } else {
            Vec::new()
        };
        let Results {
            mut ordinary,
            capture,
            mut assets,
            ..
        } = self.execute_checks(j, combined, &applicable, &media)?;
        let capture = capture.transpose()?;
        let mut checks =
            vec!["Verified the combined working inventory and staged identities.".to_string()];
        if independent {
            checks.push("Reviewed outputs match the proposed delivery. Separate files in the same export folder are preserved.".into());
        }
        for name in applicable {
            let result = if let Some(item) = assets.remove(&name) {
                item?.observed
            } else if let Some(record) = capture.as_ref().filter(|_| game_check(&name)) {
                crate::game::checks::assess(record, &name)?
            } else {
                ordinary
                    .remove(&name)
                    .context("No combined check was available.")??
            };
            checks.push(format!("{name} {result}"));
        }
        copy.unchanged()?;
        self.progress(j, Progress::Poll)?;
        Ok(checks.join(" "))
    }
}
