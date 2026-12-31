//! Per-request scheduling and execution preferences cannot grant permissions.

use crate::{
    execution::{Mode, Selection},
    store::*,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Default, Copy, Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Strategy {
    #[default]
    Automatic,
    Fast,
    Autonomous,
    Quality,
    Economy,
    Custom,
}

impl Strategy {
    pub fn of(run: &Value) -> Self {
        serde_json::from_value(run["options"]["strategy"].clone()).unwrap_or_default()
    }
    pub fn slots(self, custom: usize) -> usize {
        match self {
            Self::Fast => 8,
            Self::Economy => 1,
            Self::Custom => custom.clamp(1, 32),
            _ => 32,
        }
    }

    /// Only change the automatic pick. Manual overrides keep their exact selector.
    pub fn select(
        self,
        requested: Mode,
        selected: Selection,
        role: &str,
        visual: bool,
    ) -> (Selection, bool) {
        if requested != Mode::Auto || !matches!(role, "assistant" | "implementer") {
            return (selected, false);
        }
        match self {
            Self::Fast
                if role == "implementer"
                    && visual
                    && selected.resolved_mode == Mode::Persistent =>
            {
                (
                    Selection {
                        resolved_mode: Mode::Standard,
                        mode_reason: "Fast iteration · native Ultra on original visual work.",
                    },
                    true,
                )
            }
            Self::Fast => (
                Selection {
                    resolved_mode: Mode::Standard,
                    mode_reason: "Fast iteration · Standard for supporting work and revisions.",
                },
                false,
            ),
            Self::Economy => (
                Selection {
                    resolved_mode: Mode::Standard,
                    mode_reason: "Economy · Standard and one concurrent assignment.",
                },
                false,
            ),
            Self::Autonomous
                if role == "implementer" && selected.resolved_mode == Mode::Persistent =>
            {
                (
                    Selection {
                        resolved_mode: Mode::Persistent,
                        mode_reason: "Autonomous · sustained production for a new deliverable.",
                    },
                    false,
                )
            }
            _ => (selected, false),
        }
    }

    pub fn instruction(self, role: &str) -> &'static str {
        if !matches!(
            role,
            "planner" | "implementer" | "critic" | "researcher" | "assistant"
        ) {
            return "";
        }
        match self {
            Self::Fast => {
                "Deliver one useful first pass for human feedback. Keep an early visual preview if relevant within assigned paths. Stop aesthetic iteration after the requested output. Still check technical correctness, required formats and all explicit criteria.\n"
            }
            Self::Autonomous => {
                "Use recoverable steps and reuse completed work. Resolve routine choices within scope. If one item needs a decision, identify it precisely and finish independent work. Stop at all permission and spending boundaries.\n"
            }
            Self::Quality => {
                "Verify explicit acceptance criteria against concrete evidence, including relevant edge cases. Review the delivered result and fix material defects within assigned ownership. Avoid cosmetic churn.\n"
            }
            Self::Economy => {
                "Use the minimum relevant files and targeted checks. Reuse existing evidence for unchanged work. Avoid exploratory loops and repeated output. Keep the answer brief.\n"
            }
            _ => "",
        }
    }
}

pub fn concurrency(run: &Value) -> usize {
    Strategy::of(run).slots(n(&run["options"], "strategySlots").max(1) as usize)
}

#[cfg(test)]
mod tests {
    use crate::{intent::Options, plan::routing::preview};
    use serde_json::json;
    #[test]
    fn fast_respects_manual_modes_and_only_uses_ultra_for_original_visual_work() {
        use super::*;
        for (requested, role, visual, pick, ultra) in [
            (Mode::Auto, "implementer", true, Mode::Standard, true),
            (
                Mode::Persistent,
                "implementer",
                true,
                Mode::Persistent,
                false,
            ),
            (Mode::Standard, "implementer", true, Mode::Standard, false),
            (Mode::Auto, "implementer", false, Mode::Standard, false),
        ] {
            let initial = Selection {
                resolved_mode: if requested == Mode::Standard {
                    Mode::Standard
                } else {
                    Mode::Persistent
                },
                mode_reason: "fixture",
            };
            let (selection, flag) = Strategy::Fast.select(requested, initial, role, visual);
            assert_eq!(selection.resolved_mode, pick);
            assert_eq!(flag, ultra);
        }
    }

    #[test]
    fn strategy_scales_independent_work_without_forcing_or_bypassing_limits() {
        let strategy = |name: &str, cap: usize| {
            let options: Options =
                serde_json::from_value(json!({"strategy":name,"mode":"auto","access":"write"}))
                    .unwrap();
            let jobs = "Design the UI, add API validation, write tests, create an icon, animate a model and generate sound.";
            let single = preview("Why does this happen?", &options, cap).unwrap();
            assert_eq!(single["count"], 1);
            assert_eq!(single["editing"], false);
            preview(jobs, &options, cap).unwrap()["count"]
                .as_u64()
                .unwrap()
        };
        assert_eq!(strategy("automatic", 12), 4);
        assert_eq!(strategy("fast", 12), 6);
        assert_eq!(strategy("fast", 2), 2);
        assert_eq!(strategy("economy", 8), 1);
    }
}
