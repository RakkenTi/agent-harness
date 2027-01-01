//! Verified portable packages. Managed tools are under the current user's
//! private profile, each scoped to a project and an immutable installation ID.
//! Elevated machine-wide installs use the separate restricted broker.
mod archive;
pub(crate) mod runtime;
use crate::{
    Harness,
    feed::{Feed, TOOLS, Tool, Verified},
    policy::{Decision, Operation, Policy},
    process, projects,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use semver::Version;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::PathBuf, sync::atomic::Ordering};

const DAY: i64 = 24 * 60 * 60 * 1000;
const TOOLS_UNAVAILABLE: &str =
    "This channel updates the app only. Install missing command-line tools separately and check again.";

fn app_only() -> bool {
    option_env!("HARNESS_DESKTOP_APP_UPDATES_ONLY") == Some("1")
}

#[derive(Clone)]
struct Grant {
    project: String,
    permission: i64,
    task: Option<String>,
    interactive: bool,
    update: bool,
}
impl Grant {
    fn check(&self, tx: &Tx) -> Result<()> {
        let p = tx.get("projects", &self.project)?;
        ensure!(
            n(&p, "permission") == self.permission,
            "Project permissions changed. Review this installation again."
        );
        let task = self
            .task
            .as_ref()
            .map(|key| tx.get("tasks", key))
            .transpose()?;
        if let Some(t) = &task {
            ensure!(
                t["project"] == p["id"] && t["status"] == "working",
                "The original task is no longer active."
            );
        }
        let global = tx.get("settings", "global")?;
        ensure!(
            !yes(&global, "maintenancePending"),
            "Wait for application maintenance."
        );
        match Policy::load(tx, &p, task.as_ref())?.decide(Operation::InstallLocal, true) {
            Decision::Deny => bail!("Portable installations are restricted in this scope."),
            Decision::Allow if !self.interactive => {
                let key = if self.update {
                    "toolUpdates"
                } else {
                    "autoTools"
                };
                let on = p[key]
                    .as_bool()
                    .or_else(|| global[key].as_bool())
                    .unwrap_or(!self.update);
                ensure!(
                    on,
                    "Automatic tool setup is off. Review the package under Settings."
                );
            }
            Decision::Allow | Decision::Approval if self.interactive => (),
            _ => bail!("Open Settings and approve a project-local portable installation first."),
        }
        Ok(())
    }
}
fn owner(project: &str, name: &str) -> String {
    hash(format!("tool/{project}/{name}"))
}

fn eligible(previous: Option<&Value>, tool: &Tool) -> Result<()> {
    if let Some(row) = previous {
        let next = Version::parse(&tool.version)?;
        let old = Version::parse(s(row, "version"))?;
        ensure!(
            next > old || next == old && row["hash"] == tool.artifact.sha256,
            "This package would downgrade or replace an existing version. Check the publisher's release history."
        );
    }
    Ok(())
}
fn selected(doc: &Verified, name: &str) -> Result<Tool> {
    doc.catalog.tools.iter().find(|t|t.name==name).cloned()
        .with_context(||format!("The signed feed has no compatible {name} package. Use an existing compatible installation."))
}

impl Harness {
    fn installed_tool(
        &self,
        feed: &Feed,
        project: &str,
        name: &str,
        row: &Value,
    ) -> Result<PathBuf> {
        ensure!(
            row["id"] == owner(project, name) && row["name"] == name && row["project"] == project,
            "Wrong installation owner."
        );
        let tag = s(row, "install");
        valid_id(tag)?;
        let base = projects::within(
            self.profile(),
            &format!("Tools/{}/{tag}", &owner(project, name)[..24]),
            true,
        )?;
        let metadata = projects::within(&base, "catalog.json", true)?;
        ensure!(
            metadata.metadata()?.len() <= 1024 * 1024,
            "Unexpected tool metadata."
        );
        let signed = feed.verify(fs::read(metadata)?, None)?;
        let tool = selected(&signed, name)?;
        ensure!(
            row["hash"] == tool.artifact.sha256
                && row["version"] == tool.version
                && row["sequence"] == signed.catalog.sequence,
            "Installation differs from the original package."
        );
        archive::package(
            &tool,
            &projects::within(&base, "package.zip", true)?,
            &projects::within(&base, "content", true)?,
            false,
        )
    }
    fn install(&self, feed: &Feed, grant: &Grant, tool: &Tool, doc: &Verified) -> Result<PathBuf> {
        let _lock = self
            .0
            .provision
            .lock()
            .map_err(|_| anyhow::anyhow!("Tool installer unavailable."))?;
        let project = &grant.project;
        let name = &tool.name;
        let key = owner(project, name);
        let verify = |tx: &Tx| -> Result<Option<Value>> {
            ensure!(
                !self.0.stopping.load(Ordering::Acquire),
                "The supervisor is stopping."
            );
            grant.check(tx)?;
            feed.current(tx, doc)?;
            ensure!(
                *tool == selected(doc, name)?,
                "The approved package changed."
            );
            let prior = tx.find("managedTools", &key)?;
            eligible(prior.as_ref(), tool)?;
            Ok(prior)
        };
        let before = self.write(verify)?;
        if let Some(minimum) = tool.vc14_minimum {
            self.ensure_runtime(
                project,
                grant.permission,
                grant.task.as_deref(),
                name,
                minimum,
                !grant.interactive,
            )?;
            self.write(verify)?;
        }
        if let Some(row) = before
            .as_ref()
            .filter(|r| r["hash"] == tool.artifact.sha256)
            && let Ok(path) = self.installed_tool(feed, project, name, row)
        {
            self.write(|tx| {
                let mut v = row.clone();
                v["checked"] = json!(now());
                tx.put("managedTools", &v)
            })?;
            return Ok(path);
        }
        let parent = projects::within(self.profile(), &format!("Tools/{}", &key[..24]), false)?;
        fs::create_dir_all(&parent)?;
        let stage = tempfile::Builder::new()
            .prefix("staging-")
            .tempdir_in(&parent)?;
        let archive = feed.download(&tool.artifact, stage.path(), 128 * 1024 * 1024)?;
        let path = stage.path().join("package.zip");
        drop(archive.persist_noclobber(&path)?);
        let content = stage.path().join("content");
        fs::create_dir(&content)?;
        fs::write(stage.path().join("catalog.json"), &doc.document)?;
        let exe = archive::package(tool, &path, &content, true)?;
        self.write(verify)?;
        let detected = runtime::probe(name, &exe, true)?;
        let manifest = Version::parse(&tool.version)?;
        ensure!(
            detected == format!("{}.{}.{}", manifest.major, manifest.minor, manifest.patch),
            "Package reported a different version. Nothing was activated."
        );
        let install = id();
        let dest = parent.join(&install);
        fs::rename(stage.path(), &dest)?;
        let row = json!({"id":key,"project":project,"permission":grant.permission,"name":name,
            "owner":"harness","version":tool.version,"hash":tool.artifact.sha256,
            "install":install,"checked":now(),"sequence":doc.catalog.sequence,"at":now()});
        let path = self.installed_tool(feed, project, name, &row)?;
        self.write(|tx| {
            ensure!(verify(tx)? == before, "Tool changed during installation.");
            if let Some(prior) = &before {
                let mut retired = prior.clone();
                retired["id"] = retired["install"].clone();
                tx.put("retiredTools", &retired)?;
            }
            tx.put("managedTools", &row)?;
            tx.audit(
                &row,
                "Verified tool installed",
                &format!(
                    "{name} {} · project only · SHA-256 {}",
                    tool.version, tool.artifact.sha256
                ),
            )
        })?;
        Ok(path)
    }
    fn tool_records(&self, project: &str) -> Result<Vec<Value>> {
        self.write(|tx| tx.scoped("managedTools", project, None))
    }
    pub(crate) fn tool_scope(
        &self,
        project: &str,
        task: Option<&Value>,
        needed: &[&str],
    ) -> Result<runtime::Scope> {
        let mut preferred = BTreeMap::new();
        if needed.is_empty() {
            return Ok(runtime::Scope::enter(preferred));
        }
        let records = self.tool_records(project)?;
        let mut external = BTreeMap::new();
        for name in needed.iter().copied() {
            ensure!(TOOLS.contains(&name), "Unknown development tool.");
            if runtime::current(name).is_some() {
                continue;
            }
            if let Some(path) = process::installed(name)
                && runtime::probe(name, &path, false).is_ok()
            {
                external.insert(name.into(), path);
                continue;
            }
            let feed = Feed::configured().with_context(|| {
                format!("No compatible {name} installation. Review Settings and retry.")
            })?;
            let exe = if let Some(row) = records.iter().find(|v| v["name"] == name) {
                self.installed_tool(&feed, project, name, row)
                    .with_context(|| format!("Repair the project copy of {name} in Settings."))?
            } else {
                ensure!(!app_only(), "Missing {name}. {TOOLS_UNAVAILABLE}");
                let p = self.project(project)?;
                let grant = Grant {
                    project: project.into(),
                    permission: n(&p, "permission"),
                    task: task.map(|t| s(t, "id").into()),
                    interactive: false,
                    update: false,
                };
                self.write(|tx| grant.check(tx))?;
                let doc = feed.fetch(self)?;
                let tool = selected(&doc, name)?;
                self.install(&feed, &grant, &tool, &doc)?
            };
            preferred.insert(name.into(), exe);
        }
        Ok(runtime::Scope::pin(preferred, external))
    }

    /// Status and probes are read-only. Never fetch or install when opening settings.
    pub(crate) fn runtime_status(&self, project: &str) -> Result<Value> {
        self.project(project)?;
        let records = self.tool_records(project)?;
        let feed = Feed::configured();
        let mut preferred = BTreeMap::new();
        let mut inventory = json!({});
        for &name in TOOLS {
            let existing = process::installed(name);
            let probe = existing
                .as_deref()
                .map(|exe| runtime::probe(name, exe, true));
            if let Some(Ok(version)) = &probe {
                inventory[name] = json!({"owner":"external","version":version,"path":existing});
                continue;
            }
            let mut msg = probe
                .and_then(Result::err)
                .map(|e| crate::secrets::redact(&e.to_string()))
                .unwrap_or_else(|| "No compatible installation detected.".to_owned());
            if let Some(row) = records.iter().find(|v| v["name"] == name) {
                let managed = feed
                    .as_ref()
                    .map_err(|e| anyhow::anyhow!("{e}"))
                    .and_then(|source| self.installed_tool(source, project, name, row));
                match managed {
                    Ok(exe) => {
                        inventory[name] = json!({"owner":"harness","version":row["version"],"path":exe,"hash":row["hash"],"checked":row["checked"]});
                        preferred.insert(name.to_owned(), exe);
                        continue;
                    }
                    Err(e) => {
                        msg = format!(
                            "Repair required. {}",
                            crate::secrets::redact(&e.to_string())
                        )
                    }
                }
            }
            inventory[name] = json!({"owner":"missing","error":msg});
        }
        let _scope = runtime::Scope::enter(preferred);
        let mut status = crate::codex::describe(&inventory);
        self.wake_available(project, &status)?;
        status["inventory"] = inventory;
        status["sourceError"] = if app_only() {
            json!(TOOLS_UNAVAILABLE)
        } else {
            json!(feed.err().map(|e| e.to_string()))
        };
        Ok(status)
    }
    pub(crate) fn manual_tool(
        &self,
        project: &str,
        name: &str,
        approve: impl FnOnce(&str) -> bool,
    ) -> Result<Value> {
        ensure!(TOOLS.contains(&name), "Choose a supported tool.");
        if let Some(path) = process::installed(name)
            && runtime::probe(name, &path, true).is_ok()
        {
            return Ok(
                json!({"result":format!("Reusing {name}. The existing installation was left unchanged.")}),
            );
        }
        ensure!(!app_only(), "{TOOLS_UNAVAILABLE}");
        let p = self.project(project)?;
        let grant = Grant {
            project: project.into(),
            permission: n(&p, "permission"),
            task: None,
            interactive: true,
            update: false,
        };
        self.write(|tx| grant.check(tx))?;
        let feed = Feed::configured()?;
        let doc = feed.fetch(self)?;
        let tool = selected(&doc, name)?;
        let message = format!(
            "Install {name} {} for {} only?\n\n{}\n\nThis signed portable package uses {} MiB. Harness will verify and run its version check under your account. No machine settings will change.\n\nSHA-256 {}",
            tool.version,
            s(&p, "name"),
            s(&p, "root"),
            tool.artifact.size.div_ceil(1024 * 1024),
            tool.artifact.sha256
        );
        ensure!(approve(&message), "No tool was installed.");
        self.install(&feed, &grant, &tool, &doc)?;
        Ok(
            json!({"result":format!("Verified {name} {}. Retry the affected operation.",tool.version)}),
        )
    }

    pub(crate) fn tool_updates(&self, at: i64) -> Result<()> {
        if app_only() {
            return Ok(());
        }
        let due = self.write(|tx| {
            let mut list = Vec::new();
            for row in tx
                .list("managedTools")?
                .into_iter()
                .filter(|v| n(v, "checked") < at - DAY)
            {
                let id = s(&row, "project");
                let p = tx.get("projects", id)?;
                let grant = Grant {
                    project: id.into(),
                    permission: n(&p, "permission"),
                    task: None,
                    interactive: false,
                    update: true,
                };
                if grant.check(tx).is_ok() {
                    list.push((grant, row));
                }
            }
            Ok(list)
        })?;
        if due.is_empty() {
            return Ok(());
        }
        let feed = Feed::configured()?;
        let doc = feed.fetch(self)?;
        for (grant, mut row) in due {
            let name = s(&row, "name");
            let Ok(tool) = selected(&doc, name) else {
                continue;
            };
            if tool.version != row["version"] || tool.artifact.sha256 != row["hash"] {
                self.install(&feed, &grant, &tool, &doc)?;
            } else {
                self.write(|tx| {
                    if tx.get("managedTools", s(&row, "id"))? == row {
                        row["checked"] = json!(at);
                        tx.put("managedTools", &row)?;
                    }
                    Ok(())
                })?;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests;
