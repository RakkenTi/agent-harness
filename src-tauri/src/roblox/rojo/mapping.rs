//! Bound discovery separately from mapping. Only sources reached from the selected
//! manifest enter a build or a private copy served to Studio.
use super::*;
use files::{Folder, join, parent};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

const MAX_ENTRIES: usize = 6000;
const MAX_DEPTH: usize = 24;
const MAX_MIB: usize = 48;

fn project(path: &str) -> bool {
    path.ends_with(".project.json") || path.ends_with(".project.jsonc")
}

fn place(path: &str) -> bool {
    path.ends_with(".rbxl") || path.ends_with(".rbxlx")
}

pub(super) fn script(path: &str) -> Option<(&str, &'static str)> {
    let name = path.rsplit('/').next()?;
    let stem = name
        .strip_suffix(".luau")
        .or_else(|| name.strip_suffix(".lua"))?;
    Some(if let Some(name) = stem.strip_suffix(".server") {
        (name, "Script")
    } else if let Some(name) = stem.strip_suffix(".client") {
        (name, "LocalScript")
    } else {
        (stem, "ModuleScript")
    })
}

fn model(path: &str) -> bool {
    path.ends_with(".rbxm") || path.ends_with(".rbxmx") || path.ends_with(".model.json")
}

fn source(path: &str) -> bool {
    script(path).is_some()
        || model(path)
        || matches!(
            path.rsplit_once('.').map(|(_, ext)| ext),
            Some("json" | "jsonc" | "txt" | "csv" | "toml")
        )
}

#[derive(Default)]
pub(super) struct Index {
    dirs: BTreeMap<String, Vec<String>>,
    files: BTreeSet<String>,
    blocked: BTreeSet<String>,
    entries: usize,
    partial: bool,
}

impl Index {
    fn walk(&mut self, root: &Path, dir: &str, depth: usize, detect: bool) -> Result<bool> {
        let limit = if detect { 480 } else { MAX_ENTRIES };
        let max_depth = if detect { 3 } else { MAX_DEPTH };
        let _pin = Folder::open(root, dir)?;
        let mut folders = Vec::new();
        let mut names = Vec::new();
        for entry in fs::read_dir(root.join(dir))? {
            if self.entries >= limit {
                self.partial = true;
                break;
            }
            self.entries += 1;
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                self.blocked.insert(dir.to_owned());
                continue;
            };
            let path = join(dir, &name);
            if files::relative(&path).is_err() {
                if !name.starts_with('.') && source(&name) {
                    self.blocked.insert(dir.to_owned());
                }
                continue;
            }
            let m = fs::symlink_metadata(entry.path())?;
            if !files::plain(&m) {
                self.blocked.insert(dir.to_owned());
                continue;
            }
            if m.is_dir() {
                if depth < max_depth {
                    folders.push(path.clone());
                } else {
                    self.partial = true;
                }
            } else if m.is_file() {
                if detect
                    && (place(&name)
                        || model(&name)
                        || name == "default.project.json"
                        || name.ends_with(".luau")
                        || name.ends_with(".server.lua")
                        || name.ends_with(".client.lua")
                        || (project(&name)
                            && files::read(root, &path, 512 * 1024)
                                .ok()
                                .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
                                .is_some_and(|v| v["tree"].is_object())))
                {
                    return Ok(true);
                }
                if !source(&name) && !place(&name) {
                    continue;
                }
                self.files.insert(path.clone());
            } else {
                continue;
            }
            names.push(path);
        }
        names.sort();
        self.dirs.insert(dir.to_owned(), names);
        folders.sort();
        for folder in folders {
            if self.entries >= limit {
                self.partial = true;
                break;
            }
            if self.walk(root, &folder, depth + 1, detect)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(super) fn detect(root: &Path) -> bool {
        let Ok(root) = root.canonicalize() else {
            return false;
        };
        Self::default().walk(&root, "", 0, true).unwrap_or(false)
    }
    fn scan(root: &Path) -> Result<Self> {
        let mut index = Self::default();
        index.walk(root, "", 0, false)?;
        Ok(index)
    }
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) manifest: String,
    pub(super) revision: String,
    pub(super) port: u16,
    pub(super) place: bool,
    pub(super) name: String,
    pub(super) allow: Vec<String>,
    folders: BTreeSet<String>,
    files: BTreeMap<String, Vec<u8>>,
    mapped: BTreeMap<String, Vec<(String, String)>>,
    nodes: Vec<Value>,
    warnings: BTreeSet<String>,
    active: BTreeSet<String>,
    bytes: usize,
    steps: usize,
}

impl Snapshot {
    fn add(&mut self, root: &Path, path: &str) -> Result<()> {
        if !self.files.contains_key(path) {
            let limit = if project(path) {
                512 * 1024
            } else {
                8 * 1024 * 1024
            };
            let bytes=files::read(root,path,limit).with_context(||format!("Cannot safely include {path}. Check size, permissions, links and private material."))?;
            self.bytes += bytes.len();
            ensure!(
                self.bytes <= MAX_MIB * 1024 * 1024,
                "Mapped files exceed 48 MiB. Choose a smaller manifest."
            );
            self.files.insert(path.to_owned(), bytes);
        }
        Ok(())
    }
    fn count(&mut self, depth: usize, instance: &str) -> Result<()> {
        self.steps += 1;
        ensure!(
            self.steps <= MAX_ENTRIES * 2 && depth <= 48 && instance.len() <= 1024,
            "The Rojo hierarchy is too large or recursive."
        );
        Ok(())
    }
    fn manifest(
        &mut self,
        root: &Path,
        index: &Index,
        path: &str,
        instance: &str,
        depth: usize,
    ) -> Result<()> {
        self.count(depth, instance)?;
        ensure!(
            self.active.insert(path.to_owned()),
            "Circular Rojo project reference."
        );
        self.add(root, path)?;
        let bytes = &self.files[path];
        let data: Value = serde_json::from_slice(
            bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
        )
        .context("Rojo inspection requires valid JSON without comments or trailing commas.")?;
        ensure!(data["tree"].is_object(), "The project needs a Rojo tree.");
        ensure!(
            data.get("syncRules")
                .is_none_or(|rules| rules.as_array().is_some_and(Vec::is_empty)),
            "Custom sync rules require a manual Rojo review."
        );
        ensure!(
            data.get("serveAllowedHosts")
                .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty)),
            "Remove custom server hosts before local serving."
        );
        if data["globIgnorePaths"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
        {
            self.warnings.insert(
                "Mappings are candidates. Rojo applies globIgnorePaths during build and serve."
                    .into(),
            );
        }
        if depth == 0 {
            self.name = data["name"].as_str().unwrap_or(path).to_owned();
            ensure!(
                self.name.len() <= 240 && !self.name.chars().any(char::is_control),
                "Invalid project name."
            );
            self.place = data["tree"]["$className"] == "DataModel";
            self.port = match data.get("servePort") {
                None | Some(Value::Null) => 34872,
                Some(v) => v
                    .as_u64()
                    .and_then(|p| u16::try_from(p).ok())
                    .filter(|p| *p >= 1024)
                    .context("Choose a servePort between 1024 and 65535.")?,
            };
            if let Some(ids) = data["servePlaceIds"].as_array() {
                self.allow = ids
                    .iter()
                    .map(|v| {
                        v.as_u64()
                            .context("Invalid servePlaceIds value.")
                            .map(|i| i.to_string())
                    })
                    .collect::<Result<Vec<_>>>()?;
                if ids.is_empty() {
                    self.warnings.insert(
                        "servePlaceIds is empty. Verify the target place before connecting.".into(),
                    );
                }
            }
            if data.get("serveAddress").is_some() {
                self.warnings.insert(
                    "The server always binds to 127.0.0.1, overriding serveAddress.".into(),
                );
            }
        }
        let legacy = data["emitLegacyScripts"] != false;
        let top = if depth == 0 {
            if self.place {
                "game".to_owned()
            } else {
                self.name.clone()
            }
        } else {
            instance.to_owned()
        };
        self.node(
            root,
            index,
            parent(path),
            &data["tree"],
            &top,
            legacy,
            depth + 1,
        )?;
        self.active.remove(path);
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self,
        root: &Path,
        index: &Index,
        base: &str,
        node: &Value,
        instance: &str,
        legacy: bool,
        depth: usize,
    ) -> Result<()> {
        self.count(depth, instance)?;
        let object = node
            .as_object()
            .context("Expected a Rojo instance in the project tree.")?;
        let class = object
            .get("$className")
            .and_then(Value::as_str)
            .unwrap_or("");
        ensure!(
            class.len() <= 128 && !class.chars().any(char::is_control),
            "Invalid Rojo class name."
        );
        let mut source_path = None;
        if let Some(value) = object.get("$path") {
            let optional = value.is_object();
            let path = if optional {
                value["optional"].as_str()
            } else {
                value.as_str()
            }
            .context("Invalid Rojo $path.")?;
            let path = path.strip_prefix("./").unwrap_or(path);
            files::relative(path)
                .context("A Rojo mapping points outside the allowed project paths.")?;
            let rel = join(base, path);
            files::relative(&rel)?;
            source_path = Some(rel.clone());
            if index.dirs.contains_key(&rel) || index.files.contains(&rel) {
                self.mount(root, index, &rel, instance, legacy, depth + 1)?;
            } else if optional
                && !index
                    .blocked
                    .iter()
                    .any(|p| p.is_empty() || rel.starts_with(&format!("{p}/")))
            {
                self.warnings
                    .insert(format!("Optional source {rel} is absent."));
            } else {
                bail!("Missing, redirected or unsupported Rojo source {rel}.");
            }
        }
        if self.nodes.len() < 512 {
            self.nodes
                .push(json!({"instance":instance,"className":class,"source":source_path}));
        } else {
            self.warnings
                .insert("Showing the first 512 explicit hierarchy entries.".into());
        }
        for (key, value) in object {
            if !key.starts_with('$') {
                ensure!(
                    !key.is_empty() && key.len() <= 160 && !key.chars().any(char::is_control),
                    "Invalid Rojo instance name."
                );
                self.node(
                    root,
                    index,
                    base,
                    value,
                    &format!("{instance}/{key}"),
                    legacy,
                    depth + 1,
                )?;
            }
        }
        Ok(())
    }
    fn mount(
        &mut self,
        root: &Path,
        index: &Index,
        path: &str,
        instance: &str,
        legacy: bool,
        depth: usize,
    ) -> Result<()> {
        self.count(depth, instance)?;
        if let Some(entries) = index.dirs.get(path) {
            ensure!(
                !index.blocked.contains(path),
                "A mapped folder contains a redirected or restricted source."
            );
            self.folders.insert(path.to_owned());
            if let Some(nested) = entries.iter().find(|p| {
                p.ends_with("/default.project.json") || p.ends_with("/default.project.jsonc")
            }) {
                return self.manifest(root, index, nested, instance, depth + 1);
            }
            let mut children = BTreeSet::new();
            for child in entries {
                let leaf = child.rsplit('/').next().unwrap();
                let name = if index.dirs.contains_key(child) {
                    leaf
                } else if let Some((stem, _)) = script(child) {
                    stem
                } else if project(child) {
                    leaf.split(".project.").next().unwrap()
                } else if child.ends_with(".meta.json") {
                    self.add(root, child)?;
                    continue;
                } else if !source(child) {
                    continue;
                } else {
                    leaf.strip_suffix(".model.json")
                        .or_else(|| leaf.rsplit_once('.').map(|p| p.0))
                        .unwrap_or(leaf)
                };
                let target = if name == "init" && script(child).is_some() {
                    instance.to_owned()
                } else {
                    format!("{instance}/{name}")
                };
                ensure!(
                    children.insert(target.clone()),
                    "Multiple inputs map to {target}. Resolve the conflict before syncing."
                );
                self.mount(root, index, child, &target, legacy, depth + 1)?;
            }
        } else if project(path) {
            self.manifest(root, index, path, instance, depth + 1)?;
        } else {
            ensure!(source(path), "Rojo cannot map that source type.");
            self.add(root, path)?;
            if let Some((stem, class)) = script(path) {
                let kind = match (class, legacy) {
                    ("LocalScript", false) => "Script · Client",
                    ("Script", false) => "Script · Server",
                    _ => class,
                };
                self.mapped
                    .entry(path.into())
                    .or_default()
                    .push((instance.into(), kind.into()));
                let meta = join(parent(path), &format!("{stem}.meta.json"));
                if index.files.contains(&meta) {
                    self.add(root, &meta)?;
                }
            }
        }
        Ok(())
    }
    fn from_index(root: &Path, index: &Index, manifest: &str) -> Result<Self> {
        ensure!(
            !index.partial,
            "The folder exceeds the scan limit. Select a smaller project."
        );
        ensure!(
            index.files.contains(manifest) && project(manifest),
            "Select an available Rojo project."
        );
        let mut result = Self {
            manifest: manifest.to_owned(),
            ..Self::default()
        };
        result.manifest(root, index, manifest, "", 0)?;
        result
            .nodes
            .sort_by(|a, b| s(a, "instance").cmp(s(b, "instance")));
        let mut digest = Sha256::new();
        digest.update(manifest.as_bytes());
        digest.update([0]);
        for folder in &result.folders {
            digest.update(folder.as_bytes());
            digest.update([0]);
        }
        digest.update([0]);
        for (path, bytes) in &result.files {
            digest.update(path.as_bytes());
            digest.update([0]);
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        }
        result.revision = format!("{:x}", digest.finalize());
        Ok(result)
    }
    pub(super) fn reviewed(root: &Path, manifest: &str, revision: &str) -> Result<Self> {
        let copy = Self::from_index(root, &Index::scan(root)?, manifest)?;
        ensure!(
            copy.revision == revision,
            "The mapping or source changed. Refresh and review the project again."
        );
        Ok(copy)
    }
    pub(super) fn materialize(&self, destination: &Path) -> Result<()> {
        for dir in &self.folders {
            Folder::root(destination)?.descend(dir, true)?;
        }
        for (path, data) in &self.files {
            files::write_new(destination, path, data)?;
        }
        Ok(())
    }
    pub(super) fn count_files(&self) -> usize {
        self.files.len()
    }
    pub(super) fn changed_scripts(&self, new: &Self) -> Result<Vec<String>> {
        ensure!(
            self.manifest == new.manifest
                && self.folders == new.folders
                && self.files.keys().eq(new.files.keys()),
            "The file layout changed. Stop the server and serve a fresh copy."
        );
        let mut changes = Vec::new();
        for (path, data) in &self.files {
            if data != &new.files[path] {
                ensure!(
                    script(path).is_some(),
                    "A mapping or asset changed. Stop the server and serve a fresh copy."
                );
                changes.push(path.to_owned());
            }
        }
        ensure!(
            !changes.is_empty(),
            "The reviewed scripts already match the running copy."
        );
        ensure!(
            changes.len() <= 32,
            "For more than 32 changed scripts, stop the server and serve a fresh copy."
        );
        Ok(changes)
    }
    pub(super) fn replace_scripts(&self, destination: &Path, new: &Self) -> Result<()> {
        let paths = self.changed_scripts(new)?;
        let mut changes = Vec::new();
        for path in &paths {
            let before = std::str::from_utf8(&self.files[path])?;
            let after = std::str::from_utf8(&new.files[path])?;
            files::validate_text(after)?;
            ensure!(
                files::source(destination, path)? == before,
                "The served copy diverged. Stop and review before serving a fresh copy."
            );
            changes.push((path, before, after));
        }
        for (path, before, after) in changes {
            files::change(destination, path, before, after, || Ok(String::new()))?;
        }
        Ok(())
    }
}

pub(super) fn inspect(root: &Path, chosen: &str) -> Result<Value> {
    let index = Index::scan(root)?;
    let manifests = index
        .files
        .iter()
        .filter(|p| project(p))
        .collect::<Vec<_>>();
    let selected = if !chosen.is_empty() {
        chosen
    } else if index.files.contains("default.project.json") {
        "default.project.json"
    } else {
        manifests.first().map_or("", |p| p.as_str())
    };
    let mut error = String::new();
    let plan = if selected.is_empty() {
        None
    } else {
        Snapshot::from_index(root, &index, selected)
            .map_err(|e| error = e.to_string())
            .ok()
    };
    let mut scripts = Vec::new();
    for path in &index.files {
        if let Some((_, class)) = script(path) {
            let mapped = plan.as_ref().and_then(|p| p.mapped.get(path));
            scripts.push(json!({"path":path,"kind":class,
                "instances":mapped.map(|rows|rows.iter().map(|(instance,kind)|json!({"instance":instance,"kind":kind})).collect::<Vec<_>>()).unwrap_or_default()}));
        }
    }
    let places = index.files.iter().filter(|p| place(p)).collect::<Vec<_>>();
    let models = index.files.iter().filter(|p| model(p)).collect::<Vec<_>>();
    Ok(
        json!({"manifests":manifests,"selected":selected,"places":places,"models":models,"scripts":scripts,
        "partial":index.partial,"error":error,"plan":plan.map(|p|json!({
            "name":p.name,"revision":p.revision,"port":p.port,"place":p.place,
            "allowedPlaces":p.allow,"files":p.files.len(),"bytes":p.bytes,
            "warnings":p.warnings,"inputs":p.files.keys().collect::<Vec<_>>(),"nodes":p.nodes
        }))}),
    )
}
