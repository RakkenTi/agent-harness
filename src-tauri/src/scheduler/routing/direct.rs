//! Private briefs and separately approved scoped proposals. No history,
//! plugin context, command output or worker messages in API prompts.
use super::*;
use crate::direct_api::{self, Quote};
use crate::integration::{self, WorkerTree};

pub(in crate::scheduler) fn selected(j: &Job) -> bool {
    providers::direct::LANES.contains(&s(&j.attempt, "providerLane"))
}

pub(super) fn eligible(j: &Job) -> bool {
    if plan::role(&j.task) == "implementer" {
        return j.project["trusted"] == true
            && j.run["permission"] == j.project["permission"]
            && providers::direct::code_permission(&j.run, &j.task).is_some();
    }
    text_capable(j)
        && j.task["researchReceipt"].is_null()
        && matches!(plan::role(&j.task), "assistant" | "researcher")
        && !yes(&j.run, "editing")
        && !crate::background::limits::proactive(&j.run)
        && j.run["hubSession"].is_null()
        && j.run["options"]["hub"].is_null()
        && j.run["recovery"].is_null()
        && j.task["worktree"].is_null()
        && j.task["objective"] == j.run["objective"]
        && n(&j.run, "revision") == 1
}

pub(super) fn recheck(tx: &Tx, j: &Job, job: &providers::Job, q: &Quote) -> Result<()> {
    ensure!(
        eligible(j)
            && selected(j)
            && j.attempt["model"] == q.model
            && j.attempt["directReservation"] == q.ceiling_micros
            && j.attempt["directOutputLimit"] == q.max_output_tokens,
        "The assignment, API model or local reservation changed."
    );
    providers::direct::recheck(
        &tx.0,
        job,
        s(&j.attempt, "providerLane"),
        q,
        providers::direct::code_permission(&j.run, &j.task),
        now(),
    )
}

pub(in crate::scheduler) fn brief(tx: &Tx, j: &Job) -> Result<String> {
    let task = j.check(tx)?;
    let message = tx.get("messages", s(&j.run, "message"))?;
    ensure!(
        eligible(j)
            && plan::role(&j.task) != "implementer"
            && task["objective"] == j.run["objective"]
            && task["specialty"] == j.task["specialty"]
            && message["run"] == j.run["id"]
            && message["chat"] == j.run["chat"]
            && message["role"] == "user"
            && message["project"] == j.run["project"]
            && message["attachments"].as_array().is_some_and(Vec::is_empty)
            && message["text"] == j.run["objective"],
        "Only the original read-only text brief can be sent."
    );
    let focus = if task["role"] == "researcher" {
        format!(" Focus on {}.", s(&task, "specialty"))
    } else {
        String::new()
    };
    let prompt = format!(
        "Answer using only this brief.{focus} No files, tools, previous messages or live sources are available. State any assumptions.\n\n{}",
        s(&message, "text")
    );
    ensure!(
        prompt.len() <= 16384 && crate::secrets::redact(&prompt) == prompt,
        "Choose a shorter brief without sensitive values."
    );
    Ok(prompt)
}

/// This durable boundary precedes the only inference send. On interruption
/// it forces a manual billing review and preserves the whole reservation.
pub(in crate::scheduler) fn authorize(tx: &Tx, j: &Job, q: &Quote, prompt: &str) -> Result<()> {
    ensure!(brief(tx, j)? == prompt, "The approved brief changed.");
    record_send(tx, j, q, prompt)
}

fn record_send(tx: &Tx, j: &Job, q: &Quote, prompt: &str) -> Result<()> {
    let job = request(&tx.0, j)?.context("Direct routing is disabled.")?;
    recheck(tx, j, &job, q)?;
    let mut a = tx.get("attempts", &job.id)?;
    ensure!(
        a["directSent"].is_null()
            && a["status"] == "working"
            && a["providerLane"] == j.attempt["providerLane"]
            && a["model"] == q.model
            && a["directReservation"] == q.ceiling_micros,
        "This direct attempt changed or was already submitted."
    );
    a["directSent"] = json!(now());
    a["promptBytes"] = json!(prompt.len());
    tx.put("attempts", &a)
}

fn response(lane: &str, q: &Quote, answer: direct_api::Reply) -> Value {
    let usage = answer.usage();
    let mut result = json!({
        "text":answer.text,"runtimeModel":q.model,"directChargeMicros":answer.charge_micros,
        "usageStatus":if usage["cached_input_tokens"].is_i64() { "complete" } else { "partial" },
        "usage":usage
    });
    if lane == "openai-astra" {
        result["runtimeSelector"] = json!("medium");
    }
    result
}

pub(in crate::scheduler) fn edit_scope(
    j: &Job,
    tree: &WorkerTree,
) -> Result<direct_api::EditScope> {
    ensure!(
        eligible(j)
            && plan::role(&j.task) == "implementer"
            && selected(j)
            && tree.paths == plan::paths(&j.task),
        "Coding requires one approved assignment."
    );
    let mut objective = s(&j.task, "objective").to_owned();
    for criterion in j.task["criteria"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if criterion != s(&j.task, "objective") {
            objective.push_str("\nCheck · ");
            objective.push_str(criterion);
        }
    }
    direct_api::EditScope::capture(&tree.path, &tree.paths, &objective)
}

pub(in crate::scheduler) fn edit_guard(
    tx: &Tx,
    j: &Job,
    tree: &WorkerTree,
    q: &Quote,
    sending: Option<&str>,
) -> Result<()> {
    let current = j.check(tx)?;
    let run = tx.get("runs", s(&j.run, "id"))?;
    let job = request(&tx.0, j)?.context("Direct routing disabled.")?;
    let attempt = tx.get("attempts", &job.id)?;
    let message = tx.get("messages", s(&run, "message"))?;
    ensure!(
        message["run"] == run["id"]
            && message["chat"] == run["chat"]
            && message["role"] == "user"
            && message["project"] == run["project"]
            && message["text"] == run["objective"]
            && run["objective"] == j.run["objective"]
            && message["attachments"].as_array().is_some_and(Vec::is_empty)
            && [&message, &run, &current, &current["request"], &attempt]
                .into_iter()
                .all(providers::direct::unlinked)
            && attempt["directEdit"] == true
            && attempt["status"] == "working"
            && current["worktree"] == json!(tree)
            && tree.paths == plan::paths(&current)
            && current["tree"] == json!(tree.path)
            && current["objective"] == j.task["objective"]
            && current["criteria"] == j.task["criteria"]
            && run["revision"] == j.run["revision"]
            && run["permission"] == j.project["permission"]
            && run["base"]["sha"] == tree.base.sha
            && crate::storage::known_workspace(tx, tx.1, &job.project, &tree.path)?,
        "The assigned file, project or worker changed. Inspect the isolated checkout."
    );
    match sending {
        Some(prompt) => record_send(tx, j, q, prompt),
        None => {
            ensure!(
                attempt["directSent"].is_i64()
                    && attempt["providerLane"] == j.attempt["providerLane"],
                "No authorized proposal is pending."
            );
            recheck(tx, j, &job, q)
        }
    }
}

fn same_files(mut observed: Vec<String>, expected: &[String]) -> bool {
    let mut sorted = expected.to_vec();
    observed.sort_unstable();
    sorted.sort_unstable();
    observed == sorted
}

impl Harness {
    pub(in crate::scheduler) fn direct_edit(&self, j: &Job) -> Result<Value> {
        let lane = s(&j.attempt, "providerLane");
        let project = s(&j.project, "id");
        let _tools = self.tool_scope(project, Some(&j.task), &["git"])?;
        let q = direct_api::quote(self.profile(), lane)?;
        self.check_destination(j)?;
        let mut tree = self.worktree(j)?;
        let scope = edit_scope(j, &tree)?;
        let check = |sending| {
            self.progress(j, Progress::Poll)?;
            integration::resume(&tree, &tree.base.repo, &plan::paths(&j.task))?;
            let current = integration::baseline(&tree.base.repo)?;
            ensure!(
                current.sha == tree.base.sha
                    && current.branch == tree.base.branch
                    && current.instructions == tree.base.instructions
                    && !current
                        .dirty
                        .iter()
                        .any(|p| tree.paths.iter().any(|path| integration::overlap(p, path)))
                    && integration::changes(&tree.path)?.is_empty(),
                "Project or isolated checkout changed. Review the retained work."
            );
            self.check_destination(j)?;
            self.write(|tx| {
                ensure!(
                    !self.0.stopping.load(Ordering::Acquire),
                    "Supervisor stopping."
                );
                edit_guard(tx, j, &tree, &q, sending)
            })
        };
        let req = direct_api::Text {
            lane,
            model: &q.model,
            prompt: &scope.prompt,
            private: true,
            max_output_tokens: q.max_output_tokens,
            max_micros: q.ceiling_micros,
        };
        let reply = direct_api::checked_edit(
            self.profile(),
            project,
            req,
            &scope,
            || check(Some(&scope.prompt)),
            || check(None),
            |usage| {
                self.write(|tx| {
                    let mut attempt = tx.get("attempts", s(&j.attempt, "id"))?;
                    ensure!(
                        attempt["directSent"].is_i64()
                            && attempt["providerLane"] == lane
                            && attempt["model"] == q.model,
                        "Unrecognized proposal receipt."
                    );
                    codex::usage::record(&mut attempt, &usage, false);
                    tx.put("attempts", &attempt)
                })
            },
        )?;
        drop(scope);
        let mut result = response(lane, &q, reply);
        self.write(|tx| edit_guard(tx, j, &tree, &q, None))?;
        ensure!(
            same_files(integration::changes(&tree.path)?, &tree.paths),
            "Unexpected files changed in the isolated checkout."
        );
        let patch = integration::collect(&mut tree)?;
        ensure!(
            same_files(patch.touched.clone(), &tree.paths),
            "Review the retained staged files."
        );
        result["patch"] = json!(patch);
        Ok(result)
    }

    pub(in crate::scheduler) fn direct_turn(&self, j: &Job) -> Result<Value> {
        self.progress(j, Progress::Poll)?;
        let lane = s(&j.attempt, "providerLane");
        let project = s(&j.project, "id");
        let _scope = self.tool_scope(project, Some(&j.task), &[])?;
        let q = direct_api::quote(self.profile(), lane)?;
        let prompt = self.write(|tx| brief(tx, j))?;
        self.check_destination(j)?;
        let req = direct_api::Text {
            lane,
            model: &q.model,
            prompt: &prompt,
            private: true,
            max_output_tokens: q.max_output_tokens,
            max_micros: q.ceiling_micros,
        };
        let answer = direct_api::checked_text(self.profile(), project, req, || {
            self.progress(j, Progress::Poll)?;
            self.check_destination(j)?;
            self.write(|tx| {
                ensure!(
                    !self.0.stopping.load(Ordering::Acquire),
                    "Supervisor stopping."
                );
                authorize(tx, j, &q, &prompt)
            })
        })?;
        Ok(response(lane, &q, answer))
    }
}
