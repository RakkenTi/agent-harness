mod checkpoint;
mod dictation;
mod machine;
mod tray_state;
mod workspace;
pub(crate) use workspace::editor_archive;
pub(crate) use workspace::recover::{creative_action, creative_status, install_offline};
pub(crate) use adapter_install::adapter_action;
mod adapter_install;
use crate::{Harness, Request, store::*};
use serde_json::{Value, json};
use std::{sync::atomic::Ordering, thread, time::Duration};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, State, WindowEvent,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

pub type Reply<T = Value> = Result<T, String>;
pub fn explain(e: anyhow::Error) -> String {
    crate::secrets::redact(&format!("{e:#}"))
}
#[tauri::command]
async fn provider_auth(h: State<'_, Harness>, provider: String, action: String) -> Reply<Value> {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h,true)?;
        crate::provider_auth::run(h.profile(), &provider, &action)
            .map(|status| json!({"status":status}))
            .map_err(|_| "Provider account action unavailable.".to_owned())
    }).await.map_err(|_| "Account action interrupted.".to_owned())?
}
#[tauri::command]
async fn google_status(h: State<'_, Harness>) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h,true)?;
        Ok(crate::google_status::check())
    }).await.map_err(|_| "Account check interrupted.".to_string())?
}
#[tauri::command]
async fn provider_check(h: State<'_, Harness>) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h,true)?;
        crate::provider_host::refresh(h.profile(),true).map_err(explain)
    }).await.map_err(|_| "Account check interrupted.".to_string())?
}
#[tauri::command]
async fn local_model(h: State<'_, Harness>, request: crate::local_model::Request) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h,true)?;
        crate::local_model::run(h.profile(),request).map_err(explain)
    }).await.map_err(|_| "Local model operation interrupted.".to_string())?
}
#[tauri::command]
async fn direct_api(h: State<'_, Harness>, request: crate::direct_api::Request) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h, true)?;
        crate::direct_api::run(h.profile(),request).map_err(explain)
    }).await.map_err(|_| "Account operation interrupted.".to_string())?
}
#[tauri::command]
async fn providers(h: State<'_, Harness>, request: Value) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h,request["op"]=="save")?;
        let db = h.db().map_err(explain)?;
        crate::provider_host::settings(h.profile(), &db, request).map_err(explain)
    }).await.map_err(|_| "Could not load provider settings.".to_string())?
}
#[tauri::command]
fn snapshot(h: State<'_, Harness>) -> Reply {
    h.snapshot().map_err(explain)
}
#[tauri::command]
async fn swarm_history(h: State<'_, Harness>, run: String) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::store::timeline::swarm(&h, &run).map_err(explain)
    })
    .await
    .map_err(|_| "Could not open swarm history.".to_string())?
}
#[tauri::command]
async fn event_history(
    h: State<'_, Harness>,
    project: String,
    chat: String,
    branch: String,
    run: String,
    task: Option<String>,
    before: Option<i64>,
    limit: Option<usize>,
) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = ipc(&h, false)?;
        timeline::page(
            &h,
            &project,
            &chat,
            &branch,
            &run,
            task.as_deref(),
            before,
            limit.unwrap_or(60),
        )
        .map_err(explain)
    })
    .await
    .map_err(|_| "Could not open event history.".to_string())?
}
#[tauri::command]
fn replay(h: State<'_, Harness>, after: i64) -> Reply {
    h.replay(after).map_err(explain)
}
#[tauri::command]
async fn dispatch(window: tauri::WebviewWindow, h: State<'_, Harness>, request: Request) -> Reply {
    let _operation = ipc(&h, true)?;
    let h = h.inner().clone();
    if matches!(
        &request.action,
        crate::Action::Configure { .. }
            | crate::Action::Publication { .. }
            | crate::Action::Goal { .. }
            | crate::Action::BoardRevisions { .. }
            | crate::Action::Memory { .. }
    ) && let Some(receipt) = h.recorded_request(&request).map_err(explain)?
    {
        return Ok(receipt);
    }
    let prompt = match &request.action {
        crate::Action::BoardRevisions { change } => {
            let project = h.project(&request.project).map_err(explain)?;
            Some(change.confirmation(&project).map_err(explain)?)
        }
        crate::Action::Send { text, options, .. } if options.hub.is_some() => {
            if let Some(receipt) = h.recorded_request(&request).map_err(explain)? {
                return Ok(receipt);
            }
            let p = h.project(&request.project).map_err(explain)?;
            let link = options.hub.as_ref().unwrap();
            link.require(h.profile()).map_err(explain)?;
            if let Some(edit)=&link.edit {
                h.write(|tx|crate::scheduler::validate_hub_edit(tx,&p,edit)).map_err(explain)?;
                Some(format!("Allow one isolated Hub edit in {}?\n\nProject alias {} · claim {} · fence {}\nExact local paths:\n{}\n\nThe worker and independent reviewer use project context and your usage limits. Working copies live in Harness storage. Only verified changes may be committed here. No push or file transfer is authorized. The Hub receives status and available usage. Stop if ownership changes.\n\n{}",
                    crate::process::display(std::path::Path::new(s(&p,"root"))),edit.alias,link.work,link.fence,edit.paths.join("\n"),text.chars().take(480).collect::<String>()))
            }else{
                Some(format!("Run one read-only request in {} under Hub claim {} (revision {})?\n\nThe selected model can use project context. Your usage limits still apply. The Hub receives status and available token totals only. Losing the claim stops this worker.\n\n{}",crate::process::display(std::path::Path::new(s(&p,"root"))), link.work,link.fence,text.chars().take(480).collect::<String>()))
            }
        }
        crate::Action::Send { text, options, .. }
            if options.access == "write" && crate::intent::folder_request(text)
                && crate::plan::routing::for_message(options, text).access == "write" =>
        {
            let p = h.project(&request.project).map_err(explain)?;
            Some(format!(
                "Allow working copies outside the requested folder?\n\nOnly verified changes go to this selected project:\n{}\n\nWorkers use separate folders in Harness storage. If you need all work confined to one folder, or the project above is wrong, choose No.\n\nContinue with isolated changes?",
                crate::process::display(std::path::Path::new(s(&p, "root")))
            ))
        }
        crate::Action::Publication { change } => h
            .release_prompt(&request.project, change)
            .map_err(explain)?,
        crate::Action::Goal { change } => {
            change.validate_text().map_err(explain)?;
            change.prompt(s(&h.project(&request.project).map_err(explain)?, "root"))
        }
        crate::Action::Memory { change } => {
            let old = h
                .write(|tx| tx.find("memory", &change.entry))
                .map_err(explain)?
                .unwrap_or_default();
            if change.layer == "global" || old["layer"] == "global" {
                Some(format!(
                    "Change memory shared across all projects?\n\n{} · {}\n{}\n\nProject details may be sent to future workers in other projects.",
                    change.op,
                    if change.key.is_empty() {
                        s(&old, "key")
                    } else {
                        &change.key
                    },
                    if change.text.is_empty() {
                        s(&old, "text")
                    } else {
                        &change.text
                    }
                ))
            } else {
                None
            }
        }
        crate::Action::Configure {
            target, key, value, ..
        } if target=="project" && key=="plugins" && (yes(value,"extension") || yes(value,"connector")) => {
            let info = crate::extensions::metadata();
            Some(format!("Allow {} {} for this project?\n\n{}\nProject guidance and scenario checks can affect workers. Connecting a data source and delivering builds require separate approval.\n\nReviewed digest {}",s(&info,"name"),s(&info,"version"),info["capabilities"],s(&info,"digest")))
        }
        crate::Action::Configure { target,key,value,.. } if key == "pluginPackages" => crate::plugins::prompt(target, value).map_err(explain)?,
        crate::Action::Configure {
            target, key, value, ..
        } if key == "denied" => Some(format!(
            "Change restrictions for {target}?\n\nBlocked operations will be {value}.\n\nOutstanding approvals in this scope will be invalidated."
        )),
        _ => None,
    };
    let consent = if let Some(reason) = prompt {
        if window.label() != "main" || !window.is_visible().unwrap_or(false) {
            return Err("Use the main window to confirm this change.".into());
        }
        let result = rfd::AsyncMessageDialog::new()
            .set_title("Review scope")
            .set_description(reason)
            .set_buttons(rfd::MessageButtons::YesNo)
            .set_level(rfd::MessageLevel::Warning)
            .show()
            .await;
        if result != rfd::MessageDialogResult::Yes {
            return Err("No change was made.".into());
        }
        true
    } else {
        false
    };
    let menu = matches!(&request.action,crate::Action::Configure{key,..} if key=="pauseProactive");
    let owner = window.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        crate::connector::lookup::dispatch(&h, request, consent, &|| {
            owner.label() == "main" && owner.is_visible().unwrap_or(false)
        }).map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?;
    if result.is_ok() && menu {
        sync_pause(window.app_handle());
    }
    result
}
#[tauri::command]
async fn startup(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    mode: Option<String>,
) -> Reply {
    let _operation = ipc(&h, mode.is_some())?;
    if let Some(choice) = &mode {
        if window.label() != "main" || !window.is_visible().unwrap_or(false) {
            return Err("Choose Windows sign-in options in the main window.".into());
        }
        let action = match choice.as_str() {
            "tray" => "Launch silently in the tray",
            "open" => "Open this workspace",
            "off" => "Remove this launcher from sign-in",
            _ => return Err("Choose a sign-in option.".into()),
        };
        if !cfg!(feature = "rehearsal") {
            let launcher = std::env::current_exe().map_err(|e| e.to_string())?;
            let answer = rfd::AsyncMessageDialog::new()
                .set_title("Windows sign-in")
                .set_description(format!(
                    "{action} at Windows sign-in for the current account?\n\n{}",
                    crate::process::display(&launcher)
                ))
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                .await;
            if answer != rfd::MessageDialogResult::Yes {
                return Err("No sign-in change was made.".into());
            }
        }
    }
    crate::background::startup::startup(&h, mode.as_deref()).map_err(explain)
}
#[tauri::command]
fn operating_status(h: State<'_, Harness>, project: String) -> Reply {
    h.operating_status(&project).map_err(explain)
}
#[tauri::command]
fn recall(h: State<'_, Harness>, project: String, chat: String) -> Reply {
    h.recall(&project, &chat).map_err(explain)
}
#[tauri::command]
async fn command_catalog(h: State<'_, Harness>, project: String) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || h.command_catalog(&project).map_err(explain))
        .await
        .map_err(|e| e.to_string())?
}
impl crate::addons::Host for Harness {
    fn with<T>(
        &self,
        request: &crate::addons::Request,
        run: impl FnOnce(&rusqlite::Connection) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        use crate::policy::{Operation, Policy};
        self.write(|tx| {
            let p = tx.get("projects", &request.project)?;
            anyhow::ensure!(
                p["permission"].as_i64() == request.permission && request.permission.is_some(),
                "Project access changed. Reopen extensions."
            );
            if !request.cleanup() {
                let policy = Policy::load(tx, &p, None)?;
                policy.require(Operation::Read, false)?;
                if !request.lists() {
                    anyhow::ensure!(
                        policy.trusted && !yes(&tx.get("settings", "global")?, "pluginSafeMode"),
                        "Enable trusted project extensions first."
                    );
                    policy.require(Operation::InstallLocal, true)?;
                    policy.require(Operation::Terminal, false)?;
                }
            }
            run(&tx.0)
        })
    }
}
fn setup_scope(h:&Harness, project:&Value, change:bool) -> anyhow::Result<()> {
    use crate::policy::{Operation, Policy};
    anyhow::ensure!(!h.0.stopping.load(Ordering::Acquire), "The desktop is closing.");
    h.write(|tx| {
        let p=tx.get("projects",s(project,"id"))?;
        anyhow::ensure!(["permission","root","folderId","trusted","trustId","personal","kind","preferencesRevision","plugins"].iter()
            .all(|k|p[*k]==project[*k]), "Project access changed. Review the plan again.");
        let settings=tx.get("settings","global")?;
        anyhow::ensure!(!yes(&settings,"maintenancePending") && !yes(&settings,"pluginSafeMode"),
            "Plugin management is paused.");
        let policy=Policy::load(tx,&p,None)?;
        policy.require(Operation::Read,true)?;
        if change {
            anyhow::ensure!(policy.trusted, "Trust this project before changing an integration.");
            policy.require(Operation::InstallLocal,true)?;
        }
        Ok(())
    })
}

#[tauri::command]
async fn creative_account(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    request: crate::creative_accounts::Request,
) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let visible = || window.label() == "main" && window.is_visible().unwrap_or(false)
            && !h.0.stopping.load(Ordering::Acquire);
        if !visible() {
            return Err("Review account access in the main window.".to_owned());
        }
        let _operation = ipc(&h, !request.passive())?;
        crate::creative_accounts::dispatch(request, || {
            visible() && h.write(|tx| {
                let settings = tx.get("settings", "global")?;
                Ok(settings.get("bundledToolsDisabled").is_none_or(|value| value == false))
            }).unwrap_or(false)
        })
    }).await.map_err(|_| "Check account status before trying again.".to_owned())?
}

#[tauri::command]
async fn plugin_setup(
    window: tauri::WebviewWindow, h: State<'_, Harness>, project:String, permission:i64, input:Value
) -> Reply {
    let h=h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let visible=||window.label()=="main" && window.is_visible().unwrap_or(false);
        if !visible(){return Err("Review integration setup in the main window.".to_owned())}
        let _guard=ipc(&h,true)?;
        crate::plugins::setup::dispatch(&h,&project,permission,&input,&visible).map_err(explain)
    }).await.map_err(|_|"Plugin setup interrupted. Check current status before trying again.".to_owned())?
}

#[tauri::command]
async fn roblox(
    window: tauri::WebviewWindow, h: State<'_, Harness>, project: String,
    permission: i64, op: String, input: Value
) -> Reply {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("Open the main window to review Roblox actions.".into());
    }
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h, true)?;
        crate::roblox::dispatch(&h, &project, permission, &op, &input).map_err(explain)
    })
    .await
    .map_err(|_| "Roblox operation interrupted. Inspect Studio before retrying.".to_string())?
}

#[tauri::command]
async fn addons(h: State<'_, Harness>, request: crate::addons::Request) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h, true)?;
        crate::addons::dispatch(&h, request).map_err(explain)
    })
    .await
    .map_err(|_| "Extension interrupted.".to_string())?
}

#[tauri::command]
async fn knowledge(h: State<'_, Harness>, request: crate::knowledge::Request) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h, true)?;
        crate::knowledge::dispatch(&h, request).map_err(explain)
    })
    .await
    .map_err(|_| "Project knowledge operation interrupted.".to_string())?
}

#[tauri::command]
async fn library(h: State<'_, Harness>, request: Value) -> Reply {
    let _operation = ipc(&h, true)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || crate::library::dispatch(&h, request).map_err(explain))
        .await
        .map_err(|_| "Library operation interrupted.".to_owned())?
}
#[tauri::command]
async fn preview_route(text: String, options: crate::intent::Options, limit: usize) -> Reply {
    tauri::async_runtime::spawn_blocking(move || {
        crate::plan::routing::preview(&text, &options, limit).map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn resolve_mode(text: String) -> crate::execution::Selection {
    crate::execution::resolve(crate::execution::Mode::Auto, "assistant", &text, &[], false)
}
#[tauri::command]
async fn review(
    h: State<'_, Harness>,
    project: String,
    request: crate::integration::review::ReviewRequest,
) -> Reply {
    let _operation = ipc(&h, true)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || h.review(&project, request).map_err(explain))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn open_external(
    h: State<'_, Harness>,
    project: String,
    task: String,
    tool: String,
    path: String,
    line: u32,
) -> Reply {
    let _operation = ipc(&h, true)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        h.external(&project, &task, &tool, &path, line)
            .map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn terminal(
    h: State<'_, Harness>,
    project: String,
    request: crate::terminal::TerminalRequest,
) -> Reply {
    let _operation = ipc(&h, !matches!(request.op.as_str(), "list" | "read" | "poll"))?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || h.terminal(&project, request).map_err(explain))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn capabilities(h: State<'_, Harness>, project: String) -> Reply {
    let _operation = ipc(&h, false)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || h.runtime_status(&project).map_err(explain))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn setup_tool(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    project: String,
    name: String,
) -> Reply {
    let _operation = ipc(&h, true)?;
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("Review local tools in the main window.".into());
    }
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        h.manual_tool(&project, &name, |message| {
            window.is_visible().unwrap_or(false)
                && rfd::MessageDialog::new()
                    .set_title("Review signed package")
                    .set_description(message)
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    == rfd::MessageDialogResult::Yes
        })
        .map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn quit(app: AppHandle) {
    checkpoint::request(&app)
}
#[tauri::command]
async fn release_preview(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    project: String,
    spec: crate::publication::Proposal,
) -> Reply {
    let _operation = ipc(&h, true)?;
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("Review publication in the main window.".into());
    }
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || h.preview_release(&project, spec).map_err(explain))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn release_folder() -> Option<String> {
    rfd::AsyncFileDialog::new()
        .set_title("Choose the release destination outside this project")
        .pick_folder()
        .await
        .map(|f| crate::process::display(f.path()))
}
#[tauri::command]
async fn pick_project() -> Option<String> {
    rfd::AsyncFileDialog::new()
        .set_title("Open a project folder")
        .pick_folder()
        .await
        .map(|f| crate::process::display(f.path()))
}
#[tauri::command]
fn refresh_index(h: State<'_, Harness>, project: String) -> Reply<()> {
    h.write(|tx| {
        let mut p = tx.get("projects", &project)?;
        crate::policy::Policy::load(tx, &p, None)?.require(crate::policy::Operation::Read, true)?;
        p["indexing"] = json!(true);
        tx.put("projects", &p)
    })
    .map_err(explain)
}
#[tauri::command]
async fn list_folder(
    h: State<'_, Harness>,
    project: String,
    folder: String,
    offset: usize,
    limit: usize,
) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        h.children(&project, &folder, offset, limit)
            .map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn search_files(
    h: State<'_, Harness>,
    project: String,
    query: String,
    limit: usize,
) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || h.search(&project, &query, limit).map_err(explain))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn preview(h: State<'_, Harness>, project: String, chip: Value, query: String) -> Reply {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        h.preview(&project, &chip, &query).map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[derive(Default)]
struct DropQueue(std::sync::Mutex<Option<(String, Vec<std::path::PathBuf>, i64)>>);
#[tauri::command]
async fn attach(
    h: State<'_, Harness>,
    drops: State<'_, DropQueue>,
    project: String,
    source: String,
    ticket: Option<String>,
    name: Option<String>,
    bytes: Option<String>,
) -> Reply {
    let _operation = ipc(&h, true)?;
    use base64::{Engine, engine::general_purpose::STANDARD};
    let h = h.inner().clone();
    let access = crate::artifacts::FileAccess::open(&h, &project).map_err(explain)?;
    let dialog = rfd::AsyncFileDialog::new().set_title("Attach to chat");
    let paths = match source.as_str() {
        "folder" => dialog
            .pick_folder()
            .await
            .into_iter()
            .map(|p| p.path().to_owned())
            .collect::<Vec<_>>(),
        "file" => dialog
            .pick_files()
            .await
            .unwrap_or_default()
            .iter()
            .map(|p| p.path().to_owned())
            .collect::<Vec<_>>(),
        "drop" => {
            let (id, paths, at) = drops
                .0
                .lock()
                .map_err(|_| "Drop queue unavailable")?
                .take()
                .ok_or("No pending drop")?;
            if Some(id) != ticket || now() - at > 60000 {
                return Err("Drop expired. Drop the files again.".into());
            }
            paths
        }
        "paste" => {
            let name = name.ok_or("Missing clipboard name")?;
            let data = bytes.ok_or("Missing clipboard item")?;
            if data.len() > 64 * 1024 * 1024 {
                return Err("Use the attachment picker for large files.".into());
            }
            return tauri::async_runtime::spawn_blocking(move || {
                let raw = STANDARD
                    .decode(&data)
                    .map_err(|_| "Invalid clipboard data")?;
                h.write(|tx| access.check(tx)).map_err(explain)?;
                h.store_file(&project, &name, raw.as_slice())
                    .map(|v| json!([v]))
                    .map_err(explain)
            })
            .await
            .map_err(|e| e.to_string())?;
        }
        _ => return Err("Unknown attachment source".into()),
    };
    if paths.len() > 32 {
        return Err("Select up to 32 items at a time.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .iter()
            .map(|path| {
                h.write(|tx| access.check(tx))?;
                h.import(&project, path)
            })
            .collect::<anyhow::Result<Vec<_>>>()
            .map(Value::Array)
            .map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn media(h: State<'_, Harness>, project: String, chip: Value) -> Reply<String> {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || h.data_url(&project, &chip).map_err(explain))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn set_trust(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    project: String,
    expected: i64,
    trusted: bool,
) -> Reply {
    let _operation = ipc(&h, true)?;
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("Open the main window to review permission changes.".into());
    }
    let p = h.project(&project).map_err(explain)?;
    if trusted {
        let description = format!(
            "Trust this folder for development?\n\n{}\n\nTests and local commands can access your Windows files and network as you. Trust only code you are willing to run.\n\nOn the first edit, Harness creates local Git history if needed. Existing files are not added automatically. This also allows worktree edits, verified integration and pushes to the configured branch, including existing local commits. Publishing and machine permissions remain separate.",
            crate::process::display(std::path::Path::new(s(&p, "root")))
        );
        let ok = rfd::AsyncMessageDialog::new()
            .set_title("Trust project")
            .set_description(description)
            .set_buttons(rfd::MessageButtons::YesNo)
            .set_level(rfd::MessageLevel::Warning)
            .show()
            .await;
        if ok != rfd::MessageDialogResult::Yes {
            return Err("Project remains sandboxed.".into());
        }
    }
    h.set_trust(&project, expected, trusted).map_err(explain)
}
#[derive(serde::Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct StorageChange {
    op: String,
    scope: String,
    category: String,
    version: i64,
    reserve: u64,
    days: u64,
    item: String,
    pinned: bool,
}
#[tauri::command]
async fn connector(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    project: String,
    id: String,
    request: crate::connector::ConnectorAction,
) -> Reply {
    let _operation = ipc(&h, true)?;
    let h = h.inner().clone();
    let p = h.project(&project).map_err(explain)?;
    let mut consent = false;
    let disconnect = request.op == "configure" && !request.enabled && yes(&p, "connector");
    if !disconnect && !crate::plugins::enabled(&p, "connector") {
        return Err("Enable the Connector plugin for this project first.".into());
    }
    if let Some(message) = request.prompt(&p) {
        if window.label() != "main" || !window.is_visible().unwrap_or(false) {
            return Err("Review this Connector operation in the main window.".into());
        }
        let result = rfd::AsyncMessageDialog::new()
            .set_title("Connector · Extension")
            .set_description(message)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            .await;
        if result != rfd::MessageDialogResult::Yes {
            return Err("No Connector operation was authorized.".into());
        }
        consent = true;
    }
    tauri::async_runtime::spawn_blocking(move || {
        h.connector_action(&project, &id, &request, consent)
            .map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn playtest(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    project: String,
    id: String,
    request: crate::game::CaptureRequest,
) -> Reply {
    let _operation = ipc(&h, true)?;
    if !crate::plugins::enabled(&h.project(&project).map_err(explain)?, "godot") {
        return Err("Enable the Godot plugin in a Godot project first.".into());
    }
    if request.live && !window.is_visible().unwrap_or(false) {
        return Err("Open the game panel before launching live view.".into());
    }
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        h.capture(&project, &id, &request).map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn retry_timing(
    h: State<'_, Harness>,
    project: String,
    id: String,
    previous: String,
) -> Reply {
    let _operation = ipc(&h, true)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        h.retry_timing(&project, &id, &previous).map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn stop_playtest(h: State<'_, Harness>, project: String, id: String) -> Reply<()> {
    h.stop_capture(&project, &id).map_err(explain)
}
#[tauri::command]
async fn worker_files(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    project: String,
    task: String,
    save: Option<String>,
    preview: Option<String>,
) -> Reply {
    let _operation = ipc(&h, save.is_some())?;
    let h = h.inner().clone();
    let folder = if save.is_some() {
        if !window.is_visible().unwrap_or(false) {
            return Err("Open Activity to save a copy.".into());
        }
        let Some(folder) = rfd::AsyncFileDialog::new()
            .set_title("Save an unverified media copy outside your projects")
            .pick_folder()
            .await
        else {
            return Ok(Value::Null);
        };
        Some(folder.path().to_owned())
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || {
        match (save, folder) {
            (Some(name), Some(dir)) => h
                .recover_media(&project, &task, &name, &dir)
                .map(Value::String),
            _ => match preview {
                Some(name) => h.preview_media(&project, &task, &name),
                None => h.worker_files(&project, &task),
            },
        }
        .map_err(explain)
    })
    .await
    .map_err(|_| "Could not inspect worker files.".to_string())?
}
#[tauri::command]
async fn save_artifact(h: State<'_, Harness>, project: String, id: String) -> Reply<()> {
    let _operation = ipc(&h, true)?;
    let h = h.inner().clone();
    let access = crate::artifacts::FileAccess::open(&h, &project).map_err(explain)?;
    let item = h.write(|tx| tx.get("artifacts", &id)).map_err(explain)?;
    if item["project"] != project {
        return Err("Switch to the source project.".into());
    }
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Save a verified copy")
        .set_file_name(s(&item, "label"))
        .save_file()
        .await
    else {
        return Ok(());
    };
    let path = file.path().to_owned();
    tauri::async_runtime::spawn_blocking(move || access.export(&h, &item, &path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(explain)
}
#[tauri::command]
async fn storage(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    request: StorageChange,
) -> Reply {
    let _operation = ipc(&h, true)?;
    let h = h.inner().clone();
    let r = request;
    let folder = if r.op == "choose" {
        if !window.is_visible().unwrap_or(false) {
            return Err("Choose a folder from an open window.".into());
        }
        Some(
            rfd::AsyncFileDialog::new()
                .set_title(format!(
                    "Move managed {} files into a private subfolder",
                    r.category
                ))
                .pick_folder()
                .await
                .ok_or("Folder unchanged.")?
                .path()
                .to_path_buf(),
        )
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || {
        let scope = &r.scope;
        match r.op.as_str() {
            "report" => h.storage_report(scope),
            "archive" => h.archive_now(scope).and_then(|_| h.storage_report(scope)),
            "verify" => h.verify_archives(scope).map(|n| json!(n)),
            "discard" => h.release_capture(scope, &r.item).map(|_| Value::Null),
            "choose" | "save" | "inherit" => h.storage_configure(
                scope,
                &r.category,
                folder.as_deref(),
                crate::storage::StoragePolicy {
                    days: r.days,
                    reserve: r.reserve,
                    version: r.version,
                    inherit: r.op == "inherit",
                },
            ),
            "pin" => h.pin_file(scope, &r.item, r.pinned).map(|_| Value::Null),
            "maintain" => h.maintain_storage().and_then(|_| h.storage_report(scope)),
            _ => Err(anyhow::anyhow!("Unknown storage action.")),
        }
        .map_err(explain)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn helper_status(h: State<'_, Harness>, project: String) -> Reply {
    let _operation = ipc(&h, false)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let p = h.project(&project).map_err(explain)?;
        h.check_machine_requests(&project, None).map_err(explain)?;
        Ok(crate::broker::status_for(&p))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn decline_runtime(h: State<'_, Harness>, project: String, approval: String) -> Reply<()> {
    let _operation = ipc(&h, true)?;
    h.check_machine_requests(&project, Some(&approval))
        .map_err(explain)
}
#[tauri::command]
async fn helper_action(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    project: String,
    task: crate::broker::AdminTask,
) -> Reply<String> {
    let _operation = ipc(&h, true)?;
    use crate::broker::AdminTask;
    let h = h.inner().clone();
    let p = h.project(&project).map_err(explain)?;
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("Return to the main window for machine approval.".into());
    }
    if !matches!(task, AdminTask::Disable | AdminTask::Uninstall) {
        h.write(|tx| {
            let policy = crate::policy::Policy::load(tx, &p, None)?;
            anyhow::ensure!(
                policy.decide(crate::policy::Operation::InstallMachine, false)
                    != crate::policy::Decision::Deny,
                "Machine operations are disabled."
            );
            anyhow::ensure!(
                policy.trusted || task == AdminTask::RuntimeUac,
                "Choose an interactive package request."
            );
            Ok(())
        })
        .map_err(explain)?;
    }
    let ok=rfd::AsyncMessageDialog::new().set_title("Restricted machine action").set_description(format!("{task:?} for {}.\n\nThis changes the Windows runtime helper or installs only the approved Visual C++ x64 runtime. Windows may ask for administrator consent. No shell access is granted.",s(&p,"name"))).set_buttons(rfd::MessageButtons::YesNo).set_level(rfd::MessageLevel::Warning).show().await;
    if ok != rfd::MessageDialogResult::Yes {
        h.write(|tx| {
            tx.audit(
                &json!({"id":id(),"project":project}),
                "Machine operation",
                &format!("Declined {task:?}. No operation dispatched."),
            )
        })
        .map_err(explain)?;
        return Err("Machine action declined.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let scope = json!({"id":id(),"project":project});
        let current = h.project(&project).map_err(explain)?;
        if current["permission"] != p["permission"] {
            return Err("Project permissions changed.".into());
        }
        h.write(|tx| tx.audit(&scope, "Interactive approval", &format!("{task:?}")))
            .map_err(explain)?;
        let result = crate::broker::request(task, &current, || {
            h.write(|tx| {
                let latest = tx.get("projects", &project)?;
                if !matches!(task, AdminTask::Disable | AdminTask::Uninstall) {
                    let policy = crate::policy::Policy::load(tx, &latest, None)?;
                    anyhow::ensure!(
                        latest["permission"] == current["permission"]
                            && latest["root"] == current["root"]
                            && policy.decide(crate::policy::Operation::InstallMachine, false)
                                != crate::policy::Decision::Deny
                            && (policy.trusted || task == AdminTask::RuntimeUac),
                        "The machine operation is no longer authorized."
                    );
                }
                Ok(())
            })
        })
        .map_err(explain);
        let detail = match &result {
            Ok(m) => m,
            Err(m) => m,
        };
        h.write(|tx| tx.audit(&scope, "Machine operation", detail))
            .map_err(explain)?;
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

fn present_batch(app: &AppHandle, batch: &Value) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::{PhysicalPosition, WebviewUrl, WebviewWindowBuilder};
    let Some(main) = app.get_webview_window("main") else {
        return Ok(());
    };
    if main.is_visible()? && !main.is_minimized()? {
        return Ok(());
    }
    let Some(monitor) = main.primary_monitor()? else {
        return Ok(());
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let x = area.position.x + (area.size.width as i32 - (360. * scale).ceil() as i32).max(0);
    let y = area.position.y + (area.size.height as i32 - (136. * scale).ceil() as i32).max(0);
    let counts = &batch["counts"];
    let update = n(counts, "appUpdate") > 0;
    let page = format!(
        "index.html?milestones={}&ready={}&blocked={}&decision={}&limit={}&routes={}&update={}",
        n(counts, "milestone"),
        n(counts, "ready"),
        n(counts, "blocked"),
        n(counts, "decision"),
        n(counts, "limit"),
        n(counts, "routes"),
        n(counts, "appUpdate")
    );
    // Only aggregated totals cross the desktop boundary. No project data or task text.
    let name = format!(
        "notice-{}{}",
        if update { "update-" } else { "" },
        s(batch, "id")
    );
    for (label, prior) in app.webview_windows() {
        if label.starts_with("notice-") {
            let _ = prior.destroy();
        }
    }
    let popup = WebviewWindowBuilder::new(app, name, WebviewUrl::App(page.into()))
        .title("Agent Harness Desktop")
        .inner_size(344., 120.)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .decorations(false)
        .focusable(false)
        .focused(false)
        .visible(false)
        .build()?;
    popup.set_position(PhysicalPosition::new(x, y))?;
    popup.show()?;
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(12));
        let _ = popup.destroy();
    });
    Ok(())
}
#[tauri::command]
fn handle_notice(window: tauri::WebviewWindow, inspect: bool) -> Reply<()> {
    if !window.label().starts_with("notice-") {
        return Err("No visible notification.".into());
    }
    if inspect {
        let app = window.app_handle();
        show(app);
        if window.label().starts_with("notice-update-") {
            let _ = app.emit_to("main", "show-updates", ());
        } else {
            let batch = window.label().trim_start_matches("notice-");
            let _ = app.emit_to("main", "show-activity", batch);
        }
    }
    window.destroy().map_err(|e| e.to_string())
}

fn show(app: &AppHandle) {
    crate::panels::restore(app);
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        if win.show().is_ok() {
            tray_state::clear(app);
            if let Some(h) = app.try_state::<Harness>() {
                set_tray_state(&h, false);
            }
            let _ = win.set_focus();
        }
    }
}
fn set_tray_state(h: &Harness, tray: bool) {
    let _ = h.write(|tx| {
        let mut settings = tx.get("settings", "global")?;
        if tray && !yes(&settings, "tray") {
            settings["awaySince"] = json!(now());
        }
        if !tray && yes(&settings, "tray") {
            settings["returnedAt"] = json!(now());
        }
        settings["tray"] = json!(tray);
        tx.put("settings", &settings)
    });
}
struct PauseItem(MenuItem<tauri::Wry>);
fn sync_pause(app: &AppHandle) {
    if let Some(pause) = app.try_state::<PauseItem>() {
        let paused = app
            .state::<Harness>()
            .write(|tx| Ok(yes(&tx.get("settings", "global")?, "pauseProactive")))
            .unwrap_or(false);
        let _ = pause.0.set_text(if paused {
            "Resume proactive work"
        } else {
            "Pause proactive work"
        });
    }
}
#[cfg(test)]
mod tray_tests;
fn tray_menu(app: &AppHandle, event: tauri::menu::MenuEvent) {
    match event.id().as_ref() {
        "open" => show(app),
        "activity" => {
            show(app);
            let _ = app.emit_to("main", "show-activity", ());
        }
        "pause" => {
            let h = app.state::<Harness>();
            if h.write(|tx| {
                let mut global = tx.get("settings", "global")?;
                let value = !yes(&global, "pauseProactive");
                crate::background::pause(tx, value)?;
                global["preferencesRevision"] = json!(n(&global, "preferencesRevision") + 1);
                global["pauseProactive"] = json!(value);
                tx.put("settings", &global)
            })
            .is_ok()
            {
                sync_pause(app);
            }
        }
        "quit" => checkpoint::request(app),
        _ => {}
    }
}
fn tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Agent Harness Desktop", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", "Pause proactive work", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let history = MenuItem::with_id(app, "activity", "Activity", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &history, &pause, &quit])?;
    app.manage(PauseItem(pause));
    sync_pause(app);
    let mut builder = TrayIconBuilder::with_id("extension")
        .menu(&menu)
        .tooltip("Agent Harness Desktop")
        .show_menu_on_left_click(false)
        .on_menu_event(tray_menu)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let profile = crate::update::profile()?;
    let h = Harness::open(&profile)?;
    #[cfg(feature = "rehearsal")]
    if let Some(main) = app.get_webview_window("main") {
        if crate::test_desktop::confirm(&main, &profile).is_err() {
            std::process::exit(77);
        }
    } else {
        std::process::exit(77);
    }
    #[cfg(not(feature = "rehearsal"))]
    h.detect_volumes(
        &[
            Some(profile.clone()),
            app.path().local_data_dir().ok(),
            app.path().video_dir().ok(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>(),
    )?;
    app.manage(h.clone());
    app.manage(DropQueue::default());
    app.manage(checkpoint::Pending::default());
    tray(app.handle())?;
    let silent = std::env::args().any(|a| a == "--tray");
    set_tray_state(&h, silent);
    #[cfg(feature = "rehearsal")]
    if std::env::args().any(|arg| arg == "--compact") {
        if let Some(w) = app.get_webview_window("main") {
            w.set_size(tauri::LogicalSize::new(640., 540.))?;
        }
    }
    if !silent {
        show(app.handle());
    }
    Ok(())
}

fn ipc(h: &Harness, interactive: bool) -> Reply<crate::update::idle::Operation> {
    if !h.0.maintenance.ready.load(Ordering::Acquire) && std::env::args().any(|a| a == "--trial") {
        return Err("Waiting for startup verification.".into());
    }
    h.operating(interactive).map_err(explain)
}
#[tauri::command]
async fn workspace_ready(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    watermark: i64,
) -> Reply<()> {
    if window.label() != "main" {
        return Err("Only the main window can confirm startup.".into());
    }
    if h.0.maintenance.started.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let h = h.inner().clone();
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = h.startup_health(&app, watermark) {
            h.0.maintenance.started.store(false, Ordering::Release);
            if std::env::args().any(|a| a == "--trial") {
                // Trial services have not started. Release the profile even
                // if WebView teardown cannot process another window event.
                std::process::exit(74);
            }
            return Err(explain(e));
        }
        workspace::recover::carry_forward(&h);
        services(&app, h);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn maintenance_reply(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    ticket: String,
    ready: bool,
) -> Reply<()> {
    if window.label() != "main" {
        return Err("Use the main window.".into());
    }
    h.0.maintenance.reply(&ticket, ready).map_err(explain)
}
#[tauri::command]
async fn update_app(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    action: crate::update::Command,
) -> Reply {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("Open update settings in the main window.".into());
    }
    let h = h.inner().clone();
    let _operation = ipc(&h, false)?;
    tauri::async_runtime::spawn_blocking(move || h.update_command(&action).map_err(explain))
        .await
        .map_err(|e| e.to_string())?
}
fn services(app: &AppHandle, h: Harness) {
    // A disposable installation check may inspect the catalog on request.
    // It must never poll, stage, or restart into the regular profile.
    if crate::update::check_id().is_none() {
        let updates = h.clone();
        let launcher = app.clone();
        thread::spawn(move || updates.update_loop(launcher));
    }
    let monitor = h.clone();
    let alerts = app.clone();
    thread::spawn(move || {
        monitor.sample_loop(|batch| {
            let _ = alerts.emit_to("main", "milestones", &batch);
            if let Err(e) = present_batch(&alerts, &batch) {
                let _ = monitor.write(|tx| {
                    tx.audit(
                        &json!({}),
                        "Notification",
                        &crate::secrets::redact(&e.to_string()),
                    )
                });
            }
            if let Some(icon) = alerts.tray_by_id("extension") {
                let counts = &batch["counts"];
                let held = n(counts, "limit") + n(counts, "decision") + n(counts, "routes");
                let mark = if held > 0 {
                    Some(tray_state::Mark::Blocked)
                } else {
                    tray_state::mark(counts)
                };
                if let Some(image) = mark.and_then(tray_state::badge) {
                    let _ = icon.set_icon(Some(image));
                } else if let Some(image) = alerts.default_window_icon() {
                    let _ = icon.set_icon(Some(image.clone()));
                }
                let tooltip = if mark == Some(tray_state::Mark::Update) {
                    "Agent Harness Desktop · Update available".to_owned()
                } else if held > 0 {
                    "Agent Harness Desktop · Check work notifications".to_owned()
                } else {
                    format!(
                        "Agent Harness Desktop · {} milestones · {} blocked · {} ready",
                        n(counts, "milestone"),
                        n(counts, "blocked"),
                        n(counts, "ready")
                    )
                };
                let _ = icon.set_tooltip(Some(tooltip));
            }
        })
    });
    let release = h.clone();
    thread::spawn(move || {
        let mut previous = String::new();
        while !release.0.stopping.load(Ordering::Acquire) {
            if let Err(err) = release
                .operating(false)
                .and_then(|_permit| release.publication_pass(now()))
            {
                let reason = explain(err);
                if previous != reason {
                    let _ = release.write(|tx| tx.audit(&json!({}), "Release checks", &reason));
                    previous = reason;
                }
            } else {
                previous.clear();
            }
            thread::sleep(Duration::from_secs(4));
        }
    });
    let upstream = h.clone();
    thread::spawn(move || {
        let mut previous = String::new();
        while !upstream.0.stopping.load(Ordering::Acquire) {
            if let Err(err) = upstream
                .operating(false)
                .and_then(|_permit| upstream.retry_pushes(now()))
            {
                let reason = explain(err);
                if previous != reason {
                    let _ = upstream
                        .write(|tx| tx.audit(&json!({}), "Upstream reconciliation", &reason));
                    previous = reason;
                }
            } else {
                previous.clear();
            }
            thread::sleep(Duration::from_secs(5));
        }
    });
    let poller = h.clone();
    thread::spawn(move || {
        let mut last = 0;
        while !poller.0.stopping.load(Ordering::Acquire) {
            let stamp = now();
            let force = last == 0 || stamp - last > 60_000 || stamp < last;
            if let Err(error) = poller
                .operating(false)
                .and_then(|_permit| poller.connector_pass(force))
            {
                let _ =
                    poller.write(|tx| tx.audit(&json!({}), "Connector connection", &explain(error)));
            }
            last = now();
            thread::sleep(Duration::from_secs(5));
        }
    });
    let indexer = h.clone();
    thread::spawn(move || {
        let mut maintenance = None::<std::time::Instant>;
        let mut tool_check = None::<std::time::Instant>;
        let mut archival = None::<std::time::Instant>;
        let mut recent = std::collections::HashMap::<String, std::time::Instant>::new();
        while !indexer.0.stopping.load(Ordering::Acquire) {
            let Ok(permit) = indexer.operating(false) else {
                thread::sleep(Duration::from_millis(300));
                continue;
            };
            if maintenance.is_none_or(|stamp| stamp.elapsed() >= Duration::from_secs(90)) {
                maintenance = Some(std::time::Instant::now());
                let _ = indexer.monitor_usage();
                // A catalog change is free to observe. Refresh only waiting projects.
                if let Ok(waiting) = indexer.waiting_projects() {
                    for (project, needed) in waiting {
                        if crate::codex::catalog_has_astra(&needed)
                            && !indexer.0.stopping.load(Ordering::Acquire)
                        {
                            let _ = indexer.runtime_status(&project);
                        }
                    }
                }
                if let Err(error) = indexer.maintain_storage() {
                    let _ = indexer
                        .write(|tx| tx.audit(&json!({}), "Storage maintenance", &explain(error)));
                }
            }
            if tool_check.is_none_or(|stamp| stamp.elapsed() >= Duration::from_secs(3600)) {
                tool_check = Some(std::time::Instant::now());
                if let Err(e) = indexer.tool_updates(now()) {
                    let _ = indexer.write(|tx| tx.audit(&json!({}), "Tool update", &explain(e)));
                }
            }
            if archival.is_none_or(|stamp| stamp.elapsed() >= Duration::from_secs(1800)) {
                archival = Some(std::time::Instant::now());
                if let Err(error) = indexer.archive_now("global") {
                    let _ = indexer
                        .write(|tx| tx.audit(&json!({}), "Private archives", &explain(error)));
                }
            }
            if let Ok(projects) = indexer.write(|tx| tx.list("projects")) {
                for p in projects {
                    let key = s(&p, "id");
                    if !yes(&p, "indexing")
                        && recent
                            .get(key)
                            .is_some_and(|last| last.elapsed() < Duration::from_secs(45))
                    {
                        continue;
                    }
                    recent.insert(key.into(), std::time::Instant::now());
                    if let Err(e) = indexer.index(key) {
                        let _ = indexer.write(|tx| {
                            let mut project = tx.get("projects", key)?;
                            project["indexError"] = json!(explain(e));
                            project["indexing"] = json!(false);
                            tx.put("projects", &project)
                        });
                    }
                }
            }
            drop(permit);
            thread::sleep(Duration::from_secs(1));
        }
    });
    let handle = app.clone();
    thread::spawn(move || {
        let mut cursor = -1;
        let mut last_error = String::new();
        while !h.0.stopping.load(Ordering::Acquire) {
            if let Err(e) = h.operating(false).and_then(|_op| h.tick()) {
                let message = explain(e);
                if last_error != message {
                    let _ = handle.emit("fault", &message);
                    last_error = message;
                }
            } else {
                last_error.clear();
            }
            if let Ok(seq) = h.db().and_then(|db| seq(&db))
                && cursor != seq
            {
                cursor = seq;
                let _ = handle.emit("changed", seq);
            }
            thread::sleep(Duration::from_millis(220));
        }
    });
}

// No exception details, project paths or database contents belong in an OS
// dialog. A trial must never wait for a click while its owner is recovering.
fn startup_failure(instruction: &'static str) -> ! {
    if std::env::args().any(|a| a == "--trial") {
        std::process::exit(73);
    }
    #[cfg(feature = "rehearsal")]
    if std::env::var_os("AGENT_REHEARSAL_DESKTOP").is_some() {
        if let Ok(root) = crate::update::profile() {
            let _ = std::fs::create_dir_all(&root);
            let _ = std::fs::write(root.join("startup-fault.txt"), instruction);
        }
        std::process::exit(78);
    }
    rfd::MessageDialog::new()
        .set_title("Agent Harness Desktop couldn’t start")
        .set_description(instruction)
        .set_level(rfd::MessageLevel::Error)
        .show();
    std::process::exit(78)
}

const WINDOW_ERROR: &str = "Windows couldn’t open the workspace window. Check WebView2 and access to the local profile, then reopen Agent Harness Desktop.";

pub fn run() {
    if crate::broker::elevated().unwrap_or(true) {
        rfd::MessageDialog::new().set_title("Use an ordinary Windows account").set_description("Start Agent Harness Desktop without Run as administrator. Only the restricted package helper may request elevation.").show();
        return;
    }
    if !crate::webview::ready() {
        return;
    }
    // Window creation occurs inside the Tauri event loop. A failure there can
    // bypass Builder::build's Result. Only handle failures during startup.
    let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signal = ready.clone();
    let result = std::panic::catch_unwind(move || {
        let context = tauri::generate_context!();
        #[cfg(feature = "rehearsal")]
        let context = {
            let mut isolated = context;
            isolated.config_mut().identifier = crate::identity::PRODUCT.to_string();
            isolated
        };
        assert_eq!(context.config().identifier, crate::identity::PRODUCT);
        let mut context = context;
        if let Some(name) = crate::update::check_id() {
            context.config_mut().identifier = name.to_string();
        }
        let app=tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app,_args,_cwd|show(app)))
        .setup(|app|{
            if setup(app).is_err(){
                startup_failure("The local workspace could not open. Check that the profile is writable, has free space and is not in use by another instance. Keep the existing profile and backups when retrying.");
            }
            Ok(())
        })
        .on_window_event(|win,event|{
            crate::panels::remember(win,event);
            if win.label()=="main" {
                if let WindowEvent::DragDrop(tauri::DragDropEvent::Drop{paths,..})=event{
                    let ticket=id();
                    if let Ok(mut slot)=win.state::<DropQueue>().0.lock(){*slot=Some((ticket.clone(),paths.clone(),now()));}
                    let _=win.emit("files-dropped",ticket);
                }
                if let WindowEvent::CloseRequested{api,..}=event{
                    api.prevent_close();
                    crate::page_preview::close(win.app_handle());
                    crate::panels::hide(win.app_handle());
                    if win.hide().is_ok(){set_tray_state(&win.state::<Harness>(),true);}
                }
            }
        })
        .invoke_handler(crate::page_preview::guarded(tauri::generate_handler![crate::page_preview::open_browser,crate::page_preview::controls::browser_control,workspace::open_workspace,workspace::desktop_tools,workspace::audio::audio_take,workspace::recover::restore_companions,workspace::recover::manage_companions,adapter_install::project_adapter,workspace_ready,maintenance_reply,update_app,snapshot,replay,swarm_history,event_history,worker_files,dispatch,storage,connector,operating_status,release_preview,release_folder,startup,handle_notice,playtest,retry_timing,stop_playtest,save_artifact,recall,terminal,open_external,command_catalog,resolve_mode,preview_route,library,knowledge,addons,roblox,plugin_setup,creative_account,providers,provider_check,provider_auth, google_status,dictation::windows_dictation,dictation::stop_dictation,local_model,direct_api,crate::hub::hub,review,capabilities,setup_tool,quit,checkpoint::quit_reply,pick_project,refresh_index,list_folder,search_files,preview,attach,media,set_trust,helper_status,helper_action,machine::setup_machine,decline_runtime,crate::panels::detach]))
        .build(context);
        match app {
            Ok(app) => app.run(move |app, event| {
                if let RunEvent::Ready = event {
                    signal.store(true, Ordering::Release);
                }
                if let RunEvent::Exit = event
                    && let Some(h) = app.try_state::<Harness>()
                {
                    crate::roblox::shutdown();
                    checkpoint::shutdown(app, &h);
                }
            }),
            Err(_) => startup_failure(WINDOW_ERROR),
        }
    });
    if let Err(payload) = result {
        if ready.load(Ordering::Acquire) {
            std::panic::resume_unwind(payload);
        }
        startup_failure(WINDOW_ERROR);
    }
}
