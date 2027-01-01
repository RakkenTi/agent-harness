//! A task-list grant has no connection lifecycle or background scheduler.
//! It authorizes exactly one fixed adapter method on each explicit request.
use super::*;

const CHANGED: &str = "Project access changed. Review task-list access again.";

pub(super) fn eligible(tx: &Tx, p: &Value) -> Result<()> {
    let global = tx.get("settings", "global")?;
    ensure!(
        !yes(&global, "maintenancePending") && !yes(&global, "pluginSafeMode"),
        "Connector access is paused."
    );
    let policy = Policy::load(tx, p, None)?;
    ensure!(
        policy.trusted && !yes(p, "personal") && crate::plugins::enabled(p, "connector"),
        "Enable the matching adapter and project connector in this trusted project first."
    );
    policy.require(Operation::Read, true)?;
    policy.require(Operation::ConnectorRead, true)?;
    crate::plugins::require_match(p)
}

fn binding(p: &Value) -> String {
    hash(
        json!([
            p["id"],
            p["root"],
            p["folderId"],
            p["permission"],
            p["trustId"],
            p["extensionDigest"],
            p["connectorRevision"],
            p["connectorGrant"],
            p["connector"],
            p["plugins"]["extension"],
            p["plugins"]["connector"]
        ])
        .to_string(),
    )
}

pub(crate) fn clear(tx: &Tx, p: &mut Value) -> Result<()> {
    if let Some(id) = p["connectorTaskGrant"].as_str() {
        if let Some(mut g) = tx.find("approvals", id)?
            && g["operation"] == "connectorTasks"
            && g["project"] == p["id"]
        {
            g["status"] = json!("revoked");
            tx.put("approvals", &g)?;
        }
        p["connectorTaskGrant"] = Value::Null;
    }
    if yes(p, "connectorTaskAccess") {
        p["connectorTaskAccess"] = json!(false);
    }
    Ok(())
}

fn task_method() -> Result<()> {
    // This limited scope never inherits a command alias or parameters from
    // a different connector contract.
    ensure!(
        crate::extensions::connector()?
            .commands
            .get("tasks")
            .is_some_and(|args| args.len() == 1 && args[0] == "tasks"),
        "The reviewed connector does not support a standalone task list."
    );
    Ok(())
}

pub(super) fn limited(tx: &Tx, p: &Value) -> Result<String> {
    task_method()?;
    ensure!(
        yes(p, "connectorTaskAccess") && !yes(p, "connector"),
        CHANGED
    );
    let grant = tx.get("approvals", s(p, "connectorTaskGrant"))?;
    ensure!(
        grant["operation"] == "connectorTasks"
            && grant["source"] == "desktop"
            && grant["status"] == "active"
            && grant["project"] == p["id"]
            && grant["binding"] == binding(p)
            && s(&grant, "identity").len() == 64,
        CHANGED
    );
    Ok(s(&grant, "identity").to_owned())
}

pub(super) fn save(tx: &Tx, p: &mut Value, identity: &str) -> Result<()> {
    task_method()?;
    eligible(tx, p)?;
    ensure!(!yes(p, "connector") && identity.len() == 64, CHANGED);
    clear(tx, p)?;
    let grant = id();
    tx.put(
        "approvals",
        &json!({"id":grant,"project":p["id"],"operation":"connectorTasks",
        "source":"desktop","status":"active","at":now(),"binding":binding(p),"identity":identity}),
    )?;
    p["connectorTaskGrant"] = json!(grant);
    p["connectorTaskAccess"] = json!(true);
    tx.put("projects", p)?;
    tx.audit(
        &json!({"project":p["id"]}),
        "Connector",
        "Approved explicit task-list reads for this project only.",
    )
}

pub(super) fn change(
    h: &Harness,
    project: &str,
    permission: i64,
    enabled: bool,
    visible: &dyn Fn() -> bool,
    approve: &dyn Fn(&str, &str) -> Result<()>,
) -> Result<Value> {
    let check = || ensure_visible(h, visible);
    check()?;
    if !enabled {
        return h.write(|tx| {
            check()?;
            let mut p = tx.get("projects", project)?;
            ensure!(p["permission"].as_i64() == Some(permission), CHANGED);
            clear(tx, &mut p)?;
            tx.put("projects", &p)?;
            tx.audit(
                &json!({"project":project}),
                "Connector",
                "Revoked task-list access.",
            )?;
            Ok(json!({"enabled":false}))
        });
    }
    let snapshot = |tx: &Tx| -> Result<Value> {
        check()?;
        let p = tx.get("projects", project)?;
        ensure!(p["permission"].as_i64() == Some(permission), CHANGED);
        eligible(tx, &p)?;
        ensure!(
            !yes(&p, "connector"),
            "An existing full connection is active. Its permissions have not changed."
        );
        Ok(p)
    };
    let p = h.write(snapshot)?;
    task_method()?;
    let _pin = crate::projects::identity::pin(&p)?;
    let bridge = Bridge::locate(&p)?;
    let host = crate::extensions::connector()?;
    let root = s(&p, "root");
    ensure!(
        !root
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
        CHANGED
    );
    check()?;
    approve(
        "Allow task-list reads only?",
        &format!(
            "Project folder\n{root}\n\n{} · {}\nWorkspace {}\nAdapter SHA-256 {}\nVerified bridge identity {}\n\nOn your explicit request, the reviewed bridge can read this workspace's task list with your Windows account. Local chat saves task IDs, titles, priorities and states only. No background polling, sync, model access, task edits or publication. Revoke in Connector.",
            host.name,
            host.origin,
            host.workspace,
            s(&p, "extensionDigest"),
            bridge.identity
        ),
    )?;
    check()?;
    ensure!(Bridge::locate(&p)?.identity == bridge.identity, CHANGED);
    h.write(|tx| {
        let mut current = snapshot(tx)?;
        ensure!(
            binding(&p) == binding(&current)
                && current["connectorTaskGrant"] == p["connectorTaskGrant"]
                && current["preferencesRevision"] == p["preferencesRevision"],
            CHANGED
        );
        save(tx, &mut current, &bridge.identity)?;
        Ok(json!({"enabled":true}))
    })
}
