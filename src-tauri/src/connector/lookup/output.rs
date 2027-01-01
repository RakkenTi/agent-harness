//! Treat every remote string as untrusted display data. Project addresses,
//! comments, descriptions, assignments and draft bodies are never projected.
use super::*;
use std::collections::BTreeMap;

fn text(value: &str, max: usize) -> String {
    if value.len() > 8192
        || value.contains("://")
        || secrets::redact(value) != value
        || secrets::inspect(value.as_bytes()).is_err()
    {
        return "withheld".into();
    }
    let cleaned = value
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -.,()'/:!?&".contains(c) {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        return "untitled".into();
    }
    let mut result: String = cleaned.chars().take(max).collect();
    if result.len() < cleaned.len() {
        result.push('…');
    }
    result
}

fn tasks(rows: &[Value], pending: bool) -> Result<String> {
    let mut seen = BTreeSet::new();
    let mut states = BTreeMap::<String, usize>::new();
    let mut lines = vec![];
    for row in rows {
        let number = n(row, "id");
        ensure!(
            number > 0 && seen.insert(number) && row["title"].is_string(),
            "Invalid task list."
        );
        let state = s(row, "state").trim();
        ensure!(
            !state.is_empty() && state.len() <= 60,
            "Missing task state."
        );
        if pending
            && matches!(
                state.to_lowercase().as_str(),
                "done"
                    | "closed"
                    | "complete"
                    | "completed"
                    | "canceled"
                    | "cancelled"
                    | "archived"
            )
        {
            continue;
        }
        let state = text(state, 30);
        if states.len() < 20 || states.contains_key(&state) {
            *states.entry(state.clone()).or_default() += 1;
        } else {
            bail!("Unexpected task state count.");
        }
        if lines.len() < 250 {
            let title = text(s(row, "title"), 140);
            let priority = if s(row, "priority").is_empty() {
                "unspecified".to_owned()
            } else {
                text(s(row, "priority"), 24)
            };
            lines.push(format!("• #{number} · {state} · {priority} · {title}"));
        }
    }
    let count = states.values().sum::<usize>();
    let label = if pending {
        "outstanding tasks"
    } else {
        "tasks"
    };
    let mut heading = format!("Connector · {count} {label}");
    if count > 0 {
        heading.push('\n');
        heading.push_str(
            &states
                .into_iter()
                .map(|(state, n)| format!("{n} {state}"))
                .collect::<Vec<_>>()
                .join(" · "),
        );
    }
    Ok(render(heading, lines, count))
}

fn render(mut heading: String, lines: Vec<String>, count: usize) -> String {
    if lines.len() < count {
        heading.push_str(&format!("\nShowing the first {} of {count}.", lines.len()));
    }
    for line in lines {
        heading.push_str("\n\n");
        heading.push_str(&line);
    }
    heading
}

pub(super) fn reformat(saved: &str, list: bool) -> String {
    let mut result = String::new();
    let mut table = false;
    for line in saved.lines().filter(|line| !line.is_empty()) {
        if !result.is_empty() {
            result.push('\n');
        }
        if let Some(item) = line.strip_prefix("• ") {
            let fields: Vec<_> = item.split(" · ").collect();
            if !list && fields.len() == 4 {
                if !table {
                    result.push_str(
                        "| Task | Status | Priority | Title |\n| --- | --- | --- | --- |\n",
                    );
                    table = true;
                }
                result.push_str(&format!("| {} |", fields.join(" | ")));
            } else {
                result.push_str("- ");
                result.push_str(item);
            }
        } else {
            result.push_str(line);
            result.push('\n');
        }
    }
    result
}

pub(super) fn format(
    query: Query,
    response: &Value,
    workspace: &str,
    excluded: &str,
) -> Result<String> {
    ensure!(
        !workspace.is_empty() && response["project"] == workspace,
        "Connector workspace mismatch."
    );
    let field = match query {
        Query::Tasks | Query::Outstanding => "tasks",
        Query::Queue => "requests",
        Query::Designs => "designs",
        Query::Library => "entries",
        Query::Unknown => bail!("Unsupported lookup."),
    };
    let rows = response[field]
        .as_array()
        .context("Missing connector list.")?;
    ensure!(rows.len() <= 50_000, "Connector list too large.");
    if query.tasks() {
        return tasks(rows, query == Query::Outstanding);
    }
    let mut lines = vec![];
    let mut count = 0;
    for row in rows {
        let key = s(row, "key");
        if key.starts_with(excluded) {
            continue;
        }
        if query == Query::Queue {
            ensure!(n(row, "id") > 0, "Invalid item.");
        } else {
            valid_key(key)?;
        }
        count += 1;
        if lines.len() >= 100 {
            continue;
        }
        lines.push(match query {
            Query::Queue => format!(
                "• #{} · {} · {}",
                n(row, "id"),
                text(s(row, "state"), 28),
                text(s(row, "summary"), 100)
            ),
            Query::Designs => format!("• {} · {}", text(key, 64), text(s(row, "title"), 100)),
            Query::Library => format!("• {} · {}", text(key, 64), text(s(row, "status"), 28)),
            _ => bail!("Unsupported lookup."),
        });
    }
    Ok(render(format!("Connector · {count} {field}"), lines, count))
}
