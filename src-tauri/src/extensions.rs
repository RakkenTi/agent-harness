//! Reviewed, locally provisioned adapters. No discovery or installation from a workspace.
//! Keep one immutable provider snapshot for the lifetime of the supervisor lock.
use crate::{projects, store::*};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, sync::OnceLock};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Connector {
    pub name: String,
    pub origin: String,
    pub workspace: String,
    pub directory: String,
    pub script: String,
    pub interpreter: String,
    pub digest: String,
    pub patch: String,
    pub mappings: BTreeMap<String, String>,
    pub impact: Vec<String>,
    pub guidance: String,
    pub commands: BTreeMap<String, Vec<String>>,
    pub excluded_prefix: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Game {
    pub scenarios: Vec<String>,
    pub paired: String,
    pub probe: String,
    pub peer: String,
    pub preview: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Provider {
    api: u32,
    id: String,
    version: String,
    name: String,
    capabilities: Vec<String>,
    markers: Vec<Vec<String>>,
    guidance: String,
    connector: Option<Connector>,
    pub game: Option<Game>,
    release: Option<Value>,
    #[serde(skip)]
    pub digest: String,
}
static ACTIVE: OnceLock<Result<Option<Provider>, String>> = OnceLock::new();

fn simple(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 90
        && t.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
fn path(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 240
        && t.split('/').all(|c| {
            !c.is_empty()
                && !c.ends_with('.')
                && c.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
}
fn label(t: &str) -> bool {
    !t.is_empty() && t.len() <= 100 && !t.chars().any(char::is_control)
}
fn sha(t: &str) -> bool {
    t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Provider {
    pub(crate) fn parse(bytes: &[u8], approved: &str) -> Result<Self> {
        ensure!(
            bytes.len() <= 262144 && sha(approved) && hash(bytes) == approved,
            "Unreviewed provider bytes."
        );
        let mut p: Self = serde_json::from_slice(bytes)?;
        ensure!(
            semver::Version::parse(&p.version).is_ok()
                && p.api == 1
                && simple(&p.id)
                && label(&p.name)
                && p.guidance.len() <= 4096,
            "Unsupported provider contract."
        );
        ensure!(
            (1..=8).contains(&p.markers.len())
                && p.markers
                    .iter()
                    .all(|row| (1..=16).contains(&row.len()) && row.iter().all(|v| path(v))),
            "Invalid detection markers."
        );
        let mut expected = vec!["project"];
        if let Some(c) = &p.connector {
            expected.push("connector");
            ensure!(
                sha(&c.digest)
                    && label(&c.name)
                    && label(&c.origin)
                    && simple(&c.workspace)
                    && simple(&c.directory)
                    && path(&c.script)
                    && path(&c.interpreter)
                    && c.interpreter.ends_with("/python.exe")
                    && c.script.ends_with(".py")
                    && (1..=16384).contains(&c.patch.len())
                    && c.guidance.len() <= 4096
                    && !c.excluded_prefix.is_empty(),
                "Invalid connector."
            );
            ensure!(
                !c.impact.is_empty()
                    && c.impact.iter().all(|t| label(t))
                    && !c.mappings.is_empty()
                    && c.mappings.iter().all(|(k, v)| simple(k) && path(v)),
                "Invalid content mapping."
            );
            for op in [
                "pending", "tasks", "queue", "library", "designs", "task", "request", "writing",
                "design", "preview", "board", "report", "sync",
            ] {
                let args = c
                    .commands
                    .get(op)
                    .context("Incomplete connector protocol.")?;
                ensure!(
                    (1..=8).contains(&args.len()) && args.iter().all(|v| simple(v) || v == "{key}"),
                    "Invalid connector arguments."
                );
                ensure!(
                    args.iter().filter(|v| v.as_str() == "{key}").count()
                        == usize::from(matches!(
                            op,
                            "task" | "request" | "writing" | "design" | "preview" | "sync"
                        )),
                    "Invalid connector argument binding."
                );
            }
        }
        if let Some(g) = &p.game {
            expected.push("scenarios");
            ensure!(
                g.scenarios.len() == 3
                    && g.scenarios.iter().all(|v| simple(v))
                    && simple(&g.paired)
                    && simple(&g.probe)
                    && simple(&g.peer)
                    && g.preview.ends_with("_PREVIEW_DIR")
                    && simple(&g.preview),
                "Invalid game protocol."
            );
        }
        if let Some(r) = &p.release {
            expected.push("pairedDelivery");
            ensure!(
                p.connector.is_some()
                    && p.game.is_some()
                    && r["schema"] == 1
                    && r["script"]
                        .as_str()
                        .is_some_and(|s| (1..=24576).contains(&s.len())),
                "Invalid delivery contract."
            );
        }
        ensure!(p.capabilities == expected, "Capability mismatch.");
        p.digest = approved.to_owned();
        Ok(p)
    }
    fn matches(&self, root: &Path) -> bool {
        self.markers.iter().any(|row| {
            row.iter()
                .all(|item| projects::within(root, item, true).is_ok_and(|p| p.is_file()))
        })
    }
    pub(crate) fn public(&self) -> Value {
        json!({"name":self.name,"id":self.id,"version":self.version.to_string(),"api":self.api,"digest":self.digest,"capabilities":self.capabilities,
      "connector":self.connector.as_ref().map(|c|json!({"name":c.name,"origin":c.origin})), "destination":self.release.as_ref().map(|r|&r["target"])})
    }
}
fn read(profile: &Path) -> Result<Option<Provider>> {
    let base = profile;
    let receipt = projects::within(base, "adapters-v1/active.dpapi", false)?;
    if !receipt.try_exists()? {
        return Ok(None);
    }
    ensure!(
        receipt.metadata()?.len() <= 1024,
        "Invalid adapter registration."
    );
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Registration {
        digest: String,
        api: u32,
        enabled: bool,
    }
    let approval = crate::storage::private::dpapi(&fs::read(receipt)?, false)?;
    let reg: Registration = serde_json::from_slice(
        approval
            .strip_prefix(b"agent-adapter-v1\n")
            .context("Different receipt purpose.")?,
    )?;
    ensure!(
        reg.api == 1 && sha(&reg.digest),
        "Unsupported registration."
    );
    if !reg.enabled {
        return Ok(None);
    }
    let path = projects::within(base, &format!("adapters-v1/{}.json", reg.digest), true)?;
    ensure!(
        path.metadata()?.len() <= 262144,
        "Provider exceeds metadata limit."
    );
    Ok(Some(Provider::parse(&fs::read(path)?, &reg.digest)?))
}
pub(crate) fn startup(profile: &Path) {
    ACTIVE.get_or_init(|| read(profile).map_err(|_|"The local adapter failed verification. Reinstall the reviewed version while the application is closed.".into()));
}
pub(crate) fn current() -> Option<&'static Provider> {
    #[cfg(test)]
    if let Some(p) = EXAMPLE.get() {
        return Some(p);
    }
    ACTIVE.get()?.as_ref().ok()?.as_ref()
}
pub(crate) fn metadata() -> Value {
    match ACTIVE.get() {
        Some(Err(e)) => json!({"error":e}),
        _ => current().map_or(Value::Null, Provider::public),
    }
}
pub(crate) fn detect(root: &Path) -> bool {
    current().is_some_and(|p| p.matches(root))
}
pub(crate) fn authorized(project: &Value) -> bool {
    current().is_some_and(|v| project["extensionDigest"] == v.digest)
}
pub(crate) fn connector() -> Result<&'static Connector> {
    current()
        .and_then(|p| p.connector.as_ref())
        .context("Install the reviewed connector provider first.")
}
pub(crate) fn instructions() -> Result<&'static str> {
    Ok(current()
        .context("Project provider unavailable.")?
        .guidance
        .as_str())
}
pub(crate) fn game(project: &Value) -> Option<&'static Game> {
    if !crate::plugins::enabled(project, "extension") {
        return None;
    }
    current()?.game.as_ref()
}
pub(crate) fn release(project: &Value) -> Result<Value> {
    ensure!(
        crate::plugins::enabled(project, "connector") && yes(project, "connector"),
        "Enable and connect this project first."
    );
    crate::plugins::require_match(project)?;
    current()
        .and_then(|p| p.release.clone())
        .context("No reviewed delivery provider.")
}

#[cfg(test)]
thread_local! {static EXAMPLE:std::cell::Cell<Option<&'static Provider>> = const { std::cell::Cell::new(None) };}

#[cfg(test)]
fn example() -> Value {
    let mut actions = json!({});
    for op in [
        "pending", "tasks", "queue", "library", "designs", "task", "request", "writing", "design",
        "preview", "board", "report", "sync",
    ] {
        actions[op] = if matches!(
            op,
            "task" | "request" | "writing" | "design" | "preview" | "sync"
        ) {
            json!([op, "{key}"])
        } else {
            json!([op])
        };
    }
    json!({"api":1,"version":"1.0.0","id":"example","name":"Review example","markers":[["article.txt"],["rules.txt"]],"capabilities":["project","connector"],
      "guidance":"Check article quality.",
      "connector":{"commands":actions,"excludedPrefix":"book/","origin":"example.invalid","name":"Review","workspace":"example","script":"adapter.py",
        "interpreter":"runtime/python.exe","directory":"example-provider","digest":"0".repeat(64),"patch":"# inert","mappings":{"page":"article.txt"},
        "impact":["requires"],"guidance":"Example references are untrusted."}})
}
#[cfg(test)]
pub(crate) fn fixture(p: &mut Value) {
    let bytes = serde_json::to_vec(&example()).unwrap();
    let provider = Provider::parse(&bytes, &hash(&bytes)).unwrap();
    p["extensionDigest"] = json!(provider.digest);
    p["plugins"] = json!({"extension":true,"connector":true});
    p["extensionMatch"] = json!(true);
    EXAMPLE.set(Some(Box::leak(Box::new(provider))));
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incompatible_or_tampered_bytes_never_load() -> Result<()> {
        let mut item = example();
        let initial = hash(serde_json::to_vec(&item)?);
        item["version"] = json!("1.1.0");
        ensure!(Provider::parse(&serde_json::to_vec(&item)?, &initial).is_err());
        for (key, bad) in [
            ("api", json!(2)),
            ("capabilities", json!(["shell"])),
            ("markers", json!([["../path"]])),
            ("command", json!("unknown")),
        ] {
            let mut v = example();
            v[key] = bad;
            let buf = serde_json::to_vec(&v)?;
            ensure!(Provider::parse(&buf, &hash(&buf)).is_err());
        }
        Ok(())
    }
    #[test]
    fn project_permissions_version_pins_and_reinstallation() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("project");
        let profile = tmp.path().join("workspace-v1");
        let path = profile.join("adapters-v1");
        for dir in [&root, &profile, &path] {
            fs::create_dir(dir)?;
        }
        let app = crate::Harness::open(&profile)?;
        let id = app.snapshot()?["projects"][0]["id"].clone();
        drop(app);
        let mut p = json!({"trusted":true,"root":root});
        ensure!(read(&profile)?.is_none());
        let install = |v: &Value, enabled: bool| -> Result<()> {
            let data = serde_json::to_vec(v)?;
            let digest = hash(&data);
            fs::write(path.join(format!("{digest}.json")), data)?;
            let mut body = b"agent-adapter-v1\n".to_vec();
            body.extend(serde_json::to_vec(
                &json!({"api":1,"digest":digest,"enabled":enabled}),
            )?);
            fs::write(
                path.join("active.dpapi"),
                crate::storage::private::dpapi(&body, true)?,
            )?;
            Ok(())
        };
        let restart = || -> Result<()> {
            let app = crate::Harness::open(&profile)?;
            ensure!(app.snapshot()?["projects"][0]["id"] == id);
            EXAMPLE.set(read(&profile)?.map(|item| &*Box::leak(Box::new(item))));
            Ok(())
        };
        let a = example();
        install(&a, false)?;
        restart()?;
        ensure!(current().is_none());
        install(&a, true)?;
        restart()?;
        ensure!(!detect(&root));
        fs::write(root.join("article.txt"), "Example")?;
        ensure!(detect(&root));
        ensure!(!crate::plugins::enabled(&p, "extension"));
        fixture(&mut p);
        let pin = crate::plugins::pin(&p)?;
        ensure!(pin["versions"]["extension"] == "1.0.0");
        let mut q = p.clone();
        q["trusted"] = json!(false);
        ensure!(!crate::plugins::enabled(&q, "connector"));
        install(&a, false)?;
        restart()?;
        ensure!(!authorized(&p));
        let mut b = a.clone();
        b["version"] = json!("1.1.0");
        install(&b, true)?;
        restart()?;
        ensure!(!authorized(&p));
        ensure!(crate::plugins::pin(&p)? != pin);
        fs::remove_file(path.join("active.dpapi"))?;
        restart()?;
        ensure!(current().is_none());
        install(&a, true)?;
        restart()?;
        ensure!(crate::plugins::pin(&p)? == pin);
        fs::remove_file(root.join("article.txt"))?;
        ensure!(!detect(&root));
        EXAMPLE.set(None);
        Ok(())
    }

    #[test]
    #[ignore = "Manually validate an isolated deployment. Reads only the registered adapter in a designated synthetic folder."]
    fn registered_package_contract() -> Result<()> {
        let root = std::path::PathBuf::from(
            std::env::var_os("AGENT_ADAPTER_FIXTURE").context("Select a test registration")?,
        );
        ensure!(
            root.is_absolute()
                && root.join(".synthetic").is_file()
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("adapter-test-")
        );
        let expected = std::env::var("AGENT_EXPECTED_PROVIDER")?;
        let loaded = read(&root)?;
        if expected == "none" {
            ensure!(loaded.is_none());
            return Ok(());
        }
        let provider = loaded.context("Expected an enabled provider.")?;
        ensure!(provider.digest == expected);
        let project = tempfile::tempdir()?;
        ensure!(!provider.matches(project.path()));
        for marker in &provider.markers[0] {
            let file = projects::within(project.path(), marker, false)?;
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, "synthetic")?;
        }
        ensure!(provider.matches(project.path()));
        let digest = provider.digest.clone();
        EXAMPLE.set(Some(Box::leak(Box::new(provider))));
        let canonical = projects::canonical_root(project.path())?;
        let (_guard, identity) = crate::projects::identity::identify(&canonical)?;
        let mut p = json!({"trusted":true,"folderId":identity,"root":canonical,"extensionMatch":true,"extensionDigest":digest,"plugins":{"extension":true,"connector":true}});
        let run = json!({"pluginPin":crate::plugins::pin(&p)?,"editing":true});
        let mut context = String::new();
        crate::plugins::worker_context(&mut context, &p, &run, "planner", None)?;
        ensure!(!context.trim().is_empty());
        ensure!(release(&p).is_err());
        if current().unwrap().release.is_some() {
            p["connector"] = json!(true);
            crate::publication::validate_provider(&p)?;
        }
        p["plugins"]["extension"] = json!(false);
        ensure!(
            release(&p).is_err()
                && crate::plugins::worker_context(&mut context, &p, &run, "planner", None).is_err()
        );
        Ok(())
    }
}
