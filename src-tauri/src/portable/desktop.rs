mod companions;
mod progress;
mod route;
use super::*;
use crate::library::portable as library;
use crate::providers::Selection;
use progress::{Phase, Progress};
use route::Target;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{Emitter, Manager, State};

// The webview owns the unsent text. Native close and application-level Quit
// both need a response from that window before stopping the active worker.
#[derive(Default)]
enum CloseReview {
    #[default]
    Loading,
    Ready,
    Pending(String),
    Accepted,
}

impl CloseReview {
    fn request(&mut self) -> Option<String> {
        if matches!(self, Self::Ready) {
            *self = Self::Pending(uuid::Uuid::new_v4().to_string());
        }
        match self {
            Self::Pending(ticket) => Some(ticket.clone()),
            _ => None,
        }
    }

    fn answer(&mut self, action: &str, ticket: Option<&str>) -> Reply<bool> {
        if action == "ready" && ticket.is_none() && !matches!(self, Self::Accepted) {
            *self = Self::Ready;
            return Ok(false);
        }
        if !matches!(self, Self::Pending(id) if Some(id.as_str()) == ticket)
            || !matches!(action, "keep" | "quit")
        {
            return Err("This close request is no longer current.".into());
        }
        let quit = action == "quit";
        *self = if quit { Self::Accepted } else { Self::Ready };
        Ok(quit)
    }
}

fn defer_close(app: &tauri::AppHandle) -> bool {
    let gate = app.state::<Mutex<CloseReview>>();
    let ticket = gate.lock().unwrap_or_else(|e| e.into_inner()).request();
    if let Some(ticket) = ticket {
        let _ = app.emit_to("portable", "portable-close-requested", ticket);
        return true;
    }
    false
}

#[tauri::command]
fn portable_close(
    window: tauri::WebviewWindow,
    host: State<'_, Host>,
    gate: State<'_, Mutex<CloseReview>>,
    action: String,
    ticket: Option<String>,
) -> Reply<()> {
    if window.label() != "portable" {
        return Err("Only the desktop workspace may answer close requests.".into());
    }
    let quit = gate.lock().unwrap_or_else(|e| e.into_inner()).answer(&action, ticket.as_deref())?;
    if quit {
        host.quitting.store(true, Ordering::Release);
        crate::page_preview::close(window.app_handle());
        if !host.stop(None) {
            window.app_handle().exit(0);
        }
    }
    Ok(())
}

#[tauri::command]
async fn portable_notice(window: tauri::WebviewWindow, request: notices::Request) -> Reply<bool> {
    if window.label() != "portable" {
        return Err("This control belongs to the desktop workspace.".into());
    }
    let inspect = tauri::async_runtime::spawn_blocking(move || notices::handle(request))
        .await
        .map_err(|_| notices::UNAVAILABLE.to_owned())?
        .map_err(|_| notices::UNAVAILABLE.to_owned())?;
    if inspect {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    Ok(inspect)
}

struct Local {
    desk: Mutex<Desk>,
    profile: PathBuf,
    active: Mutex<Option<(String, Arc<AtomicBool>)>>,
    progress: Mutex<Option<Progress>>,
    quitting: AtomicBool,
}

type Host = Arc<Local>;
type Reply<T> = std::result::Result<T, String>;

impl Local {
    fn desk(&self) -> Reply<MutexGuard<'_, Desk>> {
        self.desk
            .lock()
            .map_err(|_| "Reopen the local workspace.".into())
    }
    fn stop(&self, chat: Option<&str>) -> bool {
        let Ok(active) = self.active.lock() else {
            return false;
        };
        if let Some((id, cancel)) = active.as_ref()
            && chat.is_none_or(|key| key == id)
        {
            cancel.store(true, Ordering::Release);
            return true;
        }
        false
    }
}

impl crate::addons::Host for Local {
    fn with<T>(
        &self,
        request: &crate::addons::Request,
        run: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        ensure!(
            !self.quitting.load(Ordering::Acquire),
            "The application is closing."
        );
        let mut desk = self.desk().map_err(anyhow::Error::msg)?;
        let tx = desk.db.transaction()?;
        let (path, identity): (String, String) = tx.query_row(
            "SELECT folder,identity FROM projects WHERE id=?",
            [&request.project],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if !request.cleanup() && !request.lists() {
            ensure!(
                !path.is_empty()
                    && runner::folder(Path::new(&path), &self.profile)? == (path, identity),
                "Reopen the project before managing extensions."
            );
        }
        let result = run(&tx)?;
        tx.commit()?;
        Ok(result)
    }
}
#[tauri::command]
async fn addons(local: State<'_, Host>, request: crate::addons::Request) -> Reply<Value> {
    let host = local.inner().clone();
    tauri::async_runtime::spawn_blocking(move || crate::addons::dispatch(host.as_ref(), request))
        .await
        .map_err(|_| "Extension interrupted.".to_owned())?
        .map_err(failure)
}

#[tauri::command]
async fn provider_auth(local: State<'_, Host>, provider: String, action: String) -> Reply<Value> {
    let root = local.profile.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::provider_auth::run(&root, &provider, &action)
            .map(|status| json!({"status":status}))
            .map_err(|_| "Provider account action unavailable.".to_owned())
    }).await.map_err(|_| "Account action interrupted.".to_owned())?
}
#[tauri::command]
async fn google_status() -> Reply<Value> {
    tauri::async_runtime::spawn_blocking(crate::google_status::check)
        .await
        .map_err(|_| "Account check interrupted.".to_string())
}
#[tauri::command]
async fn provider_check(local: State<'_, Host>) -> Reply<Value> {
    let root = local.profile.clone();
    tauri::async_runtime::spawn_blocking(move || account::refresh(&root, true))
        .await
        .map_err(|_| "Account check interrupted.")?
        .map_err(failure)
}
#[tauri::command]
async fn local_model(local: State<'_, Host>, request: crate::local_model::Request) -> Reply<Value> {
    let root = local.profile.clone();
    tauri::async_runtime::spawn_blocking(move || crate::local_model::run(&root, request))
        .await
        .map_err(|_| "Local model operation interrupted.".to_owned())?
        .map_err(failure)
}

#[tauri::command]
async fn direct_api(local: State<'_, Host>, request: crate::direct_api::Request) -> Reply<Value> {
    let root = local.profile.clone();
    tauri::async_runtime::spawn_blocking(move || crate::direct_api::run(&root, request))
        .await
        .map_err(|_| "Account operation interrupted.".to_owned())?
        .map_err(failure)
}

#[tauri::command]
fn providers(local: State<'_, Host>, request: Value) -> Reply<Value> {
    crate::provider_host::settings(&local.profile, &local.desk()?.db, request).map_err(failure)
}

#[tauri::command]
async fn hub(local: State<'_, Host>, request: crate::hub::Request) -> Reply<Value> {
    let root = local.profile.clone();
    tauri::async_runtime::spawn_blocking(move || crate::hub::run(&root, request))
        .await
        .map_err(|_| "Hub request interrupted.".to_owned())?
        .map_err(failure)
}

#[tauri::command]
fn portable_snapshot(
    local: State<'_, Host>,
    chat: Option<String>,
    before: Option<i64>,
) -> Reply<Value> {
    let mut data = local
        .desk()?
        .snapshot(chat.as_deref(), before)
        .map_err(failure)?;
    if let Ok(active) = local.active.lock()
        && let Some((key, _)) = active.as_ref()
    {
        if key.starts_with("check:") {
            data["checking"] = json!(true);
            return Ok(data);
        }
        data["running"] = json!(key);
        data["staging"] = json!(
            local
                .progress
                .lock()
                .is_ok_and(|s| s.as_ref().is_some_and(|p| p.in_chat(key)))
                && data["chat"] == *key
        );
    }
    Ok(data)
}

#[tauri::command]
fn portable_progress(local: State<'_, Host>, project: String, chat: String) -> Value {
    local.status(&project, &chat)
}

#[tauri::command]
async fn portable_library(local: State<'_, Host>, request: Value) -> Reply<Value> {
    let host = local.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let active = host
            .active
            .lock()
            .map_err(|_| "Workspace unavailable.".to_owned())?;
        if host.quitting.load(Ordering::Acquire) || active.is_some() {
            return Err("Wait for active work to finish before opening the library.".into());
        }
        let mut desk = host.desk()?;
        library::dispatch(&mut desk.db, &host.profile, request).map_err(failure)
    })
    .await
    .map_err(|_| "Reopen the project library.".to_owned())?
}

#[tauri::command]
fn portable_check_history(local: State<'_, Host>, project: String, chat: String) -> Reply<Value> {
    local
        .desk()?
        .check_history(&local.profile, &project, &chat)
        .map_err(failure)
}

#[tauri::command]
fn portable_check_stop(
    local: State<'_, Host>,
    project: String,
    chat: String,
    session: String,
) -> Reply<bool> {
    if !local
        .desk()?
        .active_check(&project, &chat, &session)
        .map_err(failure)?
    {
        return Ok(false);
    }
    Ok(local.stop(Some(&format!("check:{session}"))))
}

#[tauri::command]
async fn portable_check_start(
    app: tauri::AppHandle,
    local: State<'_, Host>,
    request: checks::Check,
) -> Reply<bool> {
    let mut session = local
        .desk()?
        .prepare_check(&local.profile, request)
        .map_err(failure)?;
    if !consent("Run this local check?", session.description()).await {
        return Ok(false);
    }
    let stop = local.claim(&session.token())?;
    let host = local.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Reply<bool> {
        session
            .begin(&host.desk()?.db, &host.profile)
            .map_err(failure)?;
        let run = session.run(&stop, |s, status| {
            s.save(&host.desk().map_err(anyhow::Error::msg)?.db, status)
        });
        if let Err(e) = run {
            let _ = session.save(&host.desk()?.db, "interrupted");
            return Err(failure(e));
        }
        Ok(true)
    })
    .await
    .unwrap_or_else(|_| Err("Local check interrupted. Reopen the project.".to_owned()));
    local.release(&app);
    result
}

#[tauri::command]
async fn portable_knowledge(local: State<'_, Host>, request: knowledge::Action) -> Reply<Value> {
    let host = local.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut desk = host.desk()?;
        if host.quitting.load(Ordering::Acquire) {
            return Err("The application is closing.".to_owned());
        }
        knowledge::dispatch(&mut desk.db, &host.profile, request).map_err(failure)
    })
    .await
    .map_err(|_| "Reopen project knowledge.".to_owned())?
}

#[tauri::command]
async fn portable_board(
    local: State<'_, Host>,
    project: String,
    chat: String,
    change: Option<crate::board::Change>,
) -> Reply<Vec<Value>> {
    let host = local.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut desk = host.desk()?;
        if host.quitting.load(Ordering::Acquire) {
            return Err("The application is closing.".to_owned());
        }
        desk.board(&host.profile, &project, &chat, change.as_ref())
            .map_err(failure)
    })
    .await
    .map_err(|_| "Board update interrupted. Reopen the board.".to_owned())?
}

#[tauri::command]
async fn portable_folder(local: State<'_, Host>) -> Reply<Option<String>> {
    let Some(choice) = rfd::AsyncFileDialog::new()
        .set_title("Choose a trusted project folder")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    let (path, identity) = runner::folder(choice.path(), &local.profile).map_err(failure)?;
    local
        .desk()?
        .register(&path, &identity)
        .map(Some)
        .map_err(failure)
}

#[tauri::command]
fn portable_create(local: State<'_, Host>, project: String, title: String) -> Reply<String> {
    local.desk()?.new_chat(&project, &title).map_err(failure)
}

#[tauri::command]
fn portable_note(local: State<'_, Host>, chat: String, text: String) -> Reply<()> {
    local.desk()?.note(&chat, &text).map_err(failure)
}

#[tauri::command]
fn portable_stop(local: State<'_, Host>, chat: String) -> bool {
    local.stop(Some(&chat))
}

#[tauri::command]
fn portable_file(local: State<'_, Host>, chat: String, path: String) -> Reply<Value> {
    local.desk()?.file(&chat, &path).map_err(failure)
}

async fn consent(title: &str, description: String) -> bool {
    rfd::AsyncMessageDialog::new()
        .set_title(title)
        .set_description(description)
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        .await
        == rfd::MessageDialogResult::Yes
}

async fn stage(
    local: &Host,
    chat: &str,
    tasks: Vec<edits::Assignment>,
    provider: Option<Selection>,
    recovery: Option<String>,
    parallel: Option<usize>,
    stop: Arc<AtomicBool>,
) -> Reply<bool> {
    let choices = tasks.iter().map(|v| v.provider.clone()).collect::<Vec<_>>();
    let mut batch = local.desk()?.plan_batch(chat, tasks).map_err(failure)?;
    batch.set_parallel(parallel).map_err(failure)?;
    local
        .desk()?
        .prepare_recovery(&mut batch, recovery.as_deref())
        .map_err(failure)?;
    let mut waits = local.desk()?.previous_waits(&batch).map_err(failure)?;
    let mut targets = Vec::new();
    let mut holds = vec![None; batch.changes.len()];
    let mut lines = Vec::new();
    let mut exe = None;
    for (slot, v) in batch.changes.iter().enumerate() {
        if !v.worker {
            targets.push(None);
            continue;
        }
        let target = Target::new(
            local,
            &batch.project,
            &batch.key,
            slot,
            choices[slot].as_ref().or(provider.as_ref()),
            true,
        );
        let mut target = match target {
            Ok(target) => target,
            Err(_) => {
                holds[slot] = Some(format!(
                    "Worker {} held. Review the saved provider choice.",
                    slot + 1
                ));
                targets.push(None);
                continue;
            }
        };
        target.wait = waits[slot].take();
        let preview = target.preview(local, &batch.folder, &stop).await;
        waits[slot] = target.wait.take();
        if let Some(reason) = preview.unwrap_or_else(|_| {
            Some(format!(
                "Worker {} held. Check provider settings and availability.",
                slot + 1
            ))
        }) {
            holds[slot] = Some(reason);
            targets.push(None);
            continue;
        }
        if target.uses_cli() && exe.is_none() {
            let Some(cli) = runner::cli(Path::new(&batch.folder)) else {
                holds[slot] = Some(format!(
                    "Worker {} held. Install and sign in to Codex before assigning this worker.",
                    slot + 1
                ));
                targets.push(None);
                continue;
            };
            exe = Some(cli);
        }
        lines.push(format!(
            "{} · {}\n{}\nRequired text: {}",
            v.path,
            target.label(),
            v.instruction,
            v.contains
        ));
        targets.push(Some(target));
    }
    let paused = holds
        .iter()
        .flatten()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    if !paused.is_empty() && lines.is_empty() {
        if !waits.iter().any(Option::is_some) {
            return Err(paused);
        }
        if stop.load(Ordering::Acquire) || !consent(
            "Save paused assignments on this device?",
            format!("{}\n{}\n\n{}\n\nSave this batch in place of any previous checkpoint. No requests will run. You must approve any future dispatch.",batch.folder,batch.summary(),paused),
        ).await {
            return Ok(false);
        }
    }
    let skills = if lines.is_empty() {
        (String::new(), json!([]))
    } else {
        library::packet(&local.desk()?.db, &local.profile, &batch.project, chat).map_err(failure)?
    };
    if !lines.is_empty() {
        let warning=exe.as_ref().map(|cli|format!("CLI: {}\nCodex may read other files accessible to your account. Usage charges may apply.",cli.display())).unwrap_or_default();
        let held_notice = if paused.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nThese workers will stay paused. Other proposals will be saved for review.\n{paused}"
            )
        };
        let description = format!(
            "Project: {}\n{}\n\n{}\n\nSend each worker its instruction and original file contents, plus any shared skills shown below. Only continue for a trusted project. Applying changes requires another approval.{held_notice}\n\n{}{}",
            batch.folder,
            warning,
            batch.summary(),
            lines.join("\n\n"),
            skills.0
        );
        if stop.load(Ordering::Acquire)
            || !consent(
                &format!(
                    "Allow {} requests, up to {} at once?",
                    lines.len(),
                    batch.parallel().min(lines.len())
                ),
                description,
            )
            .await
        {
            return Ok(false);
        }
    }
    let host = local.clone();
    let cancel = stop.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<Option<edits::Batch>> {
        ensure!(!cancel.load(Ordering::Acquire), "Assignment stopped.");
        let routes = choices
            .into_iter()
            .map(|choice| choice.or_else(|| provider.clone()))
            .collect();
        host.desk().map_err(anyhow::Error::msg)?.checkpoint(
            &mut batch,
            recovery.as_deref(),
            routes,
            holds.clone(),
            waits,
        )?;
        if targets.iter().all(Option::is_none) && holds.iter().any(Option::is_some) {
            return Ok(None);
        }
        let root = batch.folder.clone();
        let saved_chat = batch.chat.clone();
        let saved_key = batch.key.clone();
        let labels = targets
            .iter()
            .map(|t| t.as_ref().map(Target::label))
            .collect::<Vec<_>>();
        host.track(&batch, &labels, &holds);
        let staged = host.stage_approved(&mut batch, &cancel, &skills, &holds, |slot, request| {
            let result = targets[slot]
                .as_ref()
                .context("Missing worker approval.")?
                .execute(
                    &host,
                    request,
                    exe.as_deref(),
                    Path::new(&root),
                    &cancel,
                    &mut Meter::default(),
                );
            if let Err(error) = &result
                && let Some(pause) = error.downcast_ref::<route::QuotaPause>()
            {
                host.desk().map_err(anyhow::Error::msg)?.hold_worker(
                    &saved_chat,
                    &saved_key,
                    slot,
                    pause.to_string(),
                    pause.0.clone(),
                )?;
                return Err(edits::Held.into());
            }
            result
        });
        match staged {
            Ok(()) => Ok(Some(batch)),
            Err(e) if e.is::<edits::Held>() => Ok(None),
            Err(e) => Err(e),
        }
    })
    .await
    .map_err(|_| "An isolated assignment stopped.")?
    .map_err(failure)?;
    if stop.load(Ordering::Acquire) {
        return Err("Stopped before review. Check Changes for saved assignments.".into());
    }
    if let Some(batch) = result {
        local.desk()?.record_batch(&batch).map_err(failure)?;
    }
    Ok(true)
}

#[tauri::command]
async fn portable_stage(
    app: tauri::AppHandle,
    local: State<'_, Host>,
    chat: String,
    tasks: Vec<edits::Assignment>,
    provider: Option<Selection>,
    recovery: Option<String>,
    parallel: Option<usize>,
) -> Reply<bool> {
    let stop = local.claim(&chat)?;
    let result = stage(
        local.inner(),
        &chat,
        tasks,
        provider,
        recovery,
        parallel,
        stop,
    )
    .await;
    local.release(&app);
    result
}

#[tauri::command]
async fn portable_quota(
    local: State<'_, Host>,
    project: String,
    chat: String,
    digest: String,
    manual: bool,
) -> Reply<Value> {
    let host = local.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if host.quitting.load(Ordering::Acquire) {
            return Err("The application is closing.".to_owned());
        }
        let (folder, subscription) = host
            .desk()?
            .held_folder(&host.profile, &project, &chat, &digest)
            .map_err(failure)?;
        // Automatic readiness checks are cache-only. Only the user can start
        // a new account probe. Neither path creates or resumes a model job.
        if manual && subscription {
            account::refresh_for(&host.profile, Path::new(&folder)).map_err(failure)?;
        }
        let at = now();
        let offers = crate::provider_host::offers(&host.profile, &project, at);
        let desk = host.desk()?;
        desk.held_folder(&host.profile, &project, &chat, &digest)
            .map_err(failure)?;
        desk.quota_status(&project, &chat, &digest, manual, &offers, at)
            .map_err(failure)
    })
    .await
    .map_err(|_| "Allowance check interrupted.".to_owned())?
}

#[tauri::command]
async fn portable_clear_assignments(
    local: State<'_, Host>,
    chat: String,
    digest: String,
) -> Reply<bool> {
    if !consent("Discard saved assignments?", "Remove the saved instructions and partial proposals for this conversation. Project files and completed reviews remain unchanged.".into()).await {return Ok(false);}
    let active = local.active.lock().map_err(|_| "Restart the workspace.")?;
    if active.is_some() || local.quitting.load(Ordering::Acquire) {
        return Err("Wait for the active request to finish.".into());
    }
    local
        .desk()?
        .clear_recovery(&chat, &digest)
        .map_err(failure)?;
    Ok(true)
}

#[tauri::command]
async fn portable_verify_review(
    local: State<'_, Host>,
    chat: String,
    digest: String,
    status: String,
) -> Reply<Value> {
    let host = local.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if host.quitting.load(Ordering::Acquire) {
            return Err("The application is closing.".to_owned());
        }
        host.desk()?
            .verify_review(&chat, &digest, &status)
            .map_err(failure)
    })
    .await
    .map_err(|_| "Review check interrupted. Reopen Changes.".to_owned())?
}

#[tauri::command]
async fn portable_decide(
    local: State<'_, Host>,
    chat: String,
    digest: String,
    status: String,
    op: String,
) -> Reply<bool> {
    let batch = local
        .desk()?
        .reviewed(&chat, &digest, &status, &op)
        .map_err(failure)?;
    let action = match op.as_str() {
        "apply" => "Apply these verified file replacements?",
        "undo" => "Restore the saved originals and remove files created by this batch?",
        _ => "Discard this pending batch without changing the project?",
    };
    let description = format!(
        "{}\n\n{}\n\nReview {}\nOnly the exact recorded versions are eligible.",
        batch.folder,
        batch.summary(),
        digest
    );
    if !consent(action, description).await {
        return Ok(false);
    }
    let active = local.active.lock().map_err(|_| "Restart the workspace.")?;
    if active.is_some() || local.quitting.load(Ordering::Acquire) {
        return Err("Wait for the active request to stop.".into());
    }
    local
        .desk()?
        .integrate(&chat, &digest, &status, &op)
        .map_err(failure)?;
    Ok(true)
}

async fn ask(
    local: &Host,
    chat: String,
    text: String,
    provider: Option<Selection>,
    hub: Option<crate::hub::Link>,
    stop: Arc<AtomicBool>,
) -> Reply<bool> {
    if let Some(topic) = companions::questions::topic(&text) {
        if hub.is_some() {
            return Err("Ask about plugins outside the current Hub assignment.".into());
        }
        let host = local.clone();
        return tauri::async_runtime::spawn_blocking(move || {
            companions::questions::answer(&host, &chat, &text, topic, &stop)
        }).await.map_err(|_| "Local plugin check interrupted.".to_owned())?;
    }
    let notice = if let Some(link) = &hub {
        link.require(&local.profile).map_err(failure)?;
        format!(
            "Hub claim {} (revision {}). This shares status and available token totals with your Hub and stops on loss of the claim. The reply stays local.\n\n",
            link.work, link.fence
        )
    } else {
        String::new()
    };
    let request = local.desk()?.request(&chat, &text).map_err(failure)?;
    let project: String = local
        .desk()?
        .db
        .query_row("SELECT project FROM chats WHERE id=?", [&chat], |r| {
            r.get(0)
        })
        .map_err(|_| "Missing project.")?;
    let mut target = Target::new(local, &project, &id(), 0, provider.as_ref(), false)?;
    if let Some(reason) = target.preview(local, &request.path, &stop).await? {
        return Err(reason);
    }
    let exe=runner::cli(Path::new(&request.path)).ok_or("Codex CLI was not found. Install the CLI, sign in, then restart Agent Harness Desktop with Codex on PATH.")?;
    let dialog=rfd::AsyncMessageDialog::new().set_title("Allow one read-only Codex request?")
        .set_description(format!(
            "{notice}{}\nWorking folder: {}\nCLI: {}\n\nThis sends your request and {} prior exchanges to the model provider. Codex may read files outside this folder with your account permissions. Only continue for a trusted project. Usage charges may apply.\n\n{}",
            target.label(),request.path,exe.display(),request.history,request.message.chars().take(320).collect::<String>()))
        .set_level(rfd::MessageLevel::Warning).set_buttons(rfd::MessageButtons::YesNo).show().await;
    if dialog != rfd::MessageDialogResult::Yes || stop.load(Ordering::Acquire) {
        return Ok(false);
    }
    let assignment = hub
        .map(|link| {
            crate::hub::supervisor::start(&local.profile, &link.work, link.fence, stop.clone())
        })
        .transpose()
        .map_err(failure)?;
    let seq = local.desk()?.begin(&request).map_err(failure)?;
    let host = local.clone();
    let answer = tauri::async_runtime::spawn_blocking(move || {
        use crate::hub::supervisor::Outcome;
        if let Some(job) = &assignment {
            job.check().map_err(failure)?;
        }
        let mut meter = Meter::default();
        let result = target.execute(
            &host,
            &request,
            Some(&exe),
            Path::new(&request.path),
            &stop,
            &mut meter,
        );
        if let Some(job) = assignment {
            if let Some(total) = meter.total {
                job.tokens(total).map_err(failure)?;
            }
            let outcome = if stop.load(Ordering::Acquire) || job.check().is_err() {
                Outcome::Stopped
            } else if result.is_ok() {
                Outcome::Review
            } else {
                Outcome::Failed
            };
            job.finish(outcome).map_err(failure)?;
            if outcome == Outcome::Stopped {
                return Err("Hub work stopped. Check the assignment before retrying.".into());
            }
        }
        result.map_err(failure)
    })
    .await
    .unwrap_or_else(|_| Err("The local worker stopped unexpectedly.".into()));
    local
        .desk()?
        .finish(seq, answer.as_ref().cloned().map_err(|v| v.as_str()))
        .map_err(failure)?;
    Ok(true)
}

#[tauri::command]
async fn portable_ask(
    app: tauri::AppHandle,
    local: State<'_, Host>,
    chat: String,
    text: String,
    provider: Option<Selection>,
    hub: Option<crate::hub::Link>,
    plugins_only: Option<bool>,
) -> Reply<bool> {
    if plugins_only == Some(true) && companions::questions::topic(&text).is_none() {
        return Err("Try “What plugins are installed?” or “Is Blender enabled?” for a local check.".into());
    }
    let stop = local.claim(&chat)?;
    let result = ask(local.inner(), chat, text, provider, hub, stop).await;
    local.release(&app);
    result
}

impl Local {
    // Check the exact approved skills for each dispatch. Drop the database lock
    // before starting work so unrelated proposals can run concurrently.
    fn stage_approved(
        &self,
        batch: &mut edits::Batch,
        cancel: &AtomicBool,
        skills: &(String, Value),
        holds: &[Option<String>],
        execute: impl Fn(usize, &Request) -> Result<String> + Sync,
    ) -> Result<()> {
        batch.original()?;
        let profile = &self.profile;
        let conversation = batch.chat.clone();
        let project = batch.project.clone();
        let key = batch.key.clone();
        batch.stage_with(
            cancel,
            holds,
            |slot, dir, prompt| {
                let (path, identity) = runner::folder(dir, profile)?;
                let request = Request {
                    chat: String::new(),
                    path,
                    identity,
                    revision: 0,
                    prompt: format!("{}{}", prompt, skills.0),
                    message: String::new(),
                    history: 0,
                };
                library::recheck(
                    &self.desk().map_err(anyhow::Error::msg)?.db,
                    profile,
                    &project,
                    &conversation,
                    &skills,
                )?;
                self.phase(&key, slot, Phase::Working);
                let output = execute(slot, &request)?;
                self.phase(&key, slot, Phase::Checking);
                library::record(
                    &self.desk().map_err(anyhow::Error::msg)?.db,
                    &conversation,
                    slot,
                    &skills.1,
                )?;
                Ok(output)
            },
            |slot, change| {
                self.desk()
                    .map_err(anyhow::Error::msg)?
                    .retain(&conversation, &key, slot, change)
            },
            |slot, result| {
                self.phase(
                    &key,
                    slot,
                    match result {
                        Ok(c) if c.worker => Phase::Saved,
                        Ok(_) => Phase::Verified,
                        Err(_) if cancel.load(Ordering::Acquire) => Phase::Stopped,
                        Err(e) if e.is::<edits::Held>() => Phase::Held,
                        Err(_) => Phase::Failed,
                    },
                )
            },
        )
    }
    fn claim(&self, chat: &str) -> Reply<Arc<AtomicBool>> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut slot = self.active.lock().map_err(|_| "Restart the workspace.")?;
        if slot.is_some() || self.quitting.load(Ordering::Acquire) {
            return Err("A request is already running or the window is closing.".into());
        }
        *slot = Some((chat.into(), stop.clone()));
        Ok(stop)
    }
    fn release(&self, app: &tauri::AppHandle) {
        if let Ok(mut slot) = self.active.lock() {
            if let Ok(mut progress) = self.progress.lock() {
                progress.take();
            }
            slot.take();
        }
        if self.quitting.load(Ordering::Acquire) {
            app.exit(0);
        }
    }
}

fn startup_failure() -> ! {
    rfd::MessageDialog::new().set_title("Agent Harness Desktop could not start")
        .set_description("Use an ordinary account. Close other instances and check permissions for your application data folder.")
        .set_level(rfd::MessageLevel::Error).show();
    std::process::exit(1);
}

fn open(app: &tauri::App) -> Result<Host> {
    ensure!(
        unsafe { libc::geteuid() } != 0,
        "Use an ordinary desktop account."
    );
    let root = app.path().app_local_data_dir()?.join("desktop");
    let desk = Desk::open(&root)?;
    let profile = root.canonicalize()?;
    companions::startup(&profile, &desk);
    Ok(Arc::new(Local {
        desk: Mutex::new(desk),
        profile,
        active: Mutex::new(None),
        progress: Mutex::new(None),
        quitting: AtomicBool::new(false),
    }))
}

pub fn run() {
    let mut context = tauri::generate_context!();
    let window = &mut context.config_mut().app.windows[0];
    window.label = "portable".into();
    window.visible = true;
    window.decorations = true;
    // A compositor can place an oversized requested window below its panel.
    // Start inside a small laptop work area even before maximization is acknowledged.
    window.width = 1040.0;
    window.height = 600.0;
    window.maximized = true;
    let built = tauri::Builder::default()
        .manage(Mutex::new(CloseReview::default()))
        .manage(companions::setup::Reviews::default())
        .setup(|app| {
            app.manage(open(app).unwrap_or_else(|_| startup_failure()));
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "portable" {
                return;
            }
            let app = window.app_handle();
            match event {
                tauri::WindowEvent::CloseRequested { api, .. } if defer_close(app) => {
                    api.prevent_close();
                }
                tauri::WindowEvent::Destroyed => {
                    let gate = app.state::<Mutex<CloseReview>>();
                    *gate.lock().unwrap_or_else(|e| e.into_inner()) = CloseReview::Loading;
                    crate::page_preview::close(app);
                }
                _ => {}
            }
        })
        .invoke_handler(crate::page_preview::guarded(tauri::generate_handler![
            crate::page_preview::open_browser,
            providers,
            addons,
            provider_check,
            provider_auth, google_status,
            direct_api,
            local_model,
            hub,
            companions::manage_companions,
            companions::creative_account,
            companions::setup::plugin_setup,
            companions::restore_companions,
            companions::desktop_tools,
            companions::open_workspace,
            portable_snapshot,
            portable_close,
            portable_board,
            portable_knowledge,
            portable_check_history,
            portable_check_start,
            portable_check_stop,
            portable_library,
            portable_folder,
            portable_create,
            portable_note,
            portable_file,
            portable_stage,
            portable_progress,
            portable_notice,
            portable_decide,
            portable_verify_review,
            portable_clear_assignments,
            portable_quota,
            portable_stop,
            portable_ask
        ]))
        .build(context);
    match built {
        Ok(app) => app.run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = event
                && let Some(local) = app.try_state::<Host>()
            {
                if defer_close(app) {
                    api.prevent_exit();
                    return;
                }
                local.quitting.store(true, Ordering::Release);
                if local.stop(None) {
                    api.prevent_exit();
                }
            }
        }),
        Err(_) => startup_failure(),
    }
}

#[cfg(test)]
mod skill_workers;

#[cfg(test)]
#[test]
fn close_review_guards_both_exit_paths_without_accepting_stale_answers() {
    let mut gate = CloseReview::default();
    assert!(gate.request().is_none());
    assert!(gate.answer("quit", None).is_err());
    assert_eq!(gate.answer("ready", None), Ok(false));
    let first = gate.request().unwrap();
    assert_eq!(gate.request().as_deref(), Some(first.as_str()));
    assert!(gate.answer("quit", Some("unrelated")).is_err());
    assert_eq!(gate.answer("keep", Some(&first)), Ok(false));
    let next = gate.request().unwrap();
    assert_ne!(first, next);
    assert!(gate.answer("quit", Some(&first)).is_err());
    assert_eq!(gate.answer("quit", Some(&next)), Ok(true));
    assert!(gate.request().is_none());
    assert!(gate.answer("ready", None).is_err());
}
