use super::*;

/// A choice is never a grant. Only the saved policy can permit private data or
/// spending. Missing order inherits the selected team's rules, [] means pause.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub revision: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
}
impl Selection {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            (1..=MAX).contains(&self.revision) && self.team.as_deref().is_none_or(valid),
            "Invalid provider revision or team."
        );
        if let Some(order) = &self.order {
            choices(order)?;
        }
        Ok(())
    }

    fn verify(&self, revision: i64, policy: &Policy) -> Result<()> {
        self.validate()?;
        ensure!(
            policy.enabled,
            "Routing is disabled. Clear the provider choice or enable routing."
        );
        ensure!(
            self.revision == revision,
            "Routing settings changed. Refresh the provider choice."
        );
        ensure!(
            self.team
                .as_ref()
                .is_none_or(|id| policy.teams.iter().any(|t| &t.id == id)),
            "Selected team no longer exists. Refresh the provider choice."
        );
        Ok(())
    }

    pub(crate) fn require_current(&self, db: &Connection) -> Result<()> {
        let (revision, policy) = ledger::policy(db)?;
        self.verify(revision, &policy)
    }
}

/// Resolve only this worker's candidates before gathering adapter evidence.
/// The list is not a dispatch authorization. Reserve rechecks the policy,
/// prior attempts, private grants, spending limits and runtime evidence.
pub(crate) fn order(db: &Connection, j: &Job) -> Result<Vec<String>> {
    let (revision, policy) = ledger::policy(db)?;
    ensure!(
        policy.enabled && j.revision.is_none_or(|expected| expected == revision),
        "Routing settings changed. Review the provider choice."
    );
    let mut selected = j.clone();
    if selected.team.is_none() {
        selected.team = policy.default_team.clone();
    }
    Ok(teams::effective(db, &policy, revision, &selected, None)?.order)
}

/// Called with host-owned run and task records after project authorization.
/// Supply the same unique attempt token across its fallback chain. Call reserve
/// in the same host transaction. Its revision check also rejects interleaving
/// policy changes if the two operations must use separate transactions.
/// All work carrying project context is private, including read-only requests.
pub(crate) fn job(
    db: &Connection,
    id: &str,
    run: &Value,
    task: &Value,
    capabilities: Vec<String>,
) -> Result<Option<Job>> {
    let choice = if task["provider"].is_null() {
        &run["options"]["provider"]
    } else {
        &task["provider"]
    };
    let (revision, policy) = ledger::policy(db)?;
    if !policy.enabled && choice.is_null() {
        return Ok(None);
    }
    let selection = serde_json::from_value::<Option<Selection>>(choice.clone())
        .context("Invalid provider selection.")?;
    if let Some(selected) = &selection {
        selected.verify(revision, &policy)?;
    }
    for (key, value) in [
        ("project", &run["project"]),
        ("run", &run["id"]),
        ("chat", &run["chat"]),
        ("branch", &run["branch"]),
    ] {
        ensure!(
            task[key].is_null() || &task[key] == value,
            "Worker belongs to a different run or project."
        );
    }
    let slot = match task["number"].as_u64() {
        Some(n @ 1..=32) => Some(n as u8),
        Some(0) => None,
        None if task["number"].is_null() => None,
        _ => anyhow::bail!("Invalid worker slot."),
    };
    let j = Job {
        id: id.into(),
        job: run["id"].as_str().unwrap_or_default().into(),
        project: run["project"].as_str().unwrap_or_default().into(),
        role: task["role"].as_str().unwrap_or_default().into(),
        worker: serde_json::from_value(task["worker"].clone())?,
        slot,
        revision: Some(revision),
        team: selection.as_ref().and_then(|s| s.team.clone()),
        order: selection.and_then(|s| s.order),
        private: true,
        capabilities,
    };
    teams::resolve(&policy, &j)?;
    Ok(Some(j))
}
