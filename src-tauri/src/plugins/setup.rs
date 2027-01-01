//! Local, one-use setup proposals. The renderer selects a catalog entry, never
//! a path, command, permission grant, settings patch, or executable.
use crate::{
    Harness,
    policy::{Operation, Policy},
    store::{Tx, hash, id, n, now, s, yes},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

mod companions;
mod mcp;
mod plan;
mod registrations;
#[cfg(test)]
mod tests;
use plan::{Effect, Proposal};

const STALE: &str = "Setup changed or expired. Review a new proposal.";
const LIFETIME: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Input {
    Inventory {},
    TaskAccess {
        enabled: bool,
    },
    Plan {
        plugin: String,
        action: String,
        mode: String,
        #[serde(default, rename = "packageId")]
        package_id: Option<String>,
    },
    Apply {
        ticket: String,
    },
    Cancel {
        ticket: String,
    },
}

struct Target {
    plugin: String,
    action: String,
    read_only: bool,
    package: String,
}

impl Target {
    fn new(plugin: String, action: String, mode: String, package: Option<String>) -> Result<Self> {
        ensure!(
            matches!(
                action.as_str(),
                "setup" | "configure" | "repair" | "verify" | "enable" | "disable"
            ) && matches!(mode.as_str(), "read" | "write")
                && package.as_deref().is_none_or(|id| plugin == "mcp"
                    && (1..=64).contains(&id.len())
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))),
            "Choose a supported plugin action."
        );
        let target = Self {
            plugin,
            action,
            read_only: mode == "read",
            package: package.unwrap_or_default(),
        };
        target.name()?;
        Ok(target)
    }
    fn name(&self) -> Result<&'static str> {
        Ok(match self.plugin.as_str() {
            "blender" => "Blender",
            "godot" => "Godot",
            "studio" => "Game Studio",
            "wiki" => "Game Wiki",
            "voice" => "ElevenLabs",
            "mesh" => "Meshy",
            "suno" => "Suno",
            "roblox" => "Roblox Studio",
            "rojo" => "Rojo",
            "open-cloud" => "Roblox Open Cloud",
            "extension" => "Project adapter",
            "connector" => "Project connector",
            "files" => "Output checklist",
            "local.inventory" => "Asset inventory",
            "local.portable" => "Portable filenames",
            "mcp" => "Offline MCP extension",
            _ => bail!("Choose an installed integration."),
        })
    }
}

struct ContextView<'a> {
    h: &'a Harness,
    project: &'a str,
    permission: i64,
    visible: &'a dyn Fn() -> bool,
}
struct Scope {
    p: Value,
    global: Value,
    policy: Policy,
    stamp: String,
    busy: bool,
}
impl Scope {
    fn permits(&self, ops: &[Operation]) -> bool {
        ops.iter().all(|op| self.policy.require(*op, true).is_ok())
    }
}
impl ContextView<'_> {
    fn active(&self) -> Result<()> {
        ensure!(
            (self.visible)() && !self.h.0.stopping.load(Ordering::Acquire),
            "Review integration setup in the visible main window."
        );
        Ok(())
    }
    fn key(&self) -> String {
        hash(
            json!([
                hash(self.h.profile().as_os_str().as_encoded_bytes()),
                self.project,
                self.permission
            ])
            .to_string(),
        )
    }
    fn scope(&self, tx: &Tx) -> Result<Scope> {
        self.active()?;
        let p = tx.get("projects", self.project)?;
        ensure!(
            p["permission"].as_i64() == Some(self.permission) && p["id"] == self.project,
            "Project access changed. Reopen plugin setup."
        );
        let global = tx.get("settings", "global")?;
        ensure!(
            !yes(&global, "maintenancePending") && !yes(&global, "pluginSafeMode"),
            "Plugin management is paused during maintenance or safe mode."
        );
        let policy = Policy::load(tx, &p, None)?;
        policy.require(Operation::Read, true)?;
        ensure!(
            policy.trusted,
            "Review this folder under Projects and trust before managing integrations."
        );
        let busy = tx
            .scoped("runs", self.project, None)?
            .iter()
            .any(|r| crate::intent::active(s(r, "status")))
            || tx
                .scoped("tasks", self.project, None)?
                .iter()
                .any(|v| yes(v, "committing"));
        let stamp = hash(
            json!([
                self.key(),
                p["name"],
                p["root"],
                p["folderId"],
                p["kind"],
                p["personal"],
                p["trustId"],
                p["preferencesRevision"],
                p["plugins"],
                p["pluginDenied"],
                p["extensionMatch"],
                p["extensionDigest"],
                p["connector"],
                p["connectorTaskGrant"],
                policy.denied,
                global["preferencesRevision"],
                global["bundledToolsDisabled"],
                global["pluginPackages"]
            ])
            .to_string(),
        );
        Ok(Scope {
            p,
            global,
            policy,
            stamp,
            busy,
        })
    }
    fn snapshot(&self) -> Result<Scope> {
        self.h.write(|tx| self.scope(tx))
    }
}

struct Ticket {
    owner: String,
    deadline: Instant,
    stamp: String,
    proof: String,
    target: Target,
    exclusive: bool,
}

static TICKETS: LazyLock<Mutex<HashMap<String, Ticket>>> = LazyLock::new(Default::default);
static REVIEW: Mutex<()> = Mutex::new(());

fn register(ticket: Ticket) -> Result<String> {
    let mut all = TICKETS.lock().map_err(|_| anyhow::anyhow!(STALE))?;
    all.retain(|_, v| v.deadline > Instant::now());
    ensure!(
        all.len() < 256 && all.values().filter(|v| v.owner == ticket.owner).count() < 64,
        "Finish or cancel pending plugin reviews first."
    );
    let token = id();
    all.insert(token.clone(), ticket);
    Ok(token)
}
fn take(view: &ContextView, token: &str) -> Result<Ticket> {
    let mut all = TICKETS.lock().map_err(|_| anyhow::anyhow!(STALE))?;
    ensure!(all.get(token).is_some_and(|v| v.owner == view.key()), STALE);
    let ticket = all.remove(token).context(STALE)?;
    ensure!(ticket.deadline > Instant::now(), STALE);
    Ok(ticket)
}

struct Review<'a> {
    view: &'a ContextView<'a>,
    ticket: &'a Ticket,
}
impl Review<'_> {
    fn checked(&self, tx: &Tx) -> Result<Scope> {
        let scope = self.view.scope(tx)?;
        ensure!(
            scope.stamp == self.ticket.stamp && self.ticket.deadline > Instant::now(),
            STALE
        );
        ensure!(
            !self.ticket.exclusive || !scope.busy,
            "Wait for active work in this project to finish."
        );
        Ok(scope)
    }
    fn recheck(&self) -> Result<()> {
        self.view.h.write(|tx| self.checked(tx).map(drop))
    }
    fn fresh(&self) -> Result<(Scope, Proposal)> {
        let scope = self.view.h.write(|tx| self.checked(tx))?;
        let plan = plan::build(self.view, &scope, &self.ticket.target)?;
        ensure!(plan.available() && plan.proof() == self.ticket.proof, STALE);
        self.recheck()?;
        Ok((scope, plan))
    }
}

fn propose(view: &ContextView, target: Target) -> Result<Value> {
    let scope = view.snapshot()?;
    let _pin = crate::projects::identity::pin(&scope.p)?;
    let plan = plan::build(view, &scope, &target)?;
    let mut out = json!({
        "plugin":target.plugin,"action":target.action,"title":if target.package.is_empty(){target.name()?.to_owned()}else{format!("{} · {}",target.name()?,target.package)},
        "status":plan.status,"steps":plan.steps,"requiresApproval":plan.approval(),
        "available":plan.available(),"needsChange":plan.needs_change,
        "ticket":"","expires":0
    });
    if !plan.settings.is_empty() {
        out["settings"] = json!(plan.settings);
    }
    if plan.available() {
        ensure!(view.snapshot()?.stamp == scope.stamp, STALE);
        let token = register(Ticket {
            owner: view.key(),
            deadline: Instant::now() + LIFETIME,
            stamp: scope.stamp,
            proof: plan.proof(),
            target,
            exclusive: plan.exclusive(),
        })?;
        out["ticket"] = json!(token);
        out["expires"] = json!(now() + LIFETIME.as_millis() as i64);
    }
    Ok(out)
}

fn apply(
    view: &ContextView,
    ticket: Ticket,
    approve: &dyn Fn(&str, &str) -> Result<()>,
) -> Result<Value> {
    let _serial = if ticket.exclusive {
        Some(
            REVIEW
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another plugin review is in progress."))?,
        )
    } else {
        None
    };
    let review = Review {
        view,
        ticket: &ticket,
    };
    let (mut scope, mut plan) = review.fresh()?;
    let _pin = crate::projects::identity::pin(&scope.p)?;
    if plan.native_prompt() {
        approve(
            "Review integration setup",
            &plan.message(&scope, &ticket.target)?,
        )?;
        (scope, plan) = review.fresh()?;
    }
    review.recheck()?;
    let result = plan::perform(&review, &scope, &plan)?;
    view.active()?;
    let current = view.snapshot()?;
    let after = plan::build(view, &current, &ticket.target)?;
    let mut status = after.status;
    if let Some(text) = result["verified"].as_str() {
        status["verified"] = json!(text);
    }
    if let Some(s) = result.get("status").filter(|s| s.is_object()) {
        status = s.clone();
    }
    let mut out = json!({"summary":result["summary"],"status":status});
    let settings = result["settings"].as_str().unwrap_or(plan.settings);
    if !settings.is_empty() {
        out["settings"] = json!(settings);
    }
    Ok(out)
}

pub(crate) fn dispatch(
    h: &Harness,
    project: &str,
    permission: i64,
    input: &Value,
    visible: &dyn Fn() -> bool,
) -> Result<Value> {
    let view = ContextView {
        h,
        project,
        permission,
        visible,
    };
    view.active()?;
    ensure!(
        serde_json::to_vec(input)?.len() <= 1024,
        "Unexpected plugin setup input."
    );
    match serde_json::from_value::<Input>(input.clone())
        .map_err(|_| anyhow::anyhow!("Choose a supported plugin setup request."))?
    {
        Input::Inventory {} => mcp::inventory(&view),
        Input::TaskAccess { enabled } => {
            crate::connector::lookup::task_access(h, project, permission, enabled, visible)
        }
        Input::Plan {
            plugin,
            action,
            mode,
            package_id,
        } => propose(&view, Target::new(plugin, action, mode, package_id)?),
        Input::Cancel { ticket } => {
            take(&view, &ticket)?;
            Ok(json!({"cancelled":true}))
        }
        Input::Apply { ticket } => apply(&view, take(&view, &ticket)?, &crate::roblox::confirm),
    }
}

#[cfg(test)]
pub(crate) fn review_project_switch(
    h: &Harness,
    project: &str,
    permission: i64,
    plugin: &str,
    approve: &dyn Fn(&str, &str) -> Result<()>,
) -> Result<Value> {
    ensure!(
        matches!(plugin, "extension" | "connector"),
        "Only project integration switches can be reviewed here."
    );
    let view = ContextView {
        h,
        project,
        permission,
        visible: &|| true,
    };
    let plan = propose(
        &view,
        Target::new(plugin.into(), "enable".into(), "write".into(), None)?,
    )?;
    ensure!(
        yes(&plan, "available"),
        "Project switch unavailable. Review the registration, trust and project match."
    );
    let ticket = take(&view, s(&plan, "ticket"))?;
    let (_, review) = Review {
        view: &view,
        ticket: &ticket,
    }
    .fresh()?;
    ensure!(
        matches!(
            review.effect,
            Effect::Setting {
                target: "project",
                key: "plugins",
                ..
            } | Effect::Inspect
        ),
        "Review registration separately."
    );
    apply(&view, ticket, approve)
}
