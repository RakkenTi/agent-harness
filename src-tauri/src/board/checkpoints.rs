use super::*;

const FIELDS: [&str; 6] = [
    "title",
    "body",
    "owner",
    "requirements",
    "acceptanceCriteria",
    "dependencies",
];

// The version belongs to this card before saving the checkpoint. The client can
// select fields, but only the board's own recorded values can be restored.
pub(super) fn apply(
    tx: &dyn BoardStore,
    project: &str,
    chat: &str,
    row: &mut Value,
    item: &Item,
) -> Result<Value> {
    let saving = matches!(item.op.as_str(), "checkpoint" | "revise");
    ensure!(
        item.body.is_none()
            && item.owner.is_none()
            && item.requirements.is_none()
            && item.acceptance_criteria.is_none()
            && item.dependencies.is_none()
            && item.run.is_none()
            && item.source.is_empty()
            && item.reference.is_empty()
            && item.source_version == 0
            && !item.checked
            && (item.note.is_none() || item.op == "revise")
            && (item.op == "branch") == item.title.is_some()
            && saving == item.checkpoint_name.is_some()
            && saving == item.checkpoint_version.is_none()
            && (item.op == "restore") == item.restore_fields.is_some(),
        "Check the selected checkpoint action."
    );
    let history = row["history"].as_array().context("Missing card history.")?;
    let mut saved = history
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            matches!(s(e, "op"), "checkpoint" | "revise")
                && e["checkpoint"]["snapshot"].is_object()
        });
    if let Some(name) = &item.checkpoint_name {
        let name = name.trim();
        ensure!(
            (1..=80).contains(&name.chars().count())
                && !name.chars().any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
                && crate::secrets::inspect(name.as_bytes()).is_ok()
                && redact(name) == name,
            "Use a single line of up to 80 characters without private values."
        );
        ensure!(
            !saved
                .clone()
                .any(|(_, e)| s(&e["checkpoint"], "name").to_lowercase() == name.to_lowercase()),
            "Choose a different checkpoint name."
        );
        ensure!(
            saved.count() < 24,
            "Retire a checkpoint before saving another."
        );
        let mut snapshot = json!({});
        for field in FIELDS {
            snapshot[field] = if field == "dependencies" {
                row[field].clone()
            } else {
                json!(s(row, field))
            };
        }
        let mut saved = json!({"name":name,"version":item.version,"snapshot":snapshot});
        // A version reference is a local bookmark only. Never trust a client
        // revision or carry the bookmark into a restored or branched card.
        if !s(row, "run").is_empty()
            && let Ok(run) = local(tx, project, "runs", s(row, "run"))
            && run["revision"] == row["sourceVersion"]
            && let Some(commit) = run["commit"].as_str()
            && matches!(commit.len(), 40 | 64)
            && commit.bytes().all(|b| b.is_ascii_hexdigit())
        {
            saved["versionRef"] = json!({
                "run":row["run"], "revision":row["sourceVersion"], "commit":commit
            });
        }
        return Ok(saved);
    }
    let version = item.checkpoint_version.context("Select a checkpoint.")?;
    let (index, original) = saved
        .find(|(_, e)| e["checkpoint"]["version"] == version)
        .context("This checkpoint is unavailable. Refresh the card.")?;
    let checkpoint = &original["checkpoint"];
    let snapshot = &checkpoint["snapshot"];
    let mut event = json!({"name":checkpoint["name"],"version":version});
    if item.op == "retire" {
        // Keep all events and attribution, releasing only the saved field values.
        let retired = row["history"][index]["checkpoint"].as_object_mut().unwrap();
        retired.remove("snapshot");
        retired.remove("versionRef");
        return Ok(event);
    }
    let branching = item.op == "branch";
    let mut selected = HashSet::new();
    if let Some(fields) = &item.restore_fields {
        ensure!(
            row["status"] != "complete",
            "Reopen this card before restoring it."
        );
        ensure!(
            !fields.is_empty()
                && fields.iter().all(|key| {
                    let key = key.as_str();
                    FIELDS.contains(&key) && selected.insert(key) && row[key] != snapshot[key]
                }),
            "Select distinct changed fields to restore."
        );
        event["fields"] = json!(fields);
    }
    let chosen = |key: &str| branching || selected.contains(key);
    let saved_text = |key: &str| chosen(key).then(|| s(snapshot, key).to_string());
    let patch = Item {
        source: "manual".into(),
        title: if branching {
            item.title.clone()
        } else {
            saved_text("title")
        },
        body: saved_text("body"),
        owner: saved_text("owner"),
        requirements: saved_text("requirements"),
        acceptance_criteria: saved_text("acceptanceCriteria"),
        dependencies: chosen("dependencies")
            .then(|| serde_json::from_value(snapshot["dependencies"].clone()))
            .transpose()?,
        ..Default::default()
    };
    if branching {
        event["origin"] = row["id"].clone();
        *row = create(tx, project, chat, &patch)?;
    } else {
        text(row, &patch)?;
        row["decision"] = json!("");
    }
    fields(row, &patch)?;
    Ok(event)
}
