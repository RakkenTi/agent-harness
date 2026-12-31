//! Native setup only. Project data cannot choose a package, a UAC command or
//! a destination. Policy import requires a foreground file chooser and consent.
use super::*;
use crate::{
    broker::setup,
    policy::{Decision, Operation, Policy},
};
use anyhow::{Result, ensure};

fn authorize(h: &Harness, project: &Value) -> Result<()> {
    h.write(|tx| {
        let current = tx.get("projects", s(project, "id"))?;
        let policy = Policy::load(tx, &current, None)?;
        ensure!(
            current["permission"] == project["permission"]
                && current["root"] == project["root"]
                && policy.trusted == yes(project, "trusted")
                && policy.decide(Operation::InstallMachine, false) != Decision::Deny,
            "Machine setup is disabled or the project grant changed."
        );
        Ok(())
    })
}

fn foreground(window: &tauri::WebviewWindow) -> Reply<()> {
    if window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || window.is_minimized().unwrap_or(true)
    {
        return Err("Return to the main window to set up machine components.".into());
    }
    Ok(())
}

#[tauri::command]
pub(super) async fn setup_machine(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    project: String,
) -> Reply<String> {
    let _operation = ipc(&h, true)?;
    foreground(&window)?;
    if !setup::bundled() {
        return Err("This build has no verified machine setup package.".into());
    }
    let h = h.inner().clone();
    let project = h.project(&project).map_err(explain)?;
    let scope = json!({"id":id(),"project":project["id"]});
    authorize(&h, &project).map_err(explain)?;
    let selection = rfd::AsyncFileDialog::new()
        .set_title("Choose the publisher's signed project grant")
        .add_filter("Signed project policy", &["json"])
        .pick_file()
        .await;
    let Some(selection) = selection else {
        h.write(|tx| {
            tx.audit(
                &scope,
                "Machine operation",
                "Policy selection cancelled. Nothing was installed.",
            )
        })
        .map_err(explain)?;
        return Ok("Setup cancelled.".into());
    };
    let p = project.clone();
    let path = selection.path().to_owned();
    let setup=tauri::async_runtime::spawn_blocking(move||setup::Setup::prepare(&p,&path))
        .await.map_err(|e|e.to_string())?.map_err(|err|{
            let _=h.write(|tx|tx.audit(&scope,"Machine operation","Setup refused before Windows authorization. Check the signed package and project grant."));
            explain(err)
        })?;
    foreground(&window)?;
    authorize(&h, &project).map_err(explain)?;
    let accepted = rfd::AsyncMessageDialog::new()
        .set_title("Restricted Windows setup")
        .set_description(setup.description(&project))
        .set_buttons(rfd::MessageButtons::YesNo)
        .set_level(rfd::MessageLevel::Warning)
        .show()
        .await;
    if accepted != rfd::MessageDialogResult::Yes {
        h.write(|tx| {
            tx.audit(
                &scope,
                "Machine operation",
                "Declined setup. No Windows action dispatched.",
            )
        })
        .map_err(explain)?;
        return Ok("Setup declined. Ordinary work can continue.".into());
    }
    foreground(&window)?;
    tauri::async_runtime::spawn_blocking(move||{
        authorize(&h,&project).map_err(explain)?;
        h.write(|tx|tx.audit(&scope,"Interactive approval","Approved setup of signed components and project policy. Service registration remains separate.")).map_err(explain)?;
        let result=setup.apply(&project,||{
            ensure!(foreground(&window).is_ok(),"Restore the desktop before continuing setup.");
            authorize(&h,&project)
        }).map_err(explain);
        let note=if result.is_ok(){"Verified signed machine components. Service remains disabled."}
            else{"Setup stopped. Check the protected grant and installed components before retrying."};
        h.write(|tx|tx.audit(&scope,"Machine operation",note)).map_err(explain)?;
        result
    }).await.map_err(|e|e.to_string())?
}
