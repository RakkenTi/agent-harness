//! Reserve independently per worker. Never hold a workspace transaction while
//! waiting on account checks, consent, tools, or a model.
use super::*;
use crate::{
    provider_host,
    providers::{self, Decision, Outcome, Usage},
};
pub(super) mod direct;

#[derive(Debug)]
pub(super) struct Hold(String);
impl std::fmt::Display for Hold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} Check Providers before resuming this worker.", self.0)
    }
}
impl std::error::Error for Hold {}
fn hold(reason: impl ToString) -> anyhow::Error {
    Hold(reason.to_string()).into()
}

fn text_capable(j: &Job) -> bool {
    let basic = matches!(plan::role(&j.task), "assistant" | "planner");
    let research = plan::role(&j.task) == "researcher"
        && yes(&j.run["options"], "textResearch")
        && j.task["briefRevision"].as_i64().is_some()
        && ((j.task["briefRevision"] == j.task["revision"] && n(&j.task, "attempts") == 1)
            || (j.task["researchReceipt"].is_object() && n(&j.task, "attempts") == 2))
        && j.task["objective"] == j.run["objective"]
        && n(&j.run, "revision") == 1
        && !yes(&j.run, "editing")
        && j.run["options"]["access"] == "read"
        && j.run["mode"] == "swarm";
    (basic || research)
        && !yes(&j.run, "background")
        && !j.run["side"].is_object()
        && j.run["attachments"].as_array().is_none_or(Vec::is_empty)
}

pub(super) fn uses_model(j: &Job) -> bool {
    !local_step(&j.task, &j.run)
}
pub(super) fn local_step(task: &Value, run: &Value) -> bool {
    budget::local_collection(task)
        || matches!(plan::role(task), "verification" | "coordinator")
        || (plan::role(task) == "implementer"
            && (run["reverse"].is_array() || run["writerChange"].is_string()))
}
pub(super) fn request(db: &rusqlite::Connection, j: &Job) -> Result<Option<providers::Job>> {
    if j.task["provider"].is_null() && j.run["options"]["provider"].is_null() {
        // Pre-routing run records used only the default CLI. Do not silently
        // migrate them into a new provider policy.
        let saved = j.run["providerRevision"].as_i64().unwrap_or(0);
        ensure!(
            saved == providers::revision(db)?,
            "Inherited provider settings changed while this request waited."
        );
    }
    let text = text_capable(j);
    providers::job(
        db,
        s(&j.attempt, "id"),
        &j.run,
        &j.task,
        vec![if text { "text" } else { "tools" }.into()],
    )
}
fn select(tx: &Tx, j: &Job, lane: &str, reason: &str, quote: Option<&crate::direct_api::Quote>) -> Result<Job> {
    let mut next = j.clone();
    let mut a = tx.get("attempts", s(&j.attempt, "id"))?;
    let local = lane == "local-gguf";
    let selector = providers::astra_effort(lane);
    ensure!(
        selector.is_some() || local || lane == "native" || quote.is_some(),
        "No approved adapter for this request."
    );
    // Each retry starts from the leased worker's original settings. An
    // explicit lane may have rewritten the stored attempt before failing.
    for key in ["resolvedMode", "effort", "modeReason", "model", "rate", "astra"] {
        a[key] = j.attempt[key].clone();
    }
    if let Some(effort) = selector {
        ensure!(
            !j.run["side"].is_object() || effort == "medium",
            "Side conversations are limited to Standard Medium."
        );
        if plan::role(&j.task) == "compact" {
            ensure!(
                if effort == "persistent" {
                    a["resolvedMode"] == "persistent"
                } else {
                    a["effort"] == effort
                },
                "Compaction must retain the existing worker mode."
            );
        }
        a["resolvedMode"] = json!(if effort == "persistent" {
            "persistent"
        } else {
            "standard"
        });
        a["effort"] = if effort == "persistent" {
            Value::Null
        } else {
            json!(effort)
        };
        a["modeReason"] = json!("Selected by provider routing");
    } else if let Some(q) = quote {
        ensure!(providers::direct::LANES.contains(&lane) && direct::eligible(j),
            "Only an approved private brief or scoped text edit can use a direct API.");
        for key in ["resolvedMode", "rate", "astra", "modeReason"] {
            a[key] = Value::Null
        }
        a["model"] = json!(q.model);
        a["effort"] = json!(if lane == "openai-astra" { "medium" } else { "non-thinking" });
        a["directReservation"] = json!(q.ceiling_micros);
        a["directOutputLimit"] = json!(q.max_output_tokens);
        a["directEdit"] = json!(plan::role(&j.task) == "implementer");
    } else if local {
        ensure!(
            text_capable(j),
            "This worker needs a tool-capable provider."
        );
        for key in ["resolvedMode", "effort", "rate", "astra"] {
            a[key] = Value::Null
        }
        a["model"] = json!("Local GGUF");
    }
    a["providerLane"] = json!(lane);
    a["providerCapability"] = json!(if text_capable(j) { "text" } else { "tools" });
    a["providerReason"] = json!(reason);
    if j.task["researchReceipt"].is_object() {
        ensure!(lane=="local-gguf","A research continuation can only use the approved offline model.");
        plan::provider::research::verified(tx,&j.run,&j.task,2)?;
        let receipt = &j.task["researchReceipt"];
        a["providerReason"] = json!(format!("Approved offline continuation from {} · visible result only",s(receipt,"previous")));
        a["providerCheckpoint"] = receipt.clone();
    }
    if j.task["apiCheckpoint"].is_string() {
        plan::provider::verify_continuation(tx,&j.run,&j.task,lane)?;
        let handoff = &j.task["apiContinuation"];
        a["providerReason"] = json!(format!("Approved continuation from {} · retained checkout",s(handoff,"previous")));
        a["providerCheckpoint"] = handoff.clone();
    }
    a["scope"] = json!(crate::context::continuation::scope(
        tx,
        &j.project,
        &j.task,
        &j.run,
        &a["resolvedMode"]
    )?);
    tx.put("attempts", &a)?;
    next.attempt = a;
    Ok(next)
}
impl Harness {
    pub(super) fn check_destination(&self, j: &Job) -> Result<()> {
        self.write(|tx| {
            j.check(tx)?;
            let current = request(&tx.0, j)?;
            ensure!(
                current.is_some() == j.attempt["providerLane"].is_string(),
                "The provider policy changed during preparation."
            );
            let settings = tx.get("settings", "global")?;
            let project = tx.get("projects", s(&j.project, "id"))?;
            let at = now();
            let recovery = &j.attempt["usageRecovery"];
            if recovery.is_object() {
                ensure!(
                    n(recovery, "verifiedUntil") > at
                        && n(recovery, "checkedAt") <= at
                        && !crate::background::limits::Environment::load(&settings)
                            .muted(&self.resources()),
                    "Recovery evidence expired or quiet hours started."
                );
            }
            let wait = if j.attempt["providerLane"] == "local-gguf" || direct::selected(j) {
                crate::background::limits::daily(tx, &settings, &project, &j.run, at)?
            } else {
                crate::background::limits::usage(tx, &settings, &project, &j.task, &j.run, at)?
            };
            if let Some(held) = wait {
                if held.subscription
                    && !j.task["worktree"].is_object()
                    && j.run["hubSession"].is_null()
                {
                    let mut target = j.task.clone();
                    allowance::native(tx, &mut target, held.reset, at)?;
                    allowance::bind_selected(&mut target, &j.attempt);
                    target["usageWait"]["checkAt"] = json!(held.until);
                    target["usageWait"]["reason"] = json!(held.reason);
                    return Err(allowance::Wait(target["usageWait"].take()).into());
                }
                anyhow::bail!("{}", held.reason)
            }
            if recovery.is_object() && current.is_none() {
                let available = provider_host::subscription_offers(self.profile(), at);
                let mode = codex::Execution::from_attempt(&j.attempt);
                let available = provider_host::native::bind(&available, mode.selector()?);
                ensure!(
                    providers::recovery::verified(&tx.0, recovery, None, &available, at)?,
                    "Current account coverage could not be confirmed."
                );
            }
            if let Some(job) = current {
                let lane = s(&j.attempt, "providerLane");
                if j.task["researchReceipt"].is_object() {
                    ensure!(lane=="local-gguf","Offline continuation route changed.");
                    let run=tx.get("runs",s(&j.run,"id"))?;
                    let task=tx.get("tasks",s(&j.task,"id"))?;
                    plan::provider::research::verified(tx,&run,&task,2)?;
                }
                if direct::selected(j) {
                    let quote = crate::direct_api::quote(self.profile(), lane)?;
                    return direct::recheck(tx, j, &job, &quote);
                }
                let mut available = provider_host::offers(self.profile(), &job.project, now());
                if lane != "local-gguf" {
                    let mode = codex::Execution::from_attempt(&j.attempt);
                    let selector = mode.selector()?;
                    ensure!(j.attempt["model"] == codex::MODEL && if lane == "native" {
                        selector == crate::settings::worker_selector(&j.run, &j.task, &j.settings)
                    } else {
                        providers::astra_effort(lane) == Some(selector)
                    }, "Worker model or mode changed during preparation.");
                    available = provider_host::native::bind(&available, selector);
                }
                providers::recheck_free(&tx.0, &job, lane, &available, now())?;
                if recovery.is_object() {
                    ensure!(recovery["verifiedLane"] == lane, "The recovered provider changed.");
                    let mut proof = recovery.clone();
                    proof["lane"] = json!(lane);
                    ensure!(
                        providers::recovery::verified(&tx.0, &proof, Some(&job), &available, now())?,
                        "The recovered allowance is no longer confirmed."
                    );
                }
            }
            Ok(())
        })
        .map_err(|e| {
            if e.is::<allowance::Wait>() {
                e
            } else {
                hold(e)
            }
        })
    }
    pub(super) fn perform(&self, j: &Job) -> Result<Value> {
        if !uses_model(j) {
            return self.perform_selected(j);
        }
        if j.task["apiCheckpoint"].is_string() && !j.task["apiContinuation"].is_object() {
            return Err(hold("Inspect the retained edit and apply a single signed-in Astra effort before continuing."));
        }
        if j.task["researchReceipt"].is_object() {
            self.write(|tx| plan::provider::research::verified(tx,&j.run,&j.task,2)).map_err(hold)?;
        }
        let spec = self
            .write(|tx| {
                j.check(tx)?;
                let Some(q) = request(&tx.0, j)? else {
                    return Ok(None);
                };
                let order = providers::order(&tx.0, &q)?;
                Ok(Some((q, order)))
            })
            .map_err(hold)?;
        let Some((job, order)) = spec else {
            if yes(&j.attempt, "localDuringHold") {
                return Err(hold("Local provider unavailable."));
            }
            return self.perform_selected(j);
        };
        if !yes(&j.attempt, "localDuringHold") && order
            .iter()
            .any(|x| x == "native" || providers::astra_effort(x).is_some())
        {
            provider_host::refresh(self.profile(), false).map_err(hold)?;
        }
        let evidence = provider_host::offers(self.profile(), &job.project, now());
        self.route(j, &job, &evidence, |selected| {
            self.perform_selected(selected)
        })
    }

    pub(super) fn route(
        &self,
        j: &Job,
        job: &providers::Job,
        evidence: &[providers::Evidence],
        dispatch: impl Fn(&Job) -> Result<Value>,
    ) -> Result<Value> {
        // Apply the lease restriction here, where all paths into reservation
        // converge. A stale cached subscription offer cannot override it.
        let mut offline;
        let mut fallback = false;
        let job = if yes(&j.attempt,"localDuringHold") {
            let reset = j.attempt["localHoldReset"].as_i64();
            fallback = self.write(|tx| {
                j.check(tx)?;
                ensure!(text_capable(j) && providers::recovery::local_route(&tx.0,job,reset.is_some())?,
                    "The offline route changed. Review this worker's order.");
                Ok(!providers::recovery::local_first(&tx.0,job)?)
            }).map_err(hold)?;
            if fallback && !evidence.iter().any(|e|e.lane=="local-gguf") {
                let mut target = j.task.clone();
                self.write(|tx| allowance::native(tx,&mut target,reset,now()))?;
                target["usageWait"]["reason"] = json!("No approved offline model is available. Waiting for a verified subscription reset.");
                return Err(allowance::Wait(target["usageWait"].take()).into());
            }
            offline=job.clone();
            offline.order=Some(vec!["local-gguf".into()]);
            &offline
        } else { job };
        let mode = codex::Execution::from_attempt(&j.attempt);
        let mut scoped = provider_host::native::bind(evidence, mode.selector().map_err(hold)?);
        providers::direct::bind_scope(&mut scoped, &j.run, &j.task);
        if !direct::eligible(j) && plan::role(&j.task) != "implementer" {
            scoped.retain(|e| e.direct.is_none());
        }
        let evidence = scoped.as_slice();
        // A reset proves coverage for one specific route. A concurrent worker
        // completing on a different fallback must not redirect this lease.
        let recovery = &j.attempt["usageRecovery"];
        let mut pinned;
        let job = if recovery.is_object() {
            let lane = s(recovery, "verifiedLane");
            pinned = job.clone();
            pinned.order = Some(vec![lane.into()]);
            &pinned
        } else {
            job
        };
        loop {
            let selection=self.write(|tx|{
                j.check(tx)?;
                let at = now();
                if recovery.is_object() {
                    let lane = s(recovery, "verifiedLane");
                    let original = request(&tx.0, j)?.context("The recovery policy changed.")?;
                    ensure!(!yes(&j.attempt, "localDuringHold")
                        && n(recovery, "verifiedUntil") > at
                        && n(recovery, "checkedAt") <= at
                        && providers::order(&tx.0, &original)?.iter().any(|id| id == lane)
                        && (!yes(recovery, "routed") || recovery["lane"] == lane),
                        "Recovery proof expired or the verified route changed.");
                    // Verify before reserving, within the same transaction.
                    // Including our own new reservation would count it twice.
                    let mut proof = recovery.clone();
                    proof["lane"] = json!(lane);
                    if recovery["kind"] == "credits"
                        && !providers::recovery::verified(&tx.0, &proof, Some(&original), evidence, at)?
                    {
                        return Ok(Err("Coverage changed since the recovery check.".to_owned()));
                    }
                }
                match providers::reserve(&tx.0,job,evidence,at)? {
                    Decision::Disabled=>Ok(Err("Routing was disabled during dispatch.".to_owned())),
                    Decision::Paused(reason)=>Ok(Err(reason)),
                    Decision::Reserved{ticket,lane,ceiling_micros}=>{
                        if recovery.is_object() && recovery["kind"] != "credits" {
                            // Let a new exhaustion record its next reset and
                            // enter the normal wait path before checking success.
                            let mut proof = recovery.clone();
                            proof["lane"] = json!(lane);
                            ensure!(providers::recovery::verified(&tx.0, &proof, Some(job), evidence, at)?,
                                "Coverage changed since the recovery check.");
                        }
                        let quote = evidence.iter().find(|e| e.lane == lane).and_then(|e| e.direct.as_ref());
                        ensure!(quote.map_or(0, |q| q.ceiling_micros)==ceiling_micros,
                            "No approved reservation for this adapter.");
                        ensure!(!yes(&j.attempt,"localDuringHold") || lane=="local-gguf","Subscription is on hold.");
                        let previous:Option<(String,String)>=tx.0.query_row(
                            "SELECT lane,coalesce(reason,status) FROM provider_attempts WHERE request=?1 AND ticket<>?2 ORDER BY seq DESC LIMIT 1",
                            params![job.id,ticket],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
                        let why=previous.map(|(id,r)|format!("After {id} · {r}")).unwrap_or_else(||if fallback {
                            "Confirmed Astra allowance limit · approved offline fallback".into()
                        } else if recovery.is_object() {
                            "Fresh coverage verified for this worker’s held route".into()
                        } else { "First eligible choice".into() });
                        Ok(Ok((ticket,select(tx,j,&lane,&why,quote)?)))
                    }
                }
            }).map_err(hold)?;
            let (ticket, selected) = match selection {
                Ok(ready) => ready,
                Err(reason) => {
                    if !j.run["hubSession"].is_string()
                        && !j.task["worktree"].is_object()
                        && let Some(mut wait) = self.write(|tx| {
                            providers::recovery::wait_for(&tx.0, &job.id, evidence, now())
                        })?
                    {
                        wait["routed"] = json!(true);
                        wait["capability"] = json!(job.capabilities.first());
                        return Err(allowance::Wait(wait).into());
                    }
                    return Err(hold(reason));
                }
            };
            let result = dispatch(&selected);
            let paid = direct::selected(&selected);
            // Only retry a missing selector if the persisted attempt also
            // confirms no provider work has begun.
            let (retry, wait) = self
                .write(|tx| {
                    let a = tx.get("attempts", &job.id)?;
                    let u = result.as_ref().ok().and_then(|r| r.get("usage")).unwrap_or(&a["usage"]);
                    let usage = Usage {
                        cost_micros: if paid && a["directSent"].is_i64() {
                            result.as_ref().ok().and_then(|r| r["directChargeMicros"].as_i64())
                        } else { Some(0) },
                        input_tokens: u["input_tokens"].as_i64(),
                        output_tokens: u["output_tokens"].as_i64(),
                    };
                    let mut wait = None;
                    let state = match &result {
                        Ok(_) => Outcome::Success,
                        Err(_) if j.check(tx).is_err() => Outcome::Cancelled,
                        Err(err) if paid && err.is::<crate::direct_api::TransportFailure>() => Outcome::Network,
                        Err(err) if paid => err.downcast_ref::<crate::direct_api::Refusal>()
                            .copied().map(Outcome::Refused).unwrap_or(Outcome::Failed),
                        Err(err) if !paid && err.is::<providers::ConfirmedLimit>()
                            && before_model_start(&a)
                            && j.task["worktree"].is_null() && j.run["hubSession"].is_null() => {
                            let reset = err.downcast_ref::<providers::ConfirmedLimit>().unwrap().0;
                            let mut task = j.task.clone();
                            allowance::native(tx, &mut task, Some(reset), now())?;
                            allowance::bind_selected(&mut task, &a);
                            wait = Some(allowance::Wait(task["usageWait"].take()));
                            Outcome::Exhausted { reset_at: Some(reset) }
                        }
                        Err(err)
                            if !paid && err.is::<codex::MissingModel>()
                                && before_model_start(&a)
                                && !yes(&j.run, "editing") =>
                        {
                            Outcome::Unavailable
                        }
                        _ => Outcome::Failed,
                    };
                    Ok((providers::settle(&tx.0, &ticket, state, &usage, now())?, wait))
                })
                .map_err(hold)?;
            // The worker has already accepted a specific route. Keep it
            // pinned even if settlement reports another eligible choice.
            if let Some(wait) = wait {
                return Err(wait.into());
            }
            if !retry {
                if paid {
                    return result.map_err(hold);
                }
                return result;
            }
        }
    }

    pub(super) fn local_turn(&self, j: &Job, turn: &Turn) -> Result<Value> {
        ensure!(
            !turn.writable && turn.images.is_empty() && turn.resume.is_none(),
            "Local models accept fresh text only."
        );
        let stop = std::sync::atomic::AtomicBool::new(false);
        let text = thread::scope(|scope| -> Result<String> {
            let worker = scope.spawn(|| {
                crate::local_model::text(
                    self.profile(),
                    s(&j.project, "id"),
                    true,
                    &turn.text,
                    &stop,
                )
            });
            while !worker.is_finished() {
                if let Err(err) = self.progress(j, Progress::Poll) {
                    stop.store(true, Ordering::Release);
                    return Err(err);
                }
                thread::sleep(std::time::Duration::from_millis(250));
            }
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("Local worker interrupted."))?
        })?;
        Ok(json!({"text":text,"usageStatus":"unknown"}))
    }
}
use rusqlite::OptionalExtension;
