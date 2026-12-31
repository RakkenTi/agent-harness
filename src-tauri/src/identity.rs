// The application ID separates the WebView storage, single-instance owner,
// supervisor profile and signed catalog audience. Never reuse the preview ID.
#[cfg(feature = "rehearsal")]
pub(crate) const PRODUCT: &str = "dev.agentharness.universal.rehearsal";
#[cfg(not(feature = "rehearsal"))]
pub(crate) const PRODUCT: &str = "dev.agentharness.universal";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_channel_is_separate_from_preview_and_legacy() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], "dev.agentharness.universal");
        assert_eq!(conf["identifier"] == PRODUCT, !cfg!(feature = "rehearsal"));
        for earlier in [
            "dev.agentharness.desktop",
            "dev.agentharness.workspace",
            "dev.agentharness.legacy",
        ] {
            assert_ne!(earlier, PRODUCT);
            assert_ne!(conf["identifier"], earlier);
        }
    }
}
