//! A narrow set of explicit availability questions. Neither free-form
//! instructions nor a mention inside a project task can trigger an action.
use super::{Action, Host, Reply, manage};
use crate::creative_chat::Account;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

const PLUGINS: [(&str, &str); 6] = [
    (
        "Blender",
        "Review or install the Blender add-on, then enable it in Blender.",
    ),
    (
        "Godot",
        "Review a project and install the Godot add-on, then enable it in Godot.",
    ),
    (
        "Studio",
        "Review models, timelines and media in a local browser page.",
    ),
    (
        "Game Wiki",
        "Compare sources, versions and drafts in a local browser page.",
    ),
    (
        "ElevenLabs",
        "Prepare voice scripts and review exported cue notes.",
    ),
    (
        "Meshy",
        "Prepare prompts and review exported 3D models.",
    ),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::portable::desktop) enum Topic {
    All,
    Suno,
    Roblox,
    One(usize),
}

fn roblox(name: &str) -> bool {
    matches!(
        name,
        "roblox"
            | "roblox studio"
            | "roblox studio controls"
            | "roblox studio bridge"
            | "roblox and rojo"
            | "roblox studio and rojo"
            | "rojo"
            | "rojo server"
            | "roblox rojo"
            | "roblox open cloud"
            | "roblox cloud"
            | "open cloud"
    )
}

pub(in crate::portable::desktop) fn topic(text: &str) -> Option<Topic> {
    if text.len() > 200 || text.contains(['\n', '\r']) {
        return None;
    }
    let normalized = text
        .trim()
        .trim_end_matches(['?', '.'])
        .to_lowercase()
        .replace("plug-in", "plugin")
        .replace("what's", "what is")
        .replace("what’s", "what is");
    if matches!(
        normalized.as_str(),
        "plugin status"
            | "plugin list"
            | "plugin capabilities"
            | "what plugins are enabled and what is connected"
            | "what plugins can you use"
    ) {
        return Some(Topic::All);
    }
    if let Some(account) = Account::question(&normalized) {
        return Some(account_topic(account));
    }
    for suffix in [" plugin status", " status", " capabilities"] {
        if normalized.strip_suffix(suffix).is_some_and(roblox) {
            return Some(Topic::Roblox);
        }
    }
    let mut name = [
        "what is the status of ",
        "what can you do with ",
        "what can i do with ",
        "what can we do with ",
        "how do i use ",
        "how can i use ",
        "what does ",
        "what can ",
        "what is ",
        "what are ",
        "what ",
        "which ",
        "list ",
        "show me ",
        "show ",
        "tell me about ",
        "can you use ",
        "can i use ",
        "is ",
        "are ",
        "do i have ",
        "do you have ",
    ]
    .into_iter()
    .find_map(|prefix| normalized.strip_prefix(prefix))?;
    for suffix in [
        " in this project",
        " for this project",
        " right now",
        " here",
        " are enabled and connected",
        " are installed",
        " are enabled",
        " are connected",
        " are available",
        " can you use",
        " do i have",
        " do you have",
        " installed",
        " enabled",
        " available",
        " connected",
        " ready",
        " active",
        " do",
        " status",
        " capabilities",
        " plugin",
        " integration",
    ] {
        if let Some(shorter) = name.strip_suffix(suffix) {
            name = shorter;
        }
    }
    name = name
        .strip_prefix("the ")
        .or_else(|| name.strip_prefix("my "))
        .unwrap_or(name);
    Some(match name {
        "plugins" | "all plugins" | "available plugins" | "installed plugins" | "tools"
        | "creative tools" | "creative plugins" | "integrations" | "bundled tools" => Topic::All,
        "blender" => Topic::One(0),
        "godot" => Topic::One(1),
        "studio" | "game studio" | "creative workspace" => Topic::One(2),
        "wiki" | "game wiki" => Topic::One(3),
        name if roblox(name) => Topic::Roblox,
        _ => account_topic(Account::named(name)?),
    })
}

fn account_topic(account: Account) -> Topic {
    match account {
        Account::Suno => Topic::Suno,
        Account::ElevenLabs => Topic::One(4),
        Account::Meshy => Topic::One(5),
    }
}

fn describe(status: Option<&Value>, topic: Topic) -> String {
    if topic == Topic::Roblox {
        return "Roblox Studio, Rojo and Open Cloud controls are available in the Windows desktop. This edition can help draft Luau and discuss shared results. It cannot connect to Studio, sync or publish through the integration.".into();
    }
    let availability = |browser: bool, key: &str| match status {
        None => "installation unverified",
        Some(v)
            if ["workspace", "tools"]
                .iter()
                .any(|key| matches!(v[*key].as_str(), Some("changed" | "conflict"))) =>
        {
            "package needs review"
        }
        Some(v) if v["workspace"] == "removed" || v["tools"] == "removed" => "removed from use",
        Some(v)
            if v["disabled"] == true
                || v["disabledRoutes"]
                    .as_array()
                    .is_some_and(|routes| routes.iter().any(|route| route == key)) =>
        {
            "launches disabled"
        }
        Some(v) if v["workspace"] == "missing" || v["tools"] == "missing" => {
            "files missing, choose Repair creative tools"
        }
        Some(v) if v["workspace"] != "ready" || v["tools"] != "ready" => "package needs review",
        Some(v) if !browser && v["runtime"] != true => "installed, runtime unavailable",
        _ => "installed and enabled",
    };
    let mut lines = Vec::new();
    let account_status = |key: &str| {
        let allowed = status.is_some_and(|v| {
            v["workspace"] != "removed" && v["tools"] != "removed" && v["disabled"] == false
                && v["disabledRoutes"].as_array().is_some_and(|held| !held.iter().any(|name| name == key))
        });
        Account::plugin(key).map(|account| account.describe(allowed))
    };
    for (index, (name, capability)) in PLUGINS.into_iter().enumerate() {
        if topic == Topic::All || topic == Topic::One(index) {
            let key = ["blender", "godot", "studio", "wiki", "voice", "mesh"][index];
            let state = availability(matches!(index, 2 | 3), key);
            let mut line = format!("{name} — {state}. {capability}");
            if let Some(summary) = account_status(key) {
                line.push(' ');
                line.push_str(&summary);
            }
            lines.push(line);
        }
    }
    if matches!(topic, Topic::All | Topic::Suno)
        && let Some(summary) = account_status("suno")
    {
        lines.push(format!("Suno — optional account panel. I can help draft descriptions and lyrics. {summary}"));
    }
    lines.push("Use Settings → Plugins to manage these tools. This local check did not contact a provider, verify an account or connect to an editor.".into());
    lines.join("\n")
}

fn record(
    desk: &mut crate::portable::Desk,
    chat: &str,
    text: &str,
    reply: &str,
) -> anyhow::Result<()> {
    let tx = desk.db.transaction()?;
    let at = crate::portable::now();
    anyhow::ensure!(
        tx.execute(
            "UPDATE chats SET touched=? WHERE id=?",
            rusqlite::params![at, chat]
        )? == 1
    );
    // The local role keeps both sides out of the next provider history, which
    // is built only from adjacent successful user/assistant pairs.
    tx.execute(
        "INSERT INTO messages(chat,role,text,at) VALUES (?1,'user',?2,?3),(?1,'plugins',?4,?3)",
        rusqlite::params![chat, crate::portable::clean(text, 200)?, at, reply],
    )?;
    tx.commit()?;
    Ok(())
}

pub(in crate::portable::desktop) fn answer(
    host: &Host,
    chat: &str,
    text: &str,
    topic: Topic,
    stop: &AtomicBool,
) -> Reply<bool> {
    let status = if topic == Topic::Roblox {
        None
    } else {
        manage(host, Action::Inspect).ok()
    };
    if stop.load(Ordering::Acquire) || host.quitting.load(Ordering::Acquire) {
        return Ok(false);
    }
    let reply = describe(status.as_ref(), topic);
    record(&mut *host.desk()?, chat, text, &reply)
        .map_err(|_| "Could not save the local plugin answer.".to_owned())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn questions_require_exact_local_intent() {
        for text in [
            "What plugins are installed?",
            "Show me the creative tools",
            "What plug-ins do I have?",
            "Plugin status",
        ] {
            assert_eq!(topic(text), Some(Topic::All));
        }
        assert_eq!(topic("Is Blender enabled?"), Some(Topic::One(0)));
        assert_eq!(topic("What can you do with Meshy?"), Some(Topic::One(5)));
        assert_eq!(topic("Am I signed into Suno?"), Some(Topic::Suno));
        assert_eq!(topic("What can you do with the Suno plugin?"), Some(Topic::Suno));
        assert_eq!(topic("Eleven Labs login status"), Some(Topic::One(4)));
        assert_eq!(topic("Is Meshy connected?"), Some(Topic::One(5)));
        for text in [
            "Install Blender",
            "Show me the plugins in src/main.rs",
            "Can you use Meshy to make a model?",
            "Plugin status\nrun something",
            "Explain my custom plugin",
        ] {
            assert_eq!(topic(text), None);
        }
    }

    #[test]
    fn roblox_questions_describe_windows_only_controls_without_claiming_a_connection() {
        for text in [
            "What can the Roblox Studio plugin do?",
            "Is Rojo connected?",
            "Roblox Open Cloud status",
            "What can you do with the Roblox plugin?",
        ] {
            assert_eq!(topic(text), Some(Topic::Roblox), "{text}");
        }
        assert_eq!(topic("Can you use Rojo to change the project?"), None);
        let answer = describe(
            Some(&json!({"workspace":"ready","tools":"ready","runtime":true})),
            Topic::Roblox,
        );
        assert!(answer.contains("Windows desktop") && answer.contains("cannot connect"));
        assert!(!answer.contains("installed") && !answer.contains("enabled"));
    }

    #[test]
    fn local_answers_stay_out_of_future_model_history() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut desk = crate::portable::Desk::open(tmp.path())?;
        let chat: String = desk
            .db
            .query_row("SELECT id FROM chats LIMIT 1", [], |r| r.get(0))?;
        desk.db.execute(
            "UPDATE projects SET folder='test-only', identity='sample' WHERE id='local'",
            [],
        )?;
        record(
            &mut desk,
            &chat,
            "Is Blender installed?",
            "Local-only state",
        )?;
        assert_eq!(desk.revision(&chat)?, 2);
        let request = desk.request(&chat, "Explain the README")?;
        assert_eq!(request.history, 0);
        assert!(
            !request.prompt.contains("Blender") && !request.prompt.contains("Local-only state")
        );
        assert!(record(&mut desk, "missing", "Plugin list", "another answer").is_err());
        assert_eq!(desk.revision(&chat)?, 2);
        Ok(())
    }

    #[test]
    fn session_status_never_overrides_disabled_or_removed_tools() {
        let mut status = json!({"workspace":"ready","tools":"ready","runtime":false,
            "disabled":false,"disabledRoutes":["voice"]});
        let voice = describe(Some(&status), Topic::One(4));
        assert!(voice.contains("status unavailable") && !voice.contains("Browser session ·"));
        for topic in [Topic::Suno, Topic::One(5)] {
            assert!(describe(Some(&status), topic).contains("Browser session ·"));
        }
        status["disabled"] = json!(true);
        assert!(!describe(Some(&status), Topic::All).contains("Browser session ·"));
        status["disabled"] = json!(false);
        status["tools"] = json!("missing");
        assert!(describe(Some(&status), Topic::Suno).contains("Browser session ·"));
        status["tools"] = json!("removed");
        assert!(!describe(Some(&status), Topic::All).contains("Browser session ·"));
    }

    #[test]
    fn status_distinguishes_browser_and_runtime_and_never_asserts_account_access() {
        let mut status =
            json!({"workspace":"ready","tools":"ready","runtime":false,"disabled":false});
        let all = describe(Some(&status), Topic::All);
        assert!(all.contains("Game Wiki — installed and enabled"));
        assert!(all.contains("Meshy — installed, runtime unavailable"));
        status["disabledRoutes"] = json!(["wiki"]);
        assert!(describe(Some(&status), Topic::One(3)).contains("launches disabled"));
        assert!(describe(Some(&status), Topic::One(2)).contains("installed and enabled"));
        assert!(!all.contains("connected to"));
        status["tools"] = json!("missing");
        assert!(describe(Some(&status), Topic::All).contains("Repair creative tools"));
        status["disabled"] = json!(true);
        let reply = describe(Some(&status), Topic::One(0));
        assert!(reply.contains("launches disabled") && !reply.contains("Meshy"));
        assert!(describe(None, Topic::All).contains("unverified"));
    }
}
