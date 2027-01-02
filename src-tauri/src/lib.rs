// The full desktop supervisor embeds platform-specific helpers and IPC.
mod direct_api;
mod creative_accounts;
mod creative_chat;
mod google_status;
mod provider_auth;
mod page_preview;
mod addons;
mod provider_host;
mod local_model;
mod tool_runtime;
mod providers;
mod hub;
#[cfg(windows)]
include!("windows_host.rs");

#[cfg(any(not(windows), test))]
mod portable;
#[cfg(not(windows))]
mod board;
#[cfg(unix)]
mod library;
#[cfg(not(windows))]
mod secrets;
#[cfg(not(windows))]
pub use portable::run;
