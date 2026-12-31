//! Local USD reservations for single-request text overage, never a credit
//! or invoice guarantee. No HTTP, vault or scheduler locks in this module.
//! https://developers.openai.com/api/docs/pricing
//! https://developers.openai.com/api/docs/models/gpt-6.3-astra
//! https://developers.openai.com/api/docs/guides/prompt-caching
//! https://api-docs.deepseek.com/quick_start/pricing/
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const VALID_FROM: u64 = 1_798_675_200; // 2026-12-31 UTC
pub(super) const EXPIRES: u64 = 1_801_440_000; // 2027-02-01 UTC, exclusive
const OUTPUT: u32 = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Quote {
    pub model: String,
    pub ceiling_micros: i64,
    pub max_output_tokens: u32,
}

pub(super) struct Tariff {
    pub max_input: i64,
    pub input_cents: i64,
    pub output_cents: i64,
    pub basis: &'static str,
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(super) fn rate(lane: &str, model: &str, time: u64) -> Result<Tariff> {
    ensure!(
        (VALID_FROM..EXPIRES).contains(&time),
        "API price review expired or clock unavailable. Check the date and update the app."
    );
    let (max_input, input_cents, output_cents, basis) = match (lane, model) {
        // Default global tier, no implicit cache writes. Long-context rates
        // for the entire input and output plus 10% regional premium margin.
        (OPENAI, "gpt-6.3-astra") => (
            922_000,
            1760,
            6600,
            "Standard, medium effort, long context plus 10% margin, explicit caching without breakpoints",
        ),
        // Reserve 2^20 to cover either interpretation of the documented 1M
        // context and charge peak cache-miss rates even off peak.
        (DEEPSEEK, "deepseek-flash") => (1_048_576, 30, 120, "Peak, cache miss, non-thinking"),
        (DEEPSEEK, "deepseek-v4-pro") => (1_048_576, 132, 396, "Peak, cache miss, non-thinking"),
        _ => bail!("No reviewed direct API tariff for this model."),
    };
    Ok(Tariff {
        max_input,
        input_cents,
        output_cents,
        basis,
    })
}

impl Tariff {
    pub fn quote(&self, model: &str) -> Quote {
        // cents per million tokens / 100 = USD micros per token.
        // Pinned context and output limits keep all terms within i64.
        let amount = self.max_input * self.input_cents + i64::from(OUTPUT) * self.output_cents;
        Quote {
            model: model.into(),
            ceiling_micros: (amount + 99) / 100,
            max_output_tokens: OUTPUT,
        }
    }
}

pub(crate) fn quote(root: &Path, lane: &str) -> Result<Quote> {
    ensure!(cfg!(windows), "Paid text requires the Windows supervisor.");
    let settings = receipt(root, lane)?.context("Configure a direct API account first.")?;
    ensure!(
        settings.allow_private,
        "Private text access is disabled for this API."
    );
    Ok(rate(lane, &settings.model, now())?.quote(&settings.model))
}
