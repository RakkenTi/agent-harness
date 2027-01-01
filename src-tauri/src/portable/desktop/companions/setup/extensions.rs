//! Reuse the signed offline extension manager. An extension's text or
//! executable can never supply a setup command or change an approval.
use super::*;
use crate::addons;
use anyhow::Context;

pub(super) fn inventory(desk: &Desk, scope: &Scope) -> Result<Value> {
    if scope.folder.is_empty() {
        return Ok(json!({"packages":[]}));
    }
    let state = addons::list(&desk.db, &scope.project)?;
    let packages = state["items"]
        .as_array()
        .context(STALE)?
        .iter()
        .take(128)
        .map(|item| json!({"id":item["id"],"name":item["name"]}))
        .collect::<Vec<_>>();
    Ok(json!({"packages":packages}))
}

fn view(scope: &Scope, job: &Job, state: &Value) -> Result<Decision> {
    let title = "Signed offline extension".to_owned();
    let paused = state["safeMode"] == true;
    let Some(id) = job.package_id.as_deref() else {
        let mut plan = Decision::denied(
            title,
            "Choose a named installed extension or manage signed packages and individual tool grants in Tools.",
            "tools",
        );
        if job.action == Goal::Setup && !paused {
            plan.effect = Some(Effect::Extension {
                digest: String::new(),
                operation: "install",
            });
            plan.status["installed"] = json!("Choose a signed local package");
            plan.steps=vec![
                "Choose a local .ahplugin file in the secure file picker. Review its publisher fingerprint and approve the selected package separately.".into(),
                "Only this project is affected. New packages start disabled with no tool grants. Existing installations require separate update review in Tools.".into()
            ];
            plan.revision = json!(
                state["items"]
                    .as_array()
                    .context(STALE)?
                    .iter()
                    .map(|i| i["digest"].clone())
                    .collect::<Vec<_>>()
            );
        } else if paused {
            plan.steps = vec!["Project safe mode is active. Review this setting in Tools.".into()];
        }
        return Ok(plan);
    };
    let item = state["items"]
        .as_array()
        .context(STALE)?
        .iter()
        .find(|item| item["id"] == id)
        .context(STALE)?;
    let enabled = item["enabled"] == true;
    let quarantine = item["quarantined"] == true;
    let revoked = item["revoked"] == true;
    let digest = item["digest"].as_str().context(STALE)?;
    let mut decision = Decision {
        title: id.to_owned(),
        status: json!({"installed":"Installed for this project","enabled":if paused{"Safe mode"}else if quarantine{"Quarantined"}else if enabled{"Enabled"}else{"Disabled"},
            "configured":"Review grants in Tools","connected":"No tool started","verified":"Not checked"}),
        settings: "tools",
        steps: vec![],
        effect: None,
        revision: json!([
            scope.project,
            id,
            digest,
            enabled,
            paused,
            quarantine,
            revoked
        ]),
    };
    let (op, detail) = match job.action {
        Goal::Verify => (
            "health",
            "Recheck the local package signature, platform compatibility and rollback health without starting a tool.",
        ),
        Goal::Disable if enabled => (
            "disable",
            "Disable this extension for this project and clear its tool grants. Existing files and other extensions remain unchanged.",
        ),
        Goal::Disable => ("", "This extension is already disabled."),
        _ if paused || revoked || quarantine => (
            "",
            "Review project safe mode, revocation or quarantine in Tools. These protections stay in place.",
        ),
        Goal::Enable if !enabled => (
            "enable",
            "Review the verified publisher and approve enabling this extension in this project. No additional tool grants are requested.",
        ),
        Goal::Enable => ("", "This extension is already enabled."),
        Goal::Setup => (
            "",
            "This signed extension is already installed. Choose Enable separately or review its configuration in Tools.",
        ),
        Goal::Repair => (
            "",
            "Check package health with Verify. Review a signed replacement or rollback in Tools. Existing grants will not be reset automatically.",
        ),
        Goal::Configure => (
            "",
            "Use Tools to review the specific grants, defaults and limits for this project.",
        ),
    };
    decision.steps.push(detail.into());
    if !op.is_empty() {
        decision.effect = Some(Effect::Extension {
            operation: op,
            digest: digest.to_owned(),
        });
    }
    Ok(decision)
}

pub(super) fn inspect(desk: &Desk, scope: &Scope, job: &Job) -> Result<Decision> {
    if scope.folder.is_empty() {
        return Ok(Decision::denied(
            "Signed offline extension".into(),
            "Open a project folder before managing its signed extensions.",
            "plugins",
        ));
    }
    view(scope, job, &addons::list(&desk.db, &scope.project)?)
}

// The extension manager calls this before and after every independent
// publisher approval. Its own digest and project checks remain authoritative.
struct Bound<'a> {
    host: &'a Host,
    plan: &'a Pending,
}
impl addons::Host for Bound<'_> {
    fn with<T>(
        &self,
        request: &addons::Request,
        run: impl FnOnce(&rusqlite::Connection) -> Result<T>,
    ) -> Result<T> {
        addons::Host::with(self.host.as_ref(), request, |db| {
            ensure!(
                self.plan.valid() && request.project == self.plan.scope.project,
                STALE
            );
            let current = runner::folder(Path::new(&self.plan.scope.folder), &self.host.profile)?;
            ensure!(
                current.0 == self.plan.scope.folder && current.1 == self.plan.scope.identity,
                STALE
            );
            run(db)
        })
    }
}

pub(super) fn execute(host: &Host, plan: &Pending, digest: &str, operation: &str) -> Result<Value> {
    let scope = &plan.scope;
    let job = &plan.job;
    let bound = Bound { host, plan };
    let request: addons::Request = serde_json::from_value(json!({
        "op":operation,"project":scope.project,"id":job.package_id.as_deref().unwrap_or(""),"digest":digest
    }))?;
    let response = addons::dispatch(&bound, request)?;
    let mut status = plan.decision.status.clone();
    let summary = match operation {
        "health" => {
            let health = &response["health"];
            ensure!(
                health["digest"] == digest
                    && health["id"] == job.package_id.as_deref().context(STALE)?
            );
            let current = health["current"].as_str().context(STALE)?;
            let rollback = health["rollback"].as_str().context(STALE)?;
            status["verified"] = json!(current);
            format!(
                "Package health is {current}. Rollback health is {rollback}. No extension process ran."
            )
        }
        "install" if response["review"].is_object() => {
            let review = &response["review"];
            if review["ticket"].is_string() {
                let discard: addons::Request = serde_json::from_value(json!({
                    "op":"discard","project":scope.project,"id":review["id"],"digest":review["digest"],"ticket":review["ticket"]
                }))?;
                addons::dispatch(&bound, discard)?;
            }
            status["installed"] = json!("Already installed");
            "An existing version was found. No package changed. Review updates in Tools.".into()
        }
        "install" => {
            status["installed"] = json!("Installed for this project");
            status["enabled"] = json!("Disabled");
            status["configured"] = json!("No grants");
            status["verified"] = json!("Signed package checked");
            "Installed the selected offline package. Enable it separately and grant only the tools you need.".into()
        }
        "enable" | "disable" => {
            let desk = host.desk().map_err(anyhow::Error::msg)?;
            status = inspect(&desk, scope, job)?.status;
            ensure!(
                status["enabled"]
                    == if operation == "enable" {
                        "Enabled"
                    } else {
                        "Disabled"
                    }
                    || operation == "disable" && status["enabled"] == "Safe mode",
                STALE
            );
            if operation == "enable" {
                "Enabled the selected extension. No new tool grants were made.".into()
            } else {
                "Disabled the selected extension and cleared its tool grants.".into()
            }
        }
        _ => anyhow::bail!(STALE),
    };
    Ok(json!({"status":status,"summary":summary,"settings":"tools"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grants_and_protected_extensions_require_separate_review() -> Result<()> {
        let scope = Scope {
            project: "project".into(),
            folder: "/tmp/place".into(),
            identity: "1:2".into(),
        };
        let mut job = Job {
            plugin: "mcp".into(),
            action: Goal::Enable,
            mode: Access::Write,
            package_id: Some("example".into()),
        };
        let mut state =
            json!({"safeMode":false,"items":[{"id":"example","digest":"version","enabled":false}]});
        let enabled = view(&scope, &job, &state)?;
        assert!(
            enabled.approval()
                && matches!(
                    enabled.effect,
                    Some(Effect::Extension {
                        operation: "enable",
                        ..
                    })
                )
        );
        for field in ["revoked", "quarantined"] {
            state["items"][0][field] = json!(true);
            assert!(view(&scope, &job, &state)?.effect.is_none());
            state["items"][0][field] = json!(false);
        }
        state["safeMode"] = json!(true);
        assert!(view(&scope, &job, &state)?.effect.is_none());
        job.action = Goal::Verify;
        let verification = view(&scope, &job, &state)?;
        assert!(
            !verification.approval()
                && matches!(
                    verification.effect,
                    Some(Effect::Extension {
                        operation: "health",
                        ..
                    })
                )
        );
        job.action = Goal::Setup;
        job.package_id = None;
        assert!(view(&scope, &job, &state)?.effect.is_none());
        state["safeMode"] = json!(false);
        assert!(matches!(
            view(&scope, &job, &state)?.effect,
            Some(Effect::Extension {
                operation: "install",
                ..
            })
        ));
        Ok(())
    }
}
