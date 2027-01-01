#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    agent_workspace::run();
}

#[cfg(windows)]
fn main() {
    #[cfg(feature = "rehearsal")]
    if agent_workspace::test_desktop::enter().is_err() {
        std::process::exit(76);
    }
    let args = std::env::args().collect::<Vec<_>>();
    // Machine entry points are available only in the signed, installed helper.
    if args.get(1).is_some_and(|arg| arg.starts_with("--machine-")) {
        std::process::exit(1);
    }
    match agent_workspace::update::entry(&args) {
        Ok(true) => (),
        Ok(false) => agent_workspace::run(),
        Err(error) => {
            if !args.iter().any(|arg| {
                matches!(
                    arg.as_str(),
                    "--check-install"
                        | "--install-creative-tools"
                        | "--trial"
                        | "--maintenance-worker"
                        | "--maintenance-recover"
                )
            }) {
                rfd::MessageDialog::new()
                    .set_title("Agent Harness Desktop recovery")
                    .set_description(format!(
                        "Could not verify the installation. Your backups have been kept. {error}"
                    ))
                    .set_level(rfd::MessageLevel::Error)
                    .show();
            }
            std::process::exit(72);
        }
    }
}
