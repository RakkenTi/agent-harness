//! Windows Installer owns machine file changes. A package has no custom
//! action or service registration. Setup and a policy grant are separate.
use super::*;
use anyhow::bail;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::ApplicationInstallationAndServicing::*,
};

trait Transaction {
    fn begin(&mut self) -> Result<()>;
    fn install(&self) -> Result<()>;
    fn finish(&mut self, commit: bool) -> Result<()>;
}

// Keep the previous package until the actual protected files are checked.
// Never start a transaction when the user declined the setup prompt.
fn stage(
    engine: &mut impl Transaction,
    mut confirm: impl FnMut() -> Result<()>,
    verify: impl FnOnce() -> Result<()>,
) -> Result<()> {
    confirm()?;
    engine.begin()?;
    let check = engine
        .install()
        .and_then(|_| verify())
        .and_then(|_| confirm());
    if let Err(error) = check {
        if let Err(recovery) = engine.finish(false) {
            bail!(
                "Setup stopped ({error}). Check Windows Installer recovery before retrying ({recovery})."
            )
        }
        bail!("Setup stopped ({error}). Windows Installer rolled back this transaction.");
    }
    engine.finish(true)
}

struct WindowsPackage<'a> {
    path: &'a Path,
    transaction: MSIHANDLE,
    owner: HANDLE,
    active: bool,
}

impl Transaction for WindowsPackage<'_> {
    fn begin(&mut self) -> Result<()> {
        let label = wide(&format!("Agent Harness Desktop components {}", id()));
        let result = unsafe {
            MsiBeginTransactionW(label.as_ptr(), 0, &mut self.transaction, &mut self.owner)
        };
        ensure!(
            result == 0,
            "Windows Installer could not start a recoverable transaction ({result})."
        );
        self.active = true;
        Ok(())
    }
    fn install(&self) -> Result<()> {
        let filename = wide(&process::display(self.path));
        let options = wide("REBOOT=ReallySuppress");
        let result = unsafe { MsiInstallProductW(filename.as_ptr(), options.as_ptr()) };
        ensure!(result != 1602, "Windows authorization declined.");
        ensure!(result == 0, "Windows Installer returned {result}.");
        Ok(())
    }
    fn finish(&mut self, commit: bool) -> Result<()> {
        let state = if commit {
            MSITRANSACTIONSTATE_COMMIT
        } else {
            MSITRANSACTIONSTATE_ROLLBACK
        };
        let result = unsafe { MsiEndTransaction(state) };
        self.active = false;
        ensure!(
            result == 0,
            "Check Windows Installer recovery. Transaction ended with {result}."
        );
        Ok(())
    }
}

impl Drop for WindowsPackage<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.finish(false);
        }
        unsafe {
            if self.transaction != 0 {
                MsiCloseHandle(self.transaction);
            }
            if !self.owner.is_null() {
                CloseHandle(self.owner);
            }
        }
    }
}

pub(super) fn install(package: &Manifest, confirm: impl Fn() -> Result<()>) -> Result<()> {
    let temp = tempfile::Builder::new().prefix("Extension-setup-").tempdir()?;
    let path = temp.path().join("machine.msi");
    let mut out = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)?;
    out.write_all(MSI)?;
    out.sync_all()?;
    drop(out);
    let _pin = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)?;
    ensure!(
        artifacts::digest(&path)? == package.msi && signed(&path),
        "The staged installer could not be authenticated."
    );
    let mut setup = WindowsPackage {
        path: &path,
        transaction: 0,
        owner: std::ptr::null_mut(),
        active: false,
    };
    stage(&mut setup, confirm, || package.installed_files())?;
    ensure!(
        product_installed(package),
        "No matching machine product receipt. Inspect Windows Installer before continuing."
    );
    package.installed_files()
}

pub(super) fn product_installed(package: &Manifest) -> bool {
    let code = wide(&package.product);
    unsafe { MsiQueryProductStateW(code.as_ptr()) == INSTALLSTATE_DEFAULT }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct TestPackage {
        calls: std::cell::RefCell<Vec<&'static str>>,
        deny: bool,
        recovery_error: bool,
    }
    impl Transaction for TestPackage {
        fn begin(&mut self) -> Result<()> {
            self.calls.borrow_mut().push("start");
            Ok(())
        }
        fn install(&self) -> Result<()> {
            self.calls.borrow_mut().push("install");
            ensure!(!self.deny, "Denied");
            Ok(())
        }
        fn finish(&mut self, commit: bool) -> Result<()> {
            self.calls
                .borrow_mut()
                .push(if commit { "commit" } else { "rollback" });
            ensure!(!self.recovery_error, "Inspect transaction");
            Ok(())
        }
    }
    #[test]
    fn file_setup_rechecks_consent_and_staged_files_before_commit() -> Result<()> {
        let mut test = TestPackage::default();
        assert!(stage(&mut test, || bail!("Declined"), || Ok(())).is_err());
        assert!(test.calls.borrow().is_empty());
        for item in ["denied", "altered", "permission", "rollback", "pass"] {
            test.calls.borrow_mut().clear();
            test.deny = item == "denied";
            test.recovery_error = item == "rollback";
            let mut count = 0;
            let result = stage(
                &mut test,
                || {
                    count += 1;
                    ensure!(item != "permission" || count == 1, "Trust revoked");
                    Ok(())
                },
                || {
                    ensure!(
                        !matches!(item, "altered" | "rollback"),
                        "Unexpected protected bytes"
                    );
                    Ok(())
                },
            );
            assert_eq!(result.is_ok(), item == "pass");
            assert_eq!(
                *test.calls.borrow(),
                [
                    "start",
                    "install",
                    if item == "pass" { "commit" } else { "rollback" }
                ]
            );
            if item == "rollback" {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("Inspect transaction")
                );
            }
        }
        Ok(())
    }
}
