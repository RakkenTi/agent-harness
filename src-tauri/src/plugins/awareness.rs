//! User-initiated capability questions. Never grant access, launch a helper,
//! check a credential or put an extension's free-form text in a worker prompt.
use crate::{
    intent::Options,
    policy::{Operation, Policy},
    store::*,
};
use anyhow::Result;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Topic {
    All,
    Creative,
    Godot,
    Blender,
    Studio,
    Wiki,
    Voice,
    Mesh,
    Files,
    Inventory,
    Portable,
    Mcp,
    Adapter,
    Connector,
}

use Topic::*;
const CREATIVE: [Topic; 6] = [Godot, Blender, Studio, Wiki, Voice, Mesh];
const MORE: [Topic; 6] = [Files, Inventory, Portable, Mcp, Adapter, Connector];

fn alias(name: &str) -> Option<Topic> {
    Some(match name {
        "plugins" | "tools" | "integrations" | "extensions" | "each" | "each plugin"
        | "all plugins" | "available plugins" | "installed plugins" => All,
        "creative tools" | "creative plugins" | "bundled tools" => Creative,
        "godot" => Godot,
        "blender" => Blender,
        "studio" | "game studio" | "creative workspace" => Studio,
        "wiki" | "game wiki" => Wiki,
        "elevenlabs" | "eleven labs" | "voice studio" => Voice,
        "meshy" | "meshy ai" => Mesh,
        "output checklist" => Files,
        "asset inventory" | "local.inventory" => Inventory,
        "portable filenames" | "local.portable" => Portable,
        "mcp" | "offline mcp" | "mcp tools" | "mcp extensions" | "offline mcp extensions" => Mcp,
        "adapter" | "project adapter" | "project provider" => Adapter,
        "connector" | "project connector" | "linked source" => Connector,
        _ => return None,
    })
}

fn subject(text: &str) -> Option<&str> {
    for prefix in [
        "what can you do with ",
        "what can i do with ",
        "what can we do with ",
        "what can you use ",
        "how can i use ",
        "how do i use ",
        "tell me about ",
        "list ",
        "show me ",
        "show ",
        "what is the status of ",
        "what is ",
        "what are ",
        "is ",
        "are ",
        "can you use ",
        "can i use ",
        "do you have ",
        "what does ",
        "what can ",
        "which ",
        "what ",
    ] {
        if let Some(mut name) = text.strip_prefix(prefix) {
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
                " do you have",
                " do i have",
                " installed",
                " enabled",
                " connected",
                " available",
                " ready",
                " active",
                " for",
                " do",
                " status",
                " capabilities",
                " plugin",
                " integration",
                " extension",
            ] {
                if let Some(shorter) = name.strip_suffix(suffix) {
                    name = shorter;
                }
            }
            return Some(
                name.strip_prefix("the ")
                    .or_else(|| name.strip_prefix("my "))
                    .unwrap_or(name),
            );
        }
    }
    None
}

fn question(text: &str) -> Option<String> {
    if text.len() > 200 || text.contains(['\n', '\r']) {
        return None;
    }
    let text = text
        .trim()
        .trim_end_matches(['?', '.'])
        .to_lowercase()
        .replace("plug-in", "plugin")
        .replace("what's", "what is")
        .replace("’s", " is");
    if matches!(
        text.as_str(),
        "plugin status"
            | "plugin capabilities"
            | "plugin list"
            | "what plugins are enabled and what is connected"
    ) {
        return Some("plugins".into());
    }
    subject(&text).map(str::to_owned)
}

fn switch(on: bool) -> &'static str {
    if on { "enabled" } else { "disabled" }
}

fn installation(global: &Value, kits: Option<&Value>, workspace: bool) -> &'static str {
    if global
        .get("bundledToolsDisabled")
        .is_some_and(|v| v != false)
    {
        return "bundled tools disabled";
    }
    let Some(kit) = kits else {
        return "installation unverified";
    };
    if !workspace && kit["workspace"] != "ready" {
        return "required workspace unavailable";
    }
    match s(kit, if workspace { "workspace" } else { "tools" }) {
        "ready" if !workspace && !yes(kit, "runtime") => "installed, desktop runtime unavailable",
        "ready" => "installed and enabled",
        "missing" => "files missing",
        "removed" => "removed",
        "changed" | "conflict" => "files need review",
        _ => "installation unverified",
    }
}

fn package(global: &Value, project: &Value, pin: Option<&Value>, id: &str) -> &'static str {
    if global["pluginPackages"][id].is_null() {
        "not installed"
    } else if yes(global, "pluginSafeMode") {
        "paused in safe mode"
    } else if yes(&project["pluginDenied"], id) {
        "disabled for this project"
    } else if global["pluginPackages"][id]["enabled"] == false {
        "disabled"
    } else if pin.is_some_and(|v| v["packages"][id].is_object()) {
        "enabled"
    } else {
        "requires package review"
    }
}

fn mcp(view: &Value, global: &Value) -> String {
    let Some(items) = view["items"].as_array() else {
        return "Offline MCP extensions — status unavailable. Review Settings → Plugins.".into();
    };
    if items.is_empty() {
        return "Offline MCP extensions — none installed for this project. You can review signed tools, skills and prompts in Settings → Plugins.".into();
    }
    let paused = yes(view, "safeMode") || yes(global, "pluginSafeMode");
    let (mut enabled, mut tools, mut granted, mut available, mut entries) = (0, 0, 0, 0, 0);
    for row in items {
        if paused || !yes(row, "enabled") || yes(row, "revoked") || yes(row, "quarantined") {
            continue;
        }
        enabled += 1;
        entries += row["entries"].as_array().map_or(0, Vec::len);
        for tool in row["tools"].as_array().into_iter().flatten() {
            tools += 1;
            if row["grants"]
                .as_array()
                .is_some_and(|g| g.contains(&tool["id"]))
            {
                granted += 1;
                if n(&tool["usage"], "remaining") > 0 {
                    available += 1;
                }
            }
        }
    }
    let state = if paused { " Safe mode is on." } else { "" };
    format!(
        "Offline MCP extensions — {enabled}/{} enabled.{state} {entries} draft entries. {granted}/{tools} tools granted, {available} with calls remaining. You review and invoke tools locally. Workers cannot call them automatically.",
        items.len()
    )
}

fn approved(project: &Value, policy: &Policy) -> bool {
    policy.trusted
        && policy.require(Operation::Read, true).is_ok()
        && yes(project, "extensionMatch")
        && crate::extensions::authorized(project)
        && super::require_match(project).is_ok()
}

fn label<'a>(name: &'a str, fallback: &'a str) -> &'a str {
    if !name.is_empty()
        && name.len() <= 100
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " _-".contains(c))
        && crate::secrets::inspect(name.as_bytes()).is_ok()
    {
        name
    } else {
        fallback
    }
}

fn private_topic(name: &str, project: &Value, policy: &Policy) -> Option<Topic> {
    if !approved(project, policy) {
        return None;
    }
    let meta = crate::extensions::metadata();
    [
        (Adapter, s(&meta, "name")),
        (Connector, s(&meta["connector"], "name")),
    ]
    .into_iter()
    .find(|(kind, value)| approved_alias(name, value, *kind))
    .map(|(kind, _)| kind)
}

fn can_invoke(policy: &Policy) -> bool {
    policy.trusted
        && policy.require(Operation::InstallLocal, true).is_ok()
        && policy.require(Operation::Terminal, false).is_ok()
}

// Name matching is local to the project. A signed package may still contain
// untrusted prose. Return only allowlisted identifiers and verified counters.
fn individual(name: &str, view: &Value, global: &Value, policy: &Policy) -> Option<String> {
    if !policy.trusted || policy.require(Operation::Read, false).is_err() {
        return None;
    }
    let needle = name
        .strip_prefix("mcp ")
        .or_else(|| name.strip_suffix(" mcp"))
        .unwrap_or(name);
    let mut found = view["items"].as_array()?.iter().filter(|row| {
        ["name", "id"]
            .iter()
            .any(|k| !needle.is_empty() && s(row, k).to_lowercase() == needle)
    });
    let row = found.next()?;
    if found.next().is_some() {
        return Some(
            "Multiple local packages match. Choose the exact package ID in Settings → Plugins."
                .into(),
        );
    }
    let state = if yes(view, "safeMode") || yes(global, "pluginSafeMode") {
        "paused in safe mode"
    } else if yes(row, "revoked") {
        "permission revoked"
    } else if yes(row, "quarantined") {
        "quarantined"
    } else if !yes(row, "enabled") {
        "disabled"
    } else if !can_invoke(policy) {
        "blocked by project permissions"
    } else {
        "enabled"
    };
    if state != "enabled" {
        return Some(format!(
            "Offline MCP extension — {state}. Review Settings → Plugins."
        ));
    }
    let entries = row["entries"].as_array().map_or(0, Vec::len);
    let mut lines = vec![format!(
        "Offline MCP extension — enabled for this project. {entries} draft entries. You review each tool call locally. No active connection is assumed."
    )];
    for tool in row["tools"].as_array().into_iter().flatten().take(16) {
        let key = label(s(tool, "id"), "Tool");
        let granted = row["grants"]
            .as_array()
            .is_some_and(|g| g.contains(&tool["id"]));
        lines.push(if granted {
            format!(
                "- {key} — granted, {} calls remaining",
                n(&tool["usage"], "remaining").max(0)
            )
        } else {
            format!("- {key} — permission required")
        });
    }
    Some(lines.join("\n"))
}

fn unavailable_subject(text: &str, name: &str) -> bool {
    let lower = text.to_lowercase().replace("plug-in", "plugin");
    let words = lower.split(|c: char| !c.is_alphanumeric());
    words
        .into_iter()
        .any(|w| matches!(w, "plugin" | "adapter" | "connector" | "extension" | "mcp"))
        && name.len() <= 100
        && name.split_whitespace().count() <= 8
        && !name.split_whitespace().any(|w| {
            matches!(
                w,
                "and" | "then" | "to" | "using" | "by" | "for" | "or" | "but" | "from"
            )
        })
        && !name.contains(['?', ',', ';', '!'])
}

fn approved_alias(name: &str, full: &str, kind: Topic) -> bool {
    let name = if kind == Connector {
        name.strip_suffix(" connector").unwrap_or(name)
    } else {
        name.strip_suffix(" adapter").unwrap_or(name)
    };
    !name.is_empty()
        && (name == full.to_lowercase()
            || (kind == Connector
                && name.chars().count() >= 3
                && full
                    .split_whitespace()
                    .next()
                    .is_some_and(|v| v.eq_ignore_ascii_case(name))
                && !matches!(name, "the" | "project" | "local")))
}

fn adapter(
    topic: Topic,
    tx: &Tx,
    project: &Value,
    policy: &Policy,
    task: &Value,
    prompt: bool,
) -> String {
    let connector = topic == Connector;
    let generic = if connector {
        "Project connector"
    } else {
        "Project adapter"
    };
    if !approved(project, policy) {
        return format!(
            "{generic} — unavailable for this project. Check trust, project detection and approval in Settings → Plugins."
        );
    }
    let meta = crate::extensions::metadata();
    let name = if prompt {
        generic
    } else if connector {
        label(s(&meta["connector"], "name"), generic)
    } else {
        label(s(&meta, "name"), generic)
    };
    if connector {
        if !super::enabled(project, "connector") {
            return format!(
                "{name} — disabled. Enable the adapter and connector, then approve a connection separately."
            );
        }
        let status = if !yes(project, "connector") {
            "enabled, disconnected"
        } else if crate::connector::reader_scope(tx, project, task)
            .is_ok_and(|scope| scope[1] == true)
        {
            "enabled, connection approved for reading, live reachability unverified"
        } else {
            "enabled, connection needs permission review"
        };
        return format!(
            "{name} — {status}. Workers can use authorized linked context. You review source changes and approve writes separately."
        );
    }
    if !super::enabled(project, "extension") {
        return format!(
            "{name} — disabled. Review this version before enabling it for the project."
        );
    }
    let has = |cap: &str| {
        meta["capabilities"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == cap))
    };
    let mut result = format!("{name} — enabled. Editing workers receive project guidance.");
    if has("scenarios") {
        result.push_str(" Project playtest scenarios are available.");
    }
    if has("pairedDelivery") {
        result.push_str(" Delivery needs a connected source and separate approval.");
    }
    result
}

fn creative(
    topic: Topic,
    project: &Value,
    policy: &Policy,
    global: &Value,
    kits: Option<&Value>,
) -> String {
    let tools = installation(global, kits, false);
    let workspace = installation(global, kits, true);
    match topic {
        Godot => {
            let state = if project["kind"] != "Godot" {
                "requires a recognized Godot project"
            } else if !super::enabled(project, "godot") {
                "disabled"
            } else if policy.require(Operation::GameTest, false).is_err() {
                "enabled, playtest permission required"
            } else {
                "enabled, engine availability unverified"
            };
            format!(
                "Godot — {state}. I can help plan scene tests, review captures and diagnose frame timing. The game panel runs input tests, records video and checks performance. Editor setup is {tools}. You approve installation and enable the add-on in Godot."
            )
        }
        Blender => format!(
            "Blender — {}. Media workers can use a detected Blender installation for scene work and render checks. Editor setup is {tools}. You approve installation and enable the add-on in Blender. No running editor connection is assumed.",
            switch(super::enabled(project, "blender"))
        ),
        Studio => format!(
            "Game Studio — {workspace}. Review models and media in the creative workspace. Export notes and choose what to share with me in Studio feedback."
        ),
        Wiki => format!(
            "Game Wiki — {workspace}. Review pages and maintenance checks locally. Choose an archive to share selected feedback. I have no automatic access to its contents."
        ),
        Voice => format!(
            "ElevenLabs — Voice Studio is {tools}. I can draft lines and review exported cue notes. You select the voice and approve generation in the desktop tool. Account access and credits are unverified."
        ),
        Mesh => format!(
            "Meshy — 3D prototype tool is {tools}. I can prepare prompts and review exported models. You approve generation in the desktop tool. Account access and credits are unverified."
        ),
        _ => unreachable!(),
    }
}

struct View<'a, 'db> {
    tx: &'a Tx<'db>,
    project: &'a Value,
    policy: &'a Policy,
    task: &'a Value,
    global: Value,
    kits: Option<Value>,
    pin: Option<Value>,
}

impl<'a, 'db> View<'a, 'db> {
    fn load(
        tx: &'a Tx<'db>,
        project: &'a Value,
        policy: &'a Policy,
        task: &'a Value,
        topic: Topic,
    ) -> Result<Self> {
        let global = tx.get("settings", "global")?;
        let kits = if (CREATIVE.contains(&topic) || matches!(topic, All | Creative))
            && !global
                .get("bundledToolsDisabled")
                .is_some_and(|v| v != false)
        {
            crate::desktop::creative_status()
        } else {
            None
        };
        let pin = if matches!(topic, All | Inventory | Portable) {
            super::pin_for(tx, project).ok()
        } else {
            None
        };
        Ok(Self {
            tx,
            project,
            policy,
            task,
            global,
            kits,
            pin,
        })
    }

    fn detail(&self, topic: Topic, prompt: bool) -> String {
        let package_state = |id| package(&self.global, self.project, self.pin.as_ref(), id);
        match topic {
            Files => format!(
                "Output checklist — {}. Verification lists requested outputs from worker assignments.",
                switch(super::enabled(self.project, "files"))
            ),
            Inventory => {
                let extra = if self
                    .pin
                    .as_ref()
                    .is_some_and(|p| p["packages"]["local.inventory"]["version"] == "1.1.0")
                {
                    " This version also lists output types."
                } else {
                    ""
                };
                format!(
                    "Asset inventory — {}. Inspect task progress and prepare a read-only review draft.{extra}",
                    package_state("local.inventory")
                )
            }
            Portable => format!(
                "Portable filenames — {}. Verification checks changed paths for case collisions, invalid characters and the configured length limit.",
                package_state("local.portable")
            ),
            Mcp if !can_invoke(self.policy) => "Offline MCP extensions — calls require project trust and installation and terminal permissions. Review Settings → Plugins.".into(),
            Mcp => mcp(
                &crate::addons::list(&self.tx.0, s(self.project, "id")).unwrap_or(Value::Null),
                &self.global,
            ),
            Adapter | Connector => {
                adapter(topic, self.tx, self.project, self.policy, self.task, prompt)
            }
            _ => creative(
                topic,
                self.project,
                self.policy,
                &self.global,
                self.kits.as_ref(),
            ),
        }
    }
}

/// Only unambiguous informational questions from the main composer can bypass
/// dispatch. Never consume an assignment, attachment, approval or correction.
pub(crate) fn local_answer(
    tx: &Tx,
    project: &Value,
    policy: &Policy,
    opts: &Options,
    text: &str,
    attachments: &[Value],
) -> Result<Option<String>> {
    if !attachments.is_empty()
        || opts.hub.is_some()
        || opts.after.is_some()
        || opts.review_routes
        || opts.text_research
        || !opts.target.is_empty()
        || !matches!(opts.route.as_str(), "" | "auto" | "queue")
        || !matches!(opts.mode.as_str(), "" | "auto" | "solo")
        || !opts.paths.is_empty()
        || !opts.assignments.is_empty()
        || !opts.checks.is_empty()
    {
        return Ok(None);
    }
    let Some(name) = question(text) else {
        return Ok(None);
    };
    let Some(topic) = alias(&name).or_else(|| private_topic(&name, project, policy)) else {
        if policy.trusted
            && !name.is_empty()
            && name.len() <= 100
            && let Ok(view) = crate::addons::list(&tx.0, s(project, "id"))
            && let Some(result) = individual(&name, &view, &tx.get("settings", "global")?, policy)
        {
            return Ok(Some(result));
        }
        if unavailable_subject(text, &name) {
            return Ok(Some("That plugin is unavailable or unverified for this project. Check Settings → Plugins for installed packages and project permissions.".into()));
        }
        return Ok(None);
    };
    let task = json!({"project":project["id"]});
    let view = View::load(tx, project, policy, &task, topic)?;
    let result = if matches!(topic, All | Creative) {
        let mut lines = vec!["Plugin status for this project".to_owned()];
        for kind in CREATIVE
            .into_iter()
            .chain(MORE.into_iter().filter(|_| topic == All))
        {
            lines.push(format!("- {}", view.detail(kind, false)));
        }
        lines.join("\n")
    } else {
        view.detail(topic, false)
    };
    Ok(Some(result))
}

// Match explicit product references, never ordinary mentions such as file
// names or "fix my Godot game". A plain turn adds no prompt bytes or queries.
fn requested(text: &str) -> Option<Topic> {
    let short = text.get(..text.len().min(512))?.to_ascii_lowercase();
    if !short.contains("plugin")
        && !short.contains("connector")
        && !short.contains("adapter")
        && !short.contains("mcp")
        && !short.contains("game studio")
        && !short.contains("voice studio")
        && !short.contains("game wiki")
        && !short.contains("meshy")
        && !short.contains("elevenlabs")
    {
        return None;
    }
    let words = format!(
        " {} ",
        short
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    );
    [
        (" godot plugin ", Godot),
        (" blender plugin ", Blender),
        (" output checklist plugin ", Files),
        (" asset inventory plugin ", Inventory),
        (" portable filenames plugin ", Portable),
        (" mcp ", Mcp),
        (" game studio ", Studio),
        (" studio plugin ", Studio),
        (" game wiki ", Wiki),
        (" elevenlabs ", Voice),
        (" voice studio ", Voice),
        (" meshy ", Mesh),
        (" project adapter ", Adapter),
        (" project connector ", Connector),
    ]
    .into_iter()
    .find_map(|(phrase, topic)| words.contains(phrase).then_some(topic))
}

pub(crate) fn worker_hint(
    out: &mut String,
    tx: &Tx,
    project: &Value,
    task: &Value,
    run: &Value,
    role: &str,
) -> Result<()> {
    if !matches!(role, "assistant" | "planner" | "implementer")
        || yes(run, "background")
        || run["side"].is_object()
        || run["hubSession"].is_string()
    {
        return Ok(());
    }
    let Some(topic) = requested(s(run, "objective")) else {
        return Ok(());
    };
    let policy = Policy::load(tx, project, Some(task))?;
    if policy.require(Operation::Read, false).is_err() {
        return Ok(());
    }
    let view = View::load(tx, project, &policy, task, topic)?;
    let status = view.detail(topic, true);
    out.push_str("Current project status (no new authority). ");
    out.push_str(&status);
    out.push('\n');
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Harness, Request};

    #[test]
    fn recognizes_status_instead_of_actions() {
        for (query, expected) in [
            ("What can you do with the Godot plugin?", Godot),
            ("What can the Blender plug-in do?", Blender),
            ("Is the ElevenLabs plugin connected?", Voice),
            ("What plugins are enabled?", All),
            ("Which MCP extensions are installed?", Mcp),
            ("What can you do with Game Wiki?", Wiki),
            ("Are the creative tools available?", Creative),
            ("Show my plugins", All),
            ("What does the portable filenames plugin do?", Portable),
        ] {
            assert_eq!(
                question(query).as_deref().and_then(alias),
                Some(expected),
                "{query}"
            );
        }
        for query in [
            "Create a Godot plugin",
            "What can you do with Godot and then fix the test?",
            "Is Blender installed?\nNow delete the scene",
            "Can you use Blender to render a cube?",
        ] {
            assert_eq!(question(query).as_deref().and_then(alias), None);
        }
        assert_eq!(requested("Open scripts/godot.gd"), None);
        assert_eq!(requested("Update the Godot project"), None);
        assert_eq!(requested("Use the Godot plugin to test input"), Some(Godot));
        assert_eq!(requested("Prepare a Game Wiki review"), Some(Wiki));
    }

    #[test]
    fn creative_and_package_status_honor_disabled_and_missing_states() {
        let kit = json!({"workspace":"ready","tools":"ready","runtime":false});
        assert_eq!(
            installation(&Value::Null, Some(&kit), true),
            "installed and enabled"
        );
        assert!(installation(&Value::Null, Some(&kit), false).contains("runtime unavailable"));
        assert!(
            installation(&json!({"bundledToolsDisabled":true}), Some(&kit), true)
                .contains("disabled")
        );
        assert!(installation(&Value::Null, None, true).contains("unverified"));
        let id = "local.inventory";
        let mut global = json!({"pluginPackages":{"local.inventory":{"enabled":true}}});
        let pin = json!({"packages":{"local.inventory":{"version":"1.1.0"}}});
        assert_eq!(package(&global, &Value::Null, Some(&pin), id), "enabled");
        assert_eq!(
            package(&global, &Value::Null, None, id),
            "requires package review"
        );
        assert_eq!(
            package(
                &global,
                &json!({"pluginDenied":{"local.inventory":true}}),
                Some(&pin),
                id
            ),
            "disabled for this project"
        );
        global["pluginSafeMode"] = json!(true);
        assert_eq!(
            package(&global, &Value::Null, Some(&pin), id),
            "paused in safe mode"
        );
    }

    #[test]
    fn mcp_counts_exclude_unapproved_and_quarantined_tools_without_forwarding_manifests() {
        let active = json!({"enabled":true,"skill":"do not relay","tools":[{"id":"a","usage":{"remaining":1}},
            {"id":"b","usage":{"remaining":0}},{"id":"c","usage":{"remaining":2}}],"grants":["a","b"],
            "entries":[{"body":"do not relay"}]});
        let mut quarantine = active.clone();
        quarantine["quarantined"] = json!(true);
        let view = json!({"items":[active,quarantine,{"enabled":false,"skill":"do not relay"}]});
        let answer = mcp(&view, &Value::Null);
        assert!(
            answer.contains("1/3 enabled")
                && answer.contains("2/3 tools granted, 1 with calls remaining")
        );
        assert!(!answer.contains("do not relay"));
        assert!(mcp(&view, &json!({"pluginSafeMode":true})).contains("0/3 enabled"));
    }

    #[test]
    fn scoped_mcp_and_short_connector_names_are_safe() {
        let granted = Policy {
            trusted: true,
            ..Default::default()
        };
        let view = json!({"items":[{"name":"Sizing guide","id":"sizing","enabled":true,
            "entries":[{"body":"never transmit this body"}],
            "tools":[{"id":"measure","usage":{"remaining":2}},{"id":"edit"}],
            "grants":["measure"],"skill":"never transmit this skill"}]});
        assert!(individual("sizing", &view, &Value::Null, &Policy::default()).is_none());
        let answer = individual("sizing guide", &view, &Value::Null, &granted).unwrap();
        assert!(
            answer.contains("measure — granted, 2")
                && answer.contains("edit — permission required")
        );
        assert!(!answer.contains("never transmit"));
        let suspended = individual(
            "sizing mcp",
            &view,
            &json!({"pluginSafeMode":true}),
            &granted,
        )
        .unwrap();
        assert!(suspended.contains("safe mode") && !suspended.contains("measure"));
        assert!(approved_alias(
            "example",
            "Example Editorial Bridge",
            Connector
        ));
        assert!(!approved_alias(
            "exam",
            "Example Editorial Bridge",
            Connector
        ));
        assert!(!approved_alias(
            "example",
            "Example Editorial Bridge",
            Adapter
        ));
    }

    #[test]
    fn local_turn_records_no_work_and_reads_project_state_afresh() -> Result<()> {
        let root = tempfile::tempdir()?;
        let app = Harness::open(root.path())?;
        let pid = app.snapshot()?["projects"][0]["id"].clone();
        let chat = "questions";
        let request = |expected| -> Result<Request> {
            Ok(serde_json::from_value(
                json!({"id":id(),"project":pid,"chat":chat,
            "branch":"main","expected":expected,"action":{"kind":"send","text":"What can you do with the Godot plugin?",
              "attachments":[],"options":{"mode":"auto","strategy":"automatic","strategySlots":2,"count":3,"priority":"normal",
                "route":"auto","access":"read","effort":"medium","astra":"auto","workerModes":{}}}}),
            )?)
        };
        let first = request(0)?;
        let receipt = app.apply(first.clone())?;
        assert_eq!(receipt["route"], "local");
        assert_eq!(receipt, app.apply(first)?);
        app.write(|tx| {
            let rows = tx.scoped("messages", pid.as_str().unwrap(), Some(chat))?;
            assert_eq!(rows.len(), 2);
            assert!(
                rows.iter()
                    .all(|r| yes(r, "pluginStatus") && r["run"].is_null())
            );
            assert!(s(&rows[1], "text").contains("requires a recognized Godot project"));
            let mut p = tx.get("projects", pid.as_str().unwrap())?;
            p["kind"] = json!("Godot");
            p["plugins"] = json!({"godot":false});
            tx.put(
                "drafts",
                &json!({"id":chat,"chat":chat,"branch":"main","project":pid,
                "text":"Preserve this newer draft","attachments":[],"stamp":12345}),
            )?;
            tx.put("projects", &p)
        })?;
        let second = app.apply(request(1)?)?;
        assert_eq!(second["revision"], 2);
        app.write(|tx| {
            let p = tx.get("projects", pid.as_str().unwrap())?;
            let rows = tx.scoped("messages", s(&p, "id"), Some(chat))?;
            assert!(s(&rows[3], "text").contains("Godot — disabled"));
            assert_eq!(tx.get("drafts", chat)?["text"], "Preserve this newer draft");
            for collection in ["runs", "tasks", "attempts"] {
                assert!(tx.scoped(collection, s(&p, "id"), Some(chat))?.is_empty());
            }
            let policy = Policy::load(tx, &p, None)?;
            let unknown = local_answer(
                tx,
                &p,
                &policy,
                &Options::default(),
                "What can you do with the Orchid plugin?",
                &[],
            )?
            .unwrap();
            assert!(unknown.contains("unavailable") && !unknown.contains("Orchid"));
            assert!(
                local_answer(
                    tx,
                    &p,
                    &policy,
                    &Options::default(),
                    "Use the Orchid plugin and render my file",
                    &[]
                )?
                .is_none()
            );
            let query = "What plugins are installed?";
            assert!(
                local_answer(tx, &p, &policy, &Options::default(), query, &[json!({})])?.is_none()
            );
            let targeted = Options {
                route: "steer".into(),
                ..Default::default()
            };
            assert!(local_answer(tx, &p, &policy, &targeted, query, &[])?.is_none());
            let worker = json!({"project":pid,"chat":chat,"branch":"main","role":"assistant"});
            let run = json!({"objective":"Write a short poem","turn":3,"id":"other"});
            let mut out = String::new();
            worker_hint(&mut out, tx, &p, &worker, &run, "assistant")?;
            assert!(out.is_empty());
            worker_hint(
                &mut out,
                tx,
                &p,
                &worker,
                &json!({"objective":"Use the Godot plugin to test a scene"}),
                "assistant",
            )?;
            assert!(
                out.contains("Godot — disabled") && !out.contains("Blender") && out.len() < 512
            );
            assert!(
                crate::context::continuity(tx, &worker, &run)?["requirements"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            Ok(())
        })
    }
}
