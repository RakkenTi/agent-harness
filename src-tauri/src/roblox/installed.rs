//! Only the signed Roblox Studio companion in a normal installation is eligible.
//! Never run the user-editable batch launcher, project shims or a PATH search.
use crate::process;
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Security::{
        Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW},
        WinTrust::*,
    },
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    },
    UI::Shell::{FOLDERID_LocalAppData, FOLDERID_ProgramFiles},
};

fn company(state: &WINTRUST_DATA) -> Option<String> {
    if state.hWVTStateData.is_null() {
        return None;
    }
    // SAFETY: WinVerifyTrustEx holds these pointers until the corresponding
    // WTD_STATEACTION_CLOSE below. Only the primary signer's leaf is examined.
    unsafe {
        let data = WTHelperProvDataFromStateData(state.hWVTStateData);
        if data.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(data, 0, 0, 0);
        if signer.is_null() {
            return None;
        }
        let leaf = WTHelperGetProvCertFromChain(signer, 0).as_ref()?.pCert;
        if leaf.is_null() {
            return None;
        }
        let mut name = [0u16; 128];
        let len = CertGetNameStringW(
            leaf,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            std::ptr::null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        ) as usize;
        if len < 2 || len >= name.len() {
            return None;
        }
        String::from_utf16(&name[..len - 1]).ok()
    }
}

fn published(path: &Path) -> bool {
    let name = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        ..Default::default()
    };
    let mut state = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: the backing path buffer and structures outlive both calls.
    unsafe {
        let ok = WinVerifyTrustEx(std::ptr::null_mut(), &mut action, &mut state) == 0
            && company(&state).as_deref() == Some("Roblox Corporation");
        state.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrustEx(std::ptr::null_mut(), &mut action, &mut state);
        ok
    }
}

pub(super) fn candidates() -> Vec<PathBuf> {
    let mut result = Vec::new();
    for known in [FOLDERID_LocalAppData, FOLDERID_ProgramFiles] {
        let Ok(root) = process::known_folder(&known) else {
            continue;
        };
        let base = root.join("Roblox").join("Versions");
        let Ok(dirs) = fs::read_dir(&base) else {
            continue;
        };
        if !plain(&root.join("Roblox")) || !plain(&base) {
            continue;
        }
        for entry in dirs.flatten().take(128) {
            let path = entry.path();
            let Some(tag) = path
                .file_name()
                .and_then(|v| v.to_str())
                .and_then(|s| s.strip_prefix("version-"))
            else {
                continue;
            };
            if !(8..=64).contains(&tag.len())
                || !tag.bytes().all(|c| c.is_ascii_hexdigit())
                || !plain(&path)
            {
                continue;
            }
            let exe = path.join("StudioMCP.exe");
            if plain(&exe) && exe.is_file() && plain(&path.join("RobloxStudioBeta.exe")) {
                result.push(exe)
            }
        }
    }
    result.sort_by_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    result
}
fn plain(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
}
pub(super) fn approved_binary() -> Result<(PathBuf, fs::File)> {
    let exe = candidates()
        .into_iter()
        .next()
        .context("Install or update Roblox Studio to use its built-in MCP server.")?;
    let pin = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&exe)?;
    let m = pin.metadata()?;
    ensure!(
        m.is_file()
            && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && (1024..=256 * 1024 * 1024).contains(&m.len())
            && exe
                .canonicalize()?
                .as_os_str()
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .eq_ignore_ascii_case(&process::display(&exe))
            && published(&exe),
        "Windows could not verify the installed Roblox Studio MCP publisher. Repair the official Studio installation."
    );
    Ok((exe, pin))
}
