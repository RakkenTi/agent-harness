//! Local setup plans. An approval authorizes exactly one reviewed operation.
//! The webview never sends a path, process arguments, credentials or chat text.
use super::*;
use crate::creative_chat::Account;
use crate::portable::{id, now, runner};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, atomic::AtomicU64};
use std::time::{Duration, Instant};

mod editor;
mod extensions;
mod routes;
#[cfg(test)]
mod tests;

const STALE: &str = "Plugin or project state changed. Prepare a fresh review.";
const EXPIRY: Duration = Duration::from_secs(300);
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub(super) fn invalidate() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
}
pub(super) use routes::{blocked, holds};

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::portable::desktop) enum Goal {
    Setup,
    Configure,
    Repair,
    Verify,
    Enable,
    Disable,
}
impl Goal {
    fn verb(self) -> &'static str {
        match self {
            Self::Setup => "Set up",
            Self::Configure => "Configure",
            Self::Repair => "Repair",
            Self::Verify => "Verify",
            Self::Enable => "Enable",
            Self::Disable => "Disable",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::portable::desktop) enum Access {
    Read,
    Write,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub(in crate::portable::desktop) enum Input {
    Inventory {},
    Plan {
        plugin: String,
        action: Goal,
        mode: Access,
        #[serde(rename = "packageId")]
        package_id: Option<String>,
    },
    Apply {
        ticket: String,
    },
    Cancel {
        ticket: String,
    },
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    project: String,
    folder: String,
    identity: String,
}

impl Scope {
    fn read(desk: &Desk, profile: &Path, project: &str) -> Result<Self> {
        let (folder, identity): (String, String) = desk.db.query_row(
            "SELECT folder, identity FROM projects WHERE id=?",
            [project],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if project == "local" {
            ensure!(folder.is_empty() && identity.is_empty());
        } else {
            let registered = runner::folder(Path::new(&folder), profile)?;
            ensure!(registered.0 == folder && registered.1 == identity);
        }
        Ok(Self {
            project: project.into(),
            folder,
            identity,
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Effect {
    Inspect,
    Restore,
    Open,
    RestoreAndOpen,
    Hold(bool),
    Probe(editor::Program),
    Extension {
        digest: String,
        operation: &'static str,
    },
}

#[derive(Clone, PartialEq, Eq)]
struct Decision {
    title: String,
    status: Value,
    steps: Vec<String>,
    settings: &'static str,
    effect: Option<Effect>,
    // The full snapshot stays native. Responses contain only display values.
    revision: Value,
}
impl Decision {
    fn denied(title: String, reason: &str, settings: &'static str) -> Self {
        Self {
            title,
            settings,
            steps: vec![reason.into()],
            effect: None,
            revision: Value::Null,
            status: json!({"installed":"Unavailable","enabled":"Unavailable","configured":"Not checked",
                "connected":"Not checked","verified":"Not checked"}),
        }
    }
    fn approval(&self) -> bool {
        !matches!(
            self.effect,
            None | Some(
                Effect::Inspect
                    | Effect::Extension {
                        operation: "health",
                        ..
                    }
            )
        )
    }
}
#[derive(Clone)]
struct Job {
    plugin: String,
    action: Goal,
    mode: Access,
    package_id: Option<String>,
}
impl Job {
    fn validate(&self) -> Reply<()> {
        if !matches!(
            self.plugin.as_str(),
            "blender"
                | "godot"
                | "voice"
                | "mesh"
                | "suno"
                | "studio"
                | "wiki"
                | "mcp"
                | "roblox"
                | "rojo"
                | "open-cloud"
                | "files"
                | "local.inventory"
                | "local.portable"
                | "extension"
                | "connector"
        ) || self.package_id.as_ref().is_some_and(|s| {
            self.plugin != "mcp"
                || s.is_empty()
                || s.len() > 128
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        }) {
            return Err("Choose a supported local plugin.".into());
        }
        Ok(())
    }

    fn inspect(&self, desk: &Desk, base: &Profile<'_>, scope: &Scope) -> Reply<Decision> {
        if self.plugin == "mcp" {
            return extensions::inspect(desk, scope, self).map_err(|_| STALE.into());
        }
        if self.plugin == "suno" {
            let Ok(kits) = bundled() else {
                return Ok(Decision::denied("Suno".into(), UNAVAILABLE, "plugins"));
            };
            return routes::suno(desk, base, &kits).map_err(|_| CHANGED.into());
        }
        let Some(route) = routes::target(&self.plugin) else {
            let (name, why) = match self.plugin.as_str() {
                "roblox" | "rojo" | "open-cloud" => (
                    "Roblox integration",
                    "Studio, Rojo and Open Cloud setup is available in the Windows desktop. No editor or cloud service was contacted.",
                ),
                "connector" | "extension" => (
                    "project connection",
                    "This desktop cannot install the Windows project connector or adapter. Signed offline extensions can be managed in a project’s Tools panel.",
                ),
                _ => (
                    "project plugin",
                    "This desktop does not include that project plugin. Choose a bundled creative tool or a signed offline extension.",
                ),
            };
            return Ok(Decision::denied(name.into(), why, "plugins"));
        };
        let Ok(kits) = bundled() else {
            return Ok(Decision::denied(
                routes::title(route),
                UNAVAILABLE,
                "plugins",
            ));
        };
        routes::inspect(desk, base, &kits, self, route).map_err(|_| CHANGED.into())
    }
}

#[derive(Clone)]
struct Pending {
    ticket: String,
    scope: Scope,
    job: Job,
    decision: Decision,
    generation: u64,
    expires: i64,
    until: Instant,
    claimed: bool,
}
impl Pending {
    fn valid(&self) -> bool {
        self.expires > now()
            && self.until > Instant::now()
            && self.generation == GENERATION.load(Ordering::Acquire)
    }
}

#[derive(Default, Clone)]
pub(in crate::portable::desktop) struct Reviews(Arc<Mutex<Vec<Pending>>>);

impl Reviews {
    fn active(&self) -> Reply<MutexGuard<'_, Vec<Pending>>> {
        let mut entries = self.0.lock().map_err(|_| STALE.to_owned())?;
        entries.retain(Pending::valid);
        Ok(entries)
    }
    fn offer(&self, scope: Scope, job: Job, decision: Decision) -> Reply<Value> {
        let available = decision.effect.is_some();
        let mut response = json!({
            "plugin":job.plugin,"action":job.action,"title":decision.title,
            "steps":decision.steps,"status":decision.status,"available":available,
            "requiresApproval":decision.approval(),"needsChange":decision.approval()&&job.action!=Goal::Verify
                && !(job.action==Goal::Repair && matches!(decision.effect,Some(Effect::Open))),
            "ticket":"","expires":0,"settings":decision.settings,
        });
        if available {
            let mut active = self.active()?;
            if active.len() >= 64 {
                return Err("Close earlier plugin reviews and try again.".into());
            }
            let expires = now() + EXPIRY.as_millis() as i64;
            let ticket = id();
            response["ticket"] = json!(ticket);
            response["expires"] = json!(expires);
            active.push(Pending {
                ticket,
                scope,
                job,
                decision,
                generation: GENERATION.load(Ordering::Acquire),
                expires,
                until: Instant::now() + EXPIRY,
                claimed: false,
            });
        }
        Ok(response)
    }
    fn claim(&self, project: &str, ticket: &str) -> Reply<Pending> {
        let mut active = self.active()?;
        let plan = active
            .iter_mut()
            .find(|p| p.ticket == ticket && p.scope.project == project && !p.claimed)
            .ok_or_else(|| STALE.to_owned())?;
        plan.claimed = true;
        Ok(plan.clone())
    }
    fn remove(&self, project: &str, ticket: &str) -> Reply<bool> {
        let mut active = self.active()?;
        let previous = active.len();
        active.retain(|p| p.ticket != ticket || p.scope.project != project);
        Ok(active.len() != previous)
    }
    fn consume(&self, plan: &Pending) -> Reply<()> {
        if !plan.claimed || !self.remove(&plan.scope.project, &plan.ticket)? || !plan.valid() {
            return Err(STALE.into());
        }
        Ok(())
    }
}

fn ready(window: &WebviewWindow, host: &Host) -> Reply<()> {
    current(window, host)?;
    if host.active.lock().map_err(|_| STALE.to_owned())?.is_some() {
        return Err("Finish the active task before reviewing plugin setup.".into());
    }
    Ok(())
}

fn inspect(
    window: &WebviewWindow,
    host: &Host,
    reviews: &Reviews,
    project: &str,
    input: Input,
) -> Reply<Value> {
    let _change = guard()?;
    ready(window, host)?;
    let desk = host.desk()?;
    let base = Profile::checked(&host.profile, &desk).map_err(|_| CHANGED.to_owned())?;
    let scope = Scope::read(&desk, base.path, project).map_err(|_| STALE.to_owned())?;
    match input {
        Input::Inventory {} => extensions::inventory(&desk, &scope).map_err(|_| STALE.into()),
        Input::Plan {
            plugin,
            action,
            mode,
            package_id,
        } => {
            let job = Job {
                plugin,
                action,
                mode,
                package_id,
            };
            job.validate()?;
            let decision = if mode == Access::Read && action != Goal::Verify {
                Decision::denied(
                    "Read-only review".into(),
                    "Only verification is allowed in a read-only review.",
                    "plugins",
                )
            } else {
                job.inspect(&desk, &base, &scope)?
            };
            reviews.offer(scope, job, decision)
        }
        _ => Err(STALE.into()),
    }
}

fn execute(window: &WebviewWindow, host: &Host, reviews: &Reviews, plan: &Pending) -> Reply<Value> {
    let change = guard()?;
    ready(window, host)?;
    let desk = host.desk()?;
    let base = Profile::checked(&host.profile, &desk).map_err(|_| CHANGED.to_owned())?;
    let scope = Scope::read(&desk, base.path, &plan.scope.project).map_err(|_| STALE.to_owned())?;
    if scope != plan.scope || plan.job.inspect(&desk, &base, &scope)? != plan.decision {
        return Err(STALE.into());
    }
    current(window, host)?;
    reviews.consume(plan)?;
    if matches!(plan.decision.effect, Some(Effect::Inspect))
        && Account::plugin(&plan.job.plugin).is_some()
    {
        // The equality check above already inspected both packages and
        // re-read the local session. Account plans cannot launch a helper.
        return Ok(json!({"summary":plan.decision.steps.join(" "),
            "status":plan.decision.status, "settings":plan.decision.settings}));
    }
    if let Some(Effect::Extension { digest, operation }) = &plan.decision.effect {
        drop(desk);
        drop(change);
        return extensions::execute(host, plan, digest, operation).map_err(|_| STALE.into());
    }
    if let Some(Effect::Probe(program)) = &plan.decision.effect {
        let kits = bundled()?;
        // Editor startup can take seconds. Keep both the chat database and
        // the companion settings available for cancellation or disablement.
        drop(desk);
        drop(change);
        editor::probe(program, &plan.job.plugin, &kits[0], base.path, || {
            ensure!(
                !host.quitting.load(Ordering::Acquire) && plan.valid(),
                STALE
            );
            Ok(())
        })
        .map_err(|_| {
            "The editor did not confirm the sample scene. Check its version and availability."
                .to_owned()
        })?;
        let _guard = guard()?;
        ready(window, host)?;
        let desk = host.desk()?;
        let scope_now =
            Scope::read(&desk, base.path, &scope.project).map_err(|_| STALE.to_owned())?;
        if scope_now != scope
            || !plan.valid()
            || plan.job.inspect(&desk, &base, &scope_now)? != plan.decision
        {
            return Err(STALE.into());
        }
        let mut status = plan.decision.status.clone();
        status["verified"] = json!("Isolated editor and bridge check passed");
        return Ok(json!({"status":status,"settings":"plugins",
            "summary":"The installed editor loaded the packaged bridge and produced a sample scene report in a temporary profile. Activation in your own project remains unconfirmed."}));
    }
    routes::execute(&desk,&base,&bundled()?,plan,||{
        current(window,host).map_err(anyhow::Error::msg)?;
        ensure!(plan.valid(),STALE);
        ensure!(Scope::read(&desk,base.path,&scope.project)?==scope,STALE);
        Ok(())
    }).map_err(|_|"The plugin operation could not be confirmed. Check the package and project, then review again.".into())
}

#[tauri::command]
pub(in crate::portable::desktop) async fn plugin_setup(
    window: WebviewWindow,
    project: String,
    permission: i64,
    input: Input,
    local: State<'_, Host>,
    reviews: State<'_, Reviews>,
) -> Reply<Value> {
    if permission != 0 || project.is_empty() || project.len() > 128 {
        return Err(STALE.into());
    }
    if let Input::Cancel { ticket } = input {
        return Ok(json!({"cancelled":reviews.remove(&project,&ticket)?}));
    }
    let host = local.inner().clone();
    let queue = reviews.inner().clone();
    current(&window, &host)?;
    if let Input::Apply { ticket } = input {
        let plan = queue.claim(&project, &ticket)?;
        let decision = &plan.decision;
        // Extension enable has its own signed-package approval dialog.
        let builtin = matches!(
            decision.effect,
            Some(Effect::Extension {
                operation: "enable",
                ..
            })
        );
        if decision.approval() && !builtin {
            let mut detail = decision.steps.join("\n\n");
            if !plan.scope.folder.is_empty() {
                detail.push_str("\n\nRequested from ");
                detail.push_str(&plan.scope.folder);
            }
            if !consent(
                &format!("{} {}?", plan.job.action.verb(), decision.title),
                detail,
            )
            .await
            {
                queue.remove(&project, &ticket)?;
                return Err("Setup cancelled.".into());
            }
        }
        return tauri::async_runtime::spawn_blocking(move || {
            let answer = execute(&window, &host, &queue, &plan);
            let _ = queue.remove(&project, &ticket);
            answer
        })
        .await
        .map_err(|_| "Plugin action interrupted.".to_owned())?;
    }
    tauri::async_runtime::spawn_blocking(move || inspect(&window, &host, &queue, &project, input))
        .await
        .map_err(|_| "Plugin review interrupted.".to_owned())?
}
