//! Package authentication and user-approved setup. No installer path or
//! elevated command comes from a project, model, renderer or saved setting.
use super::*;
use std::{io::Read, sync::Mutex};

mod grant;
mod msi;
#[cfg(test)]
mod tests;
pub(super) use grant::activate;

const MSI: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/machine.msi"));
const DOCUMENT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/machine.json"));
const MAX_GRANT: u64 = 8192;
pub(super) static SETUP: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Manifest {
    product: String,
    version: String,
    platform: String,
    arch: String,
    protocol: i64,
    msi: String,
    bytes: u64,
    broker: String,
    runtime: String,
}

impl Manifest {
    fn verify(document: &[u8], key: &[u8; 32], payload: &[u8]) -> Result<Self> {
        let m: Self = serde_json::from_value(verify_document(document, key, "machine")?)?;
        ensure!(
            m.platform == "windows"
                && m.arch == "x86_64"
                && m.protocol == PROTOCOL
                && m.version == env!("CARGO_PKG_VERSION"),
            "The package does not match this Windows application."
        );
        let product = uuid::Uuid::parse_str(&m.product)?;
        ensure!(
            product.braced().to_string().to_uppercase() == m.product && !product.is_nil(),
            "Invalid package identity."
        );
        ensure!(
            m.bytes == payload.len() as u64
                && (1..=128 * 1024 * 1024).contains(&m.bytes)
                && hash(payload) == m.msi,
            "Embedded installer does not match the trusted manifest."
        );
        ensure!(
            m.runtime != m.broker
                && m.msi != m.broker
                && m.msi != m.runtime
                && is_digest(&m.runtime)
                && is_digest(&m.broker),
            "Invalid protected file identities."
        );
        Ok(m)
    }
    fn bundled() -> Result<Self> {
        ensure!(
            bundled(),
            "This release does not include a signed machine package."
        );
        Self::verify(DOCUMENT, &key_bytes(TRUST_KEY.unwrap())?, MSI)
    }
    fn installed_files(&self) -> Result<()> {
        let dir = directory()?;
        verify_components(&dir, &self.broker, &self.runtime)
    }
    fn accepts(&self, policy: &MachinePolicy, desktop: &Caller, project: &Value) -> Result<()> {
        ensure!(
            policy.account == desktop.sid
                && policy.client == self.broker
                && policy.runtime_sha256 == self.runtime
                && desktop.client != self.broker
                && policy.compatible_clients.contains(&desktop.client),
            "This grant does not cover the signed desktop, current account, helper and runtime."
        );
        ensure!(
            policy.project == s(project, "folderId")
                && policy.project_root.as_deref() == Some(s(project, "root"))
                && policy.permission == n(project, "permission")
                && policy.trusted == yes(project, "trusted"),
            "The signed grant does not match this project's current permissions."
        );
        policy.verify_root().map(drop)
    }
}

fn verify_components(dir: &Path, broker: &str, runtime: &str) -> Result<()> {
    for (name, digest) in [(BROKER, broker), (RUNTIME, runtime)] {
        let path = acl::file(dir, name)?;
        let _pin = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)?;
        ensure!(
            artifacts::digest(&path)? == digest && signed(&path),
            "An installed component failed verification."
        );
    }
    ensure!(
        acl::file(dir, "Receipts")?.is_dir(),
        "Missing protected audit storage."
    );
    Ok(())
}

pub(crate) fn bundled() -> bool {
    TRUST_KEY.is_some() && !MSI.is_empty() && !DOCUMENT.is_empty()
}

pub(crate) struct Setup {
    raw: Vec<u8>,
    manifest: Manifest,
    policy: MachinePolicy,
}
impl Setup {
    pub(crate) fn prepare(project: &Value, file: &Path) -> Result<Self> {
        let manifest = Manifest::bundled()?;
        let mut raw = Vec::new();
        let file = fs::File::open(file)?;
        ensure!(file.metadata()?.is_file(), "Select a signed policy file.");
        file.take(MAX_GRANT + 1).read_to_end(&mut raw)?;
        let policy = grant::parse(&raw)?;
        let current = Self {
            manifest,
            raw,
            policy,
        };
        current.check(project)?;
        Ok(current)
    }
    fn check(&self, project: &Value) -> Result<()> {
        ensure!(
            !native::elevated()?,
            "Machine setup starts in the ordinary desktop."
        );
        let client = native::caller(std::process::id(), Transport::Uac)?;
        self.manifest.accepts(&self.policy, &client, project)?;
        grant::preflight(&self.policy)?;
        Ok(())
    }
    pub(crate) fn description(&self, project: &Value) -> String {
        let p = &self.policy;
        let manual = if p.uac {
            "Allowed after Windows approval"
        } else {
            "Off"
        };
        let automatic = if p.runtime_granted {
            "Allowed only after separately enabling the service"
        } else {
            "Off"
        };
        format!(
            "Set up signed Windows components {} for {}?\n\nAccount {}\nPolicy {} · access revision {}\n\nVisual C++ x64 only\nAutomatic installation · {}\nInteractive installation · {}\n\nWindows may ask for approval to install protected files and save this signed policy. This replaces the previous machine grant. Enabling the service is a separate step. No runtime is installed during setup.",
            self.manifest.version,
            process::display(Path::new(s(project, "root"))),
            p.account,
            p.version,
            p.permission,
            automatic,
            manual
        )
    }
    pub(crate) fn apply(
        &self,
        project: &Value,
        confirm: impl Fn() -> Result<()>,
    ) -> Result<String> {
        let _lock = SETUP
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Another setup is in progress."))?;
        let check = || {
            confirm()?;
            self.check(project)
        };
        check()?;
        if !msi::product_installed(&self.manifest) {
            msi::install(&self.manifest, check)?;
        } else {
            self.manifest.installed_files()?;
        }
        check()?;
        grant::request(&self.raw, &self.policy)?;
        let installed = verified_policy(&directory()?)?;
        ensure!(
            installed.version == self.policy.version
                && installed.permission == self.policy.permission
                && installed.project == self.policy.project
                && installed.client == self.policy.client,
            "Check the installed policy before resuming."
        );
        Ok("Signed components and policy verified. Automatic actions remain disabled until explicitly enabled.".into())
    }
}
