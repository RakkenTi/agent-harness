//! Closed, session-bound speech and prototype requests. The native caller
//! owns consent and budget checks. A quote alone never initiates generation.
use super::*;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

const QUOTE: &str =
    "Could not confirm a single supported run and its credit cost. No generation was requested.";
const REVIEW: &str = "Review a fresh estimate for this exact selection before continuing.";
const UNKNOWN: &str = "The provider did not confirm this request. Credits may have been spent. Check your account before trying again.";
const VOICE: &str = "Choose an available stock or public library voice from the current list.";
const SPEECH: &str = "eleven_v4";
pub(super) const MESH: &str = "meshy-t3";

#[derive(Default)]
pub(super) struct State {
    voices: Vec<String>,
    quote: Option<(Instant, [u8; 32])>,
}
impl State {
    pub(super) fn replace_voices(&mut self, items: &[Item]) {
        self.quote = None;
        self.voices = items.iter().filter_map(|i| i.choice.clone()).collect();
    }
    fn consume(&mut self) -> Outcome<[u8; 32]> {
        let (issued, binding) = self.quote.take().ok_or(REVIEW)?;
        if issued.elapsed() >= Duration::from_secs(120) {
            return Err(REVIEW);
        }
        Ok(binding)
    }
}

#[cfg(test)]
#[test]
fn stale_quote_or_refreshed_voice_inventory_cannot_be_reused() {
    let mut state = State::default();
    state.quote = Some((Instant::now() - Duration::from_secs(120), [1; 32]));
    assert_eq!(state.consume(), Err(REVIEW));
    assert!(state.quote.is_none());
    state.quote = Some((Instant::now(), [2; 32]));
    state.replace_voices(&[]);
    assert_eq!(state.consume(), Err(REVIEW));
}

pub(super) fn speech_args(text: &str, voice: &str, estimate: bool) -> Value {
    let mut args = json!({"model_id":SPEECH,"prompt":text,"voice_id":voice,"generations_count":1});
    if estimate {
        args["estimate_only"] = json!(true);
    }
    args
}

pub(super) fn plan_args() -> Value {
    json!({"source":"text","purpose":"game_asset","quantity":1,"ai_model":MESH,
        "textured":false,"geometry_resolution":"standard"})
}

pub(super) fn preview_args(text: &str, id: &str) -> Value {
    json!({"ai_model":MESH,"prompt":text,"request_id":id})
}

fn empty(v: &Value) -> bool {
    v.is_null() || v.as_array().is_some_and(Vec::is_empty)
}

fn cost(v: &Value) -> Outcome<u64> {
    v.as_u64()
        .filter(|n| (1..=100_000).contains(n))
        .ok_or(QUOTE)
}

fn speech_cost(v: &Value) -> Outcome<u64> {
    let estimate = &v["estimate"];
    if estimate["generations_count"] != 1
        || !empty(&estimate["blocking_errors"])
        || !v["error_message"].is_null()
        || !v["flow_id"].is_null()
        || !empty(&v["session_ids"])
        || !empty(&v["results"])
        || !empty(&v["generations"])
        || v["has_failures"] == true
        || estimate.get("model_id").is_some_and(|id| id != SPEECH)
    {
        return Err(QUOTE);
    }
    cost(&estimate["credits"])
}

fn mesh_cost(v: &Value) -> Outcome<u64> {
    let [step] = v["steps"].as_array().ok_or(QUOTE)?.as_slice() else {
        return Err(QUOTE);
    };
    let total = cost(&v["max_total_credits"])?;
    if !matches!(
        v["status"].as_str(),
        Some("ready" | "planned" | "ok" | "ready_to_create")
    ) || v["quantity"] != 1
        || v["enough_credits"] != true
        || results::count(&v["balance"]).map_err(|_| QUOTE)? < total
        || cost(&v["total_credits"])? != total
        || cost(&step["credits"])? != total
        || !empty(&v["not_available_here"])
        || !empty(&v["plan_limits"])
        || !empty(&v["options"])
        || !step["only_if"].is_null()
        || step["tool"] != "text_to_3d_preview"
        || step["arguments"]["ai_model"] != MESH
    {
        return Err(QUOTE);
    }
    // The planner's arguments are data only. Accept exact defaults or
    // inert placeholders. Never copy them into the submission.
    for (key, value) in step["arguments"].as_object().ok_or(QUOTE)? {
        let valid = match key.as_str() {
            "ai_model" => value == MESH,
            "prompt" => value == "{{prompt}}" || value == "{{text}}",
            "request_id" => value == "{{request_id}}",
            "geometry_resolution" => value == "standard",
            "topology" => value == "quad",
            "target_polycount" => value == 7500,
            "add_low_poly" | "auto_size" => value == false,
            _ => false,
        };
        if !valid {
            return Err(QUOTE);
        }
    }
    Ok(total)
}

// Meshy also serves a catalog with no planner. Its balance response
// prices untextured geometry by explicit model. The generic preview
// price is for the provider's default model and cannot price this one.
fn geometry_cost(v: &Value) -> Outcome<u64> {
    let prices = &v["prices"];
    let total = cost(&prices["geometry"][MESH])?;
    if results::count(&v["balance"]).map_err(|_| QUOTE)? < total
        || prices
            .get("geometry_resolution")
            .is_some_and(|r| !r.is_object() || r.get("standard").is_some_and(|v| v != 0))
    {
        return Err(QUOTE);
    }
    Ok(total)
}

fn receipt(provider: Provider, v: &Value, token: &str, session: Option<&str>) -> Outcome<Receipt> {
    let (kind, field) = match provider {
        Provider::ElevenLabs => {
            if !v["error_message"].is_null()
                || !v["estimate"].is_null()
                || v["has_failures"] == true
                || v.get("status").is_some_and(|status| {
                    !matches!(
                        status.as_str(),
                        Some(
                            "submitted"
                                | "pending"
                                | "running"
                                | "started"
                                | "in_progress"
                                | "processing"
                                | "completed"
                                | "success"
                                | "succeeded"
                        )
                    )
                })
                || v.get("summary").is_some_and(|s| {
                    s["failed"] != 0 || s["generations_started"] != 1 || s["nodes_run"] != 1
                })
                || v.get("results").is_some_and(|r| {
                    !r.as_array()
                        .is_some_and(|a| a.len() == 1 && a[0]["success"] == true)
                })
                || v.get("session_ids").is_some_and(|r| {
                    !r.as_array()
                        .is_some_and(|a| a.len() == 1 && a[0].is_string())
                })
            {
                return Err(UNKNOWN);
            }
            ("speech", "flow_id")
        }
        Provider::Meshy if v["status"] == "CREATED" && v["task_type"] == "text-to-3d-preview" => {
            ("model", "task_id")
        }
        _ => return Err(UNKNOWN),
    };
    let id = v[field].as_str().ok_or(UNKNOWN)?;
    if !(8..=64).contains(&id.len())
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        || id.contains(token)
        || session.is_some_and(|s| id.contains(s))
    {
        return Err(UNKNOWN);
    }
    Ok(Receipt {
        id: id.to_owned(),
        kind: kind.to_owned(),
    })
}

impl Session {
    fn selection(
        &self,
        state: &State,
        token: &str,
        text: &str,
        voice: Option<&str>,
    ) -> Outcome<(&'static str, [u8; 32])> {
        let (tool, limits) = self.tools.generate.as_ref().ok_or(UNAVAILABLE)?;
        if text.trim() != text
            || !limits.contains(&text.chars().count())
            || text
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
            || text.contains(token)
            || self.wire.session().is_some_and(|s| text.contains(s))
        {
            return Err("Use one line of text within the supported length.");
        }
        match (self.wire.provider, voice) {
            (Provider::ElevenLabs, Some(id)) if state.voices.iter().any(|v| v == id) => {}
            (Provider::Meshy, None) => {}
            (Provider::ElevenLabs, _) => return Err(VOICE),
            _ => return Err(UNAVAILABLE),
        }
        let mut hash = Sha256::new();
        hash.update(tool.as_bytes());
        hash.update(voice.unwrap_or_default().as_bytes());
        hash.update(text.as_bytes());
        Ok((tool, hash.finalize().into()))
    }

    pub(in super::super) fn estimate(
        &self,
        http: &dyn Http,
        token: &str,
        text: &str,
        voice: Option<&str>,
    ) -> Outcome<u64> {
        let mut state = self.generation.try_lock().map_err(|_| REVIEW)?;
        state.quote = None;
        let (tool, binding) = self.selection(&state, token, text, voice)?;
        let price = match self.wire.provider {
            Provider::ElevenLabs => {
                let args = speech_args(text, voice.ok_or(VOICE)?, true);
                speech_cost(&self.wire.call(http, token, tool, args)?)?
            }
            Provider::Meshy if self.tools.plan => {
                mesh_cost(&self.wire.call(http, token, "plan_job", plan_args())?)?
            }
            Provider::Meshy => {
                let balance = self.tools.balance.ok_or(UNAVAILABLE)?;
                geometry_cost(&self.wire.call(http, token, balance, json!({}))?)?
            }
            Provider::Suno => return Err(UNAVAILABLE),
        };
        state.quote = Some((Instant::now(), binding));
        Ok(price)
    }

    pub(in super::super) fn generate(
        &self,
        http: &dyn Http,
        token: &str,
        text: &str,
        voice: Option<&str>,
    ) -> Outcome<Receipt> {
        let mut state = self.generation.try_lock().map_err(|_| REVIEW)?;
        // Consume before any effect, including an ambiguous network error.
        let binding = state.consume()?;
        let (tool, key) = self.selection(&state, token, text, voice)?;
        if key != binding {
            return Err(REVIEW);
        }
        let args = match self.wire.provider {
            Provider::ElevenLabs => speech_args(text, voice.ok_or(VOICE)?, false),
            Provider::Meshy => preview_args(text, &Uuid::new_v4().to_string()),
            Provider::Suno => return Err(UNAVAILABLE),
        };
        self.wire
            .call(http, token, tool, args)
            .and_then(|v| receipt(self.wire.provider, &v, token, self.wire.session()))
            .map_err(|e| match e {
                SIGN_IN | PERMISSION => e,
                _ => UNKNOWN,
            })
    }
}
