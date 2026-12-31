//! Single supported system dependency. No command lines, paths, or URLs come
//! from the catalog. A missing grant is a durable inbox item, never a tray prompt.
use super::*;
use crate::{
    Harness,
    policy::{Operation, Policy},
};
use anyhow::bail;
use windows_sys::Win32::System::Registry::*;

pub(crate) type RuntimeVersion = [u32; 4];

pub(crate) fn current_runtime() -> Option<RuntimeVersion> {
    let sub = wide(r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64");
    let read = |name: &str| {
        let mut v = 0u32;
        let mut size = size_of::<u32>() as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                sub.as_ptr(),
                wide(name).as_ptr(),
                RRF_SUBKEY_WOW6464KEY | RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut v as *mut u32).cast(),
                &mut size,
            )
        };
        (result == 0 && size == 4).then_some(v)
    };
    if read("Installed")? != 1 {
        return None;
    }
    Some([
        read("Major")?,
        read("Minor")?,
        read("Bld")?,
        read("Rbld").unwrap_or(0),
    ])
}

fn label(v: RuntimeVersion) -> String {
    format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3])
}

pub(crate) fn status_for(project: &Value) -> Value {
    let mut report = status();
    report["package"] = json!(setup::bundled());
    report["runtime"] = json!(current_runtime().map(label));
    if yes(&report, "available") {
        let detail = (|| -> Result<()> {
            let policy = verified_policy(&directory()?)?;
            ensure!(
                s(project, "folderId") == policy.project
                    && policy.project_root.as_deref() == Some(s(project, "root")),
                "This project has no matching machine policy."
            );
            let client = native::caller(std::process::id(), Transport::Uac)?;
            ensure!(
                policy.account == client.sid && policy.allows_client(&client.client),
                "The signed policy does not cover this account and desktop release."
            );
            report["matched"] = json!(true);
            let current = policy.verify_root().is_ok()
                && policy.permission == n(project, "permission")
                && policy.trusted == yes(project, "trusted")
                && policy.expires > now();
            report["current"] = json!(current);
            report["serviceAllowed"] = json!(current && policy.helper && policy.trusted);
            report["runtimeAllowed"] = json!(
                current
                    && policy.runtime_granted
                    && policy.trusted
                    && yes(&report, "enabled")
                    && report["status"] == "running"
            );
            report["uac"] = json!(current && policy.uac);
            if !current {
                report["reason"] = json!(
                    "The permission version or signed policy needs renewal. You can still disable or remove the helper."
                );
            }
            Ok(())
        })();
        if let Err(e) = detail {
            report["available"] = json!(false);
            report["reason"] = json!(e.to_string());
        }
    }
    report
}

/// The signed manifest authorizes a minimum version check. It never grants
/// machine access. The service separately verifies the project and installer.
fn machine_access(tx: &Tx, p: &Value, task: Option<&str>, permission: i64) -> Result<bool> {
    let task = task.map(|key| tx.get("tasks", key)).transpose()?;
    if let Some(t) = &task {
        ensure!(
            t["project"] == p["id"] && t["status"] == "working",
            "The task is no longer active."
        );
    }
    ensure!(
        p["permission"] == permission,
        "Project permissions changed."
    );
    let policy = Policy::load(tx, p, task.as_ref())?;
    let decision = policy.decide(Operation::InstallMachine, false);
    ensure!(
        decision != crate::policy::Decision::Deny,
        "The system runtime is blocked by access restrictions."
    );
    Ok(policy.trusted && decision == crate::policy::Decision::Helper)
}
fn pending(
    tx: &Tx,
    p: &Value,
    version: RuntimeVersion,
    name: &str,
    silent: bool,
) -> Result<(Value, bool)> {
    let key = hash(serde_json::to_vec(&json!([
        "vc14",
        p["id"],
        p["permission"],
        version
    ]))?);
    if let Some(row) = tx.find("approvals", &key)? {
        return Ok((row, false));
    }
    let text = format!(
        "{name} needs Visual C++ x64 {}. Review the restricted Windows helper in Settings.",
        label(version)
    );
    let row = json!({"id":key,"operation":"vc14","project":p["id"],"permission":p["permission"],
        "minimum":version,"status":"pending","source":"verified tool requirement","reason":text,"at":now()});
    tx.put("approvals", &row)?;
    if !silent {
        tx.audit(&row, "Machine approval needed", &text)?;
    }
    Ok((row, true))
}

impl Harness {
    pub(crate) fn ensure_runtime(
        &self,
        project: &str,
        permission: i64,
        task: Option<&str>,
        name: &str,
        minimum: RuntimeVersion,
        allow_service: bool,
    ) -> Result<()> {
        if current_runtime().is_some_and(|v| v >= minimum) {
            return Ok(());
        }
        let (p, eligible) = self.write(|tx| {
            let p = tx.get("projects", project)?;
            let allowed = machine_access(tx, &p, task, permission)?;
            Ok((p, allowed))
        })?;
        let state = status_for(&p);
        let silent = allow_service && eligible && yes(&state, "runtimeAllowed");
        let (row, new) = self.write(|tx| {
            let latest = tx.get("projects", project)?;
            machine_access(tx, &latest, task, permission)?;
            let (mut intent, new) = pending(tx, &latest, minimum, name, silent)?;
            if silent && new {
                intent["status"] = json!("running");
                intent["source"] = json!("protected runtime grant");
                tx.put("approvals", &intent)?;
                tx.audit(
                    &intent,
                    "Machine operation",
                    "The approved helper is checking the pinned runtime installer.",
                )?;
            }
            Ok((intent, new))
        })?;
        if !silent || !new {
            bail!(
                "{} No unattended retry. Other tasks can continue.",
                s(&row, "reason")
            );
        }
        let result = request(AdminTask::Runtime, &p, || {
            self.write(|tx| {
                let latest = tx.get("projects", project)?;
                ensure!(
                    machine_access(tx, &latest, task, permission)?
                        && tx.get("approvals", s(&row, "id"))?["status"] == "running",
                    "Machine permission changed."
                );
                Ok(())
            })
        })
        .and_then(|_| {
            ensure!(
                current_runtime().is_some_and(|v| v >= minimum),
                "Check the runtime version in Windows before retrying."
            );
            Ok(())
        });
        self.write(|tx| {
            let mut saved = tx.get("approvals", s(&row, "id"))?;
            if saved["status"] == "running" {
                saved["status"] = json!(if result.is_ok() {
                    "confirmed"
                } else {
                    "inspect"
                });
                tx.put("approvals", &saved)?;
            }
            tx.audit(
                &saved,
                "Machine operation",
                if result.is_ok() {
                    "Required runtime version verified."
                } else {
                    "Check the installer receipt and installed version before continuing."
                },
            )
        })?;
        result
    }
    pub(crate) fn check_machine_requests(
        &self,
        project: &str,
        dismiss: Option<&str>,
    ) -> Result<()> {
        let installed = current_runtime();
        self.write(|tx| {
            let p = tx.get("projects", project)?;
            for mut row in tx
                .scoped("approvals", project, None)?
                .into_iter()
                .filter(|r| {
                    r["operation"] == "vc14" && matches!(s(r, "status"), "inspect" | "pending")
                })
            {
                let minimum: RuntimeVersion = serde_json::from_value(row["minimum"].clone())?;
                if p["permission"] != row["permission"] {
                    row["status"] = json!("revoked");
                } else if installed.is_some_and(|v| v >= minimum) {
                    row["status"] = json!("confirmed");
                } else if dismiss == Some(s(&row, "id")) {
                    row["status"] = json!("declined");
                } else {
                    continue;
                }
                tx.put("approvals", &row)?;
                tx.audit(
                    &row,
                    "Machine operation",
                    &format!(
                        "Runtime request {}. Review dependent tasks before resuming.",
                        s(&row, "status")
                    ),
                )?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_missing_runtime_creates_one_pending_request_and_never_prompts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let h = Harness::open(root.path())?;
        let p = h.snapshot()?["projects"][0].clone();
        let project = s(&p, "id");
        let version = [14, 65534, 65534, 65534];
        let one = h.write(|tx| {
            assert!(!machine_access(tx, &p, None, 1)?);
            let (one, new) = pending(tx, &p, version, "node", false)?;
            assert!(new);
            assert!(!pending(tx, &p, version, "cargo", false)?.1);
            assert_eq!(tx.scoped("approvals", project, None)?.len(), 1);
            Ok(one)
        })?;
        h.check_machine_requests(project, Some(s(&one, "id")))?;
        let (row, new) = h.write(|tx| pending(tx, &p, version, "node", false))?;
        assert!(!new);
        assert_eq!(row["status"], "declined");
        h.write(|tx| {
            let mut restricted = p.clone();
            restricted["denied"] = json!([Operation::InstallMachine]);
            assert!(machine_access(tx, &restricted, None, 1).is_err());
            assert!(machine_access(tx, &p, None, 2).is_err());
            Ok(())
        })?;
        if let Some(v) = current_runtime() {
            eprintln!("Installed x64 runtime {}", label(v));
        }
        Ok(())
    }
    #[test]
    fn uncertain_machine_action_blocks_updates_and_is_never_automatically_repeated() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Harness::open(tmp.path())?;
        let p = h.snapshot()?["projects"][0].clone();
        let version = [14, 65534, 3, 0];
        let intent = h.write(|tx| {
            let (mut row, _) = pending(tx, &p, version, "cargo", true)?;
            row["status"] = json!("running");
            tx.put("approvals", &row)?;
            assert!(
                crate::update::idle::persisted(&tx.0)?
                    .unwrap()
                    .contains("restricted machine")
            );
            Ok(row["id"].clone())
        })?;
        drop(h);
        let h = Harness::open(tmp.path())?;
        h.write(|tx| {
            let (prior, new) = pending(tx, &p, version, "cargo", true)?;
            assert_eq!(prior["id"], intent);
            assert!(!new);
            assert_eq!(prior["status"], "inspect");
            crate::policy::invalidate(tx, s(&p, "id"), "Access revoked.")?;
            assert_eq!(
                tx.get("approvals", intent.as_str().unwrap())?["status"],
                "revoked"
            );
            Ok(())
        })
    }
}
