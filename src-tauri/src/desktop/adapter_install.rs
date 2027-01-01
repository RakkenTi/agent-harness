//! One Windows account registration. Only a native picker can introduce a
//! package. Review and persist the same bytes, never a renderer-supplied path.
use super::{Harness, Reply, State, ipc};
use crate::{extensions::Provider, feed::local, storage::private::dpapi, store::hash};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

static CHANGE: Mutex<()> = Mutex::new(());
const MAX_PACKAGE: u64 = 256 * 1024;
const MAX_RECEIPT: u64 = 1024;
const RECEIPT: &str = "active.dpapi";
const PURPOSE: &[u8] = b"agent-adapter-v1\n";
const CHECK: &str = "The installed adapter could not be verified. Keep the existing files and review the registration with the app closed.";
const PICK: &str =
    "Choose a valid API 1 project adapter JSON file on a local drive, up to 256 KiB.";
const WINDOW: &str = "Return to the main window to manage project adapters.";

#[derive(Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    Inspect,
    Install,
    Enable,
    Disable,
}

struct Package {
    bytes: Vec<u8>,
    digest: String,
    name: String,
    version: String,
    connector: Option<String>,
    capabilities: String,
}

// Never quote guidance, helper code, publisher destinations or arbitrary
// manifest fields in a consent prompt. Keep each display label on one line.
fn label(value: &Value, fallback: &str) -> String {
    let Some(text) = value.as_str() else {
        return fallback.into();
    };
    if text.trim().is_empty()
        || text.len() > 100
        || !text
            .chars()
            .all(|c| c.is_alphanumeric() || " ._+-()/".contains(c))
        || crate::secrets::inspect(text.as_bytes()).is_err()
    {
        return fallback.into();
    }
    text.trim().to_owned()
}

fn bounded(file: &mut File, limit: u64) -> Result<Vec<u8>> {
    let size = file.metadata()?.len();
    ensure!((1..=limit).contains(&size));
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == size);
    Ok(bytes)
}

impl Package {
    fn parse(bytes: Vec<u8>, digest: String) -> Result<Self> {
        let manifest = Provider::parse(&bytes, &digest)?.public();
        let mut capabilities = vec!["project guidance"];
        let has = |cap: &str| {
            manifest["capabilities"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == cap))
        };
        if has("connector") {
            capabilities.push("connector with Python helper");
        }
        if has("scenarios") {
            capabilities.push("playtest scenarios");
        }
        if has("pairedDelivery") {
            capabilities.push("paired delivery with Python helper");
        }
        Ok(Self {
            bytes,
            digest,
            name: label(&manifest["name"], "Project adapter"),
            version: label(&manifest["version"], "version label omitted"),
            connector: has("connector").then(|| label(&manifest["connector"]["name"], "Connector")),
            capabilities: capabilities.join(", "),
        })
    }

    fn selected(path: &Path) -> Result<Self> {
        ensure!(
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        );
        // Validate the drive and every component before querying any metadata.
        let mut file = crate::local_model::open_local(path)?;
        let bytes = bounded(&mut file, MAX_PACKAGE)?;
        let digest = hash(&bytes);
        Self::parse(bytes, digest)
    }

    fn review(&self, action: Action) -> String {
        let connector = self
            .connector
            .as_ref()
            .map_or(String::new(), |c| format!("\nConnector · {c}"));
        let change = match action {
            Action::Install => {
                "Install disabled for this Windows account? Enabling on a later launch requires a separate confirmation."
            }
            Action::Enable => {
                "Enable on the next launch? Existing project approvals for these exact bytes may resume. A connection or release needs separate approval."
            }
            Action::Disable => {
                "Disable on the next launch? Save work and quit the app to end this session. Project history and files stay in place."
            }
            Action::Inspect => unreachable!(),
        };
        format!(
            "{} · {}{connector}\nCapabilities · {}\n\nSHA-256\n{}\n\nVerify this digest independently with the publisher. A matching file format does not establish trust. Adapter helpers can execute code as your Windows account when used.\n\n{change}",
            self.name, self.version, self.capabilities, self.digest
        )
    }
}

struct Registration {
    package: Package,
    enabled: bool,
    sealed: Vec<u8>,
}

fn present(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn save(root: &Path, name: &str, data: &[u8], replace: bool) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    if replace {
        file.persist(root.join(name))?;
    } else {
        file.persist_noclobber(root.join(name))?;
    }
    Ok(())
}

fn registered(root: &Path) -> Result<Option<Registration>> {
    if !present(&root.join(RECEIPT))? {
        return Ok(None);
    }
    let sealed = bounded(&mut local::open(root, RECEIPT)?, MAX_RECEIPT)?;
    let plain = dpapi(&sealed, false)?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Record {
        api: u32,
        digest: String,
        enabled: bool,
    }
    let record: Record = serde_json::from_slice(
        plain
            .strip_prefix(PURPOSE)
            .ok_or_else(|| anyhow::anyhow!("Unrelated registration."))?,
    )?;
    ensure!(
        record.api == 1
            && record.digest.len() == 64
            && record
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    let filename = format!("{}.json", record.digest);
    let bytes = bounded(&mut local::open(root, &filename)?, MAX_PACKAGE)?;
    Ok(Some(Registration {
        package: Package::parse(bytes, record.digest)?,
        enabled: record.enabled,
        sealed,
    }))
}

fn inspect(profile: &Path) -> Result<Option<Registration>> {
    let parent = local::location(profile)?;
    let _pins = local::lock_directory(&parent)?;
    let root = parent.join("adapters-v1");
    if !present(&root)? {
        return Ok(None);
    }
    let _root_pins = local::lock_directory(&root)?;
    registered(&root)
}

fn status(state: Option<&Registration>) -> Value {
    let Some(state) = state else {
        return json!({"installed":false,"enabled":false,"running":false});
    };
    let package = &state.package;
    let running = crate::extensions::current().is_some_and(|p| p.digest == package.digest);
    json!({
        "installed":true, "enabled":state.enabled, "running":running,
        "name":package.name, "version":package.version, "connector":package.connector,
        "digest":package.digest, "capabilities":package.capabilities
    })
}

// Called only after native consent. The supervisor lock excludes the external
// manager. Recheck the exact receipt observed before the dialog as well.
fn commit(
    profile: &Path,
    package: &Package,
    before: Option<&[u8]>,
    enabled: bool,
) -> Result<Registration> {
    ensure!(before.is_some() || !enabled);
    let parent = local::location(profile)?;
    let _pins = local::lock_directory(&parent)?;
    let root = parent.join("adapters-v1");
    if before.is_none() && !present(&root)? {
        fs::create_dir(&root)?;
    }
    let _root_pins = local::lock_directory(&root)?;
    let current = registered(&root)?;
    ensure!(current.as_ref().map(|r| r.sealed.as_slice()) == before);
    if let Some(current) = current {
        ensure!(current.package.digest == package.digest && current.enabled != enabled);
    }
    let filename = format!("{}.json", package.digest);
    if before.is_none() && !present(&root.join(&filename))? {
        save(&root, &filename, &package.bytes, false)?;
    }
    // A prior interrupted install can leave an intact payload only. Reject a
    // collision and keep this file read-locked until the new receipt verifies.
    let mut payload = local::open(&root, &filename)?;
    ensure!(bounded(&mut payload, MAX_PACKAGE)? == package.bytes);
    let mut plain = PURPOSE.to_vec();
    plain.extend(serde_json::to_vec(
        &json!({"api":1,"digest":package.digest,"enabled":enabled}),
    )?);
    let sealed = dpapi(&plain, true)?;
    ensure!(sealed.len() as u64 <= MAX_RECEIPT && dpapi(&sealed, false)? == plain);
    if let Some(before) = before {
        ensure!(bounded(&mut local::open(&root, RECEIPT)?, MAX_RECEIPT)? == before);
    }
    save(&root, RECEIPT, &sealed, before.is_some())?;
    let result = registered(&root)?.ok_or_else(|| anyhow::anyhow!("Missing receipt"))?;
    ensure!(
        result.sealed == sealed
            && result.package.digest == package.digest
            && result.enabled == enabled
    );
    Ok(result)
}

fn manage(
    profile: &Path,
    action: Action,
    visible: impl Fn() -> bool,
    pick: impl FnOnce() -> Option<PathBuf>,
    review: impl FnOnce(&str, &str) -> bool,
) -> Reply<Value> {
    if !visible() {
        return Err(WINDOW.into());
    }
    let current = inspect(profile).map_err(|_| CHECK.to_owned())?;
    if action == Action::Inspect {
        return Ok(status(current.as_ref()));
    }
    if crate::extensions::current().is_some_and(|live| {
        current
            .as_ref()
            .is_none_or(|r| r.package.digest != live.digest)
    }) {
        return Err(
            "The loaded adapter changed. Quit and reopen the application before managing it."
                .into(),
        );
    }
    let cancelled = || {
        let mut state = status(current.as_ref());
        state["cancelled"] = json!(true);
        Ok(state)
    };
    let selected;
    let (package, title) = match action {
        Action::Inspect => unreachable!(),
        Action::Install => {
            if current.is_some() {
                return Err("An adapter is already registered. Manage it here or use its trusted installer with the app closed.".into());
            }
            let Some(path) = pick() else {
                return cancelled();
            };
            selected = Package::selected(&path).map_err(|_| PICK.to_owned())?;
            (&selected, "Review local project adapter")
        }
        Action::Enable | Action::Disable => {
            let Some(record) = current
                .as_ref()
                .filter(|r| r.enabled != (action == Action::Enable))
            else {
                return Err("The adapter state changed. Check the installed adapter first.".into());
            };
            (
                &record.package,
                if action == Action::Enable {
                    "Enable project adapter?"
                } else {
                    "Disable project adapter?"
                },
            )
        }
    };
    if !visible() {
        return Err(WINDOW.into());
    }
    if !review(title, &package.review(action)) {
        return cancelled();
    }
    if !visible() {
        return Err(WINDOW.into());
    }
    let after=commit(profile,package,current.as_ref().map(|r|r.sealed.as_slice()),action==Action::Enable)
        .map_err(|_|"Could not finish the change. Check the local package and current registration before retrying.".to_owned())?;
    Ok(status(Some(&after)))
}

fn native(h: &Harness, action: Action, visible: impl Fn() -> bool) -> Reply<Value> {
    // Never queue another picker or confirmation behind a pending one.
    let _change = CHANGE
        .try_lock()
        .map_err(|_| "Another adapter review is in progress. Try again shortly.".to_owned())?;
    manage(
        h.profile(),
        action,
        visible,
        || {
            rfd::FileDialog::new()
                .set_title("Choose a trusted project adapter JSON file")
                .add_filter("Project adapter JSON", &["json"])
                .pick_file()
        },
        |title, description| {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Warning)
                .set_title(title)
                .set_description(description)
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes
        },
    )
}

pub(crate) fn adapter_action(
    h: &Harness, project: &Value, action: &str, visible: &dyn Fn() -> bool,
) -> Result<Value> {
    let op = match action {
        "inspect" => Action::Inspect,
        "install" => Action::Install,
        "enable" => Action::Enable,
        "disable" => Action::Disable,
        _ => anyhow::bail!("Choose an available adapter action."),
    };
    native(h, op, || visible() && super::setup_scope(h, project, op != Action::Inspect).is_ok())
        .map_err(anyhow::Error::msg)
}

#[tauri::command]
pub(super) async fn project_adapter(
    window: tauri::WebviewWindow,
    action: Action,
    h: State<'_, Harness>,
) -> Reply<Value> {
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = ipc(&h, action != Action::Inspect)?;
        native(&h, action, || window.label() == "main" && window.is_visible().unwrap_or(false))
    })
    .await
    .map_err(|_| "Check the installed adapter after restarting.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn fixture() -> Vec<u8> {
        serde_json::to_vec(&json!({"api":1,"id":"local","name":"Local example",
            "version":"1.0.0","capabilities":["project"],"markers":[["project.txt"]],
            "guidance":"Keep this private instruction out of every preview."}))
        .unwrap()
    }

    fn accept(profile: &Path, file: &Path, action: Action) -> Reply<Value> {
        manage(
            profile,
            action,
            || true,
            || {
                assert!(action == Action::Install);
                Some(file.to_owned())
            },
            |_, body| {
                assert!(action != Action::Inspect);
                assert!(body.contains("SHA-256") && body.contains("publisher"));
                true
            },
        )
    }

    #[test]
    fn installation_is_local_disabled_and_checked_on_every_transition() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("adapters-v1");
        let input = dir.path().join("selected.json");
        let bytes = fixture();
        let pin = hash(&bytes);
        fs::write(&input, &bytes)?;
        let run = |action| accept(dir.path(), &input, action);
        assert_eq!(
            run(Action::Inspect).unwrap(),
            json!({"installed":false,"enabled":false,"running":false})
        );
        assert!(!root.exists() && run(Action::Enable).is_err());
        let result = run(Action::Install).unwrap();
        assert!(
            result["installed"] == true && result["enabled"] == false && result["running"] == false
        );
        assert!(result["digest"] == pin && result["name"] == "Local example");
        assert!(run(Action::Install).is_err() && run(Action::Disable).is_err());
        fs::remove_file(&input)?;
        assert_eq!(run(Action::Enable).unwrap()["enabled"], true);
        assert_eq!(run(Action::Inspect).unwrap()["enabled"], true);
        assert!(run(Action::Enable).is_err());
        assert_eq!(run(Action::Disable).unwrap()["enabled"], false);
        let receipt = fs::read(root.join(RECEIPT))?;
        let plain = dpapi(&receipt, false)?;
        let record: Value = serde_json::from_slice(plain.strip_prefix(PURPOSE).unwrap())?;
        assert_eq!(record, json!({"api":1,"digest":pin,"enabled":false}));
        fs::write(root.join(format!("{pin}.json")), b"changed")?;
        assert!(run(Action::Inspect).is_err() && run(Action::Enable).is_err());
        assert_eq!(fs::read(root.join(RECEIPT))?, receipt);
        Ok(())
    }

    #[test]
    fn cancellation_or_hidden_window_never_registers_a_package() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("selected.json");
        fs::write(&path, fixture())?;
        let root = temp.path().join("adapters-v1");
        let cancelled = manage(
            temp.path(),
            Action::Install,
            || true,
            || None,
            |_, _| panic!(),
        )
        .unwrap();
        assert_eq!(cancelled["cancelled"], true);
        let declined = manage(
            temp.path(),
            Action::Install,
            || true,
            || Some(path.clone()),
            |_, _| false,
        )
        .unwrap();
        assert_eq!(declined["cancelled"], true);
        assert!(
            manage(
                temp.path(),
                Action::Install,
                || false,
                || panic!(),
                |_, _| panic!()
            )
            .is_err()
        );
        let visible = Cell::new(true);
        assert!(
            manage(
                temp.path(),
                Action::Install,
                || visible.get(),
                || Some(path.clone()),
                |_, _| {
                    visible.set(false);
                    true
                }
            )
            .is_err()
        );
        assert!(!root.exists());
        Ok(())
    }

    #[test]
    fn package_picker_accepts_only_bounded_regular_valid_local_json() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("package.JSON");
        let foreign = temp.path().join("package.txt");
        fs::write(&foreign, fixture())?;
        assert!(Package::selected(&foreign).is_err());
        assert!(Package::selected(Path::new("relative.json")).is_err());
        let folder = temp.path().join("folder.json");
        fs::create_dir(&folder)?;
        assert!(Package::selected(&folder).is_err());
        for bad in [
            Vec::new(),
            b"{}".to_vec(),
            b"not JSON".to_vec(),
            vec![b' '; MAX_PACKAGE as usize + 1],
        ] {
            fs::write(&file, bad)?;
            assert!(
                manage(
                    temp.path(),
                    Action::Install,
                    || true,
                    || Some(file.clone()),
                    |_, _| panic!()
                )
                .is_err()
            );
        }
        assert!(!temp.path().join("adapters-v1").exists());
        fs::write(&file, fixture())?;
        assert_eq!(Package::selected(&file)?.digest, hash(fixture()));
        Ok(())
    }

    #[test]
    fn approval_binds_the_exact_reviewed_snapshot_without_disclosing_payload() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("selection-never-forwarded.json");
        let bytes = fixture();
        let pin = hash(&bytes);
        fs::write(&path, &bytes)?;
        let result = manage(
            temp.path(),
            Action::Install,
            || true,
            || Some(path.clone()),
            |_, description| {
                assert!(description.contains(&pin) && description.contains("project guidance"));
                assert!(description.contains("Install disabled"));
                assert!(!description.contains("private instruction"));
                fs::write(&path, b"changed after selection").unwrap();
                true
            },
        )
        .unwrap();
        assert_eq!(
            fs::read(temp.path().join("adapters-v1").join(format!("{pin}.json")))?,
            bytes
        );
        let public = result.to_string();
        for private in [
            "selection-never-forwarded",
            "private instruction",
            "project.txt",
            "guidance\":",
        ] {
            assert!(!public.contains(private));
        }
        Ok(())
    }

    #[test]
    fn previously_installed_account_receipt_can_toggle_without_picker_or_rollback_loss()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("adapters-v1");
        fs::create_dir(&root)?;
        let bytes = fixture();
        let pin = hash(&bytes);
        fs::write(root.join(format!("{pin}.json")), bytes)?;
        let plain =
            format!("agent-adapter-v1\n{{\"api\":1,\"digest\":\"{pin}\",\"enabled\":false}}");
        let receipt = dpapi(plain.as_bytes(), true)?;
        fs::write(root.join(RECEIPT), &receipt)?;
        fs::write(root.join("previous.dpapi"), b"retained rollback")?;
        let run =
            |action, consent| manage(temp.path(), action, || true, || panic!(), |_, _| consent);
        assert_eq!(run(Action::Inspect, false).unwrap()["digest"], pin);
        assert!(run(Action::Install, true).is_err());
        assert_eq!(run(Action::Enable, false).unwrap()["cancelled"], true);
        assert_eq!(fs::read(root.join(RECEIPT))?, receipt);
        assert_eq!(run(Action::Enable, true).unwrap()["enabled"], true);
        assert_eq!(run(Action::Disable, true).unwrap()["enabled"], false);
        assert_eq!(fs::read(root.join("previous.dpapi"))?, b"retained rollback");
        Ok(())
    }

    #[test]
    fn preserves_other_registrations_and_recovers_an_unregistered_package() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("adapters-v1");
        fs::create_dir(&root)?;
        let input = temp.path().join("pick.json");
        let bytes = fixture();
        let dest = root.join(format!("{}.json", hash(&bytes)));
        fs::write(&input, &bytes)?;
        fs::write(&dest, b"unrelated")?;
        assert!(accept(temp.path(), &input, Action::Install).is_err());
        assert_eq!(fs::read(&dest)?, b"unrelated");
        assert!(!root.join(RECEIPT).exists());
        fs::write(&dest, bytes)?;
        assert_eq!(
            accept(temp.path(), &input, Action::Install).unwrap()["installed"],
            true
        );
        let changed = manage(
            temp.path(),
            Action::Enable,
            || true,
            || panic!(),
            |_, _| {
                fs::write(root.join(RECEIPT), b"another registration").unwrap();
                true
            },
        );
        assert!(changed.is_err());
        assert!(accept(temp.path(), &input, Action::Install).is_err());
        assert_eq!(fs::read(root.join(RECEIPT))?, b"another registration");
        Ok(())
    }
}
