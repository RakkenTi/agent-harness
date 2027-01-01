//! A masked Windows dialog accepts long Open Cloud keys. No password in
//! the WebView, the script environment, a temporary file, or an IPC event.
use crate::direct_api::project_vault;
use anyhow::{Context, Result, ensure};
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::HWND, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};

const MAX: usize = 1900;
const FIELD: i32 = 101;
const VALID: &str = "Enter a single Open Cloud API key, without spaces.";
const MISSING: &str =
    "This Windows account no longer has a matching key. Forget the binding and set it up again.";

pub(super) struct Key(Vec<u8>);
impl Drop for Key {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}
impl Key {
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (16..=MAX).contains(&self.0.len()) && self.0.iter().all(u8::is_ascii_graphic),
            VALID
        );
        Ok(())
    }
    pub fn store(&self, scope: &str, binding: &str) -> Result<()> {
        self.validate()?;
        ensure!(binding.len() == 64, MISSING);
        let bytes = [binding.as_bytes(), self.bytes()].concat();
        project_vault("store", scope, bytes).map_err(|_| {
            anyhow::anyhow!("Could not save the key in Windows Credential Manager.")
        })?;
        Ok(())
    }
    pub fn load(scope: &str, binding: &str) -> Result<Self> {
        let record =
            Self(project_vault("lookup", scope, Vec::new()).map_err(|_| anyhow::anyhow!(MISSING))?);
        let key = Self(
            record
                .bytes()
                .strip_prefix(binding.as_bytes())
                .context(MISSING)?
                .to_vec(),
        );
        key.validate().map_err(|_| anyhow::anyhow!(MISSING))?;
        Ok(key)
    }
    pub fn forget(scope: &str) -> Result<()> {
        project_vault("clear", scope, Vec::new())
            .map_err(|_| anyhow::anyhow!("Windows Credential Manager could not remove the key."))?;
        Ok(())
    }
}

// Standard DLGTEMPLATE + four DWORD-aligned DLGITEMTEMPLATEs. Keep the
// password in this thread's callback, never in window properties/messages.
fn template(destination: &str) -> Vec<u32> {
    let style =
        WS_CAPTION | WS_POPUP | WS_SYSMENU | (DS_CENTER | DS_MODALFRAME | DS_SETFONT) as u32;
    let mut words = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        4,
        0,
        0,
        300,
        109,
        0,
        0,
    ];
    fn string(words: &mut Vec<u16>, text: &str) {
        words.extend(text.encode_utf16().chain([0]));
    }
    string(&mut words, "Agent Harness · Roblox Open Cloud");
    words.push(9);
    string(&mut words, "Segoe UI");
    let mut item = |style: u32, rect: [u16; 4], id: i32, class: u16, title: &str| {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        let style = style | WS_CHILD | WS_VISIBLE;
        words.extend([style as u16, (style >> 16) as u16, 0, 0]);
        words.extend(rect);
        words.extend([id as u16, 0xffff, class]);
        string(&mut words, title);
        words.push(0);
    };
    let prompt = format!(
        "{destination}\r\nPaste a restricted API key. Windows Credential Manager will store it for this project and account."
    );
    item(0, [10, 8, 280, 40], -1, 0x82, &prompt);
    item(
        WS_TABSTOP | WS_BORDER | (ES_AUTOHSCROLL | ES_PASSWORD) as u32,
        [10, 50, 280, 16],
        FIELD,
        0x81,
        "",
    );
    item(
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        [143, 80, 70, 18],
        IDCANCEL,
        0x80,
        "Cancel",
    );
    item(WS_TABSTOP, [220, 80, 70, 18], IDOK, 0x80, "Store key");
    if words.len() % 2 != 0 {
        words.push(0);
    }
    words
        .chunks_exact(2)
        .map(|w| w[0] as u32 | ((w[1] as u32) << 16))
        .collect()
}

thread_local! { static ENTRY: Cell<Option<Key>> = const { Cell::new(None) }; }
unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, w: usize, _: isize) -> isize {
    match (msg, (w & 0xffff) as i32) {
        (WM_INITDIALOG, _) => 1,
        (WM_COMMAND, IDOK) => {
            let mut value = [0_u16; MAX + 2];
            let n = unsafe { GetDlgItemTextW(hwnd, FIELD, value.as_mut_ptr(), value.len() as i32) }
                as usize;
            if n <= MAX && value[..n].iter().all(|c| *c < 128) {
                ENTRY.set(Some(Key(value[..n].iter().map(|c| *c as u8).collect())));
            }
            value.fill(0);
            unsafe { EndDialog(hwnd, 1) };
            1
        }
        (WM_CLOSE, _) | (WM_COMMAND, IDCANCEL) => {
            unsafe { EndDialog(hwnd, 0) };
            1
        }
        _ => 0,
    }
}

pub(super) fn prompt(destination: &str) -> Result<Key> {
    ENTRY.set(None);
    let data = template(destination);
    let status = unsafe {
        DialogBoxIndirectParamW(
            GetModuleHandleW(null()),
            data.as_ptr().cast(),
            null_mut(),
            Some(dialog),
            0,
        )
    };
    let key = ENTRY.take();
    ensure!(
        status != -1,
        "Windows could not open the secure key entry dialog."
    );
    ensure!(status == 1, "Key entry cancelled.");
    let key = key.context(VALID)?;
    key.validate()?;
    Ok(key)
}
