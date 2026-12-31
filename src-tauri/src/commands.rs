use crate::{Harness, projects, secrets, store::*};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        && ![
            "new",
            "compact",
            "clear",
            "review",
            "undo",
            "git",
            "test",
            "memory",
            "swarm",
            "files",
            "activity",
            "check",
            "history",
            "settings",
            "commands",
            "terminal",
            "decisions",
            "board",
            "library",
            "connector",
            "game",
            "goals",
            "layout",
            "evidence",
        ]
        .contains(&name)
}
pub fn save(
    tx: &Tx,
    project: &str,
    name: &str,
    template: &str,
    workspace: bool,
    remove: bool,
) -> Result<()> {
    let name = name.trim().trim_start_matches('/').to_lowercase();
    ensure!(
        valid(&name),
        "Use a unique command name of up to 64 letters, digits, dashes or underscores."
    );
    let group = if workspace { "" } else { project };
    let key = hash(format!("template/{group}/{name}"));
    if remove {
        tx.get("commands", &key)?;
        return tx.remove("commands", &key);
    }
    ensure!(
        !template.trim().is_empty() && template.len() <= 32000,
        "Enter a workflow up to 32 KB."
    );
    tx.put("commands",&json!({"id":key,"project":group,"name":name,"template":secrets::redact(template.trim()),"at":now()}))
}
fn catalog(root: &Path, base: &str, skills: bool, out: &mut Vec<Value>) {
    let Ok(dir) = projects::within(root, base, true) else {
        return;
    };
    let Ok(list) = fs::read_dir(dir) else { return };
    for file in list.flatten().take(300) {
        let name = file.file_name().to_string_lossy().to_string();
        let (label, relative) = if skills {
            (name.clone(), format!("{base}/{name}/SKILL.md"))
        } else if let Some(s) = name.strip_suffix(".md") {
            (s.into(), format!("{base}/{name}"))
        } else {
            continue;
        };
        let label = label.to_lowercase();
        if !valid(&label) {
            continue;
        }
        let Ok(path) = projects::within(root, &relative, true) else {
            continue;
        };
        if !path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024)
        {
            continue;
        }
        out.push(json!({"name":if skills{format!("skill-{label}")}else{format!("project-{label}")},"source":relative,"type":if skills{"Project skill"}else{"Project workflow"}}));
    }
}
impl Harness {
    pub fn command_catalog(&self, project: &str) -> Result<Value> {
        let p = self.require(project, crate::policy::Operation::Read, false)?;
        let root = Path::new(s(&p, "root"));
        let mut out = vec![];
        catalog(root, ".agent/commands", false, &mut out);
        catalog(root, ".agents/skills", true, &mut out);
        Ok(json!(out))
    }
}
