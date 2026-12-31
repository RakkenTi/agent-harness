use crate::background::{host::Sample, limits::Environment};

// One in-memory window per profile. Record reductions at sampling time, even
// when all slots are occupied and the queue never inspects individual tasks.
const RECOVERY_MS: i64 = 15_000;

#[derive(Clone, Default)]
pub(crate) struct Headroom {
    pub(crate) sample: Sample,
    reopen: [i64; 32],
    render_after: i64,
}

impl Headroom {
    pub(crate) fn observe(&mut self, sample: &Sample, env: &Environment, hard: usize) {
        if sample.at < self.sample.at {
            // A clock correction must not stretch a hold indefinitely.
            *self = Self::default();
        }
        self.sample = sample.clone();
        if sample.at <= 0 {
            return;
        }
        let until = sample.at.saturating_add(RECOVERY_MS);
        let slots = env.slots(sample, hard);
        // Compare against the same manual cap and foreground policy without
        // load readings. A policy change by itself never starts a cooldown.
        let ceiling = env.slots(
            &Sample {
                foreground: sample.foreground.clone(),
                ..Sample::default()
            },
            hard,
        );
        // Honor zero slots immediately. Once safe again, the first slot is
        // available at once. Higher slots recover independently by severity.
        for slot in slots.max(1)..ceiling {
            self.reopen[slot] = until;
        }
        if slots == 0
            || env.constrained(sample)
            || env.gpu_busy(sample)
            || sample.pressure().is_some()
        {
            self.render_after = until;
        }
    }

    pub(crate) fn slots(&self, env: &Environment, hard: usize) -> usize {
        let instant = env.slots(&self.sample, hard);
        self.reopen[..instant]
            .iter()
            .position(|&until| until > self.sample.at)
            .unwrap_or(instant)
    }

    pub(crate) fn render_wait(&self) -> bool {
        self.render_after > self.sample.at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(at: i64, cpu: f32) -> Sample {
        Sample {
            at,
            cpu: Some(cpu),
            ..Sample::default()
        }
    }

    #[test]
    fn reductions_are_immediate_and_each_slot_recovers_after_sustained_headroom() {
        let env = Environment::default();
        let mut state = Headroom::default();
        for (at, cpu, expected) in [
            (1, 20., 8),
            (2_000, 99., 1),
            (4_000, 20., 1),
            (6_000, 95., 1),
            (8_000, 20., 1),
            (14_000, 80., 1),
            (20_999, 20., 1),
            (21_000, 20., 4),
            (29_000, 20., 8),
        ] {
            state.observe(&sample(at, cpu), &env, 8);
            assert_eq!(state.slots(&env, 8), expected, "at {at}");
            assert_eq!(state.slots(&env, 2), expected.min(2));
        }
        let mut low = sample(30_000, 20.);
        low.available = Some(512 * 1024 * 1024);
        state.observe(&low, &env, 8);
        assert_eq!(state.slots(&env, 8), 0);
        state.observe(&sample(32_000, 20.), &env, 8);
        assert_eq!(state.slots(&env, 8), 1);
        assert!(state.render_wait());
        state.observe(&sample(45_000, 20.), &env, 8);
        assert_eq!(state.slots(&env, 8), 8);
        assert!(!state.render_wait());
    }

    #[test]
    fn manual_limits_foreground_changes_and_missing_readings_do_not_invent_pressure() {
        let env = Environment::load(
            &json!({"environment":{"foreground":["game.exe"],"alternate":"background"}}),
        );
        let mut state = Headroom::default();
        let foreground = Sample {
            at: 10_000,
            foreground: "game.exe".into(),
            ..Sample::default()
        };
        state.observe(&foreground, &env, 8);
        assert_eq!(state.slots(&env, 8), 1);
        state.observe(
            &Sample {
                at: 12_000,
                ..Sample::default()
            },
            &env,
            2,
        );
        assert_eq!(state.slots(&env, 2), 2);
        assert_eq!(state.slots(&env, 8), 8);
        assert!(!state.render_wait());
        state.observe(&sample(16_000, 99.), &env, 8);
        state.observe(&sample(1_000, 10.), &env, 8);
        assert_eq!(state.slots(&env, 8), 8);
        assert!(!state.render_wait());
    }
}
