//! Per-user sign-in registration is explicit, scoped to this launcher and reversible.
//! An unexpected value is a collision. Never replace another installation's command.
use crate::{Harness, process};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};

fn command(exe: &str, mode: &str) -> Result<Option<String>> {
    if mode == "off" {
        return Ok(None);
    }
    ensure!(
        !exe.contains(['"', '\0']) && !exe.starts_with(r"\\") && !exe.contains('\u{fffd}'),
        "Use a local Windows installation for sign-in."
    );
    let cmd = match mode {
        "tray" => format!("\"{exe}\" --tray"),
        "open" => format!("\"{exe}\""),
        _ => bail!("Unknown sign-in setting."),
    };
    ensure!(
        cmd.encode_utf16().count() < 260,
        "The launcher path is too long for Windows sign-in."
    );
    Ok(Some(cmd))
}
fn existing(exe: &str, value: Option<String>) -> Result<&'static str> {
    let Some(value) = value else {
        return Ok("off");
    };
    for mode in ["tray", "open"] {
        if command(exe, mode)?.is_some_and(|expected| expected.eq_ignore_ascii_case(&value)) {
            return Ok(mode);
        }
    }
    bail!(
        "Another command owns the Agent Harness Desktop sign-in entry. Review it in Windows before changing startup."
    );
}
#[cfg(not(any(feature = "rehearsal", test)))]
mod native {
    use anyhow::{Result, ensure};
    use windows_sys::Win32::{Foundation::*, System::Registry::*};
    fn wide(v: &str) -> Vec<u16> {
        v.encode_utf16().chain([0]).collect()
    }
    fn entry() -> (Vec<u16>, Vec<u16>) {
        (
            wide(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            wide("AgentHarnessDesktop"),
        )
    }
    pub(super) fn read() -> Result<Option<String>> {
        let (key, name) = entry();
        let mut data = [0u16; 512];
        let mut bytes = std::mem::size_of_val(&data) as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        ensure!(
            result == ERROR_SUCCESS,
            "Windows could not read this sign-in value ({result})."
        );
        let len = bytes as usize / 2;
        ensure!(
            len > 0 && len <= data.len() && bytes.is_multiple_of(2) && data[len - 1] == 0,
            "Unknown Windows sign-in format."
        );
        Ok(Some(String::from_utf16(&data[..len - 1])?))
    }
    pub(super) fn write(value: Option<&str>) -> Result<()> {
        let (key, name) = entry();
        let result = if let Some(v) = value {
            let bytes = wide(v);
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    bytes.as_ptr().cast(),
                    (bytes.len() * 2) as u32,
                )
            }
        } else {
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
        };
        ensure!(
            result == ERROR_SUCCESS || value.is_none() && result == ERROR_FILE_NOT_FOUND,
            "Windows refused the sign-in change ({result})."
        );
        Ok(())
    }
}
pub(crate) fn startup(h: &Harness, mode: Option<&str>) -> Result<Value> {
    let exe = process::display(&std::env::current_exe()?);
    h.write(|tx| {
        #[cfg(any(feature = "rehearsal", test))]
        let read = || -> Result<Option<String>> {
            Ok(tx
                .find("lab", "startup")?
                .and_then(|v| v["command"].as_str().map(str::to_owned)))
        };
        #[cfg(not(any(feature = "rehearsal", test)))]
        let read = native::read;
        let mut current = existing(&exe, read()?)?;
        if let Some(desired) = mode.filter(|m| *m != current) {
            let value = command(&exe, desired)?;
            #[cfg(any(feature = "rehearsal", test))]
            tx.put("lab", &json!({"id":"startup","command":value}))?;
            #[cfg(not(any(feature = "rehearsal", test)))]
            native::write(value.as_deref())?;
            current = existing(&exe, read()?)?;
            ensure!(
                current == desired,
                "Windows did not retain the requested sign-in setting."
            );
            tx.audit(&json!({}), "Windows sign-in", desired)?;
        }
        Ok(json!({"mode":current,"rehearsal":cfg!(any(feature="rehearsal",test))}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_commands_and_profile_only_rehearsal() -> Result<()> {
        let exe = r"C:\Extension workspace\Agent Harness Desktop.exe";
        assert_eq!(
            command(exe, "tray")?.unwrap(),
            r#""C:\Extension workspace\Agent Harness Desktop.exe" --tray"#
        );
        assert!(command(exe, "--other").is_err());
        assert!(command(r"\\share\h.exe", "open").is_err());
        assert!(existing(exe, Some(r#""C:\alt.exe" --tray"#.into())).is_err());
        assert!(existing(exe, Some(format!("\"{exe}\" --extra"))).is_err());
        assert!(command(&"a".repeat(256), "tray").is_err());
        let dir = tempfile::tempdir()?;
        for mode in ["open", "tray", "off"] {
            let h = Harness::open(dir.path())?;
            assert_eq!(startup(&h, Some(mode))?["mode"], mode);
            drop(h);
            let h = Harness::open(dir.path())?;
            assert_eq!(startup(&h, None)?["mode"], mode);
        }
        Ok(())
    }
}
