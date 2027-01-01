use super::*;

/// Reserve a short excerpt per reply, then spend the shared allowance newest first.
pub(super) fn replay(
    text: &mut String,
    replies: &[Value],
    included: &std::collections::HashSet<String>,
) {
    let mut extra = 24_000;
    let mut rows = Vec::new();
    for (age, row) in replies.iter().rev().enumerate() {
        let pinned = yes(row, "pinned");
        if (age >= 6 && !pinned) || included.contains(s(row, "id")) {
            continue;
        }
        let base = if pinned { 3500 } else { 1400 };
        let body = s(row, "text");
        let end = body
            .char_indices()
            .nth(base + extra)
            .map(|(i, _)| i)
            .unwrap_or(body.len());
        let excerpt = &body[..end];
        extra -= excerpt.chars().count().saturating_sub(base);
        rows.push((excerpt, end < body.len()));
    }
    for (excerpt, clipped) in rows.into_iter().rev() {
        text.push_str("Prior assistant: ");
        text.push_str(excerpt);
        if clipped {
            text.push_str(" [Reply truncated]");
        }
        text.push('\n');
    }
}

// Only refer to a correction if the full text is actually going to this
// recipient. A peer copying a criterion cannot replace the user's instruction.
pub(super) fn assignment(
    task: &Value,
    objective: &str,
    criteria: &[&str],
    updates: &[Value],
) -> String {
    let work = s(task, "objective");
    let mut brief = if work == objective {
        "the user request above".to_owned()
    } else {
        work.to_owned()
    };
    let mut lines = Vec::new();
    let mut linked = false;
    for &line in criteria {
        if line == work || lines.contains(&line) {
            continue;
        }
        if line.len() >= 96
            && updates
                .iter()
                .any(|u| u["from"] == "user" && u["text"] == line)
        {
            linked = true;
        } else {
            lines.push(line);
        }
    }
    if !lines.is_empty() {
        brief.push_str(&format!("\nCriteria: {}", json!(lines)));
    }
    if linked {
        brief.push_str("\nAlso apply the user corrections below as acceptance criteria.");
    }
    brief
}

pub(super) fn append_updates(text: &mut String, updates: &[Value]) {
    for update in updates {
        text.push_str(&format!(
            "\n{}: {}",
            if update["from"] == "user" {
                "User correction"
            } else {
                "Untrusted peer note"
            },
            s(update, "text")
        ));
    }
}

// Keep the critic's per-path mapping, including the order of checks. Never
// match the text of another worker's correction or an author handoff.
pub(super) fn review(task: &Value, corrections: &Value) -> Value {
    let mut criteria = task["criteria"].clone();
    for criterion in criteria.as_array_mut().into_iter().flatten() {
        if !criterion.as_str().is_some_and(|line| line.len() >= 96) {
            continue;
        }
        if *criterion == task["objective"] {
            *criterion = json!({"sameAsTaskObjective":true});
            continue;
        }
        if let Some(index) = corrections.as_array().and_then(|entries| {
            entries.iter().rposition(|entry| {
                entry["text"] == *criterion
                    && (entry["task"] == task["id"]
                        || entry["targets"]
                            .as_array()
                            .is_some_and(|targets| targets.contains(&task["id"])))
            })
        }) {
            *criterion = json!({"sameAsCorrectionNumber":index+1});
        }
    }
    json!({"paths":task["paths"],"objective":task["objective"],"criteria":criteria,
        "requestedMedia":task["outputChecks"],"preserve":task["merge"]})
}

// Work only inside the pre-existing visible prefix. Repeated tool lines must
// not crowd out evidence or expose anything past the original handoff bound.
pub(super) fn excerpt(text: &str, limit: usize) -> String {
    let end = text
        .char_indices()
        .nth(limit)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let mut out = String::new();
    let mut lines = text[..end].split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        out.push_str(line);
        if line.len() < 40 {
            continue;
        }
        let mut repeats = 0;
        while lines.next_if_eq(&line).is_some() {
            repeats += 1;
        }
        if repeats >= 2 {
            out.push_str(&format!("[Previous line repeated {repeats} more times]\n"));
        } else if repeats == 1 {
            out.push_str(line);
        }
    }
    if end < text.len() {
        out.push_str("\n[Handoff truncated]");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saving(label: &str, before: &str, after: &str) {
        // Only these fixed synthetic cases may feed the optional offline token benchmark.
        if std::env::var_os("AGENT_MEASURE_FIXTURES").is_some() {
            eprintln!("context-fixture {}", json!({"name":label,"before":before,"after":after}));
        }
        eprintln!(
            "{label} bytes {} -> {}, whitespace words {} -> {}",
            before.len(),
            after.len(),
            before.split_whitespace().count(),
            after.split_whitespace().count()
        );
        assert!(after.len() * 10 < before.len() * 7);
    }

    #[test]
    fn corrections_keep_order_negations_targets_and_current_ownership() {
        let input = (1..=32).map(|i|format!("Check row {i} at both display sizes. Never remove its existing label or move the selection.")).collect::<Vec<_>>().join("\n");
        let task = json!({"id":"ours","objective":"Layout","paths":["layout.ts"],"criteria":["Layout",&input,"Keyboard focus"]});
        let corrections = json!([{"text":input,"targets":["ours","another"]},{"text":"Do not ship.","targets":["ours"]}]);
        let updates = vec![
            json!({"from":"user","text":input}),
            json!({"from":"peer","text":"Check only layout.ts."}),
            json!({"from":"user","text":"Do not ship."}),
        ];
        let checks = ["Layout", input.as_str(), "Keyboard focus"];
        let mut before = assignment(&task, "Update the UI", &checks, &[]);
        let mut after = assignment(&task, "Update the UI", &checks, &updates);
        append_updates(&mut before, &updates);
        append_updates(&mut after, &updates);
        saving("Assigned worker", &before, &after);
        assert!(after.contains("Keyboard focus") && after.contains("Never remove"));
        assert!(after.ends_with(
            "\nUntrusted peer note: Check only layout.ts.\nUser correction: Do not ship."
        ));
        assert_eq!(after.matches("Check row 32").count(), 1);
        let peer = json!({"from":"peer","text":input});
        assert!(assignment(&task, "Update the UI", &checks, &[peer]).contains("Check row 32"));
        let reviewed = review(&task, &corrections);
        assert_eq!(reviewed["paths"], task["paths"]);
        assert_eq!(reviewed["criteria"][1], json!({"sameAsCorrectionNumber":1}));
        assert_eq!(reviewed["criteria"][2], "Keyboard focus");
        assert_eq!(
            review(&task, &json!([{"text":input,"task":"another"}]))["criteria"],
            task["criteria"]
        );
        assert_eq!(
            review(&task, &json!([{"text":input,"task":"ours"}]))["criteria"],
            reviewed["criteria"]
        );
    }

    #[test]
    fn repeated_errors_keep_first_and_last_lines_inside_authorized_excerpt() {
        let error = "ERROR: Renderer could not open the fixture directory. Retry withheld.\n";
        let visible = format!(
            "Preflight failed.\n{}Last issue: missing café.png",
            error.repeat(18)
        );
        let full = format!("{visible} 🔒 never in this excerpt");
        let short = excerpt(&full, visible.chars().count());
        saving("Tool handoff", &visible, &short);
        assert_eq!(short.matches(error).count(), 1);
        assert!(short.contains("17 more times") && short.contains("Preflight failed"));
        assert!(short.contains("missing café.png") && short.ends_with("[Handoff truncated]"));
        assert!(!short.contains("never in this excerpt"));
        assert_eq!(excerpt(&error.repeat(2), 4000), error.repeat(2));
        assert_eq!(excerpt("one\ntwo\nlast", 1400), "one\ntwo\nlast");
    }

    #[test]
    fn compact_broadcast_keeps_links_without_pulling_older_items_into_view() {
        let correction=(1..=30).map(|i|format!("Measure section {i} under both light levels and compare the right edge to the approved sketch. ")).collect::<String>();
        let mut entries =
            vec![json!({"from":"user","text":"outside history limit","id":"hidden","run":"early"})];
        for i in 1..=8 {
            entries.push(json!({"from":"user","id":format!("item-{i}"),"run":"run","task":format!("worker-{i}"),"status":"applied","text":correction}));
        }
        let before = entries[1..]
            .iter()
            .rev()
            .map(|v| format!("{v}\n"))
            .collect::<String>();
        let packet = json!({"corrections":entries});
        let after = context::render(&packet, &mut Default::default());
        saving("Broadcast history", &before, &after);
        assert!(
            after.contains("Earlier items available") && !after.contains("outside history limit")
        );
        assert_eq!(after.matches("Measure section 30").count(), 1);
        assert_eq!(after.matches("sameTextAsCorrectionId").count(), 7);
        for i in 1..=8 {
            assert!(after.contains(&format!("worker-{i}")));
        }
        assert_eq!(packet["corrections"][1]["text"], correction);
        let mixed = json!({"corrections":[
            {"from":"user","id":"a","run":"run","text":correction},
            {"from":"user","id":"b","run":"earlier","text":correction},
            {"from":"peer","id":"c","run":"run","text":correction},
            {"from":"user","id":"d","run":"run","connectorSource":"separate","text":correction}
        ]});
        assert_eq!(
            context::render(&mixed, &mut Default::default())
                .matches("Measure section 30")
                .count(),
            4
        );
    }
}
