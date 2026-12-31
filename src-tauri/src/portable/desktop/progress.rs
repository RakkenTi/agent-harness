//! Small, ephemeral status snapshots. Worker inputs and outputs stay out of
//! the live inspector. Only a validated, persisted proposal counts as saved.
use super::*;
use serde::Serialize;

#[derive(Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Phase {
    Waiting,
    Held,
    Working,
    Checking,
    Saved,
    Verified,
    Failed,
    Stopped,
}
#[derive(Serialize)]
struct Row {
    path: String,
    selected: Option<String>,
    hold: Option<String>,
    phase: Phase,
}
pub(super) struct Progress {
    chat: String,
    project: String,
    key: String,
    rows: Vec<Row>,
}

impl Progress {
    pub(super) fn in_chat(&self, chat: &str) -> bool {
        self.chat == chat
    }
}
impl Local {
    pub(super) fn track(
        &self,
        b: &edits::Batch,
        labels: &[Option<String>],
        holds: &[Option<String>],
    ) {
        let rows = b
            .changes
            .iter()
            .enumerate()
            .map(|(i, c)| Row {
                path: c.path.clone(),
                selected: labels[i].clone(),
                hold: holds[i].clone(),
                phase: if holds[i].is_some() {
                    Phase::Held
                } else {
                    Phase::Waiting
                },
            })
            .collect();
        if let Ok(mut state) = self.progress.lock() {
            *state = Some(Progress {
                chat: b.chat.clone(),
                project: b.project.clone(),
                key: b.key.clone(),
                rows,
            });
        }
    }
    pub(super) fn phase(&self, key: &str, slot: usize, phase: Phase) {
        if let Ok(mut state) = self.progress.lock()
            && let Some(batch) = state.as_mut().filter(|b| b.key == key)
            && let Some(row) = batch.rows.get_mut(slot)
            && row.phase != Phase::Held
        {
            row.phase = phase;
        }
    }
    pub(super) fn status(&self, project: &str, chat: &str) -> Value {
        let Ok(state) = self.progress.lock() else {
            return Value::Null;
        };
        let Some(batch) = state
            .as_ref()
            .filter(|b| b.project == project && b.chat == chat)
        else {
            return Value::Null;
        };
        json!(batch.rows)
    }
}
