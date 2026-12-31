//! Attribute a reported mode to this exact invocation. The latest selector
//! from a previous turn cannot attest to a resume, even on the same thread.
use super::*;

// The installed CLI omits the network field for its default read-only
// policy. Writable turns must attest to both exclusions we requested.
fn sandbox_name(policy: &Value) -> &str {
    let no_extra_roots = policy
        .get("writable_roots")
        .is_none_or(|roots| roots.as_array().is_some_and(Vec::is_empty));
    if !no_extra_roots {
        return "unverified";
    }
    match s(policy, "type") {
        "read-only" if policy.get("network_access").is_none_or(|v| v == false) => "read-only",
        "workspace-write"
            if policy["network_access"] == false
                && policy["exclude_tmpdir_env_var"] == true
                && policy["exclude_slash_tmp"] == true =>
        {
            "workspace-write"
        }
        _ => "unverified",
    }
}

#[derive(Default)]
struct ObservedTurn {
    count: u64,
    id: String,
    model: Option<String>,
    selector: Option<String>,
    sandbox: Option<String>,
    complete: bool,
    conflict: bool,
}

impl ObservedTurn {
    fn event(&mut self, row: &Value) {
        let payload = &row["payload"];
        let turn = s(payload, "turn_id");
        match (s(row, "type"), s(payload, "type")) {
            ("event_msg", "task_started") => {
                *self = Self {
                    count: self.count + 1,
                    id: turn.into(),
                    ..Self::default()
                };
            }
            ("turn_context", _) => {
                let model = s(payload, "model");
                let selection = s(payload, "effort");
                let sandbox = sandbox_name(&payload["sandbox_policy"]);
                self.conflict |= self.complete
                    || self.id != turn
                    || self.id.is_empty()
                    || self.model.as_deref().is_some_and(|old| old != model)
                    || self.selector.as_deref().is_some_and(|old| old != selection)
                    || self.sandbox.as_deref().is_some_and(|old| old != sandbox);
                self.model = Some(model.into());
                self.selector = Some(selection.into());
                self.sandbox = Some(sandbox.into());
            }
            ("event_msg", "task_complete") => {
                self.conflict |= self.id != turn || self.model.is_none();
                self.complete = true;
            }
            _ => {}
        }
    }
    fn finish(self, out: &mut Value) {
        out["startedTurns"] = json!(self.count);
        if uuid::Uuid::parse_str(&self.id).is_err() {
            return;
        }
        out["runtimeTurn"] = json!(self.id);
        // Counters from an interrupted turn can be reconciled without
        // certifying its result, granting continuation or reporting success.
        if !self.conflict {
            out["meter"] =
                json!({"model": self.model, "selector": self.selector, "sandbox": self.sandbox});
        }
        if !self.complete || self.conflict {
            return;
        }
        out["runtimeModel"] = json!(self.model);
        out["runtimeSelector"] = json!(self.selector);
        out["runtimeSandbox"] = json!(self.sandbox);
    }
}

// Only the known worker root may be resolved on the filesystem. Transcript
// paths are compared as text, never opened or used for network access.
pub(super) fn same_folder(actual: &str, expected: &Path) -> bool {
    let matches = |p: &Path| Path::new(&process::display(p)) == Path::new(actual);
    matches(expected) || expected.canonicalize().is_ok_and(|path| matches(&path))
}

pub(super) fn read(reader: impl BufRead, thread: &str, folder: Option<&Path>) -> Value {
    let mut root = None::<String>;
    let mut out = json!({});
    let mut current = ObservedTurn::default();
    let mut compacted = 0;
    for line in reader.lines().map_while(Result::ok) {
        if ![
            "\"session_meta\"",
            "\"turn_context\"",
            "\"task_started\"",
            "\"task_complete\"",
            "\"token_count\"",
            "\"compacted\"",
        ]
        .iter()
        .any(|name| line.contains(name))
        {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if row["type"] == "session_meta" {
            let meta = &row["payload"];
            let cwd = process::display(Path::new(s(meta, "cwd")));
            if root.is_some()
                || meta["id"] != thread
                || meta["source"] != "exec"
                || cwd.is_empty()
                || folder.is_some_and(|path| !same_folder(&cwd, path))
            {
                return json!({});
            }
            root = Some(cwd);
        }
        if row["type"] == "turn_context" {
            let cwd = process::display(Path::new(s(&row["payload"], "cwd")));
            if root.as_deref() != Some(cwd.as_str()) {
                return json!({});
            }
        }
        current.event(&row);
        if row["type"] == "compacted" {
            compacted += 1;
            out["context"] = Value::Null;
        }
        if row["type"] == "event_msg" && row["payload"]["type"] == "token_count" {
            let info = &row["payload"]["info"];
            if info.is_object() {
                if info["total_token_usage"].is_object() {
                    let sample = &info["total_token_usage"];
                    if usage::regressed(sample, &out["cumulative"]) {
                        out["usageStatus"] = json!("reset");
                    }
                    if n(sample, "total_tokens") >= n(&out["cumulative"], "total_tokens") {
                        out["cumulative"] = sample.clone();
                    }
                }
                out["context"] = info["last_token_usage"]["total_tokens"].clone();
                out["window"] = info["model_context_window"].clone();
            }
            let limits = &row["payload"]["rate_limits"];
            if limits.is_object() {
                out["limits"] =
                    json!({"primary":limits["primary"],"secondary":limits["secondary"]});
            }
        }
    }
    if root.is_none() {
        return json!({});
    }
    let complete = current.complete && !current.conflict;
    current.finish(&mut out);
    if out["meter"].is_object() {
        out["meter"]["folder"] = json!(hash(root.as_deref().unwrap_or_default()));
    }
    out["compactions"] = json!(compacted);
    if out["runtimeTurn"].is_string() {
        // Bind only the conversation boundary and execution policy. Account
        // counters and their arrival order can change while the CLI is idle.
        out["resumeVersion"] = json!(hash(
            json!([
                thread,
                root,
                out["startedTurns"],
                out["runtimeTurn"],
                complete,
                compacted,
                out["runtimeModel"],
                out["runtimeSandbox"],
                out["runtimeSelector"]
            ])
            .to_string()
        ));
    }
    out
}

pub(super) fn require(data: &Value, before: &Value, selector: &str, writable: bool) -> Result<()> {
    let starts = n(data, "startedTurns");
    let fresh = if before.is_null() {
        starts == 1
    } else {
        before["runtimeTurn"].is_string()
            && data["runtimeTurn"] != before["runtimeTurn"]
            && n(before, "startedTurns").checked_add(1) == Some(starts)
    };
    let expected = if writable {
        "workspace-write"
    } else {
        "read-only"
    };
    ensure!(
        fresh,
        "Expected one new turn on this Codex thread. Inspect the retained work and restart from the latest checkpoint."
    );
    let exact = data["runtimeTurn"].is_string()
        && data["runtimeModel"] == MODEL
        && data["runtimeSelector"] == selector;
    if selector == "persistent" {
        ensure!(
            exact,
            "Native Persistent Astra could not be confirmed for this turn. The work is retained. Check the runtime or explicitly choose Standard for this worker."
        );
    } else {
        ensure!(
            exact,
            "The selected Astra model and reasoning level could not be verified for this turn. The work is retained. Check runtime support."
        );
    }
    ensure!(
        data["runtimeSandbox"] == expected,
        "The CLI did not confirm the expected file and network restrictions for this worker. Inspect the retained work before retrying."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(turn: &str, selector: &str) -> [Value; 3] {
        [
            json!({"type":"event_msg","payload":{"turn_id":turn,"type":"task_started"}}),
            json!({"type":"turn_context","payload":{"cwd":ROOT,"turn_id":turn,"model":MODEL,"effort":selector,"sandbox_policy":{"type":"read-only"}}}),
            json!({"type":"event_msg","payload":{"turn_id":turn,"type":"task_complete"}}),
        ]
    }
    const ROOT: &str = r"C:\Lab\Creative";
    fn metadata() -> Value {
        json!({"type":"session_meta","payload":{"source":"exec","id":"fixture","cwd":ROOT}})
    }
    fn checked(meta: Value, items: &[Value], folder: &str) -> Value {
        let raw = std::iter::once(&meta)
            .chain(items.iter())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        read(raw.as_bytes(), "fixture", Some(Path::new(folder)))
    }
    fn scan(items: &[Value]) -> Value {
        checked(metadata(), items, ROOT)
    }
    #[test]
    fn configured_selector_receipts_require_exact_mode_and_model() -> Result<()> {
        for (_, requested) in crate::providers::astra_lanes() {
            let mut report = scan(&events(&id(), requested));
            require(&report, &Value::Null, requested, false)?;
            for (_, other) in crate::providers::astra_lanes().filter(|(_, s)| *s != requested) {
                assert!(require(&report, &Value::Null, other, false).is_err());
            }
            report["runtimeModel"] = json!("different");
            assert!(require(&report, &Value::Null, requested, false).is_err());
        }
        Ok(())
    }
    #[test]
    fn ultra_needs_an_exact_runtime_receipt() -> Result<()> {
        let supported = json!({"slug":MODEL,"supported_reasoning_levels":[{"effort":"ultra"}]});
        assert!(super::super::supports_ultra(&supported));
        assert!(!super::super::supports_ultra(&json!({"slug":MODEL,"supported_reasoning_levels":[{"effort":"max"}]})));
        assert_eq!(super::super::Execution::Standard("ultra".into()).selector()?,"ultra");
        require(&scan(&events(&id(),"ultra")),&Value::Null,"ultra",false)?;
        for alternate in ["max","persistent","medium",""] {
            assert!(require(&scan(&events(&id(),alternate)),&Value::Null,"ultra",false).is_err());
        }
        Ok(())
    }
    #[test]
    fn a_valid_selector_cannot_authorize_a_foreign_session_or_folder() {
        let rows = events(&id(), "persistent");
        for (key, value) in [("id", "other"), ("source", "other"), ("cwd", "")] {
            let mut meta = metadata();
            meta["payload"][key] = json!(value);
            assert!(
                require(
                    &checked(meta, &rows, ROOT),
                    &Value::Null,
                    "persistent",
                    false
                )
                .is_err()
            );
        }
        assert!(
            require(
                &checked(metadata(), &rows, r"C:\Lab\Other"),
                &Value::Null,
                "persistent",
                false
            )
            .is_err()
        );
        let mut wrong = rows;
        wrong[1]["payload"]["cwd"] = json!(r"C:\Lab\Other");
        assert!(require(&scan(&wrong), &Value::Null, "persistent", false).is_err());
    }
    #[test]
    fn old_or_contradictory_selection_cannot_confirm_a_new_turn() -> Result<()> {
        let first = events(&id(), "persistent");
        let before = scan(&first);
        require(&before, &Value::Null, "persistent", false)?;
        assert!(require(&before, &before, "persistent", false).is_err());
        let second = events(&id(), "persistent");
        let mut turns = first.to_vec();
        for step in &second[..2] {
            turns.push(step.clone());
            assert!(require(&scan(&turns), &before, "persistent", false).is_err());
        }
        turns.push(second[2].clone());
        let after = scan(&turns);
        require(&after, &before, "persistent", false)?;
        assert!(require(&after, &before, "medium", false).is_err());
        assert!(require(&after, &before, "persistent", true).is_err());
        let mut switched = second[1].clone();
        switched["payload"]["effort"] = json!("max");
        turns.insert(4, switched);
        assert!(require(&scan(&turns), &before, "persistent", false).is_err());
        Ok(())
    }
    #[test]
    fn a_new_turn_in_the_same_cli_thread_invalidates_an_older_resume() -> Result<()> {
        let mut log = events(&id(), "medium").to_vec();
        let before = scan(&log);
        require(&before, &Value::Null, "medium", false)?;
        // Account counters can arrive after process exit. They do not
        // constitute another conversation turn.
        log.push(json!({"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":6}}}}));
        assert_eq!(before["resumeVersion"], scan(&log)["resumeVersion"]);
        let mut changed = log.clone();
        changed.extend(events(&id(), "medium"));
        let also_valid = scan(&changed);
        require(&also_valid, &before, "medium", false)?;
        assert_ne!(before["resumeVersion"], also_valid["resumeVersion"]);
        let session = Continuation::recorded(
            &json!({"thread": id(), "resumeVersion":before["resumeVersion"]}),
        )
        .expect("verified boundary");
        assert!(session.matches(&before));
        assert!(!session.matches(&also_valid));
        assert!(Continuation::recorded(&json!({"thread":id()})).is_none());
        let mut compacted = log.clone();
        compacted.push(json!({"type":"compacted","payload":{}}));
        assert_ne!(before["resumeVersion"], scan(&compacted)["resumeVersion"]);
        let mut altered = log.clone();
        altered[1]["payload"]["sandbox_policy"]["type"] = json!("workspace-write");
        assert_ne!(before["resumeVersion"], scan(&altered)["resumeVersion"]);
        let mut incomplete = log.clone();
        incomplete.push(events(&id(), "medium")[0].clone());
        assert_ne!(before["resumeVersion"], scan(&incomplete)["resumeVersion"]);
        let mut other = metadata();
        other["payload"]["id"] = json!("another");
        let lines = std::iter::once(&other)
            .chain(log.iter())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(
            before["resumeVersion"],
            read(lines.as_bytes(), "another", Some(Path::new(ROOT)))["resumeVersion"]
        );
        Ok(())
    }
    #[test]
    fn selectors_need_identity_even_when_usage_is_missing() -> Result<()> {
        let events = events(&id(), "medium");
        let observed = scan(&events);
        require(&observed, &Value::Null, "medium", false)?;
        assert!(observed["context"].is_null() && observed["cumulative"].is_null());
        for (field, bad) in [
            ("model", json!("gpt-6.3-astra-other")),
            ("effort", json!("low")),
            ("turn_id", json!(id())),
            ("sandbox_policy", Value::Null),
        ] {
            let mut mismatch = events.clone();
            mismatch[1]["payload"][field] = bad;
            assert!(require(&scan(&mismatch), &Value::Null, "medium", false).is_err());
        }
        for absent in 0..3 {
            let mut missing = events.to_vec();
            missing.remove(absent);
            assert!(require(&scan(&missing), &Value::Null, "medium", false).is_err());
        }
        Ok(())
    }

    #[test]
    fn policy_evidence_must_exclude_extra_writes_and_network() -> Result<()> {
        let mut rows = events(&id(), "persistent");
        let write = json!({
            "type":"workspace-write",
            "network_access":false,
            "exclude_tmpdir_env_var":true,
            "exclude_slash_tmp":true
        });
        rows[1]["payload"]["sandbox_policy"] = write.clone();
        require(&scan(&rows), &Value::Null, "persistent", true)?;
        for (field, value) in [
            ("network_access", json!(true)),
            ("network_access", json!("false")),
            ("exclude_tmpdir_env_var", json!(false)),
            ("exclude_slash_tmp", Value::Null),
            ("writable_roots", json!(["another-project"])),
        ] {
            let mut bad = rows.clone();
            bad[1]["payload"]["sandbox_policy"][field] = value;
            assert!(
                require(&scan(&bad), &Value::Null, "persistent", true).is_err(),
                "Broader workspace privileges reported in {field}"
            );
            let mut mixed = rows.to_vec();
            mixed.insert(1, bad[1].clone());
            assert!(require(&scan(&mixed), &Value::Null, "persistent", true).is_err());
        }
        let mut read = events(&id(), "medium");
        for policy in [
            json!({"type":"read-only","network_access":true}),
            json!({"type":"read-only","writable_roots":["other"]}),
        ] {
            read[1]["payload"]["sandbox_policy"] = policy;
            assert!(require(&scan(&read), &Value::Null, "medium", false).is_err());
        }
        Ok(())
    }

    #[test]
    fn one_invocation_must_account_for_exactly_one_new_turn() -> Result<()> {
        let mut rows = events(&id(), "medium").to_vec();
        let first = scan(&rows);
        rows.extend(events(&id(), "medium"));
        let second = scan(&rows);
        require(&second, &first, "medium", false)?;
        assert!(require(&second, &Value::Null, "medium", false).is_err());
        rows.extend(events(&id(), "medium"));
        let third = scan(&rows);
        require(&third, &second, "medium", false)?;
        assert!(require(&third, &first, "medium", false).is_err());
        Ok(())
    }
}
