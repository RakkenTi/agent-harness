use crate::{artifacts, process, projects, store::*};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::{Security::WinTrust::*, UI::Shell::*};

mod acl;
mod lifecycle;
mod native;
mod prerequisite;
pub(crate) mod setup;
pub(crate) use prerequisite::status_for;
#[cfg(test)]
mod tests;
pub(crate) use native::elevated;
pub use native::{AdminTask, entry, request};
pub const PROTOCOL: i64 = 1;
const TRUST_KEY: Option<&str> = option_env!("HARNESS_DESKTOP_MACHINE_POLICY_PUBLIC_KEY");
const RUNTIME: &str = "VC_redist.x64.exe";
const BROKER: &str = "AgentBroker.exe";
const SERVICE: &str = "AgentHarnessDesktopRuntimeV1";
const PIPE: &str = r"\\.\pipe\AgentHarness.Desktop.Runtime.v1";
pub const RECEIPT: &str =
    "Visual C++ x64 runtime installer completed. Verify the installed runtime before resuming.";

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct MachinePolicy {
    pub version: i64,
    pub protocol: i64,
    pub expires: i64,
    pub account: String,
    pub project: String,
    pub client: String,
    pub permission: i64,
    pub runtime_sha256: String,
    pub helper: bool,
    pub uac: bool,
    pub trusted: bool,
    #[serde(default)]
    pub compatible_clients: Vec<String>,
    #[serde(default)]
    pub runtime_granted: bool,
    #[serde(default)]
    pub project_root: Option<String>,
}
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Package {
    VisualCppX64,
}
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub id: uuid::Uuid,
    pub project: String,
    pub permission: i64,
    pub version: i64,
    pub protocol: i64,
    account: String,
    package: Package,
    issued: i64,
    expires: i64,
    action: AdminTask,
}
impl Ticket {
    pub fn install(policy: &MachinePolicy, now: i64) -> Self {
        Self::issue(policy, AdminTask::Runtime, now)
    }
    fn issue(policy: &MachinePolicy, action: AdminTask, now: i64) -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            action,
            project: policy.project.clone(),
            permission: policy.permission,
            account: policy.account.clone(),
            version: policy.version,
            protocol: PROTOCOL,
            package: Package::VisualCppX64,
            issued: now,
            expires: now.saturating_add(90_000),
        }
    }
}
#[derive(PartialEq, Eq, Debug)]
pub enum Transport {
    Service,
    Uac,
}
pub struct Caller {
    pub sid: String,
    pub client: String,
    pub via: Transport,
}

pub fn verify_document(data: &[u8], key: &[u8; 32], field: &str) -> Result<Value> {
    let root = VerifyingKey::from_bytes(key)?;
    let doc: Value = serde_json::from_slice(data)?;
    let payload = doc.get(field).context("Missing signed payload")?;
    let sig = Signature::from_slice(&STANDARD.decode(s(&doc, "signature"))?)?;
    root.verify_strict(&serde_json::to_vec(payload)?, &sig)?;
    Ok(payload.clone())
}
pub fn key_bytes(raw: &str) -> Result<[u8; 32]> {
    STANDARD
        .decode(raw)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("Invalid signing root."))
}
pub fn is_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|v| v.is_ascii_hexdigit())
}
impl MachinePolicy {
    pub fn verify(data: &[u8], key: &[u8; 32]) -> Result<Self> {
        let p: Self = serde_json::from_value(verify_document(data, key, "policy")?)?;
        ensure!(
            p.protocol == PROTOCOL && p.version > 0 && p.permission > 0,
            "Incompatible machine policy"
        );
        ensure!(
            p.account.starts_with("S-1-5-")
                && p.account[6..]
                    .chars()
                    .all(|c| c == '-' || c.is_ascii_digit()),
            "Invalid policy owner"
        );
        ensure!(
            [&p.client, &p.runtime_sha256, &p.project]
                .iter()
                .all(|v| is_digest(v)),
            "Invalid machine policy digest"
        );
        ensure!(
            p.compatible_clients.len() <= 8 && p.compatible_clients.iter().all(|d| is_digest(d)),
            "Invalid approved desktop releases."
        );
        Ok(p)
    }
    fn verify_root(&self) -> Result<fs::File> {
        let path = self
            .project_root
            .as_deref()
            .context("The protected grant must name the canonical local project folder.")?;
        let (folder, identity) = projects::identity::identify(Path::new(path))?;
        ensure!(
            identity == self.project,
            "The authorized project folder changed."
        );
        Ok(folder)
    }
    fn allows_client(&self, client: &str) -> bool {
        self.client == client
            || self
                .compatible_clients
                .iter()
                .any(|approved| approved == client)
    }
    fn check(&self, t: &Ticket, caller: &Caller, action: AdminTask, at: i64) -> Result<()> {
        ensure!(
            t.account == self.account
                && caller.sid == self.account
                && self.allows_client(&caller.client),
            "Caller is not the authorized user or release."
        );
        ensure!(
            self.project == t.project
                && t.permission == self.permission
                && t.version == self.version
                && t.protocol == PROTOCOL
                && self.protocol == PROTOCOL,
            "Project, policy or grant changed."
        );
        ensure!(
            t.issued <= at
                && t.expires > at
                && t.expires
                    .checked_sub(t.issued)
                    .is_some_and(|v| (1..=90_000).contains(&v)),
            "Expired request."
        );
        ensure!(
            t.action == action && t.id.get_version_num() == 4,
            "This ticket belongs to another action."
        );
        let revoke = matches!(action, AdminTask::Disable | AdminTask::Uninstall);
        ensure!(
            revoke || self.expires > at,
            "Machine authorization expired."
        );
        let permitted = match action {
            AdminTask::Runtime => {
                caller.via == Transport::Service
                    && self.helper
                    && self.trusted
                    && self.runtime_granted
            }
            AdminTask::RuntimeUac => caller.via == Transport::Uac && self.uac,
            AdminTask::Install | AdminTask::Repair => {
                caller.via == Transport::Uac && self.helper && self.trusted
            }
            AdminTask::Disable | AdminTask::Uninstall => caller.via == Transport::Uac,
        };
        ensure!(
            permitted,
            "The machine policy does not authorize this operation or transport."
        );
        Ok(())
    }
    fn consume(&self, dir: &Path, t: &Ticket) -> Result<()> {
        // Creating this immutable intent is the point of no automatic retry.
        let path = projects::within(dir, &format!("{}.intent", t.id), false)?;
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .context("Duplicate or inaccessible request.")?;
        file.write_all(&serde_json::to_vec(t)?)?;
        file.sync_all()?;
        Ok(())
    }
    pub fn authorize(
        &self,
        dir: &Path,
        t: &Ticket,
        caller: &Caller,
        at: i64,
        runtime_hash: &str,
        signed: bool,
    ) -> Result<()> {
        let action = match caller.via {
            Transport::Service => AdminTask::Runtime,
            Transport::Uac => AdminTask::RuntimeUac,
        };
        self.check(t, caller, action, at)?;
        ensure!(
            runtime_hash == self.runtime_sha256 && signed,
            "Installer signature or pinned version mismatch."
        );
        self.consume(dir, t)
    }
    fn authorize_management(
        &self,
        dir: &Path,
        t: &Ticket,
        caller: &Caller,
        action: AdminTask,
        at: i64,
    ) -> Result<()> {
        ensure!(
            !matches!(action, AdminTask::Runtime | AdminTask::RuntimeUac),
            "Package approval is separate from service setup."
        );
        self.check(t, caller, action, at)?;
        self.consume(dir, t)
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn from_wide(ptr: *mut u16) -> Result<String> {
    ensure!(!ptr.is_null(), "Missing Windows string");
    unsafe {
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        Ok(String::from_utf16(std::slice::from_raw_parts(ptr, len))?)
    }
}
fn program_files() -> Result<PathBuf> {
    process::known_folder(&FOLDERID_ProgramFiles)
}
fn destination() -> Result<PathBuf> {
    let base = program_files()?;
    acl::protected(&base)?;
    let parent = projects::within(&base, "Agent Harness Desktop", false)?;
    let target = projects::within(&base, "Agent Harness Desktop/Machine", false)?;
    for path in [&parent, &target] {
        if path.try_exists()? {
            ensure!(path.is_dir(), "Machine destination requires a directory.");
            acl::protected(path)?;
        }
    }
    Ok(target)
}
fn directory() -> Result<PathBuf> {
    let path = destination()?;
    ensure!(path.is_dir(), "Set up the signed machine components first.");
    Ok(path)
}
fn policy(dir: &Path) -> Result<MachinePolicy> {
    let p = verified_policy(dir)?;
    ensure!(p.expires > now(), "Machine authorization expired.");
    p.verify_root()?;
    Ok(p)
}
fn verified_policy(dir: &Path) -> Result<MachinePolicy> {
    let key = key_bytes(
        TRUST_KEY.context("Machine policy signing root is not provisioned in this build.")?,
    )?;
    let file = acl::file(dir, "policy.json")?;
    ensure!(
        file.metadata()?.len() <= 64 * 1024,
        "The machine policy is oversized."
    );
    MachinePolicy::verify(&fs::read(file)?, &key)
}
pub fn signed(path: &Path) -> bool {
    let path = wide(&process::display(path));
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwProvFlags: WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    unsafe { WinVerifyTrustEx(std::ptr::null_mut(), &mut action, &mut data) == 0 }
}
fn record(ledger: &Path, t: &Ticket, caller: &Caller, result: &Result<()>) -> Result<()> {
    let path = projects::within(ledger, &format!("{}.receipt", t.id), false)?;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    let entry = json!({"at":now(),"id":t.id,"action":t.action,"project":t.project,"version":t.version,
        "source":match caller.via{Transport::Service=>"signed service grant",Transport::Uac=>"interactive Windows authorization"},
        "outcome":if result.is_ok(){"completed"}else{"inspect"},
        "recovery":"Check the protected receipt and Windows service state before retrying."});
    file.write_all(&serde_json::to_vec(&entry)?)?;
    file.sync_all()?;
    Ok(())
}
pub(crate) fn check_upgrade(next: &str) -> Result<()> {
    let p = policy(&directory()?)?;
    ensure!(
        p.allows_client(next),
        "The signed machine policy must approve this desktop version before updating."
    );
    Ok(())
}

fn install(t: &Ticket, caller: &Caller, confirm: impl FnOnce() -> Result<()>) -> Result<()> {
    let dir = directory()?;
    let package = acl::file(&dir, RUNTIME)?;
    let _pin = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&package)?;
    let digest = artifacts::digest(&package)?;
    let valid = signed(&package);
    let ledger = acl::file(&dir, "Receipts")?;
    confirm()?;
    let p = policy(&dir)?;
    let _held = p.verify_root()?;
    if caller.via == Transport::Service {
        ensure!(!dir.join("disabled").try_exists()?, "Helper disabled");
    }
    p.authorize(&ledger, t, caller, now(), &digest, valid)?;
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new(package);
    cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    let system = process::system("");
    let windows = system
        .parent()
        .context("Windows system folder unavailable.")?;
    cmd.env_clear()
        .env("SystemRoot", windows)
        .env("WINDIR", windows)
        .env("PATH", &system)
        .current_dir(&dir)
        .args(["/install", "/quiet", "/norestart"]);
    let result = process::output(&mut cmd, 600).and_then(|_| {
        ensure!(
            prerequisite::current_runtime().is_some(),
            "Installer returned without a registered x64 runtime."
        );
        Ok(())
    });
    record(&ledger, t, caller, &result)?;
    result
}
pub fn status() -> Value {
    let check = || -> Result<Value> {
        ensure!(
            TRUST_KEY.is_some(),
            "This build has no machine signing root. Ordinary development remains available."
        );
        let dir = directory()?;
        let p = verified_policy(&dir)?;
        let file = acl::file(&dir, BROKER)?;
        ensure!(
            artifacts::digest(&file)? == p.client && signed(&file),
            "Broker requires signed repair."
        );
        Ok(
            json!({"available":true,"version":p.version,"protocol":p.protocol,"enabled":p.helper&&p.trusted&&p.expires>now()&&!dir.join("disabled").exists(),"expired":p.expires<=now(),"uac":p.uac&&p.expires>now(),"action":"Visual C++ x64 runtime","status":native::service_state()}),
        )
    };
    check()
        .unwrap_or_else(|e| json!({"available":false,"protocol":PROTOCOL,"reason":e.to_string()}))
}
