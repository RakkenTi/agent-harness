use super::*;

#[derive(Serialize)]
pub(super) enum Effect {
    Blocked,
    Inspect,
    Creative(&'static str),
    ProviderHandoff,
    Editor(String),
    Roblox,
    RobloxRead,
    RojoPicker,
    Adapter(&'static str),
    Setting {
        target: &'static str,
        key: &'static str,
        value: Value,
    },
    Mcp {
        op: &'static str,
        digest: String,
    },
}

#[derive(Serialize)]
pub(super) struct Proposal {
    pub status: Value,
    pub steps: Vec<String>,
    pub settings: &'static str,
    pub effect: Effect,
    pub needs_change: bool,
    // Host-only revision, e.g. the selected Studio session generation.
    pub revision: Value,
    pub native_detail: String,
}

pub(super) fn state(
    installed: &str,
    enabled: &str,
    configured: &str,
    connected: &str,
    verified: &str,
) -> Value {
    json!({"installed":installed,"enabled":enabled,"configured":configured,"connected":connected,"verified":verified})
}
pub(super) fn yn(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

impl Proposal {
    pub(super) fn new(status: Value, revision: Value) -> Self {
        Self {
            status,
            revision,
            steps: vec![],
            settings: "",
            effect: Effect::Inspect,
            needs_change: false,
            native_detail: String::new(),
        }
    }
    pub(super) fn step(&mut self, text: &str) {
        self.steps.push(text.to_owned());
    }
    pub(super) fn block(&mut self, settings: &'static str, text: &str) {
        self.effect = Effect::Blocked;
        self.settings = settings;
        self.needs_change = false;
        self.step(text);
    }
    pub(super) fn available(&self) -> bool {
        !matches!(self.effect, Effect::Blocked)
    }
    pub(super) fn approval(&self) -> bool {
        !matches!(
            self.effect,
            Effect::Blocked
                | Effect::Inspect
                | Effect::RobloxRead
                | Effect::Mcp { op: "health", .. }
        )
    }
    pub(super) fn exclusive(&self) -> bool {
        self.approval()
    }
    pub(super) fn native_prompt(&self) -> bool {
        matches!(
            self.effect,
            Effect::Setting { .. }
                | Effect::Creative(_)
                | Effect::ProviderHandoff
                | Effect::Roblox
                | Effect::Mcp { op: "disable", .. }
        )
    }
    pub(super) fn proof(&self) -> String {
        hash(serde_json::to_vec(self).expect("serializable plan"))
    }
    pub(super) fn message(&self, scope: &Scope, t: &Target) -> Result<String> {
        let root = s(&scope.p, "root");
        ensure!(
            !root
                .chars()
                .any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
            "Review this project in Settings."
        );
        Ok(format!(
            "{} · {}\nProject folder\n{root}\n\n{}\n\n{}\n\nContinue with this action?",
            t.name()?,
            t.action,
            self.steps.join("\n"),
            self.native_detail
        ))
    }
}

pub(super) fn build(view: &ContextView, scope: &Scope, t: &Target) -> Result<Proposal> {
    use Operation::*;
    let mut p = match t.plugin.as_str() {
        "studio" | "wiki" | "voice" | "mesh" => {
            companions::creative(scope, t, crate::desktop::creative_status())
        }
        "godot" | "blender" => companions::editor(view, scope, t)?,
        "roblox" | "rojo" | "open-cloud" => companions::roblox(view, scope, t)?,
        "files" => registrations::files(scope, t)?,
        "extension" | "connector" => registrations::adapter(view, scope, t)?,
        "local.inventory" | "local.portable" => registrations::package(scope, t)?,
        "mcp" => mcp::preview(view, scope, t)?,
        _ => bail!("Unknown integration."),
    };
    if t.read_only && (t.action != "verify" || p.approval()) {
        p.steps.clear();
        p.block(
            "",
            "Read-only mode allows local checks only. Nothing will be launched or changed.",
        );
    } else if p.exclusive() && scope.busy {
        p.block(
            "",
            "Finish active work in this project before applying this plan.",
        );
    } else if p.approval() && t.action != "verify" && !scope.permits(&[InstallLocal]) {
        p.block(
            "projects",
            "Local changes are restricted. Review the project permissions.",
        );
    }
    if p.steps.is_empty() {
        p.step("Inspect local status again. No tool will run.");
    }
    Ok(p)
}

pub(super) fn perform(review: &Review, scope: &Scope, plan: &Proposal) -> Result<Value> {
    let view = review.view;
    let t = &review.ticket.target;
    let p = &scope.p;
    let result = match &plan.effect {
        Effect::Blocked => bail!(STALE),
        Effect::Inspect if matches!(t.plugin.as_str(), "voice" | "mesh" | "open-cloud") => {
            json!({"summary":plan.steps.join(" ")})
        }
        Effect::Inspect => {
            json!({"summary":"Checked the current local state. No changes were made."})
        }
        Effect::Setting { target, key, value } => registrations::save(review, target, key, value)?,
        Effect::Creative(action) => {
            let state = crate::desktop::creative_action(view.h, p, action)?;
            let message = match *action {
                "disable" => "Disabled the bundled creative tools for this desktop profile.",
                "enable" => {
                    "Enabled the verified creative tools for this desktop profile. Editor and account permissions are unchanged."
                }
                _ if yes(&state, "disabled") => {
                    "Restored the missing bundled files. The creative tools remain disabled."
                }
                _ => {
                    "Verified the bundled files and restored missing packages. Existing settings were kept."
                }
            };
            json!({"summary":message})
        }
        Effect::ProviderHandoff => {
            crate::desktop::provider_handoff(view.h, &t.plugin, &|| review.recheck())?;
            companions::provider_receipt(&t.plugin)?
        }
        Effect::Editor(revision) => {
            super::super::editors::apply(view.h, p, &t.plugin, &t.action, revision, &|| {
                review.recheck()
            })?
        }
        Effect::Roblox | Effect::RobloxRead | Effect::RojoPicker => {
            crate::roblox::setup(view.h, p, &t.plugin, &t.action)?
        }
        Effect::Adapter(action) => {
            let after =
                crate::desktop::adapter_action(view.h, p, action, &|| review.recheck().is_ok())?;
            let summary = if yes(&after, "cancelled") {
                "Adapter review cancelled. No registration changed."
            } else {
                match *action {
                    "install" => {
                        "Installed the reviewed adapter disabled. Enable it separately, then restart and authorize only the matching project."
                    }
                    "enable" => {
                        "Enabled the adapter for the next launch. Restart the desktop and review the matching project."
                    }
                    _ => {
                        "Disabled the adapter for the next launch. Restart to unload the current version."
                    }
                }
            };
            json!({"summary":summary})
        }
        Effect::Mcp { op, digest } => mcp::run(review, op, digest)?,
    };
    if plan.approval() {
        let event = if matches!(plan.effect, Effect::ProviderHandoff) {
            "local helper started · account unverified"
        } else {
            "review completed"
        };
        view.h.write(|tx| {
            tx.audit(
                &json!({"project":view.project}),
                "Plugin setup",
                &format!("{} · {} · {event}", t.plugin, t.action),
            )
        })?;
    }
    Ok(result)
}
