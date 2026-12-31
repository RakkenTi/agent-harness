//! Bounded, per-attempt tool measurements. No arguments, output or paths
//! are copied into usage receipts. CLI item IDs are local to this invocation.
use super::*;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::sync::LazyLock;

// Keep the union of intervals, since tool calls can overlap and finish in any
// order. At most one span per measured tool call survives (4096 per invocation).
#[derive(Default)]
struct Intervals {
    spans: Vec<(i64, i64)>,
    ms: i64,
}
impl Intervals {
    fn include(&mut self, mut start: i64, mut end: i64) {
        let first = self.spans.partition_point(|&(_, to)| to < start);
        let after = self.spans.partition_point(|&(from, _)| from <= end);
        for (from, to) in self.spans.drain(first..after) {
            start = start.min(from);
            end = end.max(to);
            self.ms -= to - from;
        }
        self.spans.insert(first, (start, end));
        self.ms += end - start;
    }
}

// Only count explicit, single wait operations. A command that happens to
// mention sleep in an argument or chains productive work is not a wait.
fn wait_command(cmd: &str) -> bool {
    static WAIT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r#"(?i)^(?:(?:"[^"]+[\\/](?:pwsh|powershell)\.exe"|(?:pwsh|powershell)(?:\.exe)?|(?:/bin/)?(?:ba)?sh)(?: -noprofile)? -(?:c|command|lc) ["']?)?(?:(?:start-sleep|sleep) (?:-(?:seconds|milliseconds|s|m) )?\d+(?:\.\d+)?[smh]?|wait-process -id \d+)["']?$"#
    ).unwrap()
    });
    WAIT.is_match(cmd.trim())
}

// Category also matches operands like "rg blender". Only accept an explicit
// invocation for timing reports, and ignore compound shell commands.
fn blender_invocation(cmd: &str) -> bool {
    static BLENDER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r#"(?i)^(?:(?:"[^"]+[\\/](?:pwsh|powershell)\.exe"|(?:pwsh|powershell)(?:\.exe)?)"#,
            r#"(?: -noprofile)? -(?:c|command) ["']?)?(?:& )?["']?"#,
            r#"(?:[a-z]:[\\/][^"';|&\r\n]*[\\/])?blender(?:\.exe)?["']?\s+[^;|&\r\n]+$"#
        ))
        .unwrap()
    });
    BLENDER.is_match(cmd.trim())
}

// Report only paired Blender save/timing records. Never infer frame times
// from command duration, CPU use, a frame filename or a progress message.
fn frame_times(output: &str, elapsed: i64) -> Option<(u32, i64)> {
    static TIME: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"^Time: (?:(\d{1,3}):)?(\d{2}):([0-5]\d)\.(\d{2}) \(Saving: (?:\d{1,3}:)?\d{2}:[0-5]\d\.\d{2}\)$"
    ).unwrap()
    });
    if output.len() > 262144 {
        return None;
    }
    let (mut saved, mut frames, mut ms) = (false, 0, 0);
    for line in output.lines().map(str::trim) {
        if saved && let Some(c) = TIME.captures(line) {
            let hours = match c.get(1) {
                Some(h) => h.as_str().parse::<i64>().ok()?,
                None => 0,
            };
            let minutes = c[2].parse::<i64>().ok()?;
            let seconds = c[3].parse::<i64>().ok()?;
            ms += ((hours * 60 + minutes) * 60 + seconds) * 1000 + c[4].parse::<i64>().ok()? * 10;
            frames += 1;
            if ms > elapsed {
                return None;
            }
        }
        saved = line.starts_with("Saved: '") && line.ends_with('\'') && line.len() > 9;
    }
    (frames > 0 && ms > 0).then_some((frames, ms))
}

#[derive(Default)]
pub(super) struct Tools {
    pending: HashMap<String, i64>,
    seen: HashSet<String>,
    previous: HashMap<String, (bool, Option<i64>)>,
    failures: HashMap<String, (&'static str, [u8; 32])>,
    counters: std::collections::BTreeMap<&'static str, [i64; 4]>,
    tail: std::collections::VecDeque<Value>,
    busy: Intervals,
    waiting: Intervals,
    timed: usize,
    reported_frames: u32,
    reported_ms: i64,
    reads: HashSet<u64>,
    read_bytes: usize,
    duplicate_reads: usize,
    duplicate_bytes: usize,
}

fn category(command: &str) -> &'static str {
    let lower = command.to_ascii_lowercase();
    let mut words = lower.split(|c: char| !c.is_alphanumeric() && c != '-');
    for candidate in [
        "blender",
        "ffprobe",
        "ffmpeg",
        "godot",
        "cargo",
        "git",
        "python",
        "node",
        "rg",
        "get-content",
    ] {
        if words.clone().any(|w| w == candidate) {
            return candidate;
        }
    }
    if words.any(|w| w == "pwsh" || w == "powershell") {
        "PowerShell"
    } else {
        "Other"
    }
}

impl Tools {
    pub(super) fn event(&mut self, item: &Value, done: bool, at: i64) -> Option<Value> {
        let kind = s(item, "type");
        let auxiliary = match kind {
            "mcp_tool_call" => Some("MCP"),
            "dynamic_tool_call" => Some("Dynamic tool"),
            "file_change" | "command_execution" => None,
            _ => return None,
        };
        let id = s(item, "id");
        let key = format!("{kind}:{id}");
        if done && kind != "command_execution" && !self.seen.contains(&key) {
            self.previous.clear();
            self.failures.clear();
            self.reads.clear();
        }
        if kind == "file_change"
            || id.is_empty()
            || self.seen.contains(&key)
            || self.seen.len() >= 4096
        {
            return None;
        }
        if !done {
            if self.pending.len() < 256 {
                self.pending.entry(key).or_insert(at);
            }
            return None;
        }
        self.seen.insert(key.clone());
        let start = self
            .pending
            .remove(&key)
            .filter(|start| *start >= 0 && *start <= at);
        let elapsed = start.map(|start| at - start);
        // MCP and dynamic receipts are opaque. Preserve only measured time,
        // an invocation-local handle, the call kind and explicit status.
        let cmd = if auxiliary.is_none() {
            s(item, "command")
        } else {
            ""
        };
        let tool = auxiliary.unwrap_or_else(|| category(cmd));
        let exit = item["exit_code"].as_i64().filter(|_| auxiliary.is_none());
        let failed = item["status"] == "failed"
            || exit.is_some_and(|v| v != 0)
            || (auxiliary.is_some()
                && (item["success"] == false
                    || item["result"]["isError"] == true
                    || item["result"]["is_error"] == true
                    || !item["error"].is_null()));
        let outcome_known = failed
            || exit.is_some()
            || item["status"] == "completed"
            || (auxiliary.is_some() && item["success"] == true);
        // A repeated command and a repeated deterministic cause are distinct.
        // A successful opaque mutation may have repaired any of the inputs.
        let output = s(item, "aggregated_output");
        let mut read = None;
        let cause = (failed && auxiliary.is_none())
            .then(|| repetition::failure_cause(item))
            .flatten();
        let mut repeated_failure = false;
        let repeated = if cmd.trim().is_empty() || !outcome_known {
            false
        } else {
            let identity = hash(
                serde_json::to_vec(&(
                    cmd.trim(),
                    &item["cwd"],
                    &item["workdir"],
                    &item["tool"],
                    &item["tool_version"],
                    &item["input_digest"],
                    &item["environment_digest"],
                ))
                .ok()?,
            );
            if exit == Some(0)
                && !failed
                && (1..=262144).contains(&output.len())
                && repetition::diagnostic(cmd)
            {
                // Process-local equality only. No durable digest of a private
                // command or its output, and no key survives a restart.
                static TAGS: LazyLock<RandomState> = LazyLock::new(RandomState::new);
                let tag = TAGS.hash_one((&identity, output));
                self.read_bytes += output.len();
                if !self.reads.insert(tag) {
                    self.duplicate_reads += 1;
                    self.duplicate_bytes += output.len();
                }
                read = Some((format!("{tag:016x}"), output.len()));
            }
            if exit == Some(0) && !repetition::diagnostic(cmd) {
                self.failures.clear();
            }
            let old = self.failures.remove(&identity);
            let repeated =
                self.previous.insert(identity.clone(), (failed, exit)) == Some((failed, exit));
            if let Some(current) = cause {
                repeated_failure = repeated && old == Some(current);
                self.failures.insert(identity, current);
            }
            repeated
        };
        if let (Some(start), Some(elapsed)) = (start, elapsed) {
            self.timed += 1;
            self.busy.include(start, at);
            if wait_command(cmd) {
                self.waiting.include(start, at);
            }
            if tool == "blender"
                && !failed
                && exit == Some(0)
                && blender_invocation(cmd)
                && let Some((frames, ms)) = frame_times(output, elapsed)
            {
                self.reported_frames += frames;
                self.reported_ms += ms;
            }
        }
        let stats = self.counters.entry(tool).or_default();
        stats[0] += 1;
        stats[1] += failed as i64;
        stats[2] += repeated as i64;
        stats[3] += elapsed.unwrap_or(0);
        if self.tail.len() == 16 {
            self.tail.pop_front();
        }
        let mut record = json!({"key":&hash(key)[..16],"tool":tool,"ms":elapsed,"at":at,"failed":failed,"outcomeKnown":outcome_known,"repeated":repeated});
        if failed {
            record["repeatedFailure"] = json!(repeated_failure);
            if let Some((label, _)) = cause {
                record["failureCategory"] = json!(label);
            }
        }
        if let Some((tag, len)) = read {
            record["readTag"] = json!(tag);
            record["readBytes"] = json!(len);
        }
        self.tail.push_back(record);
        Some(
            json!({"groups":self.counters,"recent":self.tail,"truncated":self.seen.len()>=4096,
            "timing":{"timed":self.timed,"untimed":self.seen.len()-self.timed,
                "busyMs":self.busy.ms,"waitMs":self.waiting.ms,
                "reportedFrames":self.reported_frames,"reportedMs":self.reported_ms,
                "readBytes":self.read_bytes,"duplicateReads":self.duplicate_reads,"duplicateBytes":self.duplicate_bytes}}),
        )
    }
}
#[test]
fn typed_calls_share_the_measured_span_without_recording_their_payloads() {
    let mut tools = Tools::default();
    let mcp = json!({"type":"mcp_tool_call","id":"PRIVATE-id","server":"PRIVATE",
        "tool":"PRIVATE","arguments":{"cmd":"PRIVATE"},"result":{"isError":true,"content":"PRIVATE"}});
    let command =
        json!({"type":"command_execution","id":"PRIVATE-id","command":"rg PRIVATE","exit_code":0});
    let dynamic = json!({"type":"dynamic_tool_call","id":"dynamic","success":true,"command":"sleep 100",
        "result":{"text":"PRIVATE"}});
    assert!(tools.event(&mcp, false, 10).is_none());
    assert!(tools.event(&command, false, 30).is_none());
    assert!(tools.event(&dynamic, false, 50).is_none());
    let first = tools.event(&mcp, true, 110).unwrap();
    assert!(!first.to_string().contains("PRIVATE"));
    assert_eq!(first["groups"]["MCP"], json!([1, 1, 0, 100]));
    assert!(tools.event(&mcp, true, 111).is_none());
    tools.event(&command, true, 130).unwrap();
    let result = tools.event(&dynamic, true, 150).unwrap();
    assert_eq!(result["groups"]["Dynamic tool"], json!([1, 0, 0, 100]));
    assert_eq!(result["timing"]["timed"], 3);
    assert_eq!(result["timing"]["busyMs"], 140);
    assert_eq!(result["timing"]["waitMs"], 0);
    assert_eq!(result["recent"][2]["outcomeKnown"], true);
    assert!(!result.to_string().contains("PRIVATE"));
    let unknown = tools
        .event(&json!({"type":"mcp_tool_call","id":"late"}), true, 170)
        .unwrap();
    assert!(unknown["recent"][3]["ms"].is_null());
    assert_eq!(unknown["recent"][3]["outcomeKnown"], false);
    assert_eq!(unknown["timing"]["untimed"], 1);
}
#[test]
fn same_exit_is_not_the_same_failure_after_a_change_or_a_transient() {
    let mut tools = Tools::default();
    for (i, (cmd, output, exit, expected)) in [
        ("run", "SyntaxError: PRIVATE A", 1, false),
        ("run", "SyntaxError: PRIVATE B", 1, false),
        ("run", "SyntaxError: PRIVATE B", 1, true),
        ("repair", "", 0, false),
        ("run", "SyntaxError: PRIVATE B", 1, false),
        ("run", "SyntaxError: PRIVATE B\ncancelled", 1, false),
        ("run", "SyntaxError: PRIVATE B", 1, false),
        ("run", "SyntaxError: PRIVATE B", 130, false),
    ]
    .into_iter()
    .enumerate()
    {
        let item = json!({"type":"command_execution","id":i.to_string(),"exit_code":exit,"command":cmd,"aggregated_output":output});
        let data = tools.event(&item, true, i as i64).unwrap();
        let row = &data["recent"][i];
        assert_eq!(yes(row, "repeatedFailure"), expected);
        if expected {
            assert_eq!(row["failureCategory"], "Script syntax error");
        }
        assert!(!data.to_string().contains("PRIVATE"));
    }
}
#[test]
fn measure_concurrent_commands_and_explicit_waits_once() {
    let mut tools = Tools::default();
    let mut metrics = Value::Null;
    for (i, (cmd, start, end)) in [
        ("Start-Sleep -Seconds 3", 10, 3000),
        ("pwsh -Command \"Wait-Process -Id 7\"", 25, 2030),
        ("sleep 2; cargo test", 2500, 6000),
        ("rg 'sleep 3'", 6200, 7000),
        ("git status", 5900, 6500),
        ("sleep 2", 7000, 6900),
    ]
    .into_iter()
    .enumerate()
    {
        let item =
            json!({"type":"command_execution","command":cmd,"id":i.to_string(),"exit_code":0});
        tools.event(&item, false, start);
        metrics = tools.event(&item, true, end).unwrap();
    }
    assert_eq!(metrics["timing"]["busyMs"], 6990);
    assert_eq!(metrics["timing"]["waitMs"], 2990);
    assert_eq!(metrics["timing"]["timed"], 5);
    assert_eq!(metrics["timing"]["untimed"], 1);
    assert!(metrics["recent"][5]["ms"].is_null());
}

#[test]
fn measure_only_reported_frame_durations_for_successful_blender_commands() {
    let output = "Saved: 'PRIVATE.png'\r\nTime: 00:00.20 (Saving: 00:00.01)\r\nSaved: 'PRIVATE_2.png'\nTime: 00:00:00.10 (Saving: 00:00.00)";
    for (cmd, exit, end, frames) in [
        ("blender -b", 0, 501, 2),
        ("blender -b", 1, 501, 0),
        ("blender -b", 0, 200, 0),
        ("rg needle", 0, 501, 0),
        ("rg blender old.log", 0, 501, 0),
        ("blender -b; cat prior.log", 0, 501, 0),
        (
            r#"pwsh -Command "& 'C:\Program Files\Blender\blender.exe' -b -f 1""#,
            0,
            501,
            2,
        ),
    ] {
        let mut tools = Tools::default();
        let item = json!({"type":"command_execution","command":cmd,"id":"render","exit_code":exit,"aggregated_output":output});
        tools.event(&item, false, 1);
        let metrics = tools.event(&item, true, end).unwrap();
        assert_eq!(metrics["timing"]["reportedFrames"], frames);
        assert_eq!(metrics["timing"]["reportedMs"], frames * 150);
        assert!(!metrics.to_string().contains("PRIVATE"));
    }
    assert_eq!(frame_times("Time: 00:00.20 (Saving: 00:00.01)", 500), None);
}

#[test]
fn measure_read_equality_without_storing_arguments_or_output() {
    let mut tools = Tools::default();
    let read = |tools: &mut Tools, id, cmd: &str, text: &str| {
        let item = json!({"type":"command_execution","command":cmd,"id":format!("read-{id}"),"exit_code":0,"aggregated_output":text});
        let metrics = tools.event(&item, true, 10).unwrap();
        assert!(!metrics.to_string().contains("PRIVATE"));
        metrics
    };
    let cmd = "Get-Content PRIVATE.txt";
    let first = read(&mut tools, 1, cmd, "PRIVATE");
    read(&mut tools, 2, cmd, "PRIVATE2");
    let t = read(&mut tools, 3, cmd, "PRIVATE");
    assert_eq!(t["timing"]["duplicateBytes"], 7);
    assert_eq!(t["timing"]["readBytes"], 22);
    assert!(first["recent"][0]["readTag"].is_string());
    assert_eq!(t["recent"][0]["readTag"], t["recent"][2]["readTag"]);
    assert_ne!(t["recent"][0]["readTag"], t["recent"][1]["readTag"]);
    tools.event(&json!({"type":"file_change"}), true, 10);
    assert_eq!(
        read(&mut tools, 4, cmd, "PRIVATE")["timing"]["duplicateReads"],
        1
    );
    assert!(read(&mut tools, 5, "cargo test", "PRIVATE")["recent"][4]["readTag"].is_null());
}

#[test]
fn measure_repeats_only_in_unchanged_context_with_matching_outcome() {
    let mut tools = Tools::default();
    let run = |tools: &mut Tools, id, exit, extra: Value| {
        let mut item = json!({"id":format!("call-{id}"),"type":"command_execution",
            "command":"cargo test","exit_code":exit});
        item.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let data = tools.event(&item, true, id).unwrap();
        assert!(!data.to_string().contains("PRIVATE"));
        data["recent"].as_array().unwrap().last().unwrap()["repeated"]
            .as_bool()
            .unwrap()
    };
    assert!(!run(&mut tools, 1, 0, json!({})));
    assert!(!run(&mut tools, 2, 1, json!({})));
    assert!(run(&mut tools, 3, 1, json!({})));
    assert!(!run(&mut tools, 4, 2, json!({})));
    for (i, field) in [
        "cwd",
        "workdir",
        "tool_version",
        "input_digest",
        "environment_digest",
    ]
    .iter()
    .enumerate()
    {
        assert!(!run(
            &mut tools,
            5 + i as i64,
            1,
            json!({(*field):"PRIVATE"})
        ));
    }
    tools.event(&json!({"type":"file_change"}), true, 10);
    assert!(!run(&mut tools, 11, 1, json!({})));
}
#[test]
fn measure_tools_once_without_content() {
    let mut t = Tools::default();
    for (key, repeats) in [("a", 0), ("b", 1)] {
        let item = json!({"id":key,"command":"pwsh -c blender.exe --background PRIVATE_SCENE","type":"command_execution","exit_code":1});
        assert!(t.event(&item, false, 1).is_none());
        let metrics = t.event(&item, true, 11).unwrap();
        assert_eq!(metrics["groups"]["blender"][2], repeats);
        assert_eq!(metrics["recent"][0]["ms"], 10);
        assert!(!metrics.to_string().contains("PRIVATE_SCENE"));
        assert!(t.event(&item, true, 20).is_none());
    }
}
