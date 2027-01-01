use super::*;
use Operation::*;
use plan::{state, yn};

fn account_check(plugin: &str) -> Option<&'static str> {
    match plugin {
        "voice" => Some("In Voice Studio, choose Voices & balance → Check balance online."),
        "mesh" => Some("In Meshy, choose Save balance & prices and select a private folder for the snapshot."),
        _ => None,
    }
}

// The Settings launcher confirms process creation only. It cannot observe
// the masked prompt, a refused key, a balance or even a cancelled lookup.
pub(super) fn provider_receipt(plugin: &str) -> Result<Value> {
    let step = account_check(plugin).context(STALE)?;
    Ok(json!({
        "summary":format!("Local helper process started. Account access remains unverified in chat. {step} Enter a key only in its masked prompt. If the helper reports HTTP 401 or 403, access was blocked. Check the key and read permissions, then retry only the balance check in that window."),
        "verified":"local files and runtime only",
        "settings":"plugins"
    }))
}

pub(super) fn creative(scope: &Scope, t: &Target, kits: Option<Value>) -> Proposal {
    let check = account_check(&t.plugin);
    let tools = check.is_some();
    let disabled = scope
        .global
        .get("bundledToolsDisabled")
        .is_some_and(|v| v != false);
    let Some(kit) = kits else {
        let mut p = Proposal::new(
            state(
                "unknown",
                yn(!disabled),
                "unknown",
                "unverified",
                "unavailable",
            ),
            Value::Null,
        );
        p.block(
            "tools",
            "This build could not inspect both bundled packages. Check the desktop installation.",
        );
        return p;
    };
    let dirs = [s(&kit, "workspace"), s(&kit, "tools")];
    let changed = dirs
        .iter()
        .any(|s| !matches!(*s, "ready" | "missing" | "removed"));
    let removed = dirs.contains(&"removed");
    let missing = dirs.contains(&"missing");
    let runtime = !tools || yes(&kit, "runtime");
    let ready = dirs[0] == "ready" && (!tools || dirs[1] == "ready");
    let installed = if ready {
        "yes"
    } else if removed {
        "removed"
    } else if changed {
        "modified"
    } else {
        "incomplete"
    };
    let mut p = Proposal::new(
        state(
            installed,
            yn(!disabled),
            if !runtime {
                "runtime missing"
            } else if tools {
                "masked key prompt per action"
            } else {
                yn(ready)
            },
            if tools { "unknown in chat" } else { "local only" },
            if ready && tools && runtime {
                "local files and runtime only"
            } else if ready && tools {
                "local files only"
            } else if ready {
                "package receipts"
            } else {
                "incomplete"
            },
        ),
        kit.clone(),
    );
    p.needs_change = missing && !removed && !changed;
    let action = t.action.as_str();
    if action == "verify" {
        p.step("Checked the installed packages locally. No account access was tested.");
    } else if action == "disable" {
        if !disabled {
            p.effect = Effect::Creative("disable");
            p.needs_change = true;
            p.step("Disable all six bundled creative tools for this desktop profile. Keep project switches and files.");
        } else {
            p.step("The shared creative tools are already disabled.");
        }
    } else if changed {
        p.block("tools","A folder has custom or conflicting files. Review the local copies before changing anything.");
    } else if removed && action != "enable" {
        p.block("tools","The shared packages were explicitly removed. Only an approved enable request can restore them.");
    } else if action == "enable" && (disabled || missing || removed) {
        p.needs_change = true;
        p.effect = Effect::Creative("enable");
        if removed {
            p.step("Reinstate the intentionally removed packages from this installation.");
        }
        p.step("Restore missing packages and enable all six bundled creative tools for this desktop profile. Keep individual project switches.");
    } else if missing {
        p.effect = Effect::Creative("repair");
        p.step("Restore missing shared packages from this installation after verification. Keep existing files and disabled settings.");
    } else {
        p.step("Both shared packages are intact. Leave their files and preferences unchanged.");
        if disabled {
            p.settings = "tools";
            p.step("Use a separate enable request to lift the profile hold.");
        }
    }
    if tools && action == "verify" && (!ready || disabled) {
        p.settings = "tools";
        p.step(if disabled {
            "The shared tools are disabled. Review a separate enable request before using an account tool."
        } else if changed || removed {
            "Review the changed or removed packages in Settings before opening an account tool."
        } else {
            "Repair the missing packages before opening an account tool."
        });
    } else if !runtime {
        p.settings = "tools";
        p.step("Review the missing desktop runtime under Tools. This plan does not download or install a runtime.");
    } else if let Some(step) = check
        && ready && !disabled && matches!(action, "setup" | "configure" | "repair" | "verify") {
        p.settings = "plugins";
        if t.read_only {
            p.step("Read-only review leaves the helper closed. To check access separately, request Configure in work mode. Keep keys out of chat.");
            return p;
        }
        if !scope.permits(&[Terminal, ConnectorRead, InstallLocal]) {
            p.block("projects", "Review terminal, connector read and local installation permissions before opening an account tool.");
            return p;
        }
        p.effect = Effect::ProviderHandoff;
        p.step("Approval starts the verified local helper with your Windows permissions. No project, chat or key is passed to it. Opening it does not contact a provider or spend credits.");
        p.step(step);
        p.step("Only enter a key in the helper’s masked prompt for this optional check. It is not saved. Cancel to stay offline. Check the result in that window.");
    }
    p
}

#[cfg(test)]
mod handoff_tests {
    use super::*;

    #[test]
    fn account_handoffs_require_an_enabled_ready_pair_and_separate_native_consent() -> Result<()> {
        let mut scope = Scope {
            p: json!({}),
            global: json!({}),
            policy: Policy { trusted: true, denied: Vec::new() },
            stamp: String::new(),
            busy: false,
        };
        let ready = json!({"workspace":"ready","tools":"ready","runtime":true});
        for id in ["voice", "mesh"] {
            let plan = |s: &Scope, op: &str, kit: Value| {
                let t = Target::new(id.into(), op.into(), "write".into(), None).unwrap();
                creative(s, &t, Some(kit))
            };
            let local = Target::new(id.into(), "verify".into(), "read".into(), None)?;
            let check = creative(&scope, &local, Some(ready.clone()));
            assert!(!check.approval() && !check.native_prompt());
            assert_eq!(check.status["connected"], "unknown in chat");
            assert!(check.steps.join(" ").contains("helper closed"));
            for op in ["setup", "configure", "repair", "verify"] {
                let open = plan(&scope, op, ready.clone());
                assert!(matches!(open.effect, Effect::ProviderHandoff));
                assert!(open.approval() && open.native_prompt() && !open.needs_change);
                assert!(open.steps.iter().any(|step| step.contains("masked prompt")));
                assert_ne!(open.proof(), check.proof());
            }
            let receipt = provider_receipt(id)?;
            assert_eq!(receipt["verified"], "local files and runtime only");
            let summary = s(&receipt, "summary");
            assert!(summary.contains(account_check(id).unwrap()) && summary.contains("unverified"));
            assert!(summary.contains("If the helper reports HTTP 401 or 403"));
            scope.global["bundledToolsDisabled"] = json!(true);
            assert!(!plan(&scope, "configure", ready.clone()).approval());
            assert!(!plan(&scope, "verify", ready.clone()).approval());
            scope.global["bundledToolsDisabled"] = json!(false);
            for denied in [ConnectorRead, Terminal, InstallLocal] {
                scope.policy.denied = vec![denied];
                assert!(!plan(&scope, "configure", ready.clone()).available());
                assert!(!plan(&scope, "verify", ready.clone()).available());
                assert!(creative(&scope, &local, Some(ready.clone())).available());
            }
            scope.policy.denied.clear();
            for name in ["changed", "conflict", "removed", "missing"] {
                let mut kit = ready.clone();
                kit["tools"] = json!(name);
                assert!(!plan(&scope, "verify", kit.clone()).approval());
                assert!(!matches!(plan(&scope, "repair", kit).effect, Effect::ProviderHandoff));
            }
            let mut no_runtime = ready.clone();
            no_runtime["runtime"] = json!(false);
            assert!(!plan(&scope, "verify", no_runtime.clone()).approval());
            assert!(!plan(&scope, "configure", no_runtime).approval());
        }
        assert!(provider_receipt("studio").is_err());
        Ok(())
    }

    #[test]
    fn open_cloud_checks_only_public_binding_states_without_a_second_prompt() {
        let unbound = json!({"configured":false});
        let bound = json!({"configured":true,"stale":false,"binding":"private-marker",
            "target":{"placeId":"private-destination"}});
        let current = cloud_status(&bound, &unbound);
        assert!(current.available() && !current.approval() && !current.native_prompt());
        assert_eq!(current.settings, "roblox-cloud");
        assert_eq!(current.status["configured"], "Development bound locally · Release unbound");
        assert_eq!(current.status["connected"], "not checked online");
        assert!(!serde_json::to_string(&current).unwrap().contains("private-"));
        assert!(!current.steps.join(" ").contains("blocked"));
        let stale = json!({"configured":true,"stale":true});
        for status in ["pending", "unknown"] {
            let mut waiting = bound.clone();
            waiting["last"] = json!({"receipt":{"status":status},"operation":"private-operation"});
            let interrupted = cloud_status(&stale, &waiting);
            assert_eq!(interrupted.status["configured"], "Development stale · Release pending result");
            assert_ne!(interrupted.proof(), current.proof());
            assert!(!serde_json::to_string(&interrupted).unwrap().contains("private-"));
            assert!(interrupted.steps.join(" ").contains("Creator Dashboard"));
        }
    }
}

fn project_gate(scope: &Scope, t: &Target, key: &str) -> Option<Proposal> {
    let applicable = match key {
        "godot" => scope.p["kind"] == "Godot",
        "roblox" => scope.p["kind"] == "Roblox" && !yes(&scope.p, "personal"),
        _ => true,
    };
    let enabled = super::super::enabled(&scope.p, key);
    let mut p = Proposal::new(
        state("bundled", yn(enabled), "unknown", "unverified", "pending"),
        Value::Null,
    );
    if !applicable {
        p.block(
            "projects",
            "Choose a matching project folder before reviewing this integration.",
        );
    } else if matches!(t.action.as_str(), "enable" | "disable") {
        if key == "roblox" && t.plugin != "roblox" {
            p.block("roblox","Rojo and Open Cloud share the Roblox Studio project switch. Ask to enable or disable Roblox Studio explicitly.");
        } else if t.action == "enable" && !scope.permits(&[Editor]) {
            p.block("projects", "Editor access is restricted for this project.");
        } else {
            registrations::toggle(scope, t, &mut p);
        }
    } else if !enabled {
        p.block("plugins","This project switch is off. Enable it separately before inspecting or configuring the integration.");
    } else {
        return None;
    }
    Some(p)
}

pub(super) fn editor(view: &ContextView, scope: &Scope, t: &Target) -> Result<Proposal> {
    if let Some(block) = project_gate(scope, t, &t.plugin) {
        return Ok(block);
    }
    let mut p = Proposal::new(
        state("unknown", "yes", "unknown", "unverified", "pending"),
        Value::Null,
    );
    if !scope.permits(&[Editor, Terminal]) {
        p.block(
            "projects",
            "Editor or terminal access is restricted. No application will run.",
        );
        return Ok(p);
    }
    let status = super::super::editors::inspect(view.h, &scope.p, &t.plugin)?;
    for key in ["installed", "configured", "connected", "verified"] {
        if status[key].is_string() {
            p.status[key] = status[key].clone();
        }
    }
    let rev = s(&status, "revision");
    p.revision = json!(rev);
    p.needs_change = yes(&status, "needsChange");
    if t.read_only {
        p.step("Check local editor metadata and existing receipts only. A live test requires separate approval.");
    } else if rev.is_empty() {
        p.block(
            "plugins",
            "The editor installation could not be identified. Review it in Plugins.",
        );
    } else {
        p.effect = Effect::Editor(rev.to_owned());
        p.step(match t.action.as_str(){
            "verify"=>"Review the editor binary, then launch an isolated check with a disposable project and profile.",
            "configure"=>"Select a local editor in the native picker and review its identity before saving the choice.",
            "repair"=>"Review the installed add-on and repair recognized missing files only. Keep customized files and activation preferences.",
            _=>"Review the exact bundled add-on and destination. Editor activation remains a separate choice.",
        });
    }
    Ok(p)
}

// Restrict the setup card to public state labels. The underlying protected
// receipts may contain destination and operation details for the Cloud UI.
fn cloud_status(development: &Value, release: &Value) -> Proposal {
    fn label(status: &Value) -> &'static str {
        if status["configured"] == false {
            "unbound"
        } else if status["configured"] != true || status["stale"] != false {
            "stale"
        } else if matches!(status["last"]["receipt"]["status"].as_str(), Some("pending" | "unknown")) {
            "pending result"
        } else {
            "bound locally"
        }
    }
    let states = [label(development), label(release)];
    let mut p = Proposal::new(
        state("bundled", "yes", &format!("Development {} · Release {}", states[0], states[1]),
              "not checked online", "local receipts only"),
        Value::Null,
    );
    p.settings = "roblox-cloud";
    p.step("Checked local Open Cloud bindings only. No key was read and no request was sent to Roblox.");
    if states.contains(&"stale") || states.contains(&"pending result") {
        p.step("Changes are blocked for stale or pending setups. Check Creator Dashboard for pending results before changing or forgetting any setup.");
    }
    if states.contains(&"unbound") {
        p.step("To add a binding, select the intended environment in Open Cloud and use its secure setup prompt.");
    }
    if states.contains(&"bound locally") {
        p.step("Choose Check destination in Open Cloud to approve an online check for a current binding.");
    }
    if states.contains(&"stale") || states.contains(&"bound locally") {
        p.step("For a stale binding or a rejected key, review Manage local key in Open Cloud before setting it up again.");
    }
    p
}

pub(super) fn roblox(view: &ContextView, scope: &Scope, t: &Target) -> Result<Proposal> {
    if let Some(block) = project_gate(scope, t, "roblox") {
        return Ok(block);
    }
    let mut p = Proposal::new(
        state("bundled", "yes", "unknown", "unverified", "pending"),
        Value::Null,
    );
    let cloud = t.plugin == "open-cloud";
    let rojo = t.plugin == "rojo";
    p.settings = if cloud {
        "roblox-cloud"
    } else if rojo {
        "roblox-rojo"
    } else {
        "roblox"
    };
    let permitted = if cloud {
        scope.permits(&[ConnectorRead])
    } else if rojo {
        scope.permits(&[Editor, Terminal])
    } else {
        scope.permits(&[Editor, Terminal, ConnectorRead])
    };
    if !permitted {
        p.block(
            "projects",
            "The required project permissions are restricted. No connection will be attempted.",
        );
        return Ok(p);
    }
    if cloud {
        let status = |environment: &str| {
            crate::roblox::dispatch(view.h, view.project, view.permission, "cloud.status", &json!({"environment":environment}))
        };
        return Ok(cloud_status(&status("development")?, &status("release")?));
    }
    if !rojo {
        let meta = crate::roblox::setup_status(&scope.p);
        p.status["installed"] = json!(yn(yes(&meta, "installed")));
        p.status["connected"] = meta["studio"].clone();
        p.status["verified"] = json!(if meta["studio"] == "connected" {
            "recent session"
        } else {
            "unverified"
        });
        p.revision = meta;
    }
    if rojo {
        if t.action == "verify" {
            p.step("Inspect the local Rojo configuration. No server will start.");
        } else {
            p.step("Open the native Rojo executable review. No download, sync or publishing is included.");
        }
        p.effect = if t.action == "verify" {
            Effect::RobloxRead
        } else {
            Effect::RojoPicker
        };
    } else if t.read_only {
        p.step("Read the latest local Studio status. No bridge or editor process will start.");
    } else {
        p.effect = Effect::Roblox;
        p.step("Verify the local Roblox Studio installation and launch or attach its MCP bridge for this project. Select a Studio session separately.");
        p.step("No project edits, tests, publishing, Cloud requests or purchases.");
    }
    Ok(p)
}
