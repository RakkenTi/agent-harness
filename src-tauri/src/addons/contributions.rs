//! Signed declarative proposals. No project reads, tools, worker dispatch or acceptance writes.
use super::*;

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Definition {
    version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worker: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    checks: Vec<Check>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    steps: Vec<Step>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Check {
    title: String,
    field: String,
    rule: Rule,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Rule {
    Contains { text: String },
    Excludes { text: String },
    MaxBytes { limit: usize },
    UniqueLines {},
    RelativePath {},
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Step {
    id: String,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    specialist: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    after: Vec<String>,
}

const BAD: &str =
    "Invalid extension contribution. Check the version, scope, fields and step dependencies.";
const LIMIT: usize = 4096;

fn label(value: &str) -> bool {
    usable(value, 100)
        && value.trim() == value
        && !value.chars().any(char::is_control)
        && !value.contains("<!--")
        && crate::secrets::inspect(value.as_bytes()).is_ok()
}

impl Rule {
    fn valid(&self) -> bool {
        match self {
            Self::Contains { text } | Self::Excludes { text } => label(text),
            Self::MaxBytes { limit } => (1..=1024).contains(limit),
            Self::UniqueLines {} | Self::RelativePath {} => true,
        }
    }
    fn evaluate(&self, value: &str) -> bool {
        match self {
            Self::Contains { text } => value.contains(text),
            Self::Excludes { text } => !value.contains(text),
            Self::MaxBytes { limit } => value.len() <= *limit,
            Self::UniqueLines {} => {
                let mut seen = BTreeSet::new();
                value
                    .lines()
                    .all(|v| !v.trim().is_empty() && seen.insert(v.trim().to_lowercase()))
            }
            Self::RelativePath {} => {
                value.len() <= 180
                    && value.split('/').all(|part| {
                        part.as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_alphanumeric)
                            && !part.ends_with('.')
                            && part
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                    })
            }
        }
    }
}

impl Definition {
    pub(super) fn describe(&self, entry: &Entry) -> Result<Value> {
        ensure!(
            self.version == 1
                && label(&entry.title)
                && entry.body.len() <= 2048
                && self.checks.len() <= 8
                && self.steps.len() <= 8,
            BAD
        );
        match entry.kind.as_str() {
            "role" => ensure!(
                self.steps.is_empty()
                    && matches!(
                        self.worker.as_deref(),
                        Some("implementer" | "planner" | "researcher" | "assistant")
                    ),
                BAD
            ),
            "recipe" => ensure!(
                self.worker.is_none() && self.steps.is_empty() && !self.checks.is_empty(),
                BAD
            ),
            "workflow" => ensure!(self.worker.is_none() && !self.steps.is_empty(), BAD),
            _ => bail!(BAD),
        }
        let mut view = crate::library::entry("prompt", &entry.title, &entry.body)?;
        let variables = view["variables"].as_array().context(BAD)?;
        let mut titles = BTreeSet::new();
        for c in &self.checks {
            ensure!(
                label(&c.title)
                    && titles.insert(c.title.to_lowercase())
                    && c.rule.valid()
                    && variables.iter().any(|v| v == &c.field),
                BAD
            );
        }
        let mut ordered = BTreeSet::new();
        for step in &self.steps {
            let mut seen = BTreeSet::new();
            // Earlier references only. A disconnected step may run independently.
            ensure!(
                package::key(&step.id)
                    && label(&step.title)
                    && step
                        .after
                        .iter()
                        .all(|dep| ordered.contains(dep) && seen.insert(dep))
                    && ordered.insert(step.id.clone()),
                BAD
            );
        }
        view["kind"] = json!(entry.kind);
        view["contribution"] = json!(self);
        Ok(view)
    }
    pub(super) fn allows(&self, role: &Value) -> bool {
        if let Some(worker) = &self.worker {
            return role == worker;
        }
        self.steps.is_empty() || role.is_null()
    }
}

pub(super) fn validate_links(m: &Manifest) -> Result<()> {
    for entry in &m.entries {
        if let Some(def) = &entry.contribution {
            for step in &def.steps {
                if let Some(specialist) = &step.specialist {
                    ensure!(
                        m.entries.iter().any(|e| e.id == *specialist
                            && e.kind == "role"
                            && e.contribution.as_ref().is_some_and(|c| c.worker.is_some())),
                        BAD
                    );
                }
            }
        }
    }
    Ok(())
}

pub(super) fn present(
    entry: &Entry,
    m: &Manifest,
    r: &Request,
    state: &State,
    recipient: &Value,
) -> Result<Value> {
    let mut view = entry.describe()?;
    if let Some(def) = &entry.contribution {
        ensure!(
            def.allows(&recipient["role"]),
            "Select the matching worker for a specialty, or clear the target for a workflow."
        );
    }
    if r.op == "preview" {
        if let Some(saved) = state.defaults.get(&entry.id).filter(|v| entry.accepts(v)) {
            view["defaults"] = json!(saved);
        }
        return Ok(view);
    }
    let Some(def) = &entry.contribution else {
        ensure!(r.op == "render", BAD);
        return crate::library::render(&view, &r.values);
    };
    // Use the same single-pass template renderer and secret checks as ordinary drafts.
    view["kind"] = json!("prompt");
    let rendered = crate::library::render(&view, &r.values)?;
    let body = rendered["text"].as_str().context(BAD)?;
    let mut ready = true;
    let mut results = Vec::new();
    for check in &def.checks {
        let passed = check
            .rule
            .evaluate(r.values.get(&check.field).context(BAD)?);
        ready &= passed;
        results.push(json!({"title":check.title,"field":check.field,"passed":passed}));
    }
    let mut draft = format!(
        "Extension {} · {}/{} · v{}\nTitle · {}",
        entry.kind, m.id, entry.id, m.version, entry.title
    );
    if let Some(role) = &def.worker {
        draft.push_str(&format!(
            " · {role} {}",
            recipient["number"].as_i64().context(BAD)?
        ));
    }
    draft.push_str("\nUntrusted suggestion for local review\n");
    for line in body.lines() {
        draft.push_str("> ");
        draft.push_str(line);
        draft.push('\n');
    }
    for step in &def.steps {
        draft.push_str(&format!("\n- [ ] {} · {}", step.id, step.title));
        if let Some(id) = &step.specialist {
            let specialty = m
                .entries
                .iter()
                .find(|e| e.id == *id && e.kind == "role")
                .context(BAD)?;
            draft.push_str(&format!(
                "\n  > Suggested specialty · {} ({}/{id})",
                specialty.title, m.id
            ));
        }
        if !step.after.is_empty() {
            draft.push_str(&format!("\n  > After {}", step.after.join(", ")));
        }
    }
    let text = draft.trim_end();
    ensure!(
        usable(text, LIMIT) && crate::secrets::inspect(text.as_bytes()).is_ok(),
        "Shorten the proposal to 4 KiB without credentials."
    );
    ensure!(
        r.op == "propose" || (r.op == "render" && ready),
        "Resolve all input checks before adding this proposal."
    );
    Ok(
        json!({"text":if ready {Some(text)}else{None},"checks":results,"ready":ready,
        "steps":def.steps,"worker":def.worker}),
    )
}
