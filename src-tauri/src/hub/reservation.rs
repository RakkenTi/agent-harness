//! Resource names coordinate devices. They are never resolved as paths and
//! provide no permission to open a folder or start local work.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reservation {
    project: String,
    resources: Vec<String>,
}

fn alias(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

impl Reservation {
    pub(super) fn whole(&self) -> bool {
        self.resources.is_empty()
    }
    #[cfg(windows)]
    pub(super) fn exclusive(alias: &str) -> Result<[u8;32]> {
        Self {project:alias.into(),resources:vec![]}.stamp()
    }
    fn validate(&self) -> Result<()> {
        check(&self.project, 48)?;
        ensure!(
            alias(&self.project),
            "Use a lowercase project alias with letters, numbers, hyphens or underscores."
        );
        ensure!(
            self.resources.len() <= 32 && self.resources.windows(2).all(|w| w[0] < w[1]),
            "Choose up to 32 distinct resource aliases in order."
        );
        for name in &self.resources {
            check(name, 128)?;
            ensure!(
                name.split('/').count() <= 8 && name.split('/').all(alias),
                "Use short resource aliases. Never share file paths."
            );
        }
        Ok(())
    }
    pub(super) fn attach(self, payload: &mut Value) -> Result<()> {
        self.validate()?;
        payload["project"] = json!(self.project);
        payload["resources"] = json!(self.resources);
        Ok(())
    }
    pub(super) fn stamp(&self) -> Result<[u8; 32]> {
        self.validate()?;
        Ok(Sha256::digest(serde_json::to_vec(self)?).into())
    }
    pub(super) fn read(row: &Value) -> Result<Option<[u8; 32]>> {
        match (
            row.get("project"),
            row.get("resources"),
            row.get("needsRecovery"),
        ) {
            (None, None, None) => Ok(None),
            (Some(Value::String(project)), Some(Value::Array(resources)), Some(flag))
                if flag == 0 || flag == 1 =>
            {
                if project.is_empty() && resources.is_empty() {
                    return Ok(None);
                }
                let reservation = Self {
                    project: project.clone(),
                    resources: serde_json::from_value(json!(resources))?,
                };
                Ok(Some(reservation.stamp()?))
            }
            _ => bail!("Incomplete Hub reservation. Sync again before continuing."),
        }
    }
}
