//! Conversational reads run only from a visible desktop window. The bridge
//! runs outside SQLite. Its result is bound to the current conversation and
//! authorization again in the final message transaction.
use super::*;
use crate::Request;
mod grant;
mod output;
mod question;
#[cfg(test)]
mod tests;
pub(crate) use grant::clear;
use question::Query;

pub(crate) fn recognizes(text: &str) -> bool {
    question::parse(text, &crate::extensions::metadata()).is_some()
}

fn ensure_visible(h: &Harness, visible: &dyn Fn() -> bool) -> Result<()> {
    ensure!(
        visible() && !h.0.stopping.load(Ordering::Acquire),
        "Use the visible main desktop window for Connector access."
    );
    Ok(())
}

pub(crate) fn task_access(
    h: &Harness,
    project: &str,
    permission: i64,
    enabled: bool,
    visible: &dyn Fn() -> bool,
) -> Result<Value> {
    grant::change(
        h,
        project,
        permission,
        enabled,
        visible,
        &crate::roblox::confirm,
    )
}

#[cfg(test)]
pub(crate) fn review_task_access(
    h: &Harness,
    project: &str,
    permission: i64,
    approve: &dyn Fn(&str, &str) -> Result<()>,
) -> Result<Value> {
    grant::change(h, project, permission, true, &|| true, approve)
}

pub(crate) fn task_only(tx: &Tx, p: &Value) -> bool {
    grant::eligible(tx, p).is_ok() && grant::limited(tx, p).is_ok()
}

struct Authority {
    project: Value,
    identity: String,
    stamp: String,
}

fn authorize(tx: &Tx, p: &Value, query: Query) -> Result<Authority> {
    grant::eligible(tx, p)?;
    let identity = if yes(p, "connector") {
        available(tx, p, n(p, "permission"), Operation::ConnectorRead)?;
        s(p, "connectorIdentity").to_owned()
    } else {
        ensure!(
            query.tasks(),
            "Task-list permission does not cover this area."
        );
        grant::limited(tx, p)?
    };
    let stamp = hash(
        json!([
            connection(p)?,
            p["folderId"],
            p["trustId"],
            p["preferencesRevision"],
            p["extensionDigest"],
            p["connectorTaskGrant"],
            tx.get("settings", "global")?["preferencesRevision"],
            identity
        ])
        .to_string(),
    );
    Ok(Authority {
        project: p.clone(),
        identity,
        stamp,
    })
}

impl Authority {
    fn bridge(&self) -> Result<Bridge> {
        let bridge = if yes(&self.project, "connector") {
            Bridge::active(&self.project)?
        } else {
            Bridge::locate(&self.project)?
        };
        ensure!(
            bridge.identity == self.identity,
            "Approved connector installation changed."
        );
        Ok(bridge)
    }
}

pub(crate) struct Answer {
    request: String,
    stamp: String,
    text: String,
    blocked: &'static str,
}

impl Answer {
    fn blocked(kind: &'static str) -> Self {
        let reason = match kind {
            "authentication" => {
                "Check the account configured for this connector. Its sign-in or authorization is missing or expired."
            }
            "permission" => {
                "Review project trust, plugin switches and Connector permissions. Task-list access does not enable sync or other sources."
            }
            "connection" => {
                "The reviewed bridge could not reach its source. Check the connection and retry."
            }
            "unavailable" => {
                "This source or reviewed bridge is unavailable. Check the adapter and the matching project."
            }
            _ => {
                "The connector could not confirm a current list for this project. Review the source and retry."
            }
        };
        Self {
            request: String::new(),
            stamp: String::new(),
            text: format!("Blocked · {reason}"),
            blocked: kind,
        }
    }
    fn current(&self, tx: &Tx, req: &Request, p: &Value, query: Query) -> bool {
        !self.blocked.is_empty()
            || (self.request == req.id
                && authorize(tx, p, query).is_ok_and(|v| v.stamp == self.stamp))
    }
}

fn conversation(tx: &Tx, req: &Request) -> Result<()> {
    for key in [&req.id, &req.project, &req.chat, &req.branch] {
        valid_id(key)?;
    }
    ensure!(
        req.branch != format!("side-{}", req.chat),
        "Use a main chat for this lookup."
    );
    if let Some(chat) = tx.find("chats", &req.chat)? {
        ensure!(
            chat["project"] == req.project
                && chat["branch"] == req.branch
                && n(&chat, "revision") == req.expected
                && !yes(&chat, "archived")
                && !yes(&chat, "background")
                && !chat["side"].is_object(),
            "Conversation changed. Review and retry."
        );
    } else {
        ensure!(
            req.expected == 0 && !tx.list("chats")?.iter().any(|c| c["branch"] == req.branch),
            "Choose a new conversation branch."
        );
    }
    if let Some(draft) = tx.find("drafts", &req.chat)? {
        ensure!(
            draft["project"] == req.project && draft["branch"] == req.branch,
            "Draft scope changed."
        );
    }
    Ok(())
}

fn fetch(req: &Request, authority: &Authority, query: Query, source: &dyn Source) -> Answer {
    let Some(read) = query.read() else {
        return Answer::blocked("unavailable");
    };
    let Ok(host) = crate::extensions::connector() else {
        return Answer::blocked("unavailable");
    };
    let response = match source.read(read) {
        Ok(value) => value,
        Err(error) => {
            let msg = error.to_string();
            return Answer::blocked(if msg.contains("scope missing or expired") {
                "authentication"
            } else if msg.contains("offline") {
                "connection"
            } else {
                "other"
            });
        }
    };
    match output::format(query, &response, &host.workspace, &host.excluded_prefix) {
        Ok(text) => Answer {
            request: req.id.clone(),
            stamp: authority.stamp.clone(),
            text,
            blocked: "",
        },
        Err(_) => Answer::blocked("other"),
    }
}

pub(crate) fn dispatch(
    h: &Harness,
    req: Request,
    consent: bool,
    visible: &dyn Fn() -> bool,
) -> Result<Value> {
    let Some(query) = question::candidate(&req) else {
        return h.apply_checked(req, consent);
    };
    ensure_visible(h, visible)?;
    if let Some(receipt) = h.recorded_request(&req)? {
        return Ok(receipt);
    }
    let gate = h.project_gate(&req.project)?;
    let _read = gate
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Connector is busy. Retry this lookup when it finishes."))?;
    if let Some(receipt) = h.recorded_request(&req)? {
        return Ok(receipt);
    }
    let access = h.write(|tx| {
        conversation(tx, &req)?;
        let p = tx.get("projects", &req.project)?;
        ensure!(
            question::eligible(&req),
            "Send a fresh connector question by itself in the main chat."
        );
        if !question::current_permission(&req, &p) {
            return Ok(None);
        }
        Ok(authorize(tx, &p, query).ok())
    })?;
    let answer = if query == Query::Unknown {
        Answer::blocked("unavailable")
    } else if let Some(access) = access {
        let _pin = projects::identity::pin(&access.project)?;
        if let Ok(bridge) = access.bridge() {
            ensure_visible(h, visible)?;
            let current = h.write(|tx| {
                conversation(tx, &req)?;
                let p = tx.get("projects", &req.project)?;
                Ok(authorize(tx, &p, query).is_ok_and(|now| now.stamp == access.stamp))
            })?;
            if current {
                let reply = fetch(&req, &access, query, &bridge);
                if access.bridge().is_ok() {
                    reply
                } else {
                    Answer::blocked("unavailable")
                }
            } else {
                Answer::blocked("permission")
            }
        } else {
            Answer::blocked("unavailable")
        }
    } else {
        Answer::blocked("permission")
    };
    ensure_visible(h, visible)?;
    h.apply_local(req, consent, Some(&answer))
}

// A lookup is visible in this chat but must never enter a model prompt.
// Reuse only the displayed snapshot, never the underlying bridge response.
fn saved_list(tx: &Tx, req: &Request, text: &str) -> Result<Option<String>> {
    if !crate::plan::routing::reply_format(text) || !question::eligible(req) {
        return Ok(None);
    }
    let rows = tx.scoped("messages", &req.project, Some(&req.chat))?;
    // Skip consecutive formatting turns, including a previous build's
    // acknowledgment or blocked attempt. Stop at any different request.
    let mut revision = req.expected;
    for user in rows
        .iter()
        .rev()
        .filter(|m| m["branch"] == req.branch && m["role"] == "user")
    {
        if n(user, "revision") != revision || !crate::plan::routing::reply_format(s(user, "text")) {
            break;
        }
        revision -= 1;
    }
    let Some(row) = rows.iter().rev().find(|m| {
        m["branch"] == req.branch && m["role"] == "assistant" && n(m, "revision") == revision
    }) else {
        return Ok(None);
    };
    if !yes(row, "connectorLookup") || !yes(row, "local") || yes(row, "blocked") {
        return Ok(None);
    }
    conversation(tx, req)?;
    let list = text.to_lowercase().contains("list") || text.to_lowercase().contains("bullet");
    Ok(Some(output::reformat(s(row, "text"), list)))
}

/// Called by the normal send path, including replays outside the desktop.
/// A recognized question without a verified desktop answer stays local.
pub(crate) fn record(
    tx: &Tx,
    req: &Request,
    p: &Value,
    chat: &mut Value,
    receipt: &mut Value,
    answer: Option<&Answer>,
) -> Result<bool> {
    let crate::Action::Send { text, .. } = &req.action else {
        return Ok(false);
    };
    if let Some(saved) = saved_list(tx, req, text)? {
        crate::policy::Policy::load(tx, p, None)?.require(Operation::Read, false)?;
        return store(tx, req, chat, receipt, text, &saved, "");
    }
    let Some(query) = question::candidate(req) else {
        return Ok(false);
    };
    conversation(tx, req)?;
    ensure!(
        question::eligible(req),
        "Send a fresh connector question by itself in the main chat."
    );
    let blocked = Answer::blocked("permission");
    let result = answer
        .filter(|v| question::current_permission(req, p) && v.current(tx, req, p, query))
        .unwrap_or(&blocked);
    store(tx, req, chat, receipt, text, &result.text, result.blocked)
}

fn store(
    tx: &Tx,
    req: &Request,
    chat: &mut Value,
    receipt: &mut Value,
    text: &str,
    body: &str,
    blocked: &str,
) -> Result<bool> {
    let time = now();
    if req.expected == 0 {
        chat["title"] = json!("Connector lookup");
    }
    chat["revision"] = json!(req.expected + 1);
    chat["at"] = json!(time);
    tx.put("chats", chat)?;
    for (role, body, at) in [("user", text, time), ("assistant", body, time + 1)] {
        let mut row = json!({"id":id(),"project":req.project,"chat":req.chat,"branch":req.branch,
            "revision":req.expected+1,"role":role,"text":body,"at":at,"attachments":[],
            "local":true,"pluginStatus":true,"connectorLookup":true,"connectorSource":"local-only"});
        if role == "assistant" {
            row["blocked"] = json!(!blocked.is_empty());
            if !blocked.is_empty() {
                row["blockedKind"] = json!(blocked);
            }
        }
        tx.put("messages", &row)?;
    }
    if let Some(draft) = tx.find("drafts", &req.chat)?
        && draft["text"] == text
        && draft["attachments"].as_array().is_some_and(Vec::is_empty)
    {
        tx.remove("drafts", &req.chat)?;
    }
    receipt["route"] = json!("local");
    receipt["revision"] = chat["revision"].clone();
    Ok(true)
}
