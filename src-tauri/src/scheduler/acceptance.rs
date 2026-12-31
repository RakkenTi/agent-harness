mod checks;
mod combination;
use super::*;
use crate::{
    integration::{self, Candidate, Patch},
    plan,
    policy::{Operation, Policy},
    verification,
};
use checks::{Results, game_check};
use std::path::Path;

impl Harness {
    pub(super) fn verify_candidate(&self, j: &Job) -> Result<Value> {
        if yes(&j.task, "timingPending") && j.task["candidate"].is_object() {
            let c: Candidate = serde_json::from_value(j.task["candidate"].clone())?;
            if self.refresh_candidate(j, &c)? {
                return Ok(json!({"text":"Rebuilding the timing pass after a new commit."}));
            }
            if self.write(|tx| {
                crate::storage::known_workspace(tx, self.profile(), s(&j.project, "id"), &c.path)
            })? && integration::validate(&c, &c.tree).is_ok()
            {
                plan::regression::check_candidate(&j.run, &c)?;
                crate::board::revision::recheck(&j.run, &c.base.repo, Some(&c.base), Some(&c.touched))?;
                let learn = !j.run["recovery"].is_object() && !j.task["guidance"].is_object();
                return self.check_tree(j, c, learn);
            }
        }
        let patches = self.write(|tx| {
            j.check(tx)?;
            plan::for_run(tx, &j.run)?
                .into_iter()
                .filter(|t| t["role"] == "implementer" && t["status"] == "completed")
                .map(|t| Ok(serde_json::from_value::<Patch>(t["patch"].clone())?))
                .collect::<Result<Vec<_>>>()
        })?;
        let store = self.storage_path(s(&j.project, "id"), "worktrees", 1024 * 1024)?;
        let c = match integration::prepare(
            Path::new(s(&j.project, "root")),
            &store,
            s(&j.attempt, "id"),
            &patches,
        ) {
            Ok(candidate) => candidate,
            Err(error) => {
                let Some(conflict) = error.downcast_ref::<integration::merge::Conflict>() else {
                    return Err(error);
                };
                return self
                    .resolve_overlap(j, conflict, &store)
                    .with_context(|| format!("{conflict}"));
            }
        };
        plan::regression::check_candidate(&j.run, &c)?;
        crate::board::revision::recheck(&j.run, &c.base.repo, Some(&c.base), Some(&c.touched))?;
        self.check_tree(j, c, !j.run["recovery"].is_object())
    }
    fn check_execution(&self, j: &Job) -> Result<()> {
        ensure!(
            !self.0.stopping.load(Ordering::Acquire),
            "Stopping at a checkpoint."
        );
        self.write(|tx| {
            let t = j.check(tx)?;
            if plan::role(&t) == "coordinator" {
                let owner = plan::for_run(tx, &j.run)?
                    .into_iter()
                    .find(|t| t["role"] == "verification" && t["status"] == "completed")
                    .context("Verification scope changed.")?;
                plan::require_worker(tx, &j.project, &j.run, &owner)?;
                Policy::load(tx, &j.project, Some(&owner))?.require(Operation::GameTest, false)?;
            }
            Policy::load(tx, &j.project, Some(&t))?.require(Operation::GameTest, false)?;
            crate::policy::require_contributors(tx, &j.project, &j.run, Operation::GameTest)
        })
    }
    fn check_tree(&self, j: &Job, c: Candidate, learn: bool) -> Result<Value> {
        super::supervised::edit::scope(&j.run, &c.touched)?;
        let fingerprint = verification::fingerprint(&c)?;
        let required = self.write(|tx| {
            Ok(verification::requirements_for(
                &j.run,
                &c,
                &plan::for_run(tx, &j.run)?,
            ))
        })?;
        self.write(|tx| {
            let mut t = j.check(tx)?;
            if learn {
                t["guidance"] = Value::Null;
            }
            for mut prior in tx.scoped("evidence", s(&j.project, "id"), Some(s(&j.run, "chat")))? {
                if prior["run"] == j.run["id"]
                    && prior["status"] != "stale"
                    && (prior["fingerprint"] != fingerprint
                        || prior["revision"] != j.run["revision"])
                {
                    prior["status"] = json!("stale");
                    prior["reuseReason"] =
                        json!("The verification rules, candidate or revision changed.");
                    tx.put("evidence", &prior)?;
                }
            }
            t["candidate"] = json!(c);
            t["tree"] = json!(c.path);
            t["criteria"] = json!(required);
            tx.put("tasks", &t)
        })?;
        let pid = s(&j.project, "id");
        let current = self.write(|tx| {
            Ok(tx
                .scoped("evidence", pid, Some(s(&j.run, "chat")))?
                .into_iter()
                .filter(|e| {
                    e["fingerprint"] == fingerprint
                        && e["revision"] == j.run["revision"]
                        && e["run"] == j.run["id"]
                        && e["status"] == "passed"
                        && e["tree"] == c.tree
                        && yes(e, "accessible")
                })
                .collect::<Vec<_>>())
        })?;
        let Results {
            mut ordinary,
            capture,
            mut assets,
            reused_assets,
        } = self.execute_checks(j, &c, &required, &current)?;
        let mut missing = std::collections::BTreeSet::new();
        let mut defects = std::collections::BTreeSet::new();
        let mut deferred = None;
        for key in &required {
            self.progress(j, Progress::Poll)?;
            let mut items = vec![];
            let mut capture_id = Value::Null;
            let mut observation = None;
            let mut asset_proof = Value::Null;
            let mut environment = format!(
                "{} {} · Harness {}",
                std::env::consts::OS,
                std::env::consts::ARCH,
                env!("CARGO_PKG_VERSION")
            );
            let result = if let Some(capture) = capture.as_ref().filter(|_| game_check(key)) {
                match capture {
                    Ok(record) => {
                        let report = &record["report"];
                        let first = &report["seats"][0];
                        environment.push_str(&format!(
                            " · Godot {} · {} · {}",
                            s(first, "engine"),
                            s(first, "renderer"),
                            s(first, "gpu")
                        ));
                        capture_id = record["id"].clone();
                        items = report["artifacts"].as_array().cloned().unwrap_or_default();
                        observation = Some(report["fingerprint"].clone());
                        crate::game::checks::assess(record, key)
                    }
                    Err(e) => {
                        if let Some(wait) = e.downcast_ref::<crate::game::Deferred>() {
                            Err(crate::game::Deferred(wait.0.clone()).into())
                        } else {
                            Err(anyhow::anyhow!("{e:#}"))
                        }
                    }
                }
            } else if let Some(asset) = assets.remove(key) {
                asset.and_then(|proof| {
                    items = json!(proof.artifacts)
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    observation = Some(json!(proof.binding(&c, &j.run, key)?));
                    asset_proof = json!(proof);
                    Ok(proof.observed)
                })
            } else if let Some(result) = ordinary.remove(key) {
                result
            } else if checks::static_receipt(key)
                && let Some(receipt) = current.iter().find(|e| e["kind"] == *key)
            {
                self.write(|tx| {
                    j.check(tx)?;
                    let mut saved = tx.get("evidence", s(receipt, "id"))?;
                    ensure!(&saved == receipt, "Stored verification changed. Check again.");
                    saved["lastReuseAttempt"] = j.attempt["id"].clone();
                    saved["lastReuseAt"] = json!(now());
                    saved["reuseReason"] = json!("The same revision, tested tree and patch inputs still match this local file check.");
                    tx.put("evidence", &saved)
                })?;
                continue;
            } else {
                anyhow::bail!("No verification result for {key}.");
            };
            let reused = reused_assets.get(key).cloned().or_else(|| {
                capture_id.as_str()?;
                current.iter().find(|e| e["capture"] == capture_id)
                    .map(|e| s(e, "id").to_owned())
            });
            let reason = if reused.is_some() && capture_id.is_string() {
                "The validated scene capture matched the request. The check assessed the recording again."
            } else if reused.is_some() {
                "The media inputs, readers and preview objects were checked before reusing the measured result."
            } else if current.iter().any(|e| e["kind"] == *key) {
                "The earlier result could not confirm all current inputs or tools. A fresh check was required."
            } else {
                "No matching passed result was available for this revision and candidate."
            };
            let (state, observed) = match result {
                Ok(report) => ("passed", report),
                Err(err) => {
                    let msg = secrets::redact(&format!("{err:#}"));
                    if let Some(wait) = err.downcast_ref::<crate::game::Deferred>() {
                        deferred = Some(crate::game::Deferred(wait.0.clone()));
                        ("deferred", msg)
                    } else if err.is::<verification::Defect>() {
                        defects.insert(msg.clone());
                        ("failed", msg)
                    } else {
                        missing.insert(msg.clone());
                        ("missing", msg)
                    }
                }
            };
            self.write(|tx|{
                j.check(tx)?;
                for mut old in tx.scoped("evidence",pid,Some(s(&j.run,"chat")))?{
                    if old["run"]==j.run["id"]&&old["kind"]==*key&&old["status"]!="stale"{old["status"]=json!("stale");tx.put("evidence",&old)?;}
                }
                tx.put("evidence",&json!({"id":id(),"run":j.run["id"],"task":j.task["id"],
                    "attempt":j.attempt["id"],"branch":j.run["branch"],
                    "reused":reused.is_some(),"reusedFrom":reused,"reuseReason":reason,
                    "project":j.project["id"],"chat":j.run["chat"],"tree":c.tree,"fingerprint":fingerprint,"revision":j.run["revision"],"kind":key,"status":state,"observed":observed,"environment":environment,"accessible":state=="passed","artifacts":items,"capture":capture_id,"assetProof":asset_proof,"captureFingerprint":observation,"at":now()}))
            })?;
        }
        if self.refresh_candidate(j, &c)? {
            return Ok(json!({"text":"Rebuilding for a newer branch revision."}));
        }
        ensure!(
            missing.is_empty(),
            "{}",
            missing.into_iter().collect::<Vec<_>>().join("\n")
        );
        integration::validate(&c, &c.tree)?;
        if !defects.is_empty() {
            let failures = defects.into_iter().collect::<Vec<_>>();
            let scheduled = self.write(|tx| {
                j.check(tx)?;
                let mut current = tx.get("runs", s(&j.run, "id"))?;
                plan::repair::failed_checks(tx, &mut current, &failures, &c.tree)
            })?;
            if scheduled {
                return Ok(
                    json!({"text":"A failed check was routed back to its assigned worker."}),
                );
            }
            anyhow::bail!("{}", failures.join("\n"));
        }
        if let Some(wait) = deferred {
            return Err(wait.into());
        }
        if learn && j.run["hubStages"].is_null() && let Some(updated) = self.learned_candidate(j, &c)? {
            return self.check_tree(j, updated, false);
        }
        Ok(
            json!({"candidate":c,"text":format!("Verified {} required checks on {}.",required.len(),c.tree)}),
        )
    }
    pub(crate) fn verify_captures(
        &self,
        selected: &Value,
        c: &Candidate,
        required: &[String],
    ) -> Result<()> {
        let pid = s(selected, "project");
        let rows = self.write(|tx| {
            Ok(tx
                .scoped("evidence", pid, Some(s(selected, "chat")))?
                .into_iter()
                .filter(|v| {
                    v["run"] == selected["id"]
                        && v["status"] == "passed"
                        && v["tree"] == c.tree
                        && v["revision"] == selected["revision"]
                })
                .collect::<Vec<_>>())
        })?;
        let mut validated = std::collections::BTreeMap::new();
        for row in rows {
            if !required.iter().any(|v| v == s(&row, "kind")) {
                continue;
            }
            if row["assetProof"].is_object() {
                self.validate_asset(selected, c, &row)?;
            } else if let Some(key) = row["capture"].as_str() {
                if !validated.contains_key(key) {
                    validated.insert(key.to_owned(), self.validate_capture(pid, key, &c.path)?);
                }
                let record = &validated[key];
                ensure!(
                    record["run"] == selected["id"]
                        && record["report"]["artifacts"] == row["artifacts"]
                        && record["report"]["fingerprint"] == row["captureFingerprint"],
                    "Capture scope changed."
                );
                ensure!(
                    crate::game::checks::assess(record, s(&row, "kind"))? == row["observed"],
                    "Capture report changed."
                );
            } else if crate::verification::media(s(&row, "kind")) {
                anyhow::bail!("A media check requires its measured source and artifact receipts.");
            }
        }
        Ok(())
    }
    pub(super) fn accept(&self, j: &Job) -> Result<Value> {
        self.accept_using(j, &crate::connector::RunSource::default())
    }
    pub(super) fn accept_using(&self, j: &Job, source: &crate::connector::RunSource) -> Result<Value> {
        let (candidate, review, authors) = self.write(|tx| {
            j.check(tx)?;
            let tasks = plan::for_run(tx, &j.run)?;
            let selected = |role: &str| {
                tasks
                    .iter()
                    .find(|t| t["role"] == role && t["status"] == "completed")
            };
            let v = selected("verification").context("Verification is incomplete")?;
            let c: Candidate = serde_json::from_value(v["candidate"].clone())?;
            let critic = selected("critic").context("Missing critic")?;
            let review = tx.get("reviews", s(&critic["review"], "id"))?;
            ensure!(
                review["status"] == "current" && review["worker"] == critic["worker"],
                "Review no longer current."
            );
            let authors = tasks
                .iter()
                .filter(|t| t["role"] == "implementer")
                .map(|t| s(t, "worker").into())
                .collect::<Vec<String>>();
            Ok((c, review, authors))
        })?;
        let c = &candidate;
        let hub_edit = j.run["hubStages"].is_object();
        super::supervised::edit::scope(&j.run, &c.touched)?;
        plan::regression::check_candidate(&j.run, c)?;
        crate::board::revision::recheck(&j.run, &c.base.repo, Some(&c.base), Some(&c.touched))?;
        plan::regression::repository(&j.run, &c.base.repo)?;
        crate::game::editor::before_write(&c.base.repo, c.touched.iter().map(String::as_str))?;
        if self.refresh_candidate(j, c)? {
            return Ok(json!({"text":"Repeating review after a concurrent commit."}));
        }
        let required = self.write(|tx| {
            Ok(verification::requirements_for(
                &j.run,
                c,
                &plan::for_run(tx, &j.run)?,
            ))
        })?;
        let fingerprint = verification::fingerprint(c)?;
        integration::validate(c, &c.tree)?;
        self.verify_captures(&j.run, c, &required)?;
        self.connector_validate_with(&j.project, &j.run, source)?;
        let remote = if hub_edit { None } else { integration::destination(&c.base.repo).ok() };
        let key = hash(format!(
            "{}/{}:integrate",
            s(&j.run, "id"),
            n(&j.run, "revision")
        ));
        let authorize = |tx: &Tx| -> Result<(Value, Vec<Value>)> {
            let task = j.check(tx)?;
            super::references::confirm(tx, self.profile(), j, &review)?;
            let records = tx
                .scoped("evidence", s(&j.project, "id"), Some(s(&j.run, "chat")))?
                .into_iter()
                .filter(|v| v["run"] == j.run["id"])
                .collect::<Vec<_>>();
            verification::check_criteria(&j.run, &review, c)?;
            verification::decide(
                &required,
                &records,
                &review,
                n(&j.run, "revision"),
                &c.tree,
                &fingerprint,
                &authors,
            )?;
            plan::regression::verify(tx, &j.run)?;
            integration::review::require_clear(tx, s(&j.project, "id"))?;
            crate::policy::require_transfer(tx, &j.project, &j.run, &task, Operation::Integrate)?;
            ensure!(
                !tx.scoped("effects", s(&j.project, "id"), None)?
                    .iter()
                    .any(|e| e["kind"] == "integration"
                        && matches!(s(e, "status"), "sending" | "hold")),
                "A previous integration in this project still needs recovery."
            );
            ensure!(
                tx.find("effects", &key)?
                    .is_none_or(|v| v["status"] == "rolled_back"),
                "An integration was started. Reconcile its receipt before retrying."
            );
            ensure!(
                tx.get("reviews", s(&review, "id"))? == review,
                "Independent review changed."
            );
            Ok((task, records))
        };
        self.write(authorize)?;
        let title = if j.run["recovery"].is_object() {
            let action = if j.run["reverse"].is_array() {
                "Revert selected changes after failed repairs of"
            } else {
                "Repair regression in"
            };
            format!("{action} {}", s(&j.run["recovery"], "commit"))
        } else if j.run["reverse"].is_array() {
            format!(
                "Revert selected Harness contributions across {} files",
                c.touched.len()
            )
        } else if yes(&j.run, "numbered") {
            format!(
                "Add {} verified numbered files under docs/temp",
                n(&j.run, "count")
            )
        } else {
            // A commit may leave the machine. Describe only paths in the
            // verified tree delta, never private instructions or reviewer text.
            let paths = c
                .touched
                .iter()
                .take(3)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let summary = paths
                .chars()
                .filter(|v| !v.is_control())
                .take(60)
                .collect::<String>();
            let more = if summary != paths || c.touched.len() > 3 {
                "…"
            } else {
                ""
            };
            format!("Update {summary}{more}")
        };
        let proposal = integration::stage(c, &title, &c.tree)?;
        self.check_combination(j, c, &proposal, &required)?;
        let workspace = proposal.workspace().to_owned();
        // Last proof before authorization. The journal then locks the index,
        // confirms branch, HEAD and workspace, and checks every old file.
        crate::board::revision::recheck(&j.run, &c.base.repo, Some(&c.base), Some(&c.touched))?;
        super::supervised::edit::renew(self.profile(), &j.run)?;
        self.write(|tx|{
            let (mut task,records)=authorize(tx)?;
            ensure!(records.iter().any(|v|v["kind"]=="workspace"&&v["workspace"]==workspace&&v["status"]=="passed"&&v["tree"]==c.tree&&v["revision"]==j.run["revision"]),"The proposed workspace needs current verification.");
            task["committing"]=json!(true);tx.put("tasks",&task)?;
            tx.put("approvals",&json!({"id":id(),"project":j.project["id"],"chat":j.run["chat"],"run":j.run["id"],"revision":j.run["revision"],"operation":"integrate","workspace":workspace,"source":"coordinator","review":review["id"],"tree":c.tree,"fingerprint":fingerprint,"evidence":records.iter().map(|e|&e["id"]).collect::<Vec<_>>(),"status":"accepted","at":now()}))?;
            tx.put("effects",&json!({"id":key,"status":"sending","project":j.project["id"],"chat":j.run["chat"],"run":j.run["id"],"revision":j.run["revision"],"kind":"integration","workspace":workspace,"destination":remote,"tree":c.tree,"task":task["id"],"permission":j.project["permission"],"user":required.iter().any(|v|verification::media(v)),"folder":c.folder,"at":now()}))
        })?;
        // Recheck local authority before each file and the final ref update.
        // The integration journal can roll back if a claim expires partway.
        let guard = || {
            if hub_edit {
                self.write(|tx| j.check(tx).map(|_| ()))
            } else {
                Ok(())
            }
        };
        let receipt = match proposal.apply_guarded(c, |prepared, digest| {
            self.write(|tx| {
                let actor = j.check(tx)?;
                crate::policy::require_transfer(
                    tx,
                    &j.project,
                    &j.run,
                    &actor,
                    Operation::Integrate,
                )?;
                let mut effect = tx.get("effects", &key)?;
                ensure!(
                    effect["status"] == "sending",
                    "Integration authorization changed."
                );
                effect["prepared"] = json!(prepared);
                effect["digest"] = json!(digest);
                tx.put("effects", &effect)
            })
        }, guard) {
            Ok(ok) => ok,
            Err(err) => {
                let rolled_back = self.write(|tx| {
                    let mut effect = tx.get("effects", &key)?;
                    let clean = effect["prepared"].is_null()
                        || effect["prepared"]["journal"].as_str().is_some_and(|d| {
                            std::fs::read(Path::new(d).join("reverted"))
                                .is_ok_and(|v| v == c.base.sha.as_bytes())
                        });
                    effect["status"] = json!(if clean { "rolled_back" } else { "hold" });
                    effect["reason"] = json!(secrets::redact(&format!("{err:#}")));
                    tx.put("effects", &effect)?;
                    if clean {
                        let mut task = if hub_edit {
                            // Recording rollback does not require a renewed grant.
                            let current = tx.get("tasks", s(&j.task, "id"))?;
                            ensure!(current["revision"] == j.task["revision"]
                                && current["attempts"] == j.task["attempts"], "Task changed during rollback.");
                            current
                        } else {
                            j.check(tx)?
                        };
                        task["committing"] = json!(false);
                        tx.put("tasks", &task)?;
                        for mut grant in
                            tx.scoped("approvals", s(&j.project, "id"), Some(s(&j.run, "chat")))?
                        {
                            if grant["run"] == j.run["id"]
                                && grant["operation"] == "integrate"
                                && grant["revision"] == j.run["revision"]
                            {
                                grant["status"] = json!("superseded");
                                tx.put("approvals", &grant)?;
                            }
                        }
                    }
                    Ok(clean)
                })?;
                if rolled_back && !hub_edit && self.refresh_candidate(j, c)? {
                    return Ok(json!({"text":"Review restarted after a concurrent commit."}));
                }
                return Err(err);
            }
        };
        let (approved,push_key)=self.write(|tx|{
            let mut effect=tx.get("effects",&key)?;
            effect["status"]=json!("delivered");effect["receipt"]=json!(receipt);tx.put("effects",&effect)?;
            tx.put("receipts",&json!({"id":key,"run":j.run["id"],"chat":j.run["chat"],"project":j.project["id"],"kind":"integration","workspace":receipt.workspace,"at":now(),"commit":receipt.commit,"tree":c.tree,"previous":receipt.previous}))?;
            let mut run=tx.get("runs",s(&j.run,"id"))?;
            run["reviewedAssets"]=json!(receipt.assets);
            run["reviewedMoves"]=json!(receipt.moved_from);
            run["testedWorkspace"]=json!(receipt.workspace);run["technical"]=json!("verified");run["commit"]=json!(receipt.commit);run["testedTree"]=json!(c.tree);
            run["user"]=json!(if required.iter().any(|v|verification::media(v)){"required"}else{"not_required"});
            tx.put("runs",&run)?;
            crate::decisions::accepted(tx,&run,&review,c)?;
            super::learning::remember(tx,&run,c)?;
            let allowed=remote.is_some() && j.check(tx).is_ok() && crate::policy::require_transfer(tx,&j.project,&run,&j.task,Operation::Push).is_ok();
            let key=crate::delivery::push_effect(tx,&run,&j.task,remote,allowed,true)?;
            Ok((allowed,key))
        })?;
        let mut note = if approved {
            self.perform_push(&push_key)?
        } else {
            "No approved upstream. The commit is local.".to_owned()
        };
        if !hub_edit && let Err(error) = self.connector_after(&j.project, s(&j.run, "id"), source) {
            let problem = secrets::redact(&error.to_string());
            note.push_str(&format!(" Connector confirmation pending. {problem}"));
            self.write(|tx| tx.audit(&j.run, "Connector confirmation pending", &problem))?;
        }
        Ok(
            json!({"text":format!("Verified and committed {} file(s) in {}. {note}\n\n{}",c.touched.len(),&receipt.commit[..10],s(&review,"observations"))}),
        )
    }
}
