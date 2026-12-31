//! Native counters describe a thread. Persist the boundary of this attempt
//! before the first poll so an interrupted resume never bills prior turns.
use super::*;

pub(super) fn boundary(tid: &str, turn: &Turn, prior: &Value, selector: &str) -> Value {
    let mut roots = vec![hash(process::display(&turn.cwd))];
    if let Ok(path) = turn.cwd.canonicalize() {
        let resolved = hash(process::display(&path));
        if resolved != roots[0] {
            roots.push(resolved);
        }
    }
    json!({"thread":tid,"roots":roots,"selector":selector,"writable":turn.writable,
        "startedTurns":n(prior,"startedTurns"),"runtimeTurn":prior["runtimeTurn"],
        "cumulative":prior["cumulative"]})
}

pub(super) fn matches_turn(receipt: &Value, prior: &Value, selector: &str, writable: bool) -> bool {
    let meter = &receipt["meter"];
    n(prior, "startedTurns").checked_add(1) == receipt["startedTurns"].as_i64()
        && receipt["runtimeTurn"].is_string()
        && receipt["runtimeTurn"] != prior["runtimeTurn"]
        && meter["model"] == MODEL
        && meter["selector"] == selector
        && meter["sandbox"]
            == if writable {
                "workspace-write"
            } else {
                "read-only"
            }
}

pub(crate) fn late(attempt: &Value) -> Value {
    let tid = s(attempt, "thread");
    if attempt["usageBoundary"]["thread"] != tid || uuid::Uuid::parse_str(tid).is_err() {
        return Value::Null;
    }
    reconcile(attempt, &metrics(tid))
}

fn reconcile(attempt: &Value, receipt: &Value) -> Value {
    let bound = &attempt["usageBoundary"];
    if bound["thread"] != attempt["thread"]
        || !bound["roots"]
            .as_array()
            .is_some_and(|roots| roots.contains(&receipt["meter"]["folder"]))
        || !matches_turn(receipt, bound, s(bound, "selector"), yes(bound, "writable"))
    {
        return Value::Null;
    }
    let mut data = json!({"limits":receipt["limits"],"usage":watch::delta(
        &receipt["cumulative"],&bound["cumulative"],n(bound,"startedTurns")>0)});
    if receipt["usageStatus"] == "reset" || regressed(&receipt["cumulative"], &bound["cumulative"])
    {
        data["usageStatus"] = json!("reset");
    }
    data
}

const FIELDS: [&str; 5] = [
    "total_tokens",
    "input_tokens",
    "output_tokens",
    "cached_input_tokens",
    "reasoning_output_tokens",
];

pub(super) fn regressed(next: &Value, last: &Value) -> bool {
    FIELDS.iter().any(|field| {
        next[*field]
            .as_i64()
            .is_some_and(|n| n < 0 || last[*field].as_i64().is_some_and(|old| old > n))
    })
}

// Samples are snapshots, never increments. Do not replace an existing total
// with a lower final receipt, or complete an estimate using an older breakdown.
pub(crate) fn record(attempt: &mut Value, usage: &Value, reset: bool) {
    let previous = &attempt["usage"];
    let reset = reset || attempt["usageStatus"] == "reset" || regressed(usage, previous);
    if let Some(total) = usage["total_tokens"].as_i64().filter(|v| *v >= 0) {
        let previous_total = previous["total_tokens"].as_i64();
        if previous_total.is_none_or(|v| total >= v) {
            let mut snapshot = json!({});
            for field in FIELDS {
                if let Some(n) = usage[field].as_i64().filter(|n| *n >= 0) {
                    snapshot[field] = json!(n);
                } else if previous_total == Some(total) && previous[field].is_i64() {
                    snapshot[field] = previous[field].clone();
                }
            }
            if snapshot != *previous {
                attempt["usage"] = snapshot;
                attempt["updated"] = json!(now());
            }
        }
    }
    let sample = &attempt["usage"];
    let full = match (
        sample["input_tokens"].as_i64(),
        sample["cached_input_tokens"].as_i64(),
        sample["output_tokens"].as_i64(),
    ) {
        (Some(i), Some(c), Some(o)) => {
            i >= c
                && i.checked_add(o)
                    .is_some_and(|t| sample["total_tokens"] == t)
                && sample["reasoning_output_tokens"]
                    .as_i64()
                    .is_none_or(|r| r <= o)
        }
        _ => false,
    };
    attempt["usageStatus"] = json!(if reset {
        "reset"
    } else if full {
        "complete"
    } else if sample["total_tokens"].is_i64() {
        "partial"
    } else {
        "missing"
    });
}

pub(crate) fn recover(attempt: &mut Value, receipt: &Value) {
    if receipt["limits"].is_object() {
        attempt["limits"] = receipt["limits"].clone();
    }
    let previous = attempt["usage"].clone();
    record(
        attempt,
        &receipt["usage"],
        receipt["usageStatus"] == "reset",
    );
    if previous != attempt["usage"] {
        attempt["usageRecovered"] = json!(true);
        attempt["sampledAt"] = json!(now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_resume_requires_one_new_scoped_turn() {
        let folder = hash("worker");
        let mut row = json!({"thread":"fixture","usageBoundary":{"thread":"fixture","roots":[folder],
            "selector":"medium","writable":false,"startedTurns":3,"runtimeTurn":"prior",
            "cumulative":{"input_tokens":600,"cached_input_tokens":500,"output_tokens":20,"total_tokens":620}}});
        let receipt = json!({"meter":{"folder":folder,"model":MODEL,"selector":"medium","sandbox":"read-only"},
            "startedTurns":4,"runtimeTurn":"current","cumulative":{"input_tokens":680,"cached_input_tokens":540,"output_tokens":30,"total_tokens":710}});
        let snap = reconcile(&row, &receipt);
        recover(&mut row, &snap);
        assert_eq!(
            row["usage"],
            json!({"input_tokens":80,"cached_input_tokens":40,"output_tokens":10,"total_tokens":90})
        );
        assert_eq!(row["usageStatus"], "complete");
        assert_eq!(row["usageRecovered"], true);
        let saved = row.clone();
        recover(&mut row, &snap);
        assert_eq!(saved, row);
        for (key, value) in [
            ("startedTurns", json!(5)),
            ("runtimeTurn", json!("prior")),
            ("meter", Value::Null),
        ] {
            let mut bad = receipt.clone();
            bad[key] = value;
            assert!(reconcile(&row, &bad).is_null());
        }
        for key in ["folder", "model", "sandbox", "selector"] {
            let mut bad = receipt.clone();
            bad["meter"][key] = json!("other");
            assert!(reconcile(&row, &bad).is_null());
        }
        row["thread"] = json!("wrong");
        assert!(reconcile(&row, &receipt).is_null());
    }
    #[test]
    fn late_partial_and_reset_samples_never_reduce_totals() {
        let mut a = json!({});
        record(&mut a, &Value::Null, false);
        assert_eq!(a["usageStatus"], "missing");
        record(&mut a, &json!({"total_tokens":326748}), false);
        assert_eq!(a["usageStatus"], "partial");
        record(
            &mut a,
            &json!({"total_tokens":326748,"input_tokens":309865,"cached_input_tokens":270190,"output_tokens":16883}),
            false,
        );
        record(&mut a, &json!({"total_tokens":326748}), false);
        assert_eq!(a["usageStatus"], "complete");
        record(&mut a, &json!({"total_tokens":20}), false);
        assert_eq!(a["usageStatus"], "reset");
        assert_eq!(a["usage"]["total_tokens"], 326748);
        record(&mut a, &json!({"total_tokens":400000}), false);
        assert_eq!(a["usage"]["total_tokens"], 400000);
        assert!(a["usage"]["input_tokens"].is_null());
    }
}
