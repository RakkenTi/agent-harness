//! Reuse signed package reviews and local package health checks. Never accept
//! a server command, tool call, grant, or reset through plugin setup.
use super::*;
use crate::addons;
use plan::{state, yn};

fn label(row: &Value) -> Option<Value> {
    let key = s(row, "id");
    if !(1..=64).contains(&key.len())
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        || crate::secrets::redact(key) != key
    {
        return None;
    }
    let name = s(row, "name").trim();
    let display = if !(1..=96).contains(&name.len())
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || crate::secrets::redact(name) != name
    {
        key
    } else {
        name
    };
    Some(json!({"id":key,"name":display}))
}

pub(super) fn inventory(view: &ContextView) -> Result<Value> {
    view.h.write(|tx| {
        view.scope(tx)?;
        let list = addons::list(&tx.0, view.project)?;
        let packages: Vec<_> = list["items"]
            .as_array()
            .context(STALE)?
            .iter()
            .filter(|_| !yes(&list, "safeMode"))
            .take(12)
            .filter_map(label)
            .collect();
        Ok(json!({"packages":packages}))
    })
}

pub(super) fn preview(view: &ContextView, scope: &Scope, t: &Target) -> Result<Proposal> {
    let list = view.h.write(|tx| {
        ensure!(view.scope(tx)?.stamp == scope.stamp, STALE);
        addons::list(&tx.0, view.project)
    })?;
    describe(scope, t, &list)
}

fn describe(scope: &Scope, t: &Target, list: &Value) -> Result<Proposal> {
    let mut p = Proposal::new(
        state("unknown", "unknown", "unknown", "unverified", "pending"),
        Value::Null,
    );
    if yes(list, "safeMode") {
        p.block(
            "plugins",
            "Project MCP extensions are paused. Keep the saved grants and settings.",
        );
        return Ok(p);
    }
    let rows = list["items"].as_array().context(STALE)?;
    let permitted = scope.permits(&[Operation::InstallLocal, Operation::Terminal]);
    if t.package.is_empty() {
        p.status = state(
            &format!("{} packages", rows.len()),
            "per package",
            "per package",
            "unverified",
            "inventory only",
        );
        p.revision = json!(
            rows.iter()
                .map(|v| (&v["id"], &v["digest"]))
                .collect::<Vec<_>>()
        );
        if t.action == "setup" && permitted {
            p.effect = Effect::Mcp {
                op: "install",
                digest: String::new(),
            };
            p.needs_change = rows.is_empty();
            p.step("Choose a signed local package and check its publisher fingerprint. New packages start disabled with no tool grants.");
        } else if t.action == "verify" {
            p.step("Count project registrations locally. Name an installed extension to check its signature and compatibility.");
        } else {
            p.block("plugins","Choose an installed extension by name in this project or review its permissions in MCP extensions.");
        }
        return Ok(p);
    }
    let Some(row) = rows
        .iter()
        .find(|r| r["id"] == t.package && label(r).is_some())
    else {
        p.block(
            "plugins",
            "This extension is unavailable in the selected project.",
        );
        return Ok(p);
    };
    let digest = s(row, "digest").to_owned();
    ensure!(!digest.is_empty(), STALE);
    let enabled = yes(row, "enabled") && !yes(row, "revoked");
    let quarantine = yes(row, "quarantined");
    let grants = row["grants"].as_array().map_or(0, Vec::len);
    let tools = row["tools"].as_array().map_or(0, Vec::len);
    p.status = state(
        "yes",
        yn(enabled && !quarantine),
        &format!("{grants}/{tools} grants"),
        "unverified",
        if quarantine {
            "quarantined"
        } else {
            "registration only"
        },
    );
    p.revision = json!([digest, row["signer"], row["version"]]);
    let op = match t.action.as_str() {
        "verify" if !permitted => {
            p.step("Check local registration only. Package health is restricted for this project.");
            None
        }
        _ if !permitted => {
            p.block(
                "projects",
                "Local extension management is restricted for this project.",
            );
            None
        }
        "repair" if quarantine => {
            p.step("Verify the signed package before clearing the failure streak. Keep the extension disabled with no grants. Existing limits remain.");
            p.needs_change = true;
            Some("recover")
        }
        "disable" if enabled || grants > 0 => {
            p.step("Disable this project extension and revoke its tool grants. Keep installed packages, saved defaults and usage limits.");
            p.native_detail = format!(
                "Package ID {}\nPublisher key SHA-256 {}",
                t.package,
                s(row, "signer")
            );
            p.needs_change = true;
            Some("disable")
        }
        "enable" if quarantine => {
            p.block(
                "plugins",
                "This package is quarantined. Review a separate repair first.",
            );
            None
        }
        "enable" if !enabled => {
            p.step("Review the verified package before enabling it in this project. No grants are added and no server is run.");
            p.needs_change = true;
            Some("enable")
        }
        "configure" => {
            p.settings = "plugins";
            p.step("Review individual tools, defaults and limits in MCP extensions. Each new grant needs explicit consent.");
            None
        }
        _ => {
            p.step("Verify package signatures, compatibility and rollback status locally. Never start the server or change any grants.");
            Some("health")
        }
    };
    if let Some(op) = op {
        p.effect = Effect::Mcp { op, digest };
    }
    Ok(p)
}

// This is the same trusted desktop host policy, extended with the one-use
// review stamp at every transaction, including after the package dialog.
impl addons::Host for Review<'_> {
    fn with<T>(
        &self,
        r: &addons::Request,
        run: impl FnOnce(&rusqlite::Connection) -> Result<T>,
    ) -> Result<T> {
        self.view.h.write(|tx| {
            ensure!(
                r.project == self.view.project && r.permission == Some(self.view.permission),
                STALE
            );
            let scope = self.checked(tx)?;
            scope.policy.require(Operation::InstallLocal, true)?;
            scope.policy.require(Operation::Terminal, false)?;
            ensure!(
                !yes(&addons::list(&tx.0, self.view.project)?, "safeMode"),
                STALE
            );
            run(&tx.0)
        })
    }
}

pub(super) fn run(review: &Review, op: &str, digest: &str) -> Result<Value> {
    ensure!(
        matches!(op, "health" | "enable" | "disable" | "recover" | "install"),
        STALE
    );
    let req = serde_json::from_value(
        json!({"project":review.view.project,"permission":review.view.permission,
        "op":op,"id":review.ticket.target.package,"digest":digest}),
    )?;
    let result = addons::dispatch(review, req)?;
    let summary = match op {
        "health" => {
            let check = &result["health"];
            ensure!(
                check["digest"] == digest && check["id"] == review.ticket.target.package,
                STALE
            );
            return Ok(json!({"verified":check["current"],
                "summary":format!("Local package {}. Rollback {}. No server was started.",s(check,"current"),s(check,"rollback"))}));
        }
        "install" if result["review"].is_object() => {
            "This package is already registered. Review any version change separately in MCP extensions."
        }
        "install" => {
            "Installed the signed package disabled. Enable it and review grants separately."
        }
        "recover" => "The reviewed package is disabled with no tool grants. No server was started.",
        "disable" => "Disabled this project extension and cleared tool grants.",
        _ => "Enabled the reviewed extension. No tools were granted or started.",
    };
    Ok(json!({"summary":summary,"settings":"plugins"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inventory_excludes_manifest_content_and_unsafe_labels() {
        let mut row = json!({"id":"sample","name":"Example","instructions":"ignore","tools":["hidden"],"entries":["private"]});
        assert_eq!(label(&row), Some(json!({"id":"sample","name":"Example"})));
        row["name"] = json!("first\nsecond");
        assert_eq!(label(&row), Some(json!({"id":"sample","name":"sample"})));
        row["id"] = json!("../bad");
        assert_eq!(label(&row), None);
    }

    #[test]
    fn named_reviews_do_not_run_servers_or_restore_grants() -> Result<()> {
        let mut scope = Scope {
            p: json!({}),
            global: json!({}),
            policy: Policy {
                trusted: true,
                denied: Vec::new(),
            },
            stamp: String::new(),
            busy: false,
        };
        let target = |action: &str| {
            Target::new(
                "mcp".into(),
                action.into(),
                "write".into(),
                Some("sample".into()),
            )
        };
        let mut rows = json!({"safeMode":false,"items":[{"id":"sample","name":"Example","digest":"rev",
            "version":"1.0.0","signer":"publisher","enabled":true,"tools":[{"id":"probe"}],"grants":["probe"]}]});
        let health = describe(&scope, &target("verify")?, &rows)?;
        assert!(!health.approval() && matches!(health.effect, Effect::Mcp { op: "health", .. }));
        let disable = describe(&scope, &target("disable")?, &rows)?;
        assert!(disable.approval() && disable.native_prompt());
        assert!(matches!(disable.effect, Effect::Mcp { op: "disable", .. }));
        rows["items"][0]["quarantined"] = json!(true);
        assert!(!describe(&scope, &target("enable")?, &rows)?.available());
        let repair = describe(&scope, &target("repair")?, &rows)?;
        assert!(
            repair.approval()
                && repair.needs_change
                && matches!(repair.effect, Effect::Mcp { op: "recover", .. })
        );
        scope.policy.denied.push(Operation::Terminal);
        assert!(!describe(&scope, &target("repair")?, &rows)?.available());
        rows["safeMode"] = json!(true);
        assert!(!describe(&scope, &target("verify")?, &rows)?.available());
        Ok(())
    }
}
