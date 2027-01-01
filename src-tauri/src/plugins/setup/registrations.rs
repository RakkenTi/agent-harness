//! Project switches and bundled packages use the same policy, dependency
//! resolver, receipt validation and revisioned settings writes as Settings.
use super::*;
use crate::plugins::{self, enabled};
use plan::{state, yn};

pub(super) fn toggle(scope: &Scope, t: &Target, p: &mut Proposal) {
    let on = t.action == "enable";
    let key = t.plugin.as_str();
    let project = &scope.p;
    if enabled(project, key) == on {
        p.step("The project switch already has the requested value.");
        return;
    }
    let mut switches = project["plugins"].clone();
    if !switches.is_null() && !switches.is_object() {
        p.block("plugins", "Review the current project preferences first.");
        return;
    }
    switches[key] = json!(on);
    if !on && matches!(key, "extension" | "connector") && yes(project, "connector") {
        p.block(
            "connector",
            "Disconnect the linked source separately before disabling this integration.",
        );
        return;
    }
    if key == "extension" && !on && yes(&switches, "connector") {
        p.block("plugins", "Disable the project connector first.");
        return;
    }
    if yes(&switches, "extension") || yes(&switches, "connector") {
        let granting = key == "extension" && on && !yes(&switches, "connector");
        if (!granting && !crate::extensions::authorized(project))
            || !yes(project, "extensionMatch")
            || plugins::require_match(project).is_err()
        {
            p.block(
                "plugins",
                "Review the matching adapter version before changing any project switches.",
            );
            return;
        }
        let info = crate::extensions::metadata();
        p.native_detail = format!(
            "Local adapter {} {}\nCapabilities {}\nReviewed SHA-256 {}\nProject guidance and checks can affect workers. Links and publishing need separate approval.",
            s(&info, "name"),
            s(&info, "version"),
            info["capabilities"],
            s(&info, "digest")
        );
    }
    p.needs_change = true;
    p.effect = Effect::Setting {
        target: "project",
        key: "plugins",
        value: switches,
    };
    p.step(if on {
        "Enable this integration for this project only. Preserve other plugin settings."
    } else {
        "Disable this integration for this project only. Keep the installed files."
    });
    if key == "roblox" && !on {
        p.step("Disconnect active Studio and Rojo sessions for this project.");
    }
}

pub(super) fn files(scope: &Scope, t: &Target) -> Result<Proposal> {
    let on = enabled(&scope.p, "files");
    let pin = plugins::pin(&scope.p)?;
    let mut p = Proposal::new(
        state(
            "bundled",
            yn(on),
            "built in",
            "local only",
            "catalog checked",
        ),
        pin,
    );
    if matches!(t.action.as_str(), "enable" | "disable") {
        toggle(scope, t, &mut p)
    } else {
        p.step("Check the output checklist in the bundled catalog. It uses assigned output metadata and needs no external service.");
        if !on {
            p.step("The current project has it disabled. Request enable separately.");
        }
    }
    Ok(p)
}

pub(super) fn adapter(view: &ContextView, scope: &Scope, t: &Target) -> Result<Proposal> {
    let project = &scope.p;
    let connector = t.plugin == "connector";
    let mut p = Proposal::new(
        state("unknown", "no", "unknown", "unverified", "pending"),
        Value::Null,
    );
    if connector
        && (!enabled(project, "extension")
            || !scope.permits(&[Operation::ConnectorRead])
            || plugins::require_match(project).is_err()
            || crate::extensions::connector().is_err())
    {
        p.block(
            "plugins",
            "Review the matching project adapter and connector permissions first.",
        );
        return Ok(p);
    }
    // No names, paths, digests, instruction text or account metadata are sent
    // to chat. The operator sees the exact identity only in native approval.
    let local = crate::desktop::adapter_action(view.h, project, "inspect", view.visible)?;
    let installed = yes(&local, "installed");
    let loaded = yes(&local, "running");
    let active = yes(&local, "enabled");
    let matches =
        loaded && yes(project, "extensionMatch") && plugins::require_match(project).is_ok();
    let on = enabled(project, &t.plugin) && matches;
    let tasks = connector
        && on
        && view.h.write(|tx| {
            let current = view.scope(tx)?;
            ensure!(current.stamp == scope.stamp, STALE);
            Ok(crate::connector::lookup::task_only(tx, &current.p))
        })?;
    p.revision = json!([local["digest"], active, loaded, matches, tasks]);
    p.status = state(
        yn(installed),
        if on {
            "project"
        } else if active && !loaded {
            "restart required"
        } else {
            "no"
        },
        if matches {
            "folder matched"
        } else if loaded {
            "folder review needed"
        } else {
            "inactive"
        },
        if !connector {
            "local only"
        } else if on && yes(project, "connector") {
            "approved, reachability unknown"
        } else if tasks {
            "task-list access only, reachability unknown"
        } else {
            "no"
        },
        if installed {
            "registration checked"
        } else {
            "none"
        },
    );
    if t.action == "verify" {
        p.step("Check the local registration and matching project consent only. No linked data will be fetched.");
    } else if !installed {
        if t.action == "setup" && !connector {
            p.effect = Effect::Adapter("install");
            p.needs_change = true;
            p.step("Choose a trusted local adapter JSON file. Review its digest and capabilities in the native window before installation for this account.");
            p.step("The adapter starts disabled. Enable and restart separately, then authorize a matching project.");
        } else {
            p.block(
                "plugins",
                "No local adapter is installed. Request project adapter setup to review a file.",
            );
        }
    } else if t.action == "enable" && !active && !connector {
        p.effect = Effect::Adapter("enable");
        p.needs_change = true;
        p.step("Enable the installed adapter for this Windows account on the next launch. Keep individual project approvals unchanged.");
    } else if !active || !loaded {
        p.block("plugins",if active{"Restart the desktop to load the enabled adapter before reviewing project access."}
            else{"The local registration is disabled. Enable it separately, then restart before changing project access."});
    } else if !matches {
        p.block(
            "projects",
            "Refresh the matching project folder before authorizing this adapter.",
        );
    } else if matches!(t.action.as_str(), "enable" | "disable") {
        toggle(scope, t, &mut p);
    } else if !on {
        p.block("plugins","The registration is intact. Request enable separately to review this project's access.");
    } else if connector {
        p.settings = "connector";
        p.step("Review the connection and approved sources in the connector panel. No connection is made automatically.");
    } else {
        p.step("Verify the current registration and project match. Keep installed versions and explicit permissions.");
        p.settings = "plugins";
    }
    Ok(p)
}

const INVENTORY: &str = "local.inventory";
const PATHS: &str = "local.portable";
fn install(key: &str) -> Value {
    json!({"api":plugins::API,"op":"install","id":key,"version":if key==INVENTORY{"1.1.0"}else{"1.0.0"}})
}
pub(super) fn package(scope: &Scope, t: &Target) -> Result<Proposal> {
    let key = t.plugin.as_str();
    let all = &scope.global["pluginPackages"];
    let row = &all[key];
    let present = row.is_object();
    let held = yes(&scope.p["pluginDenied"], key);
    let enabled = yes(row, "enabled");
    let valid = plugins::compatible_profile(&scope.global).is_ok();
    let mut p = Proposal::new(
        state(
            yn(present),
            if held { "project hold" } else { yn(enabled) },
            if present && valid {
                "saved limits"
            } else {
                "pending"
            },
            "local only",
            if !valid {
                "review needed"
            } else if present {
                "catalog and dependencies"
            } else {
                "not installed"
            },
        ),
        row.clone(),
    );
    let op = t.action.as_str();
    let mut changes = vec![];
    if !valid {
        p.block("plugins","Review the damaged package or dependency in Settings. Keep current limits, versions and backups.");
    } else if op == "verify" {
        p.step("Check embedded versions, rollback entries, saved limits and dependencies locally.");
    } else if held {
        p.block(
            "plugins",
            "This project has an explicit package hold. Review it in Settings.",
        );
    } else if op == "setup" && !present {
        if key == PATHS && all[INVENTORY].is_null() {
            if yes(&scope.p["pluginDenied"], INVENTORY) {
                p.block(
                    "plugins",
                    "The required Asset inventory package has a project hold.",
                );
                return Ok(p);
            }
            changes.push(install(INVENTORY));
            p.step("Include the required Asset inventory package in the same review.");
        }
        changes.push(install(key));
        p.step("Install the reviewed built-in package for this desktop profile. Newly installed packages start disabled.");
    } else if !present {
        p.block(
            "plugins",
            "This package is absent. Request setup to install it after review.",
        );
    } else if op == "configure" {
        p.settings = "plugins";
        p.step("Check saved preferences. Choose an explicit package limit under Install packages.");
    } else if matches!(op, "enable" | "disable") && enabled != (op == "enable") {
        if op == "enable"
            && key == PATHS
            && (!yes(&all[INVENTORY], "enabled") || yes(&scope.p["pluginDenied"], INVENTORY))
        {
            p.block(
                "plugins",
                "Enable the required Asset inventory package separately first.",
            );
            return Ok(p);
        }
        changes.push(json!({"api":plugins::API,"op":op,"id":key}));
        p.step("Change package availability for all projects in this profile. Project holds stay in force.");
        if op == "disable" && key == INVENTORY && yes(&all[PATHS], "enabled") {
            p.step("This also disables Portable filenames, which depends on Asset inventory.");
        }
    } else {
        p.step(
            "The package is intact. Preserve its installed version, limits and current enablement.",
        );
    }
    if !changes.is_empty() {
        for value in &changes {
            if let Some(info) = plugins::prompt("global", value)? {
                p.native_detail.push_str(&info);
                p.native_detail.push('\n');
            }
        }
        p.effect = Effect::Setting {
            target: "global",
            key: "pluginPackages",
            value: json!(changes),
        };
        p.needs_change = true;
    }
    Ok(p)
}

pub(super) fn save(review: &Review, target: &str, key: &str, value: &Value) -> Result<Value> {
    let h = review.view.h;
    let t = &review.ticket.target;
    h.write(|tx| {
        let scope = review.checked(tx)?;
        scope.policy.require(Operation::InstallLocal, true)?;
        let mut revision = n(
            if target == "global" {
                &scope.global
            } else {
                &scope.p
            },
            "preferencesRevision",
        );
        // A bundled dependency and its dependent commit together, or not at all.
        for value in value
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(std::slice::from_ref(value))
        {
            let req = crate::Request {
                id: id(),
                project: review.view.project.to_owned(),
                chat: String::new(),
                branch: String::new(),
                expected: 0,
                action: crate::Action::Configure {
                    target: target.into(),
                    key: key.into(),
                    value: value.clone(),
                    version: revision,
                },
            };
            let changed = crate::settings::save(tx, &req, target, key, value, revision, true)?;
            revision = n(&changed, "preferencesRevision");
        }
        Ok(())
    })?;
    if t.plugin == "roblox" && t.action == "disable" {
        crate::roblox::disconnect(review.view.project);
    }
    Ok(json!({"summary":match t.action.as_str(){
        "enable"=>"Enabled the reviewed integration. Connection and tool approvals remain separate.",
        "disable"=>"Disabled the reviewed integration. Installed files were kept.",
        _=>"Installed the reviewed package selection disabled. Enable each package separately.",
    }}))
}
