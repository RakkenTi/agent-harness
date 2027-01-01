use super::*;

pub(in crate::portable::desktop::companions) fn holds(desk: &Desk) -> Result<Vec<String>> {
    let mut q = desk
        .db
        .prepare("SELECT route FROM companion_route_holds ORDER BY route")?;
    Ok(q.query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

pub(in crate::portable::desktop::companions) fn blocked(
    desk: &Desk,
    route: Launch,
) -> Result<bool> {
    if preference(desk, None)? {
        return Ok(true);
    }
    let held = holds(desk)?;
    let name = match route {
        Launch::Tool(None) | Launch::Browser(None) => return Ok(!held.is_empty()),
        Launch::Browser(Some(WorkspaceTarget::Studio)) => "studio",
        Launch::Browser(Some(WorkspaceTarget::Wiki)) => "wiki",
        Launch::Browser(Some(WorkspaceTarget::Voice)) => "voice",
        Launch::Browser(Some(WorkspaceTarget::Meshy)) => "mesh",
        Launch::Tool(_) => route.route().0,
    };
    Ok(held.iter().any(|v| v == name))
}
pub(super) fn target(plugin: &str) -> Option<Launch> {
    Some(match plugin {
        "blender" => Launch::Tool(Some(ToolTarget::Blender)),
        "godot" => Launch::Tool(Some(ToolTarget::Godot)),
        "studio" => Launch::Browser(Some(WorkspaceTarget::Studio)),
        "wiki" => Launch::Browser(Some(WorkspaceTarget::Wiki)),
        "voice" => Launch::Tool(Some(ToolTarget::Voice)),
        "mesh" => Launch::Tool(Some(ToolTarget::Mesh)),
        _ => return None,
    })
}
pub(super) fn title(route: Launch) -> String {
    let name = match route {
        Launch::Tool(Some(ToolTarget::Blender)) => "Blender",
        Launch::Tool(Some(ToolTarget::Godot)) => "Godot",
        _ => route.route().2,
    };
    name.to_owned()
}

fn display(
    statuses: [Status; 2],
    disabled: bool,
    held: bool,
    ready: bool,
    runtime: bool,
    editor: bool,
) -> Value {
    let installed = if ready {
        "Verified bundled files"
    } else if statuses.contains(&Status::Removed) {
        "Set aside"
    } else if statuses.contains(&Status::Changed) || statuses.contains(&Status::Conflict) {
        "Review existing files"
    } else {
        "Missing package files"
    };
    let enabled = if disabled {
        "All creative tools disabled"
    } else if held {
        "Disabled on this device"
    } else if !ready {
        "Not launchable"
    } else {
        "Allowed on this device"
    };
    let configured = if !ready {
        "Package unavailable"
    } else if !runtime {
        "Launcher unavailable"
    } else if editor {
        "Check in editor setup"
    } else {
        "Local entry point available"
    };
    json!({"installed":installed,"enabled":enabled,"configured":configured,
        "connected":"No connection checked","verified":if ready {"Local package files only"}else{"Incomplete"}})
}

fn account_review(decision: &mut Decision, account: Account) {
    decision.effect = Some(Effect::Inspect);
    decision.settings = account.settings();
    decision.status["enabled"] = json!("Browser access available");
    decision.status["configured"] = json!("Optional browser sign-in");
    decision.status["connected"] = json!(account.summary());
    decision.steps.push(account.guidance().into());
}

// Suno is a Settings panel only. No Launch target, route hold, package
// restore or account command may be inferred from an account request.
pub(super) fn suno(desk: &Desk, base: &Profile<'_>, kits: &[Kit<'_>; 2]) -> Result<Decision> {
    let statuses = states(base, kits)?;
    let ready = statuses == [Status::Ready; 2];
    let disabled = preference(desk, None)?;
    let held = holds(desk)?.iter().any(|key| key == "suno");
    let mut decision = Decision {
        title: "Suno".into(),
        settings: "plugins",
        steps: vec![],
        effect: None,
        status: display(statuses, disabled, held, ready, true, false),
        revision: json!([statuses, disabled, held, kits[0].pin, kits[1].pin]),
    };
    decision.status["installed"] = json!("Built-in account panel");
    if !statuses.contains(&Status::Removed) && !disabled && !held {
        account_review(&mut decision, Account::Suno);
        decision.status["verified"] = json!("Local session status only");
    } else {
        decision.steps.push("Review the shared creative tools first. Existing files, removals and disabled settings are unchanged.".into());
    }
    Ok(decision)
}

pub(super) fn inspect(
    desk: &Desk,
    base: &Profile<'_>,
    kits: &[Kit<'_>; 2],
    job: &Job,
    route: Launch,
) -> Result<Decision> {
    let statuses = states(base, kits)?;
    let disabled = preference(desk, None)?;
    let held = holds(desk)?.contains(&job.plugin);
    let editor = matches!(job.plugin.as_str(), "blender" | "godot");
    let (_, entry, label) = route.route();
    let index = usize::from(matches!(route, Launch::Tool(_)));
    let ready = statuses == [Status::Ready; 2] && kits[index].contains(entry);
    let runtime = if index == 0 {
        Path::new(if cfg!(target_os = "macos") {
            "/usr/bin/open"
        } else {
            "/usr/bin/gio"
        })
        .is_file()
    } else {
        crate::tool_runtime::available(base.path)
    };
    let mut result = Decision {
        title: title(route),
        settings: "plugins",
        steps: vec![],
        effect: None,
        status: display(statuses, disabled, held, ready, runtime, editor),
        revision: json!([statuses, disabled, held, runtime, kits[0].pin, kits[1].pin]),
    };
    let account = Account::plugin(&job.plugin);
    if let Some(account) = account
        && !disabled && !held && !statuses.contains(&Status::Removed)
        && !matches!(job.action, Goal::Enable | Goal::Disable)
    {
        account_review(&mut result, account);
        if job.action == Goal::Repair && statuses.contains(&Status::Missing)
            && !statuses.iter().any(|s| matches!(s, Status::Changed | Status::Conflict))
            && kits[index].contains(entry)
        {
            result.effect = Some(Effect::Restore);
            result.steps.push("Separate file repair restores missing shared packages only. Existing files and account preferences stay unchanged.".into());
        } else if !ready || !runtime {
            result.steps.push("The optional key helper needs verified local files and a desktop runtime. Existing files are unchanged.".into());
        }
        return Ok(result);
    }
    let step = match job.action {
        Goal::Disable if held => "Launches of this tool are already disabled.",
        Goal::Disable => {
            result.effect = Some(Effect::Hold(true));
            "Disable this tool’s launch in Agent Harness for all projects on this device. Keep the files, editor settings and other tools unchanged."
        }
        _ if statuses
            .iter()
            .any(|s| matches!(s, Status::Changed | Status::Conflict)) =>
        {
            "The active or inactive folders have changed. Preserve custom files and review the folders in Plugin settings. Nothing will be overwritten."
        }
        _ if statuses.contains(&Status::Removed) => {
            "The packages were set aside. Reinstate them in Plugin settings, then choose whether to enable launches."
        }
        _ if !kits[index].contains(entry) => {
            "The selected entry is missing from this build. Use a complete desktop package."
        }
        Goal::Repair if !ready => {
            result.effect = Some(Effect::Restore);
            "Restore only missing shared creative-tool folders from the app’s verified files. Keep all existing files and launch preferences. No tool will open."
        }
        Goal::Repair if !editor && account.is_none() => {
            "Both creative-tool packages match this desktop. No file repair is necessary."
        }
        Goal::Verify if !ready => {
            "Package verification is incomplete. Repair missing local files first."
        }
        Goal::Verify => {
            result.effect = Some(Effect::Inspect);
            if editor {
                editor::check_archive(&job.plugin, &kits[0])?;
                if job.mode == Access::Write
                    && !disabled
                    && !held
                    && let Some(program) = editor::discover(&job.plugin)
                {
                    result.steps.push(format!(
                        "Run the installed editor at {} in a temporary profile and sample scene.",
                        program.path.display()
                    ));
                    result.effect = Some(Effect::Probe(program));
                    "Check the bundled bridge in a background session. The editor receives a disposable project and profile. The temporary copy is removed afterwards."
                } else {
                    "Verify both packages and the editor add-on archive without starting an editor."
                }
            } else {
                "Verify both local packages and this entry point. No browser, tool or provider will be opened."
            }
        }
        _ if disabled => {
            "All launches are disabled in Plugin settings. Review that preference there first. This request cannot enable unrelated tools."
        }
        Goal::Enable if !ready => "Repair the missing package files before enabling this tool.",
        Goal::Enable if !held => {
            "This tool is already allowed on this device. Editor and account settings are separate."
        }
        Goal::Enable => {
            result.effect = Some(Effect::Hold(false));
            "Allow just this tool to launch in Agent Harness for all projects on this device. Nothing opens automatically."
        }
        _ if held => {
            "This tool is disabled. Ask to enable it separately before setup. No launch preference was changed."
        }
        _ if account.is_some() => "Review this account in Creative tools. No helper was launched.",
        _ if !runtime && (ready || !cfg!(target_os = "macos") || index == 0) => {
            if index == 0 {
                "The operating system browser launcher is unavailable."
            } else if cfg!(target_os = "macos") {
                "Check the packaged helper in Plugin settings."
            } else {
                "Check the system Python and Tk packages in your Linux installation."
            }
        }
        Goal::Setup | Goal::Configure | Goal::Repair => {
            if job.action == Goal::Repair {
                result.steps.push("Both packages match the app. No file repair is needed. You can inspect the integration in its own setup window.".into());
            }
            if !ready {
                result.steps.push("Restore only missing shared creative-tool folders. Preserve existing folders and all launch preferences.".into());
                result.effect = Some(Effect::RestoreAndOpen);
            } else {
                result.effect = Some(Effect::Open);
            }
            result.steps.push(format!("Open {label} on this device. No project path, chat text or account details will be passed to it."));
            match job.plugin.as_str() {
                "blender" => {
                    "Choose the Blender profile in the setup window. Review the add-on, install or update it with separate approval, then enable it in Blender."
                }
                "godot" => {
                    "Choose the Godot project in the setup window. Review and approve the add-on there, then enable it in Godot."
                }
                _ => {
                    "Your default browser opens a verified local page. Choose any files to work with there."
                }
            }
        }
    };
    result.steps.push(step.into());
    Ok(result)
}

pub(super) fn execute(
    desk: &Desk,
    base: &Profile<'_>,
    kits: &[Kit<'_>; 2],
    plan: &Pending,
    recheck: impl Fn() -> Result<()>,
) -> Result<Value> {
    let job = &plan.job;
    let route = target(&job.plugin).ok_or_else(|| anyhow::anyhow!(STALE))?;
    let effect = plan
        .decision
        .effect
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!(STALE))?;
    if matches!(effect, Effect::Restore | Effect::RestoreAndOpen) {
        recheck()?;
        ensure!(kits::restore(base, kits, false)?);
        remember(desk, kits, env!("CARGO_PKG_VERSION"))?;
    }
    let summary = match effect {
        Effect::Hold(hold) => {
            recheck()?;
            if *hold {
                ensure!(
                    desk.db.execute(
                        "INSERT INTO companion_route_holds(route) VALUES(?)",
                        [&job.plugin]
                    )? == 1
                );
                "Launches disabled only for the selected tool. Other tools and editor settings are unchanged."
            } else {
                ensure!(
                    desk.db.execute(
                        "DELETE FROM companion_route_holds WHERE route=?",
                        [&job.plugin]
                    )? == 1
                );
                "Launches enabled for the selected tool. No editor or provider was contacted."
            }
        }
        Effect::Restore => {
            "Restored the missing creative-tool files and preserved every launch preference."
        }
        Effect::Open | Effect::RestoreAndOpen => {
            ensure!(Account::plugin(&job.plugin).is_none(), STALE);
            let mut cmd = prepare(base, kits, route, blocked(desk, route)?)?;
            recheck()?;
            let mut child = cmd.spawn()?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            match job.plugin.as_str() {
                "blender" | "godot" => {
                    "Started the editor setup window. Select the intended destination and use Verify there. Editor installation and activation remain unconfirmed."
                }
                _ => {
                    "Sent the verified local page to the browser launcher. Browser rendering has not been checked."
                }
            }
        }
        Effect::Inspect => {
            recheck()?;
            ensure!(states(base, kits)? == [Status::Ready; 2]);
            if matches!(job.plugin.as_str(), "blender" | "godot") {
                "Verified both packages and every add-on archive member. No live editor or project was opened."
            } else {
                "Verified both package inventories and the selected local entry. Account access and live connectivity were not tested."
            }
        }
        Effect::Probe(_) | Effect::Extension { .. } => anyhow::bail!(STALE),
    };
    if !matches!(effect, Effect::Inspect) {
        invalidate();
    }
    let after = inspect(desk, base, kits, job, route)?;
    Ok(json!({"summary":summary,"status":after.status,"settings":after.settings}))
}
