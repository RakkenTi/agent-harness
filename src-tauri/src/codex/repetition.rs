//! Post-completion signal for one CLI invocation. No tool dispatch or file reads.
use super::*;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{HashSet, VecDeque};
use std::sync::LazyLock;

const OPERATIONS: usize = 32;
const EVENTS: usize = 4096;
type Fingerprint = [u8; 32];

struct Failure {
    operation: Fingerprint,
    signature: Fingerprint,
    event: Fingerprint,
}

#[derive(Default)]
pub(super) struct Repetition {
    prior: VecDeque<Failure>,
    seen: HashSet<Fingerprint>,
    order: VecDeque<Fingerprint>,
}

// A read between two failures is not a repair. This narrow classification is
// used only for forgetting history, never to authorize command execution.
pub(super) fn diagnostic(command: &str) -> bool {
    let command = command.trim().to_ascii_lowercase();
    let mut body = command.as_str();
    for option in [" -command ", " -c ", " -lc "] {
        if let Some((prefix, rest)) = command.split_once(option) {
            let shell = prefix
                .trim_end_matches(" -noprofile")
                .trim_end_matches(" -nologo")
                .trim_matches('"')
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("");
            if matches!(
                shell,
                "pwsh" | "powershell" | "pwsh.exe" | "powershell.exe" | "bash" | "sh"
            ) {
                body = rest.trim().trim_matches(['"', '\'']);
                break;
            }
        }
    }
    if body.contains([
        ';', '&', '>', '<', '\n', '\r', '$', '(', ')', '{', '}', '\u{60}',
    ]) {
        return false;
    }
    body.split('|').all(|part| {
        let mut words = part.split_whitespace();
        match words.next() {
            Some(
                "get-content" | "get-command" | "test-path" | "get-childitem" | "get-item"
                | "get-location" | "get-filehash" | "select-object" | "select-string"
                | "resolve-path" | "measure-object" | "cat" | "head" | "tail" | "pwd" | "ls"
                | "grep" | "wc" | "stat" | "which",
            ) => true,
            Some("rg" | "rg.exe") => !part.contains("--pre") && !part.contains("--hostname-bin"),
            Some("git" | "git.exe") => {
                matches!(
                    words.next(),
                    Some(
                        "status" | "ls-files" | "diff" | "log" | "show" | "rev-parse" | "--version"
                    )
                ) && ![
                    "--output",
                    "--ext-diff",
                    "--textconv",
                    "--exec",
                    "--open-files-in-pager",
                    "--paginate",
                ]
                .iter()
                .any(|flag| part.contains(flag))
            }
            _ => false,
        }
    })
}

pub(super) fn excerpt(value: &str) -> String {
    if value.chars().nth(1600).is_none() {
        return value.to_owned();
    }
    let head = &value[..value.char_indices().nth(500).unwrap().0];
    let tail = &value[value.char_indices().rev().nth(1049).unwrap().0..];
    let middle = &value[head.len()..value.len() - tail.len()];
    // A long renderer shutdown or cleanup log can bury the actionable
    // diagnostic. Keep one bounded excerpt of the already-redacted text.
    if let Some(line) = recent(middle).lines().rev().find(|line| {
        let lower = line.to_ascii_lowercase();
        !WARNING.is_match(&lower)
            && (DENIALS.iter().any(|s| lower.contains(s))
                || ERRORS.iter().any(|(s, _)| lower.contains(s)))
    }) {
        let cause: String = line.trim().chars().take(450).collect();
        let end = &tail[tail.char_indices().nth(500).unwrap().0..];
        return format!("{head}\n… [diagnostic] …\n{cause}\n… [tail] …\n{end}");
    }
    format!("{head}\n… [middle omitted] …\n{tail}")
}

fn recent(value: &str) -> &str {
    &value[value.ceil_char_boundary(value.len().saturating_sub(64 * 1024))..]
}

const DENIED: &str = "Tool access denied. Check the assigned folder, temporary directory and tool permissions. Inspect retained files before retrying.";
const DENIALS: &[&str] = &[
    "permissionerror:",
    "unauthorizedaccessexception",
    "access is denied",
    "permission denied",
    "sandbox denied",
];
const ERRORS: &[(&str, &str)] = &[
    ("modulenotfounderror:", "Missing Python module"),
    ("filenotfounderror:", "Missing input or executable"),
    ("no such file or directory", "Missing input or executable"),
    ("commandnotfoundexception", "Tool unavailable"),
    ("is not recognized as", "Tool unavailable"),
    ("unrecognized option", "Unsupported tool option"),
    ("unknown option", "Unsupported tool option"),
    ("attributeerror:", "Unsupported API"),
    ("syntaxerror:", "Script syntax error"),
    ("no gpu context", "GPU context unavailable"),
    ("gpu is not initialized", "GPU context unavailable"),
    ("gpu module is not available", "GPU context unavailable"),
    (
        "invalid data found when processing input",
        "Invalid media input",
    ),
    ("unknown encoder", "Unsupported encoder"),
    ("no space left on device", "Insufficient scratch space"),
    (
        "there is not enough space on the disk",
        "Insufficient scratch space",
    ),
];
const TRANSIENT: &[&str] = &[
    "timed out",
    "timeout",
    "try again",
    "temporarily",
    "connection reset",
    "connection refused",
    "network is unreachable",
    "service unavailable",
    "too many requests",
    "rate limit",
    "resource busy",
    "cancelled",
    "canceled",
    "interrupted",
    "keyboardinterrupt",
    "user abort",
    "operation aborted",
    "broken pipe",
    "sharing violation",
    "being used by another process",
    "retry later",
];

// Keep identifiers, quoted arguments, paths, line numbers and versions intact.
// Remove terminal colour and labelled timing noise only, never blanket digits.
static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap());
static WARNING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b[a-z]*warnings?\b|\bwarn\b").unwrap());
static TIMING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?x)(?:^|[\s,;|]+)[\[(]?\s*(?:(?:elapsed(?:\s+time)?|time|duration|took|in)\s*[:=]?\s*[0-9]+(?:[.,][0-9]+)?\s*(?:ms|s|sec|secs|seconds|milliseconds)|(?:at\s+)?[0-9]{2}:[0-9]{2}:[0-9]{2}(?:[.,][0-9]+)?)\s*[\])]?\s*$"
).unwrap()
});

enum Signal {
    Denied,
    Failure(&'static str, Fingerprint),
}

fn classify(output: &str) -> Option<Signal> {
    let tail = COLOR.replace_all(recent(output), "").to_ascii_lowercase();
    let mut result = None;
    for line in tail.lines().rev().map(str::trim) {
        if line.is_empty() || WARNING.is_match(line) {
            continue;
        }
        if TRANSIENT.iter().any(|v| line.contains(v)) {
            return None;
        }
        if DENIALS.iter().any(|v| line.contains(v)) {
            result = Some(Signal::Denied);
        }
        if result.is_some() {
            continue;
        }
        if let Some(&(pattern, category)) = ERRORS.iter().find(|(p, _)| line.contains(p)) {
            let (before, after) = line.split_once(pattern)?;
            // POSIX tools put a missing path before the diagnostic.
            let cause = if matches!(
                pattern,
                "no such file or directory" | "is not recognized as" | "no space left on device"
            ) {
                before
                    .trim()
                    .trim_end_matches(':')
                    .rsplit_once(": ")
                    .map_or(line, |(_, file)| file)
            } else {
                after.trim()
            };
            let cause = TIMING.replace(cause, "");
            result = Some(Signal::Failure(
                category,
                Sha256::digest(cause.trim()).into(),
            ));
        }
    }
    result
}

// Expose the same constrained interpretation to accounting. Keep the
// cause fingerprint in memory only, never in an attempt or diagnostic.
pub(super) fn failure_cause(item: &Value) -> Option<(&'static str, [u8; 32])> {
    let exit = item["exit_code"].as_i64()?;
    if matches!(exit, 0 | 124 | 130 | 137 | 143 | -1073741510 | 3221225786)
        || matches!(
            s(item, "status"),
            "cancelled" | "canceled" | "aborted" | "interrupted" | "timed_out" | "denied"
        )
    {
        return None;
    }
    match classify(s(item, "aggregated_output"))? {
        Signal::Failure(label, cause) => Some((label, cause)),
        Signal::Denied => None,
    }
}

impl Repetition {
    // Rotation keeps duplicate delivery harmless even in long sessions.
    fn duplicate(&mut self, event: Fingerprint) -> bool {
        if self.seen.contains(&event) {
            return true;
        }
        if self.order.len() == EVENTS {
            self.seen.remove(&self.order.pop_front().unwrap());
        }
        self.seen.insert(event);
        self.order.push_back(event);
        false
    }
    pub(super) fn observe(&mut self, item: &Value) -> Option<&'static str> {
        match s(item, "type") {
            "reasoning" | "agent_message" | "todo_list" | "web_search" => return None,
            _ => (),
        }
        let id = s(item, "id");
        let event: Fingerprint = Sha256::digest(id.as_bytes()).into();
        if !id.is_empty() && self.duplicate(event) {
            return None;
        }
        if item["type"] != "command_execution" {
            // A file change or opaque tool call may have repaired any input.
            self.prior.clear();
            return None;
        }
        let command = s(item, "command").trim();
        if command.is_empty() {
            return None;
        }
        let operation: Fingerprint = Sha256::digest(
            serde_json::to_vec(&(command, &item["cwd"], &item["workdir"], &item["tool"])).ok()?,
        )
        .into();
        let prior = self.prior.iter().position(|f| f.operation == operation);
        if let Some(i) = prior
            && self.prior[i].event == event
            && !id.is_empty()
        {
            return None;
        }
        let previous = prior.and_then(|i| self.prior.remove(i));
        if matches!(
            s(item, "status"),
            "cancelled" | "canceled" | "aborted" | "interrupted" | "timed_out"
        ) {
            return None;
        }
        if item["status"] == "denied" {
            return Some(DENIED);
        }
        let exit = item["exit_code"].as_i64()?;
        if exit == 0 {
            if !diagnostic(command) {
                self.prior.clear();
            }
            return None;
        }
        if matches!(exit, 124 | 130 | 137 | 143 | -1073741510 | 3221225786) {
            return None;
        }
        let signal = classify(s(item, "aggregated_output"))?;
        let Signal::Failure(category, cause) = signal else {
            return Some(DENIED);
        };
        if id.is_empty() {
            return None;
        }
        // Only compare metadata actually supplied by this invocation. No
        // probing the environment or trying to resolve caller-controlled paths.
        let signature = Sha256::digest(
            serde_json::to_vec(&(
                exit,
                category,
                cause,
                &item["tool_version"],
                &item["input_digest"],
                &item["environment_digest"],
            ))
            .ok()?,
        )
        .into();
        if previous.is_some_and(|f| f.signature == signature) {
            return Some(category);
        }
        if self.prior.len() == OPERATIONS {
            self.prior.pop_front();
        }
        self.prior.push_back(Failure {
            operation,
            signature,
            event,
        });
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn operation(id: usize, command: &str, output: &str) -> Value {
        json!({"id":format!("event-{id}"),"type":"command_execution","command":command,
            "status":"failed","exit_code":1,"aggregated_output":output})
    }
    #[test]
    fn long_cleanup_does_not_bury_actionable_failures() {
        let mut guard = Repetition::default();
        let log = format!(
            "render\n{}SyntaxError: missing token\n{}exit",
            "🌱\n".repeat(600),
            "cleanup\n".repeat(2000)
        );
        let detail = excerpt(&log);
        assert!(detail.starts_with("render") && detail.ends_with("exit"));
        assert!(detail.contains("SyntaxError: missing token"));
        assert!(detail.chars().count() <= 1600);
        assert_eq!(guard.observe(&operation(1, "render", &log)), None);
        assert_eq!(
            guard.observe(&operation(2, "render", &log)),
            Some("Script syntax error")
        );
        let transient = format!("{log}\nCancelled");
        for id in 3..=4 {
            assert_eq!(guard.observe(&operation(id, "render", &transient)), None);
        }
        let denied = format!("Permission denied\n{}", "cleanup\n".repeat(2000));
        assert_eq!(
            guard.observe(&operation(5, "render", &denied)),
            Some(DENIED)
        );
        assert!(excerpt(&"é".repeat(1601)).chars().count() <= 1600);
    }
    #[test]
    fn alternating_commands_and_observation_only_reads_preserve_each_operation() {
        let mut guard = Repetition::default();
        let output = "AttributeError: missing texture";
        assert_eq!(guard.observe(&operation(1, "run a", output)), None);
        assert_eq!(guard.observe(&operation(2, "run b", output)), None);
        let reads = [
            "pwsh.exe -NoProfile -Command \"Get-Content file | Select-Object -First 10\"",
            "rg -n missing src",
            "git status --short",
            "git diff --stat",
            "git ls-files",
            "/bin/bash -lc 'cat a.py'",
            "Select-String -Path a.py -Pattern missing",
        ];
        for (i, cmd) in reads.iter().enumerate() {
            assert!(diagnostic(cmd), "{cmd}");
            let mut read = operation(i + 3, cmd, "");
            read["exit_code"] = json!(0);
            assert_eq!(guard.observe(&read), None);
        }
        assert_eq!(guard.observe(&operation(20, "rg pattern", "")), None);
        assert_eq!(
            guard.observe(&operation(21, "run a", output)),
            Some("Unsupported API")
        );
        assert_eq!(
            guard.observe(&operation(22, "run b", output)),
            Some("Unsupported API")
        );
        for cmd in [
            "rg --pre generator x",
            "git diff --output=x",
            "git restore file",
            "cat file | tee out",
            "git -c alias.status=repair status",
        ] {
            assert!(!diagnostic(cmd), "{cmd}");
        }
    }
    #[test]
    fn redundant_timing_and_colour_change_but_relevant_arguments_and_causes_do_not() {
        let mut guard = Repetition::default();
        let run = |id, msg: &str| operation(id, "export clip", msg);
        assert_eq!(
            guard.observe(&run(1, "[01:30] Unknown encoder codec1 (elapsed 1.2 s)")),
            None
        );
        assert_eq!(
            guard.observe(&run(2, "[01:31] Unknown encoder codec2 (elapsed 7.3 s)")),
            None
        );
        assert_eq!(
            guard.observe(&run(
                3,
                "\x1b[31mUnknown encoder codec2\x1b[0m [time=137ms]\nFrame 25"
            )),
            Some("Unsupported encoder")
        );
        assert_eq!(
            guard.observe(&run(4, "renderer: mesh1: No such file or directory")),
            None
        );
        assert_eq!(
            guard.observe(&run(5, "renderer: mesh2: No such file or directory")),
            None
        );
        assert_eq!(
            guard.observe(&run(6, "renderer: mesh2: No such file or directory")),
            Some("Missing input or executable")
        );
        for field in ["input_digest", "environment_digest", "tool_version", "cwd"] {
            let mut guard = Repetition::default();
            let test = |id, version| {
                let mut row = run(id, "SyntaxError: expected token");
                row[field] = json!(version);
                row
            };
            assert_eq!(guard.observe(&test(1, "first")), None);
            assert_eq!(guard.observe(&test(2, "second")), None);
            assert_eq!(
                guard.observe(&test(3, "second")),
                Some("Script syntax error")
            );
        }
    }
    #[test]
    fn warnings_transients_and_cancellations_never_imply_a_deterministic_defect() {
        let mut guard = Repetition::default();
        for (i, msg) in [
            "Warning: Permission denied",
            "[WARN] No such file or directory",
            "RuntimeWarning: AttributeError: fallback",
            "Unknown option --fake\nCancelled by user",
            "KeyboardInterrupt\nPermission denied",
            "Connection refused\nAttributeError: fallback",
            "Sharing violation: Access is denied",
            "No GPU context\nService unavailable",
        ]
        .iter()
        .enumerate()
        {
            for j in 0..2 {
                assert_eq!(
                    guard.observe(&operation(i * 2 + j, "render", msg)),
                    None,
                    "{msg}"
                );
            }
        }
        for (i, state) in [
            "cancelled",
            "canceled",
            "interrupted",
            "aborted",
            "timed_out",
        ]
        .iter()
        .enumerate()
        {
            let mut item = operation(20 + i, "render", "Permission denied");
            item["status"] = json!(state);
            assert_eq!(guard.observe(&item), None);
        }
        let mut killed = operation(30, "render", "Permission denied");
        killed["exit_code"] = json!(130);
        assert_eq!(guard.observe(&killed), None);
        let denied = operation(31, "render", "Permission denied: private-file");
        assert_eq!(guard.observe(&denied), Some(DENIED));
        assert!(!DENIED.contains("private-file"));
        for i in 32..34 {
            let item = operation(
                i,
                "render",
                "Warning: Permission denied\nSyntaxError: invalid token",
            );
            assert_eq!(
                guard.observe(&item),
                (i == 33).then_some("Script syntax error")
            );
        }
    }
    #[test]
    fn successful_repairs_clear_history_and_duplicate_detection_keeps_rotating() {
        let mut guard = Repetition::default();
        let fail = |id| operation(id, "render", "No GPU context");
        assert_eq!(guard.observe(&fail(1)), None);
        let mut repair = operation(2, "Set-Content scene data", "");
        repair["exit_code"] = json!(0);
        assert_eq!(guard.observe(&repair), None);
        assert_eq!(guard.observe(&fail(3)), None);
        for i in 4..EVENTS + 10 {
            assert_eq!(
                guard.observe(&operation(i, &format!("export {i}"), "No GPU context")),
                None
            );
        }
        assert_eq!(guard.prior.len(), OPERATIONS);
        assert_eq!(guard.seen.len(), EVENTS);
        assert_eq!(guard.order.len(), EVENTS);
        let event = fail(EVENTS + 11);
        assert_eq!(guard.observe(&event), None);
        assert_eq!(guard.observe(&event), None);
        assert_eq!(
            guard.observe(&fail(EVENTS + 12)),
            Some("GPU context unavailable")
        );
    }
    #[test]
    fn diagnostic_reads_do_not_hide_repeated_failures_or_the_last_error() {
        let mut guard = Repetition::default();
        let failed = |id: &str| json!({"id":id,"type":"command_execution","command":"python render.py","exit_code":1,"aggregated_output":"AttributeError: texture"});
        assert!(guard.observe(&failed("1")).is_none());
        let read = json!({"id":"2","type":"command_execution","exit_code":0,"command":"pwsh.exe -Command \"Get-Content render.py\""});
        assert!(guard.observe(&read).is_none());
        assert!(guard.observe(&failed("1")).is_none());
        assert_eq!(guard.observe(&failed("3")), Some("Unsupported API"));
        for cmd in [
            "Get-Content file ; Set-Content file",
            "Get-Item a > b",
            "Get-Content x | python",
            "Get-Command $(repair)",
        ] {
            assert!(!diagnostic(cmd));
        }
        let log = excerpt(&format!(
            "renderer {}\nAttributeError: texture",
            "frame 🌱\n".repeat(1000)
        ));
        assert!(
            log.starts_with("renderer")
                && log.ends_with("AttributeError: texture")
                && log.chars().count() <= 1600
        );
    }
    #[test]
    fn clocks_do_not_mask_unchanged_errors_but_changed_arguments_do() {
        let mut guard = Repetition::default();
        let failed = |id: &str, file: &str| json!({"id":id,"type":"command_execution","command":format!("ffmpeg -i {file}"),"exit_code":1,"aggregated_output":format!("{id} Unknown encoder hevc_bad\nTime {id}")});
        assert!(guard.observe(&failed("1", "A")).is_none());
        assert!(guard.observe(&failed("2", "B")).is_none());
        assert_eq!(
            guard.observe(&failed("3", "B")),
            Some("Unsupported encoder")
        );
    }
    #[test]
    fn unchanged_failures_stop_once_but_progress_resets() {
        let mut guard = Repetition::default();
        let failed = |id: &str| json!({"id":id,"type":"command_execution","command":"renderer build","exit_code":1,"aggregated_output":"AttributeError: no material"});
        assert_eq!(guard.observe(&failed("1")), None);
        assert_eq!(guard.observe(&failed("1")), None);
        assert_eq!(guard.observe(&json!({"type":"file_change"})), None);
        assert_eq!(guard.observe(&failed("2")), None);
        assert_eq!(guard.observe(&failed("3")), Some("Unsupported API"));
        let mut ok = failed("4");
        ok["exit_code"] = json!(0);
        assert_eq!(guard.observe(&ok), None);
        let mut blocked = failed("5");
        blocked["aggregated_output"] = json!("PermissionError: operation failed");
        assert!(guard.observe(&blocked).unwrap().contains("denied"));
        blocked["aggregated_output"] = json!("timed out");
        for _ in 0..3 {
            assert!(guard.observe(&blocked).is_none());
        }
    }
}
