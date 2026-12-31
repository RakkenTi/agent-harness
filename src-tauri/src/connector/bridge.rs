use crate::{artifacts, process, projects, store::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::extensions::connector;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Read {
    Pending,
    Tasks,
    Queue,
    Library,
    Designs,
    Task(i64),
    Request(i64),
    Writing(String),
    Design(String),
    Preview(String),
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Write {
    Feedback(Value),
    Proposal(Value),
    Report(Value),
    Sync(String),
}
pub(super) trait Source {
    fn read(&self, call: Read) -> Result<Value>;
    fn write(&self, call: Write) -> Result<Value>;
}
pub(super) fn mapping(key: &str) -> Result<&'static str> {
    let (kind, no) = key
        .split_once('/')
        .context("Select a stable writing key.")?;
    ensure!(
        !no.is_empty() && no.len() < 16 && no.bytes().all(|v| v.is_ascii_digit()),
        "Choose one numeric writing ID."
    );
    connector()?
        .mappings
        .get(kind)
        .map(String::as_str)
        .context("This entry has no reviewed mapping.")
}
pub(super) fn valid_key(key: &str) -> Result<()> {
    ensure!(
        key.len() <= 140
            && !key.is_empty()
            && !key.starts_with('-')
            && key.split('/').all(|v| !v.is_empty()
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
                && v != "."
                && v != ".."),
        "Invalid reference key."
    );
    Ok(())
}
pub(super) struct Bridge {
    pub root: PathBuf,
    pub script: PathBuf,
    pub executable: PathBuf,
    pub identity: String,
}
impl Bridge {
    pub(super) fn locate(project: &Value) -> Result<Self> {
        ensure!(
            crate::plugins::enabled(project, "connector"),
            "Enable Connector in the matching project before connecting."
        );
        crate::plugins::require_match(project)?;
        let root = projects::canonical_root(Path::new(s(project, "root")))?;
        let base = root
            .parent()
            .context("No folder for the optional Connector adapter.")?;
        let home = projects::within(base, &connector()?.directory, true)
            .context("Connector adapter unavailable. Restore the reviewed adapter installation.")?;
        let script = projects::within(&home, &connector()?.script, true)?;
        let executable = projects::within(&home, &connector()?.interpreter, true)?;
        ensure!(
            artifacts::digest(&script)? == connector()?.digest.as_str(),
            "Connector bridge changed. Update the reviewed adapter before reconnecting."
        );
        let identity = hash(serde_json::to_vec(&json!([
            root,
            script,
            executable,
            connector()?.digest.as_str(),
            artifacts::digest(&executable)?
        ]))?);
        Ok(Self {
            root,
            script,
            executable,
            identity,
        })
    }
    pub(super) fn active(project: &Value) -> Result<Self> {
        let bridge = Self::locate(project)?;
        ensure!(
            yes(project, "connector") && project["connectorIdentity"] == bridge.identity,
            "Reconnect Connector to this exact verified installation."
        );
        Ok(bridge)
    }
    fn invoke(&self, op: &str, key: &str, item: Option<&Value>) -> Result<String> {
        let args = connector()?
            .commands
            .get(op)
            .context("Missing adapter operation.")?
            .iter()
            .map(|a| if a == "{key}" { key } else { a.as_str() });
        ensure!(
            artifacts::digest(&self.script)? == connector()?.digest.as_str(),
            "Connector bridge changed."
        );
        let mut cmd = process::hidden(&self.executable);
        cmd.current_dir(process::display(&self.root))
            .args(["-I", "-B"])
            .arg(process::display(&self.script))
            .arg("--agent")
            .args(args);
        let body = item
            .map(serde_json::to_vec)
            .transpose()?
            .unwrap_or_default();
        process::input(&mut cmd,&body,40).map_err(|e|{
            let msg=e.to_string();
            anyhow::anyhow!("{}",if msg.contains("409"){"Connector revision conflict. Reread the item before retrying."}else if msg.contains("403")||msg.contains("401")||msg.contains("credential"){"Connector scope missing or expired. Check the provisioned Windows account."}else{"Connector is offline or the scoped bridge failed. Check installation and connection."})
        })
    }
    pub(super) fn patch(&self, tree: &Path, change: &Value, apply: bool) -> Result<Value> {
        patch(&self.executable, &self.script, tree, change, apply)
    }
}
pub(super) fn patch(
    exe: &Path,
    script: &Path,
    tree: &Path,
    change: &Value,
    apply: bool,
) -> Result<Value> {
    mapping(s(change, "key"))?;
    ensure!(
        artifacts::digest(script)? == connector()?.digest.as_str(),
        "Unreviewed writing adapter."
    );
    for path in connector()?.mappings.values() {
        ensure!(
            projects::within(tree, path, true)?.is_file(),
            "Missing writing table."
        );
    }
    let mut cmd = process::hidden(exe);
    cmd.current_dir(process::display(tree))
        .args(["-I", "-B", "-c", connector()?.patch.as_str()])
        .arg(process::display(script))
        .arg(connector()?.digest.as_str());
    let payload = serde_json::to_vec(&json!({"change":change,"apply":apply}))?;
    let result = process::input(&mut cmd, &payload, 30).map_err(|_| {
        anyhow::anyhow!(
            "Scoped writing patch failed. Check the current mapped source, key and reviewed fields."
        )
    })?;
    let receipt: Value = serde_json::from_str(&result)?;
    ensure!(
        receipt["key"] == change["key"]
            && receipt["verified"] == true
            && receipt["applied"] == apply,
        "Writing table round trip failed."
    );
    Ok(receipt)
}
impl Source for Bridge {
    fn read(&self, call: Read) -> Result<Value> {
        use Read::*;
        let raw = match call {
            Pending => self.invoke("pending", "", None)?,
            Tasks => self.invoke("tasks", "", None)?,
            Queue => self.invoke("queue", "", None)?,
            Library => self.invoke("library", "", None)?,
            Designs => self.invoke("designs", "", None)?,
            Task(i) | Request(i) => {
                ensure!(i > 0, "Select a positive item number.");
                self.invoke(
                    if matches!(call, Task(_)) {
                        "task"
                    } else {
                        "request"
                    },
                    &i.to_string(),
                    None,
                )?
            }
            Writing(ref k) | Design(ref k) => {
                valid_key(k)?;
                ensure!(
                    !k.starts_with(&connector()?.excluded_prefix),
                    "This item stays in the source workspace."
                );
                self.invoke(
                    if matches!(call, Writing(_)) {
                        "writing"
                    } else {
                        "design"
                    },
                    k,
                    None,
                )?
            }
            Preview(k) => {
                mapping(&k)?;
                for path in connector()?.mappings.values() {
                    projects::within(&self.root, path, true)?;
                }
                let result = self.invoke("preview", &k, None)?;
                let data: Value = serde_json::from_str(
                    result.split_once('\n').context("Missing sync preview.")?.1,
                )?;
                ensure!(
                    data.as_array()
                        .is_some_and(|v| v.len() == 1 && v[0]["key"] == k),
                    "Expected exactly one matching sync entry."
                );
                return Ok(data[0].clone());
            }
        };
        let data: Value = serde_json::from_str(&raw).context("Invalid Connector response.")?;
        ensure!(
            data["project"].is_null() || data["project"] == connector()?.workspace,
            "Wrong Connector workspace."
        );
        Ok(data)
    }
    fn write(&self, call: Write) -> Result<Value> {
        let raw = match call {
            Write::Feedback(v) | Write::Proposal(v) => self.invoke("board", "", Some(&v))?,
            Write::Report(v) => self.invoke("report", "", Some(&v))?,
            Write::Sync(k) => {
                mapping(&k)?;
                let raw = self.invoke("sync", &k, None)?;
                let status = raw
                    .trim()
                    .strip_prefix(&format!("{k} "))
                    .context("Sync receipt does not match the key.")?;
                ensure!(
                    !status.is_empty() && !status.contains('\n'),
                    "Unexpected sync receipt."
                );
                return Ok(json!({"key":k,"status":status}));
            }
        };
        Ok(serde_json::from_str(&raw)?)
    }
}
pub(super) fn files_intact(root: &Path) -> Result<()> {
    for path in connector()?.mappings.values() {
        let file = projects::within(root, path, true)?;
        ensure!(fs::metadata(file)?.is_file(), "Missing mapping file.");
    }
    Ok(())
}
