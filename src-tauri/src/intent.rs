use crate::{secrets, store::*};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct SideQuestion {
    #[serde(rename = "draftStamp", skip_serializing_if = "Option::is_none")]
    pub draft_stamp: Option<i64>,
    pub chat: String,
    pub run: String,
    pub revision: i64,
    pub expected: i64,
    pub task: Option<String>,
    pub message: Option<String>,
    pub attempt: Option<String>,
    pub evidence: Option<String>,
    pub text: String,
    pub model: bool,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Recipient {
    pub id: String,
    pub revision: i64,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    pub project: String,
    pub chat: String,
    pub branch: String,
    pub expected: i64,
    pub action: Action,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Action {
    AskSide {
        question: SideQuestion,
    },
    RenameSide {
        chat: String,
        expected: i64,
        name_version: i64,
        title: String,
    },
    Send {
        text: String,
        #[serde(default)]
        options: Options,
        #[serde(default)]
        attachments: Vec<Value>,
    },
    Draft {
        text: String,
        attachments: Vec<Value>,
        selection: [usize; 2],
        stamp: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        options: Option<Box<Options>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        permission: Option<i64>,
    },
    Archive {
        archived: bool,
    },
    ClearInactive,
    AddProject {
        root: String,
    },
    Link {
        target: String,
        enabled: bool,
    },
    Group {
        name: String,
    },
    Publication {
        change: crate::publication::Change,
    },
    Goal {
        change: crate::background::goals::GoalChange,
    },
    Board {
        change: crate::board::Change,
    },
    BoardWorker {
        change: crate::board::worker::Change,
    },
    BoardRevisions {
        change: crate::board::revision::Batch,
    },
    Decision {
        change: crate::decisions::Change,
    },
    SetMode {
        task: String,
        revision: i64,
        mode: crate::execution::Mode,
    },
    SetProvider {
        task: String,
        revision: i64,
        provider: crate::providers::Selection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checkpoint: Option<String>,
    },
    Command {
        name: String,
        template: String,
        workspace: bool,
        remove: bool,
    },
    Configure {
        target: String,
        key: String,
        value: Value,
        version: i64,
    },
    Memory {
        #[serde(flatten)]
        change: crate::context::MemoryEdit,
    },
    Pin {
        message: String,
    },
    Fork {
        message: String,
        include: bool,
    },
    Rewind {
        message: String,
        include: bool,
    },
    ReplayMessage {
        message: String,
        edit: bool,
        restore: bool,
    },
    Revert {
        run: String,
        path: String,
        hunk: Option<usize>,
        digest: String,
    },
    Comment {
        path: String,
        line: u32,
        revision: String,
        text: String,
        task: String,
    },
    Broadcast {
        run: String,
        revision: i64,
        permission: i64,
        access: String,
        members: Vec<Recipient>,
        text: String,
    },
    Control {
        run: String,
        task: Option<String>,
        command: String,
    },
    ResumeRoutes {
        run: String,
        reviews: Vec<crate::plan::provider::review::Receipt>,
    },
    Feedback {
        run: String,
        revision: i64,
        verdict: String,
        text: String,
        #[serde(default)]
        paths: Vec<String>,
    },
}
#[derive(Default, Clone, Serialize, Deserialize, Debug)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Options {
    pub mode: String,
    pub strategy: crate::strategy::Strategy,
    pub strategy_slots: usize,
    pub count: usize,
    pub priority: String,
    pub access: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission: Option<i64>,
    pub effort: String,
    pub astra: crate::execution::Mode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<crate::plan::dependency::Prerequisite>,
    pub worker_modes: std::collections::BTreeMap<String, crate::execution::Mode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<crate::providers::Selection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hub: Option<crate::hub::Link>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub text_research: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub roblox_team: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub review_routes: bool,
    pub assignments: Vec<crate::plan::Assignment>,
    pub route: String,
    pub target: String,
    pub paths: Vec<String>,
    pub checks: Vec<String>,
}
impl Options {
    // Worker targeting survives a restart, but is revalidated on send.
    // A draft never grants permission to steer a worker.
    fn draft_choices(&self, project: &Value, permission: Option<i64>) -> Result<Value> {
        crate::plan::validate_options(self)?;
        ensure!(
            self.hub.is_none() && self.after.is_none() && !self.roblox_team
                && self.assignments.is_empty()
                && self.paths.is_empty()
                && self.checks.is_empty(),
            "Draft settings can only contain composer choices."
        );
        let write = self.access == "write"
            && yes(project, "trusted")
            && permission.is_some()
            && project["permission"].as_i64() == permission;
        let mut saved = json!({
            "mode":if self.mode.is_empty() {"auto"} else {&self.mode},
            "count":if self.count<2 {3} else {self.count},
            "access":if write {"write"} else {"read"},
            "priority":if self.priority.is_empty() {"normal"} else {&self.priority},
            "route":if self.route.is_empty() {"auto"} else {&self.route},
            "effort":if self.effort.is_empty() {"medium"} else {&self.effort},
            "astra":self.astra,"workerModes":self.worker_modes,
            "strategy":self.strategy, "strategySlots":self.strategy_slots
        });
        if !self.target.is_empty() {
            saved["target"] = json!(self.target);
            saved["route"] = json!("steer");
        }
        // A stale choice must not prevent saving the user's draft. Dispatch
        // rechecks its revision and the current policy before any work starts.
        if let Some(provider) = &self.provider {
            saved["provider"] = json!(provider);
        }
        Ok(saved)
    }
}

pub fn active(status: &str) -> bool {
    matches!(
        status,
        "queued"
            | "working"
            | "pausing"
            | "verifying"
            | "redirecting"
            | "stopping"
            | "paused"
            | "interrupted"
    )
}

pub fn handle(tx: &Tx, req: &Request, profile: &std::path::Path, consent: bool) -> Result<Value> {
    handle_local(tx,req,profile,consent,None)
}
pub(crate) fn handle_local(tx:&Tx,req:&Request,profile:&std::path::Path,consent:bool,lookup:Option<&crate::connector::lookup::Answer>)->Result<Value>{
    for key in [&req.id, &req.project, &req.chat, &req.branch] {
        valid_id(key)?;
    }
    let project = tx.get("projects", &req.project)?;
    let existing = tx.find("chats", &req.chat)?;
    let mut chat=existing.clone().unwrap_or_else(||json!({"id":req.chat,"project":req.project,"branch":req.branch,"title":"New chat","revision":0,"archived":false,"at":now()}));
    ensure!(
        chat["project"] == req.project && chat["branch"] == req.branch,
        "Conversation belongs to a different project or branch."
    );
    ensure!(
        n(&chat, "revision") == req.expected,
        "Conversation changed. Review the latest messages and retry."
    );
    if let Some(draft) = tx.find("drafts", &req.chat)? {
        ensure!(
            draft["project"] == req.project && draft["branch"] == req.branch,
            "Draft scope mismatch"
        );
    }
    let mut receipt =
        json!({"operation":id(),"chat":req.chat,"branch":req.branch,"revision":req.expected});
    if chat["side"].is_object() || req.branch == format!("side-{}", req.chat) {
        ensure!(
            matches!(&req.action, Action::Control{command, ..} if command=="cancel")
                || matches!(&req.action, Action::Archive { .. })
                || matches!(&req.action,Action::Draft{attachments,options,..} if attachments.is_empty()&&options.is_none()),
            "Side chats only support questions and stopping their own replies."
        );
    }
    match &req.action {
        Action::RenameSide {
            chat: child,
            expected,
            name_version,
            title,
        } => {
            crate::side::rename(tx, req, &project, child, *expected, *name_version, title)?;
        }
        Action::AskSide { question } => {
            receipt["side"] = crate::side::ask(tx, req, &project, &chat, question)?;
        }
        Action::Publication { change } => {
            receipt["release"] = crate::publication::apply(tx, &req.project, change, consent)?
        }
        Action::Goal { change } => {
            receipt["goal"] = crate::background::goals::save(tx, &req.project, change, consent)?
        }
        Action::Board { change } => {
            receipt["board"] = crate::board::save(tx, &req.project, &req.chat, change)?
        }
        Action::BoardWorker { change } => {
            crate::board::worker::apply(tx, &project, &chat, change)?
        }
        Action::BoardRevisions { change } => {
            ensure!(consent, "Confirm the selected revision branches on the desktop.");
            receipt["board"] = crate::board::revision::queue(tx, &project, &chat, change, profile)?;
        }
        Action::Decision { change } => {
            receipt["decision"] = crate::decisions::save(tx, &req.project, &req.chat, change)?
        }
        Action::SetMode {
            task,
            revision,
            mode,
        } => crate::execution::set_mode(tx, &project, &chat, task, *revision, *mode)?,
        Action::SetProvider {
            task,
            revision,
            provider,
            checkpoint,
        } => match checkpoint {
            Some(source) => crate::plan::provider::research::approve(tx, &project, &chat, task, *revision, provider, source)?,
            None => crate::plan::provider::set(tx, &project, &chat, task, *revision, provider)?,
        },
        Action::Command {
            name,
            template,
            workspace,
            remove,
        } => crate::commands::save(tx, &req.project, name, template, *workspace, *remove)?,
        Action::Configure {
            target,
            key,
            value,
            version,
        } => {
            receipt["configuration"] =
                crate::settings::save(tx, req, target, key, value, *version, consent)?
        }
        Action::Memory { change } => {
            receipt["memory"] =
                crate::context::edit(tx, &req.project, &req.chat, &req.branch, change, consent)?
        }
        Action::AddProject { root } => {
            receipt["project"] = crate::projects::add(tx, root, profile)?
        }
        Action::Link { target, enabled } => {
            crate::projects::link(tx, &req.project, target, *enabled)?
        }
        Action::Group { name } => {
            let mut p = project.clone();
            ensure!(name.len() < 100, "Keep group names under 100 characters");
            p["group"] = json!(name.trim());
            tx.put("projects", &p)?;
        }
        Action::Send {
            text,
            options,
            attachments,
        } => {
            ensure!(!yes(&chat, "archived"), "Restore this chat first.");
            if crate::connector::lookup::record(tx,req,&project,&mut chat,&mut receipt,lookup)? {
                return Ok(receipt);
            }
            let policy = crate::policy::Policy::load(tx, &project, None)?;
            policy.require(crate::policy::Operation::Read, false)?;
            crate::plan::validate_options(options)?;
            ensure!(
                !crate::plan::plugin_setup::management_request(text),
                "Review plugin setup in the main chat. No request was sent to a provider."
            );
            if options.roblox_team {
                ensure!(!yes(&chat, "background") && text.trim() != "/compact",
                    "Use the Roblox team for a new main chat request.");
            }
            if options.access == "write" {
                ensure!(
                    options
                        .permission
                        .is_none_or(|revision| revision == n(&project, "permission")),
                    "Project permissions changed. Review the file access choice before sending."
                );
                policy.require(crate::policy::Operation::IsolatedEdit, false)?;
            }
            let checked = secrets::redact(text);
            ensure!(
                &checked == text,
                "Review possible private values before sending. Nothing was sent. Remove the value or replace it with a placeholder."
            );
            let text = checked;
            ensure!(
                !text.trim().is_empty() && text.len() <= 1_000_000,
                "Enter a message up to 1 MB."
            );
            ensure!(attachments.len() <= 32, "Attach up to 32 items at a time.");
            let attachments = attachments
                .iter()
                .map(|chip| crate::projects::resolve(tx, &req.project, chip, &text))
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                serde_json::to_vec(&attachments)?.len() <= 2_000_000,
                "Narrow the selected excerpts to 2 MB or less."
            );
            if existing.is_none() {
                ensure!(
                    !tx.list("chats")?.iter().any(|c| c["branch"] == req.branch),
                    "Choose a new conversation branch."
                );
                chat["title"] = json!(
                    text.lines()
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .take(72)
                        .collect::<String>()
                );
            }
            chat["revision"] = json!(req.expected + 1);
            chat["at"] = json!(now());
            tx.put("chats", &chat)?;
            ensure!(
                options.after.is_none()
                    || options.route == "queue" && options.target.is_empty() && text != "/compact",
                "Linked prerequisites apply to a new queued request. Clear the worker target first."
            );
            // Narrow authority before steering. A question must never inherit a
            // live editor's rights, or prepare a repository just to answer.
            let mut effective = crate::plan::routing::for_message(options, &text);
            if let Some(edit) = effective.hub.as_ref().and_then(|link|link.edit.as_ref()){
                ensure!(effective.access=="write" && effective.paths.is_empty() && attachments.is_empty()
                    && consent && edit.project==req.project,"Choose a fresh, explicitly approved Hub project edit.");
                crate::scheduler::validate_hub_edit(tx,&project,edit)?;
                effective.paths=edit.paths.clone();
            }
            let options = &effective;
            if options.review_routes {
                ensure!(options.access == "write" && options.route == "queue"
                    && options.target.is_empty() && options.hub.is_none() && text != "/compact",
                    "Route review needs a new local editing request. Check Work mode.");
            }
            if options.text_research {
                ensure!(text.len()<=4500 && options.access=="read" && options.route=="queue" && options.hub.is_none()
                    && options.target.is_empty() && options.after.is_none() && attachments.is_empty()
                    && text!="/compact", "Text research is only available for a new read-only swarm without attachments.");
            }
            if let Some(link) = &options.hub {
                ensure!(consent && options.mode=="solo" && (if link.edit.is_some(){ options.access=="write" } else { options.access=="read" && options.paths.is_empty() })
                    && options.route=="queue" && options.target.is_empty() && options.after.is_none()
                    && options.assignments.is_empty() && options.checks.is_empty()
                    && options.permission==project["permission"].as_i64() && text!="/compact",
                    "Hub assignments require one separately approved request in the claimed access mode.");
                link.require(profile)?;
                ensure!(!crate::hub::supervisor::in_use(profile,&link.work),"This assignment already has a worker.");
            }
            if let Some(answer) = crate::plugins::awareness::local_answer(
                tx, &project, &policy, options, &text, &attachments,
            )? {
                let time = now();
                for (role, body, at) in [("user", &text, time), ("assistant", &answer, time + 1)] {
                    tx.put("messages", &json!({
                        "id":id(), "project":req.project, "chat":req.chat, "branch":req.branch,
                        "revision":req.expected+1, "role":role, "text":body, "at":at,
                        "attachments":[], "local":true, "pluginStatus":true
                    }))?;
                }
                // An autosave may already contain the next draft.
                if let Some(draft) = tx.find("drafts", &req.chat)?
                    && draft["text"] == text && draft["attachments"].as_array().is_some_and(Vec::is_empty)
                {
                    tx.remove("drafts", &req.chat)?;
                }
                receipt["route"] = json!("local");
                receipt["revision"] = chat["revision"].clone();
                return Ok(receipt);
            }
            let steering = crate::plan::steer(tx, &chat, options, &text)?;
            ensure!(options.hub.is_none() || steering.is_none(), "Send a new Hub request.");
            let run = steering.clone().unwrap_or_else(id);
            let message = id();
            tx.put("messages",&json!({"id":message,"project":req.project,"chat":req.chat,"branch":req.branch,"revision":req.expected+1,"run":run,"role":"user","text":text,"at":now(),"attachments":attachments,"targets":if options.target.is_empty(){Value::Null}else{json!([options.target])}}))?;
            let objective = json!({"id":run,"message":message,"project":req.project,"chat":req.chat,"branch":req.branch,"objective":text,"options":options,"status":"queued","permission":project["permission"],"at":now(),"revision":1,"turn":req.expected+1,"reason":"Waiting for a worker","technical":"pending","user":"pending","writing":"none","publication":"none"});
            if steering.is_none() {
                crate::plan::enqueue(tx, &objective, options)?;
                if options.text_research {
                    ensure!(tx.get("runs",&run)?["mode"]=="swarm","Use a read-only swarm for text research.");
                }
                if options.hub.is_some() {
                    crate::scheduler::bind_hub(tx,&run)?;
                }
            } else {
                let mut active = tx.get("runs", &run)?;
                crate::projects::sessions::require(tx, &active)?;
                crate::projects::sessions::bind(tx, &mut active)?;
                tx.put("runs", &active)?;
                receipt["route"] = json!("steer");
            }
            tx.remove("drafts", &req.chat)?;
            receipt["run"] = json!(run);
            receipt["revision"] = chat["revision"].clone();
        }
        Action::Draft {
            text,
            attachments,
            selection,
            stamp,
            options,
            permission,
        } => {
            ensure!(
                text.len() <= 1_000_000 && attachments.len() <= 32,
                "Draft too large"
            );
            if tx
                .find("drafts", &req.chat)?
                .is_none_or(|d| n(&d, "stamp") < *stamp)
            {
                let settings = options
                    .as_deref()
                    .map(|v| v.draft_choices(&project, *permission))
                    .transpose()?;
                tx.put("drafts",&json!({"id":req.chat,"project":req.project,"chat":req.chat,"branch":req.branch,"text":secrets::redact(text),"attachments":attachments,"selection":selection,"stamp":stamp,"options":settings,"permission":project["permission"],"at":now()}))?;
            }
        }
        Action::Archive { archived } => {
            ensure!(existing.is_some(), "There is no saved chat to close.");
            if *archived {
                ensure!(
                    !protected(tx, &chat)?,
                    "Keep this chat open until work and drafts are resolved."
                );
            }
            chat["archived"] = json!(archived);
            tx.put("chats", &chat)?;
        }
        Action::ClearInactive => {
            for mut other in tx.scoped("chats", &req.project, None)? {
                if !protected(tx, &other)? && !yes(&other, "background") {
                    other["archived"] = json!(true);
                    tx.put("chats", &other)?;
                }
            }
        }
        Action::Pin { message } => {
            let mut item = tx.get("messages", message)?;
            ensure!(item["chat"] == req.chat, "Message is outside this chat");
            item["pinned"] = json!(!yes(&item, "pinned"));
            tx.put("messages", &item)?;
        }
        Action::Rewind { message, include } => {
            receipt = crate::history::rewind(tx, req, profile, message, *include)?
        }
        Action::Revert {
            run,
            path,
            hunk,
            digest,
        } => receipt = crate::history::revert(tx, req, profile, run, path, *hunk, digest)?,
        Action::Comment {
            path,
            line,
            revision,
            text,
            task,
        } => {
            receipt["comment"] =
                crate::history::comment(tx, req, path, *line, revision, text, task)?
        }
        Action::ReplayMessage {
            message,
            edit,
            restore,
        } => {
            receipt = crate::history::replay_message(tx, req, profile, message, *edit, *restore)?;
        }
        Action::Fork { message, include } => {
            let msgs = tx.scoped("messages", &req.project, Some(&req.chat))?;
            let end = msgs
                .iter()
                .position(|v| v["id"] == *message)
                .ok_or_else(|| anyhow::anyhow!("Unknown branch point"))?;
            let fork = id();
            let branch = id();
            chat["parent"] = chat["id"].clone();
            chat["background"] = json!(false);
            chat["id"] = json!(fork);
            chat["branch"] = json!(branch);
            chat["at"] = json!(now());
            chat["revision"] = json!(0);
            chat["archived"] = json!(false);
            // Keep the number at the visible edge even when the title is truncated.
            let origin = chat["sourceTitle"]
                .as_str()
                .unwrap_or_else(|| s(&chat, "title"))
                .to_owned();
            let taken = tx
                .scoped("chats", &req.project, None)?
                .into_iter()
                .map(|c| s(&c, "title").to_owned())
                .collect::<std::collections::HashSet<_>>();
            let mut number = 1;
            while taken.contains(&format!("Branch {number} · {origin}")) {
                number += 1;
            }
            chat["title"] = json!(format!("Branch {number} · {origin}"));
            chat["sourceTitle"] = json!(origin);
            tx.put("chats", &chat)?;
            for mut item in msgs.into_iter().take(end + usize::from(*include)) {
                item["source"] = item["id"].clone();
                item["id"] = json!(id());
                item["chat"] = json!(fork);
                item["branch"] = json!(branch);
                item["run"] = Value::Null;
                item["revision"] = json!(0);
                tx.put("messages", &item)?;
            }
            receipt["chat"] = json!(fork);
            receipt["branch"] = json!(branch);
            receipt["revision"] = json!(0);
        }
        Action::Feedback {
            run,
            revision,
            verdict,
            text,
            paths,
        } => {
            let mut r = tx.get("runs", run)?;
            ensure!(
                r["project"] == req.project
                    && r["chat"] == req.chat
                    && r["branch"] == req.branch
                    && r["revision"] == *revision,
                "This test belongs to another revision."
            );
            let regression = verdict == "regression";
            let approval = id();
            let mut recovery = Value::Null;
            let waiting = r["status"] == "ready_to_test" && r["user"] == "required";
            ensure!(
                r["technical"] == "verified"
                    && (waiting || regression && r["status"] == "completed"),
                "This revision is no longer eligible for feedback."
            );
            ensure!(
                r["permission"] == project["permission"] && r["commit"].is_string(),
                "Recheck project access and the tested commit."
            );
            let text = secrets::redact(text.trim());
            match verdict.as_str() {
                "accept" => {
                    r["user"] = json!("accepted");
                    r["status"] = json!("completed");
                    r["reason"] = json!("Technical checks passed. You accepted the result.");
                }
                "changes" | "regression" => {
                    ensure!(
                        !text.is_empty() && text.len() <= 10000,
                        "Describe the change you want."
                    );
                    let owners = crate::plan::for_run(tx, &r)?
                        .iter()
                        .filter(|t| t["role"] == "implementer")
                        .flat_map(crate::plan::paths)
                        .collect::<Vec<_>>();
                    ensure!(
                        paths.iter().all(|p| owners.contains(p)),
                        "Select only paths owned by this run."
                    );
                    let mut options: Options = serde_json::from_value(r["options"].clone())?;
                    options.paths = if paths.is_empty() {
                        owners
                    } else {
                        paths.clone()
                    };
                    options.access = "write".into();
                    options.route = "queue".into();
                    options.target.clear();
                    options.assignments.clear();
                    options.worker_modes.clear();
                    options.review_routes = false;
                    options.after = None;
                    let prompt = if regression {
                        recovery = crate::plan::regression::authorize(tx, &r, paths, &approval)?;
                        let prompt = format!(
                            "Reproduce and repair the reported regression in commit {}. Preserve unrelated work and keep the repair in the selected files. Original requirement: {}\nUser report: {text}",
                            s(&r, "commit"),
                            s(&r, "objective")
                        );
                        let files = crate::plan::paths(&recovery);
                        let checks: Vec<String> =
                            serde_json::from_value(recovery["checks"].clone())?;
                        options = Options {
                            access: "write".into(),
                            route: "queue".into(),
                            mode: "solo".into(),
                            count: 1,
                            paths: files.clone(),
                            checks: checks.clone(),
                            astra: crate::execution::Mode::Standard,
                            assignments: vec![crate::plan::Assignment {
                                objective: prompt.clone(),
                                paths: files,
                                checks,
                                after: vec![],
                                specialty: "Regression repair".into(),
                                outputs: vec![],
                            }],
                            ..Default::default()
                        };
                        prompt
                    } else {
                        format!(
                            "Revise the previously tested implementation from commit {}. Original requirement: {}\nUser feedback: {text}",
                            s(&r, "commit"),
                            s(&r, "objective")
                        )
                    };
                    ensure!(
                        tx.find("drafts", &req.chat)?
                            .is_none_or(|d| s(&d, "text").is_empty()
                                && d["attachments"].as_array().is_none_or(Vec::is_empty)),
                        "Keep the draft safe. Send or clear it before submitting feedback."
                    );
                    let mut next = req.clone();
                    next.action = Action::Send {
                        text: prompt,
                        options,
                        attachments: vec![],
                    };
                    receipt = handle(tx, &next, profile, false)?;
                    if regression {
                        let mut next = tx.get("runs", s(&receipt, "run"))?;
                        next["recovery"] = recovery.clone();
                        tx.put("runs", &next)?;
                    }
                    r["user"] = json!(if regression {
                        "repair_requested"
                    } else {
                        "changes_requested"
                    });
                    r["status"] = json!("reopened");
                    r["technical"] = json!("superseded");
                    r["followup"] = receipt["run"].clone();
                    r["reason"] = json!(if regression {
                        "Regression reported. Repair before considering a reviewed reversal."
                    } else {
                        "Reopened after a request for changes."
                    });
                    for kind in ["evidence", "reviews"] {
                        for mut e in tx
                            .scoped(kind, &req.project, Some(&req.chat))?
                            .into_iter()
                            .filter(|e| e["run"] == *run)
                        {
                            e["status"] = json!("stale");
                            e["reason"] = r["reason"].clone();
                            tx.put(kind, &e)?;
                        }
                    }
                }
                _ => anyhow::bail!("Choose accept, request changes or report a regression."),
            }
            tx.put("approvals",&json!({"id":approval,"project":req.project,"chat":req.chat,"run":run,"operation":if regression{"regression"}else{"playtest"},"scope":recovery,"paths":paths,"source":"user","status":r["user"],"at":now(),"revision":revision,"commit":r["commit"],"text":text}))?;
            tx.put("runs", &r)?;
            tx.audit(&r, "Result feedback", &text)?;
        }
        Action::Broadcast {
            run,
            revision,
            permission,
            access,
            members,
            text,
        } => {
            let r = tx.get("runs", run)?;
            ensure!(
                !yes(&chat, "archived")
                    && r["project"] == req.project
                    && r["chat"] == req.chat
                    && r["branch"] == req.branch
                    && r["revision"] == *revision
                    && matches!(s(&r, "status"), "queued" | "working" | "redirecting")
                    && !yes(&r, "background")
                    && !r["side"].is_object(),
                "This team changed. Review the current workers."
            );
            let editing = yes(&r, "editing") || r["options"]["access"] == "write";
            ensure!(
                project["permission"] == *permission
                    && r["permission"] == project["permission"]
                    && access == if editing { "write" } else { "read" },
                "Check current project and worker permissions."
            );
            ensure!(
                !text.trim().is_empty()
                    && text.len() <= 10000
                    && secrets::redact(text) == *text
                    && !text.contains("[redacted]")
                    && !text.trim_start().starts_with('/'),
                "Use a short message without commands or private values."
            );
            ensure!(
                !editing || !folder_request(text),
                "Review folder restrictions in a separate request."
            );
            let policy = crate::policy::Policy::load(tx, &project, None)?;
            policy.require(crate::policy::Operation::Read, false)?;
            if editing {
                policy.require(crate::policy::Operation::IsolatedEdit, false)?;
            }
            ensure!(
                (2..=32).contains(&members.len()),
                "Select between two and 32 workers."
            );
            let mut ids = std::collections::HashSet::new();
            for member in members {
                valid_id(&member.id)?;
                let t = tx.get("tasks", &member.id)?;
                ensure!(
                    ids.insert(member.id.clone())
                        && t["run"] == *run
                        && t["project"] == req.project
                        && t["chat"] == req.chat
                        && t["revision"] == member.revision
                        && !yes(&t, "committing")
                        && matches!(s(&t, "role"), "implementer" | "researcher")
                        && matches!(
                            s(&t, "status"),
                            "queued" | "working" | "redirecting" | "paused"
                        ),
                    "One or more workers changed. Check the selection before sending."
                );
                crate::plan::require_worker(tx, &project, &r, &t)?;
            }
            crate::projects::sessions::require(tx, &r)?;
            let options = Options {
                target: members[0].id.clone(),
                access: access.clone(),
                route: "steer".into(),
                ..Default::default()
            };
            let chosen = crate::plan::steer_selection(tx, &chat, &options, text, Some(&ids))?;
            ensure!(
                chosen.as_ref() == Some(run),
                "The assignment changed. Refresh the team."
            );
            let mut current = tx.get("runs", run)?;
            crate::projects::sessions::bind(tx, &mut current)?;
            tx.put("runs", &current)?;
            chat["revision"] = json!(req.expected + 1);
            chat["at"] = json!(now());
            tx.put("chats", &chat)?;
            tx.put("messages",&json!({"id":id(),"project":req.project,"chat":req.chat,"branch":req.branch,
                "revision":req.expected+1,"run":run,"role":"user","targets":ids,"text":text,"at":now(),"attachments":[]}))?;
            receipt["route"] = json!("steer");
            receipt["run"] = json!(run);
            receipt["revision"] = chat["revision"].clone();
        }

        Action::ResumeRoutes { run, reviews } => {
            crate::plan::provider::review::resume(tx, &project, &chat, run, reviews)?;
        }
        Action::Control { run, task, command } => {
            let mut r = tx.get("runs", run)?;
            ensure!(
                r["project"] == req.project && r["chat"] == req.chat && r["branch"] == req.branch,
                "Operation belongs to another chat"
            );
            if let Some(key) = crate::Harness::claim_reconciliation(
                tx,
                &project,
                &r,
                task.as_deref(),
                command,
                &req.id,
            )? {
                receipt["reconcileIntegration"] = json!(key);
            } else {
                crate::plan::control(tx, &project, &mut r, task.as_deref(), command)?;
            }
        }
    }
    Ok(receipt)
}
fn protected(tx: &Tx, chat: &Value) -> Result<bool> {
    let cid = s(chat, "id");
    if let Some(draft) = tx.find("drafts", cid)?
        && (!s(&draft, "text").is_empty()
            || draft["attachments"]
                .as_array()
                .is_some_and(|a| !a.is_empty()))
    {
        return Ok(true);
    }
    Ok(tx
        .scoped("runs", s(chat, "project"), Some(cid))?
        .iter()
        .any(|r| active(s(r, "status"))))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::Harness;
    #[test]
    fn feedback_is_revision_bound_and_never_approves_writing_or_release() -> Result<()> {
        for verdict in ["accept", "changes"] {
            let root = tempfile::tempdir()?;
            let h = Harness::open(root.path())?;
            let project = h.snapshot()?["projects"][0]["id"].clone();
            h.write(|tx|{
            let mut p=tx.get("projects",project.as_str().unwrap())?;
            p["personal"]=json!(false);p["trusted"]=json!(true);p["trustId"]=json!("user-grant");p["git"]=json!(true);
            tx.put("projects",&p)?;
            tx.put("approvals",&json!({"id":"user-grant","source":"desktop","status":"active","root":hash(s(&p,"root")),"folderId":p["folderId"],"operation":"trust","project":project}))?;
            tx.put("chats",&json!({"id":"q","project":project,"branch":"b","revision":1}))?;
            tx.put("runs",&json!({"id":"r","project":project,"chat":"q","branch":"b","revision":2,"permission":1,"commit":"fixture","user":"required","status":"ready_to_test","technical":"verified","writing":"provisional","publication":"none","options":{},"objective":"Fix grid"}))?;
            tx.put("tasks",&json!({"id":"t","role":"implementer","project":project,"chat":"q","run":"r","status":"completed","paths":["grid.gd","story.txt"]}))?;
            tx.put("evidence",&json!({"id":"e","project":project,"chat":"q","run":"r","status":"passed"}))
        })?;
            let feedback = |version: i64| {
                h.apply(serde_json::from_value(json!({"id":id(),"project":project,"chat":"q","branch":"b","expected":1,"action":{"kind":"feedback","run":"r","revision":version,"verdict":verdict,"text":"Make rows clearer","paths":["grid.gd"]}}))?)
            };
            assert!(feedback(1).is_err());
            feedback(2)?;
            assert!(feedback(2).is_err());
            let snap = h.snapshot()?;
            assert_eq!(snap["runs"][0]["writing"], "provisional");
            assert_eq!(snap["runs"][0]["publication"], "none");
            if verdict == "accept" {
                assert_eq!(snap["runs"][0]["user"], "accepted");
            } else {
                assert_eq!(snap["runs"][0]["status"], "reopened");
                assert_eq!(snap["evidence"][0]["status"], "stale");
                assert_eq!(snap["tasks"][1]["paths"], json!(["grid.gd"]));
            }
        }
        Ok(())
    }
}

pub(crate) fn folder_request(text: &str) -> bool {
    static RULE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?is)\b(?:only|strictly|exclusively|confine\w*|restrict\w*|work(?:ing)?\s+(?:in|under|inside|within)|do not (?:leave|write outside))\b.{0,140}?(?:\b(?:folder|directory)\b|[a-z]:[\\/])|(?:\b(?:folder|directory)\b|[a-z]:[\\/]).{0,80}?\b(?:only|exclusively)\b").unwrap()
    });
    RULE.is_match(text)
}
#[test]
fn folder_scope_matches_explicit_bounds() {
    assert!(folder_request(
        r"Work in the scratch folder C:\Samples\output and save the export there."
    ));
    assert!(folder_request("Work strictly inside this folder."));
    assert!(!folder_request(
        "Make a small matching icon and sound effect."
    ));
}
