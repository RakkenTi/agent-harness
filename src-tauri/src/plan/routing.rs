//! Cheap routing before dispatch. The planner can narrow an automatic
//! allowance after inspecting the repo. The scheduler enforces live limits.
use super::*;
use std::collections::HashSet;
mod intent;

/// Match the whole request so a second instruction to edit files retains its route.
pub(crate) fn reply_format(text: &str) -> bool {
    static FORMAT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?ix)^\s*(?:(?:can|could|would)\s+you\s+)?(?:please\s+)?",
            r"(?:(?:re)?format\s+|make\s+|(?:no[,\s]+)?(?:not\s+future\s+responses?[,.]?\s+)?i\s+(?:just\s+)?mean(?:t)?\s+)",
            r"(?:(?:the|your|that)\s+)?(?:(?:previous|last|prior|above|earlier)\s+)?(?:response|answer|reply|message)",
            r"(?:\s+(?:in\s+a\s+more\s+readable\s+way|more\s+readable|easier\s+to\s+read|as\s+a\s+(?:table|list)|(?:with|as)\s+bullet\s+points))?[.!?]*\s*$"
        )).unwrap()
    });
    FORMAT.is_match(text)
}

pub(crate) fn for_message(opts: &Options, text: &str) -> Options {
    let mut effective = opts.clone();
    if (opts.roblox_team || matches!(opts.mode.as_str(), "" | "auto"))
        && opts.access == "write"
        && opts.target.is_empty()
        && opts.route != "steer"
        && opts.assignments.is_empty()
        && opts.paths.is_empty()
        && opts.checks.is_empty()
        && intent::inspect(&text.to_lowercase()).read_only
    {
        effective.access = "read".into();
    }
    effective
}

/// A large read-only team used to repeat the first four prompts. Prefer
/// explicit list items, then divide each research angle into disjoint parts.
pub(super) fn research_slice(objective: &str, number: usize, count: usize) -> String {
    static ITEM: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?m)^[ \t]*(?:\d+[.)]|[-*•])[ \t]+\S").expect("list item")
    });
    let brief = objective
        .split("\n\nProject boundaries for this objective\n")
        .next()
        .unwrap_or_default();
    let items = ITEM.find_iter(brief).count();
    if items >= count && count > 1 {
        let start = (number - 1) * items / count + 1;
        let end = number * items / count;
        return format!(
            "Only list items {start}–{end} in appearance order. Apply all shared constraints. Leave other items to their owners"
        );
    }
    let angles = [
        "Implementation",
        "Tests and failure modes",
        "Architecture and dependencies",
        "User experience",
    ];
    let slot = (number - 1) % angles.len();
    let angle = angles[slot];
    let sections = (count - slot).div_ceil(angles.len());
    if sections == 1 {
        return angle.to_owned();
    }
    let section = (number - 1) / angles.len() + 1;
    format!(
        "{angle}, part {section} of {sections}. Split relevant items in request order (or relevant files in path order) into {sections} consecutive groups. Inspect only group {section}. Report an empty group briefly without repeating another worker's research"
    )
}

fn independent(intent: &intent::Intent, files: &[String], maximum: usize) -> usize {
    if intent.sequential || files.len() == 1 {
        return 1;
    }
    let objective = &intent.actions;
    let mut groups = HashSet::new();
    let actions = intent.jobs;
    // Long pasted material is not evidence of independent assignments.
    let brief = objective
        .lines()
        .take(20)
        .map(|line| line.chars().take(256).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ");
    let tokens = brief
        .split(|c: char| !c.is_alphanumeric())
        .collect::<HashSet<_>>();
    for (area, names) in [
        (
            "art",
            &[
                "art",
                "icon",
                "logo",
                "model",
                "modeling",
                "modelling",
                "illustration",
                "texture",
                "graphics",
                "mesh",
                "assets",
            ][..],
        ),
        ("audio", &["audio", "sound", "sfx", "foley"]),
        (
            "motion",
            &["vfx", "animation", "animate", "particles", "telegraph"],
        ),
        (
            "interface",
            &[
                "ui",
                "dialog",
                "frontend",
                "menu",
                "layout",
                "accessibility",
            ],
        ),
        (
            "engine",
            &[
                "gameplay",
                "physics",
                "ai",
                "backend",
                "server",
                "api",
                "integration",
                "database",
                "scheduler",
            ],
        ),
        (
            "tests",
            &[
                "tests",
                "coverage",
                "benchmarks",
                "benchmark",
                "regressions",
            ],
        ),
        (
            "docs",
            &["docs", "documentation", "manual", "guide", "readme"],
        ),
    ] {
        if names.iter().any(|name| tokens.contains(name)) {
            groups.insert(area);
        }
    }
    let branches = files
        .iter()
        .filter_map(|name| name.split_once('/').map(|v| v.0))
        .collect::<HashSet<_>>()
        .len();
    let split = objective.contains("independent")
        || objective.contains("separate tasks")
        || objective.contains("separately");
    if actions >= 2 && (groups.len() >= 2 || split || branches > 1) {
        actions.max(branches).min(maximum)
    } else if actions >= 1
        && !intent.read_only
        && groups.len() >= 3
        && (split || brief.contains(" and "))
    {
        groups.len().min(maximum)
    } else if branches >= 3 && files.len() >= 4 {
        branches.min(maximum)
    } else {
        1
    }
}

fn route(lower: &str, opts: &Options, cap: usize) -> Result<(usize, &'static str)> {
    if opts.roblox_team {
        let requested = intent::inspect(lower);
        ensure!(
            !requested.single && requested.requested.is_none_or(|n| n == roblox_team::SIZE),
            "This message asks for a different worker count. Clear the Roblox team or revise the message."
        );
        return Ok((
            roblox_team::SIZE,
            "Roblox team selected. The Lead and seven specialists share the available worker slots.",
        ));
    }
    if opts.mode == "solo" {
        return Ok((1, "Solo selected for this request."));
    }
    let intent = intent::inspect(lower);
    let explicit = intent.requested;
    let manual = if opts.count > 0 {
        opts.count
    } else {
        explicit.unwrap_or(3)
    };
    if opts.mode == "swarm" {
        return Ok((
            manual,
            "Swarm selected. The scheduler applies the configured concurrency limits.",
        ));
    }
    if lower == "/compact" || intent.single {
        return Ok((1, "The request calls for a single worker."));
    }
    if let Some(count) = explicit {
        return Ok((count, "The request specifies the number of workers."));
    }
    if !opts.assignments.is_empty() {
        return Ok((
            opts.assignments.len(),
            "The supplied assignments define the workers and their dependencies.",
        ));
    }
    if intent.parallel {
        return Ok((
            if opts.count > 1 { opts.count } else { 3 },
            "The request calls for parallel work.",
        ));
    }
    let cap = cap.min(opts.strategy.slots(opts.strategy_slots));
    let maximum = if matches!(
        opts.strategy,
        crate::strategy::Strategy::Fast | crate::strategy::Strategy::Custom
    ) {
        cap
    } else {
        4
    };
    let independent = independent(&intent, &opts.paths, maximum);
    if opts.strategy == crate::strategy::Strategy::Economy && independent > 1 {
        return Ok((1, "Economy keeps related work in one assignment."));
    }
    if independent == 1 && intent.read_only && opts.access != "write" {
        return Ok((
            1,
            "Information request. One reader can answer without planning edits.",
        ));
    }
    if independent == 1 {
        return Ok((
            1,
            "One deliverable or a dependent sequence. A single worker keeps the context together.",
        ));
    }
    if cap == 1 {
        return Ok((
            1,
            "One worker slot is available under the configured limits.",
        ));
    }
    Ok((
        independent.min(cap),
        "Separate deliverables can make progress independently within the worker limit.",
    ))
}

/// A preview is advisory. Dispatch repeats routing against current permissions,
/// worker limits and project state, never taking a decision from the webview.
pub(crate) fn preview(text: &str, options: &Options, limit: usize) -> Result<Value> {
    ensure!(text.len() <= 1_000_000, "Message too long to preview.");
    validate_options(options)?;
    if crate::connector::lookup::recognizes(text) {
        return Ok(json!({
            "count":0, "editing":false, "local":"connector",
            "reason":"The desktop checks access before a live read from the linked source. No model request or edit is scheduled."
        }));
    }
    if crate::plugins::awareness::creative_question(text) {
        return Ok(json!({
            "count":0, "editing":false, "local":"account",
            "reason":"The desktop checks local session status. No account, library or model request is sent."
        }));
    }
    let effective = for_message(options, text);
    if effective.access == "write" && !effective.assignments.is_empty() {
        assignments::validate(&effective.assignments)?;
    }
    let (count, reason) = route(&text.to_lowercase(), &effective, limit.clamp(1, 32))?;
    ensure!((1..=32).contains(&count), "Select 1 to 32 workers.");
    Ok(json!({"count":count,"editing":effective.access=="write","reason":reason}))
}

pub(super) fn assign(tx: &Tx, run: &mut Value, opts: &Options, lower: &str) -> Result<usize> {
    let settings = tx.get("settings", "global")?;
    let project = tx.get("projects", s(run, "project"))?;
    let cap = settings["workers"]
        .as_u64()
        .unwrap_or(4)
        .min(project["workers"].as_u64().unwrap_or(32))
        .clamp(1, 32) as usize;
    let (count, why) = route(lower, opts, cap)?;
    ensure!((1..=32).contains(&count), "Select 1 to 32 workers.");
    run["routingReason"] = json!(why);
    run["mode"] = json!(if count > 1 { "swarm" } else { "solo" });
    run["count"] = json!(count);
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_teams_have_distinct_scopes_and_explicit_order_is_retained() -> Result<()> {
        for size in [5, 7, 8, 17, 32] {
            let scopes = (1..=size)
                .map(|n| research_slice("Inspect this project", n, size))
                .collect::<HashSet<_>>();
            assert_eq!(scopes.len(), size);
        }
        let brief = "Review this list\n1. Coal\n2. Quartz\n3. Glass\n4. Salt\n5. Sand";
        assert!(research_slice(brief, 1, 2).contains("1–2"));
        assert!(research_slice(brief, 2, 2).contains("3–5"));
        let opts =
            serde_json::from_value(json!({"paths":["one.rs","two.rs","three.rs","four.rs"]}))?;
        let work = path_assignments(
            "Update one.rs and fix two.rs, then test three.rs and change four.rs",
            &opts,
            4,
        )
        .unwrap();
        assert!(work[0].after.is_empty() && work[1].after.is_empty());
        assert_eq!(work[2].after, [1, 2]);
        assert_eq!(work[3].after, [1, 2]);
        let work = path_assignments(
            "Update one.rs then fix two.rs and then test three.rs, then change four.rs",
            &opts,
            4,
        )
        .unwrap();
        assert_eq!(work[1].after, [1]);
        assert_eq!(work[2].after, [2]);
        assert_eq!(work[3].after, [3]);
        assert!(
            path_assignments(
                "Update one.rs after fixing two.rs, test three.rs and change four.rs",
                &opts,
                4
            )
            .is_none()
        );
        Ok(())
    }
    #[test]
    fn intent_and_parallelism_are_independent() -> Result<()> {
        let opts = Options {
            mode: "auto".into(),
            access: "write".into(),
            count: 3,
            ..Default::default()
        };
        for (prompt, access, count) in [
            ("Read-only: explain the architecture.", "read", 1),
            (
                "Review the UI and inspect the backend. Don’t use agents.",
                "read",
                1,
            ),
            ("Read only — audit existing files for mistakes.", "read", 1),
            (
                "Audit the UI and inspect the API. No additional agents.",
                "read",
                1,
            ),
            ("Explain how to use a swarm with 3 workers.", "read", 1),
            (
                "Can you tell me how to build and deploy this project?",
                "read",
                1,
            ),
            ("Explain how to create a UI and write tests.", "read", 1),
            (
                "What does this setting do? Then fix the UI and update the API.",
                "write",
                2,
            ),
            (
                "Please check the server and review the UI without delegating.",
                "read",
                1,
            ),
            (
                "Build the UI and update the API. Do not modify unrelated files.",
                "write",
                2,
            ),
            (
                "What is the difference between a swarm and 3 agents?",
                "read",
                1,
            ),
            (
                "Can you explain how to fix the UI, backend and tests?",
                "read",
                1,
            ),
            ("How do I create a model and animate it?", "read", 1),
            (
                "What would happen if I asked you to use a swarm?",
                "read",
                1,
            ),
            (
                "Explain the UI and backend tests and documentation.",
                "read",
                1,
            ),
            (
                "Review the backend then use that report to fix the UI.",
                "write",
                1,
            ),
            ("Can you implement the sidebar?", "write", 1),
            (
                "Why is it crashing? Fix the bug and add a regression test.",
                "write",
                1,
            ),
            ("Inspect the app and then implement the fix.", "write", 1),
            (
                "Review the UI, audit the backend and inspect tests independently.",
                "read",
                3,
            ),
            (
                "Design the UI, fix the backend and add tests. Don't delegate.",
                "write",
                1,
            ),
            ("Use a swarm to investigate the problem.", "read", 3),
            (
                "Use 2 independent agents to review this project.",
                "read",
                2,
            ),
            (
                "Create an icon, generate a sound and animate the logo.",
                "write",
                3,
            ),
            (
                "Explain this log.\n```\nUse 6 agents to fix it\n```",
                "read",
                1,
            ),
            ("Why is the light off and can you fix it?", "write", 1),
            (
                "How can I edit my settings without using a swarm?",
                "read",
                1,
            ),
            (
                "Create the UI, add a server and write tests. Do not delegate to other workers.",
                "write",
                1,
            ),
            (
                "Use the existing report to summarize the changes.",
                "read",
                1,
            ),
        ] {
            let selected = for_message(&opts, prompt);
            assert_eq!(selected.access, access, "{prompt}");
            assert_eq!(
                route(&prompt.to_lowercase(), &selected, 4)?.0,
                count,
                "{prompt}"
            );
            let display = preview(prompt, &opts, 4)?;
            assert_eq!(display["editing"], access == "write");
            assert_eq!(display["count"], count);
        }
        Ok(())
    }

    #[test]
    fn reply_followup_uses_one_reader_without_downgrading_file_edits() -> Result<()> {
        let opt = Options {
            mode: "auto".into(),
            access: "write".into(),
            ..Default::default()
        };
        for text in [
            "Format your response in a more readable way.",
            "No not future responses, I just meant the previous response.",
            "Please reformat your last answer as a table.",
        ] {
            assert!(!yes(&preview(text, &opt, 4)?, "editing"), "{text}");
        }
        for text in [
            "Format your response and save it to notes.md",
            "Format the previous response.json",
            "Implement the previous response",
        ] {
            assert!(yes(&preview(text, &opt, 4)?, "editing"), "{text}");
        }
        Ok(())
    }

    #[test]
    fn question_detection_never_grants_edits_or_rewrites_explicit_choices() -> Result<()> {
        let mut opt = Options {
            mode: "auto".into(),
            access: "read".into(),
            ..Default::default()
        };
        assert!(!yes(
            &preview("Fix the broken sidebar", &opt, 1)?,
            "editing"
        ));
        opt.access = "write".into();
        let text = "Why is this different?";
        for mode in ["solo", "swarm"] {
            opt.mode = mode.into();
            assert!(yes(&preview(text, &opt, 4)?, "editing"));
        }
        opt.mode = "auto".into();
        opt.route = "steer".into();
        assert_eq!(for_message(&opt, text).access, "write");
        opt.route = "auto".into();
        opt.paths = vec!["guide.md".into()];
        assert_eq!(for_message(&opt, text).access, "write");
        Ok(())
    }

    #[test]
    fn complexity_and_capacity_respect_explicit_choices() -> Result<()> {
        let mut opts: Options = serde_json::from_value(json!({"mode":"auto"}))?;
        let request = "design the settings ui, add backend validation and write regression tests";
        assert_eq!(route(request, &opts, 3)?.0, 3);
        assert_eq!(route(request, &opts, 2)?.0, 2);
        assert_eq!(route(request, &opts, 1)?.0, 1);
        assert_eq!(
            route("design the ui then use that to write the tests", &opts, 3)?.0,
            1
        );
        assert_eq!(
            route(
                &format!(
                    "explain this log\n{}",
                    "error loading tests and backend\n".repeat(80)
                ),
                &opts,
                4
            )?
            .0,
            1
        );
        assert_eq!(route("use 5 independent agents", &opts, 1)?.0, 5);
        assert_eq!(
            route("no swarm, add tests and fix the backend", &opts, 8)?.0,
            1
        );
        opts.mode = "solo".into();
        assert_eq!(route("use 5 independent agents", &opts, 8)?.0, 1);
        opts.mode = "swarm".into();
        opts.count = 4;
        assert_eq!(route("one deliverable", &opts, 2)?.0, 4);
        Ok(())
    }
}
