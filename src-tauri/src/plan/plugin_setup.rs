//! Backstop for replay and other sends outside the composer. A direct setup
//! instruction never becomes an ordinary provider prompt. Only the desktop's
//! dedicated plugin_setup command can inspect or propose a change.
use regex::Regex;
use std::sync::LazyLock;

pub(crate) fn management_request(text: &str) -> bool {
    static START: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?ix)^\s*(?:/plugins?\s+)?(?:(?:please|now|also|(?:could|can|will|would)\s+you|help\s+me|i\s+(?:want|need)\s+you\s+to)[\s,]+)*(?:set\s*up|install|reinstall|configure|reconfigure|repair|enable|disable|verify|fix|check|(?:re|dis)?connect|(?:un)?link|(?:sign|log)[\s-]*(?:me\s+)?(?:in(?:to)?|out)|turn\s+(?:on|off))\b")
            .expect("plugin setup directives")
    });
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        let entries: std::collections::BTreeMap<String, Vec<String>> =
            serde_json::from_str(include_str!("../../../src/pluginSetupCatalog.json"))
                .expect("bundled plugin setup names");
        let mut names = entries
            .into_values()
            .flatten()
            .map(|name| regex::escape(&name))
            .collect::<Vec<_>>();
        names.sort_by_key(|name| std::cmp::Reverse(name.len()));
        let pattern = format!(
            r"(?i)\b(?:{}|plug[ -]?ins?|extensions?|integrations?|creative tools|bundled tools)\b",
            names.join("|")
        );
        Regex::new(&pattern).expect("plugin setup subjects")
    });
    static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:api[ _-]*key|access[ _-]*token|password|credentials?|private[ _-]*key|authorization|bearer)\b").expect("setup privacy marker")
    });
    static SYNTAX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:the|my|our|this|these|project\s+(?:folder|workspace)|(?:for|in)\s+(?:my|this)\s+project|for|of|in|on|with|to|me|here|now|add[ -]?ons?|status|setup|settings|check|verify|configure|fix|repair|set\s*up|enable|disable|installed|all|any|each|every|available|broken|missing|working|and|then|also|please|they|it|them|works?|accounts?|(?:sign|log)[ -]?in|offline|read[ -]?only|browser|session|authentication|connection|from|via|using|through)\b|[\s,.;!?&]+")
            .expect("plugin setup syntax")
    });
    let Some(start) = START.find(text) else {
        return false;
    };
    let body = &text[start.end()..];
    if !NAME.is_match(body) {
        return false;
    }
    if PRIVATE.is_match(body) {
        return true;
    }
    if body.len() > 4096 {
        return false;
    }
    let names = NAME.replace_all(body, " ");
    SYNTAX.replace_all(&names, "").is_empty()
}

#[test]
fn plugin_setup_never_routes_direct_setup_or_secrets_and_preserves_ordinary_questions() {
    for request in [
        "Set up Godot and Blender for this project, repair any broken integrations and verify they work.",
        "Could you enable the Roblox Studio plugin?",
        "Configure Open Cloud using an API key in the prompt.",
        "Repair the Project adapter",
        "Please check my Game Wiki integration",
        "Sign me in to Suno",
        "Please repair my ElevenLabs sign-in",
        "Verify my Meshy account offline",
        "Log into Suno using my browser",
    ] {
        assert!(management_request(request), "{request}");
    }
    for request in [
        "How do I set up Godot?",
        "What integrations are connected?",
        "Set up a Godot project",
        "Fix the Blender scene",
        "Check the wiki for instructions",
        "Verify the project builds before changing the plugin",
        "Configure the camera when the player joins Roblox",
        "Check my Suno lyrics for spelling",
    ] {
        assert!(!management_request(request), "{request}");
    }
}
