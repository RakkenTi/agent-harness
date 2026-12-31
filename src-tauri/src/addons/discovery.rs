//! Local composer index. No worker metadata enters an MCP request, and
//! opening the picker neither reads an executable nor starts a server.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Recipient {
    chat: String,
    branch: String,
    task: String,
    write: bool,
    #[serde(default)]
    stamp: String,
}

pub(super) fn view(db: &Connection, r: &Request) -> Result<Value> {
    if !r.composer {
        return list(db, &r.project);
    }
    let worker = recipient(db, r)?;
    let mut items = Vec::new();
    let mut catalog = list(db, &r.project)?;
    if catalog["safeMode"] == true {
        return Ok(json!({"items":[],"worker":worker,"safeMode":true}));
    }
    for row in catalog["items"].as_array_mut().context(STALE)? {
        if row["enabled"] != true || row["revoked"] == true || row["quarantined"] == true {
            continue;
        }
        let grants = row["grants"].as_array().context(STALE)?.clone();
        let tools = row["tools"].as_array_mut().context(STALE)?;
        tools.retain(|tool| grants.contains(&tool["id"]));
        let entries = row["entries"].as_array_mut().context(STALE)?;
        entries.retain(|entry| match entry["kind"].as_str() {
            Some("role") => !worker.is_null() && entry["contribution"]["worker"] == worker["role"],
            Some("workflow") => worker.is_null(),
            _ => true,
        });
        for entry in entries {
            *entry = json!({"id":entry["id"],"kind":entry["kind"],"title":entry["title"]});
        }
        if row["tools"] == json!([]) && row["entries"] == json!([]) {
            continue;
        }
        // Do not include package instructions, templates, saved answers,
        // rollback history or names of tools without explicit project grants.
        items.push(
            json!({"id":row["id"],"name":row["name"],"signer":row["signer"],
            "version":row["version"],"digest":row["digest"],"enabled":true,
            "entries":row["entries"],"tools":row["tools"],"grants":grants,
            "used":row["used"],"limit":row["limit"],"unassigned":row["unassigned"]}),
        );
    }
    Ok(json!({"items":items,"worker":worker}))
}

const CHANGED: &str =
    "The draft target changed or is unavailable. Recheck the selected worker and project access.";

#[cfg(not(windows))]
pub(super) fn recipient(_: &Connection, r: &Request) -> Result<Value> {
    ensure!(r.recipient.is_none(), CHANGED);
    Ok(Value::Null)
}

// Display a worker label only for an explicit current task. The ordinary
// send path still decides whether steering is allowed. No prompt, messages,
// worker-generated specialty or files are returned to the picker.
#[cfg(windows)]
pub(super) fn recipient(db: &Connection, r: &Request) -> Result<Value> {
    let Some(target) = &r.recipient else {
        return Ok(Value::Null);
    };
    for id in [&target.chat, &target.branch, &target.task] {
        crate::store::valid_id(id)?;
    }
    let permission = r.permission.context(CHANGED)?;
    let (role, number, status, run, revision, task_revision): (
        String,
        i64,
        String,
        String,
        i64,
        i64,
    ) = db
        .query_row(
            "SELECT t.body->>'role', t.body->>'number', r.body->>'status', r.id,
                r.body->>'revision', t.body->>'revision'
         FROM records t JOIN records r ON r.collection='runs' AND r.id=t.body->>'run'
         JOIN records c ON c.collection='chats' AND c.id=?2
         WHERE t.collection='tasks' AND t.id=?1 AND t.chat=?2 AND r.chat=?2
           AND t.project=?3 AND r.project=?3 AND c.project=?3
           AND t.body->>'branch'=?4 AND r.body->>'branch'=?4 AND c.body->>'branch'=?4
           AND r.body->>'permission'=?5 AND NOT coalesce(c.body->>'archived',0)
           AND NOT coalesce(c.body->>'background',0) AND NOT coalesce(r.body->>'background',0)
           AND c.body->>'side' IS NULL AND r.body->>'side' IS NULL
           AND r.body->>'hubSession' IS NULL AND r.body->>'reverse' IS NULL
           AND NOT coalesce(json_extract(r.body,'$.options.textResearch'),0)
           AND (?6 OR (NOT coalesce(r.body->>'editing',0)
                  AND coalesce(json_extract(r.body,'$.options.access'),'') != 'write'))
           AND t.body->>'status' != 'cancelled'
           AND NOT (t.body->>'role'='planner' AND t.body->>'status'='completed')
           AND NOT EXISTS (SELECT 1 FROM json_each(t.body,'$.denied')
                           WHERE value='read' OR (value='isolatedEdit' AND r.body->>'editing'))",
            params![
                target.task,
                target.chat,
                r.project,
                target.branch,
                permission,
                target.write
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .optional()?
        .context(CHANGED)?;
    ensure!(
        crate::intent::active(&status)
            && matches!(
                role.as_str(),
                "implementer" | "assistant" | "planner" | "researcher"
            ),
        CHANGED
    );
    let stamp = package::digest(
        json!([
            r.project,
            permission,
            target.chat,
            target.branch,
            target.task,
            target.write,
            run,
            revision,
            task_revision,
            role,
            number
        ])
        .to_string()
        .as_bytes(),
    );
    ensure!(r.op == "list" || stamp == target.stamp, CHANGED);
    Ok(json!({"role":role,"number":number,"stamp":stamp}))
}
