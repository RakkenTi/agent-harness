//! Explicit terminal outcomes only. A claim in ordinary prose, a transient
//! tool error or a quoted example is not a worker completion signal.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Kind {
    Authentication,
    Permission,
    Connection,
    Unavailable,
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Blocked {
    pub kind: Kind,
    reason: String,
}

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = secrets::redact(self.reason.trim());
        if reason.is_empty() {
            return f.write_str("The worker could not complete this request.");
        }
        f.write_str(&reason.chars().take(1200).collect::<String>())
    }
}
impl std::error::Error for Blocked {}

pub(super) fn connector() -> Blocked {
    Blocked {
        kind: Kind::Connection,
        reason:"The required project connector check did not finish. Review the connection and its permissions.".into(),
    }
}

pub(super) fn text(reply: &str) -> Result<()> {
    if let Some((tag, reason)) = reply.trim_start().split_once(':')
        && (tag.eq_ignore_ascii_case("blocked") || tag.eq_ignore_ascii_case("failed"))
    {
        return Err(Blocked {
            kind: Kind::Other,
            reason: reason.into(),
        }
        .into());
    }
    Ok(())
}

pub(super) fn planner(value: &Value) -> Result<()> {
    if let Some(report) = value.get("blocked") {
        // Do not allow assignments alongside a reported blocker. Even a
        // malformed report fails closed before creating any editing worker.
        let issue: Blocked = serde_json::from_value(report.clone()).map_err(|_| {
            anyhow::anyhow!("The planner reported a blocker without a valid reason.")
        })?;
        return Err(issue.into());
    }
    text(s(value, "answer"))
}

#[cfg(test)]
mod tests;
