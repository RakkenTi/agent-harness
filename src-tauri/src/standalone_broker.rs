#![windows_subsystem = "windows"]

// Compiled and signed separately, then embedded in the one desktop download.
// A broker entry point must never fall through into GUI or worker startup.
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    if !matches!(agent_workspace::broker::entry(&args), Ok(true)) {
        std::process::exit(1)
    }
}
