//! Only native adapters can supply route evidence. A passive preview never starts a process.
use crate::providers::{self, Availability, Evidence};
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::Path;
#[cfg(windows)]
mod account;
#[cfg(windows)]
pub(crate) use account::{authenticate, cached as subscription_offers, refresh};
#[cfg(windows)]
pub(crate) mod native;

// The portable host has no per-project Astra selector for the native lane.
// This is also the selector checked when issuing its subscription evidence.
#[cfg(not(windows))]
pub(crate) const PORTABLE_NATIVE_EFFORT: &str = "medium";
pub(crate) fn restrict(cmd: &mut std::process::Command) {
    for name in [
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "OPENAI_BASE_URL",
        "OPENAI_API_BASE",
        "OPENAI_ORG_ID",
        "OPENAI_PROJECT_ID",
    ] {
        cmd.env_remove(name);
    }
    cmd.args([
        "-c",
        r#"forced_login_method="chatgpt""#,
        "-c",
        r#"model_provider="openai""#,
    ]);
}

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
pub(crate) fn offers(root: &Path, project: &str, at: i64) -> Vec<Evidence> {
    #[cfg(windows)]
    let mut list = account::cached(root, at);
    #[cfg(windows)]
    for id in providers::direct::LANES {
        if let Ok(quote) = crate::direct_api::quote(root, id) {
            list.push(providers::direct::offer(id, quote, at));
        }
    }
    #[cfg(not(windows))]
    let mut list = crate::portable::account::cached(root, at);
    if !project.is_empty() && crate::local_model::eligible(root, project, true) {
        list.push(Evidence::subscription(
            "local-gguf",
            at,
            true,
            vec!["text".into()],
        ));
    }
    list
}

pub(crate) fn settings(root: &Path, db: &Connection, request: Value) -> Result<Value> {
    let at = now();
    #[cfg(windows)]
    if request["op"] == "editPreview" {
        let tx = crate::store::Tx(db.unchecked_transaction()?, root);
        return crate::plan::provider::review::preview(&tx, &request);
    }
    if request["op"] == "budget" {
        // A ledger inspection never touches the account cache or model files.
        return providers::settings_with_evidence(db, request, &[], at);
    }
    let project = request["project"].as_str().unwrap_or_default();
    let list = offers(root, project, at);
    #[cfg(windows)]
    if request["op"] == "preview" {
        return native::preview(root, db, request, &list, at);
    }
    #[cfg(windows)]
    let code_permission = providers::direct::grant_scope(db, &request, &list)?;
    let mut request = request;
    if request["op"] == "get" || request["op"] == "save" {
        request.as_object_mut().unwrap().remove("project");
    }
    let mut row = providers::settings_with_evidence(db, request, &list, at)?;
    #[cfg(windows)]
    if let Some(permission) = code_permission {
        row["codePermission"] = json!(permission);
    }
    if let Some(lanes) = row["lanes"].as_array_mut() {
        for lane in lanes {
            #[cfg(windows)]
            if lane["id"] == "native" {
                lane["model"] = json!("GPT-6.3 Astra");
                lane["effort"] = json!("Worker setting");
                lane["reason"] = json!("Preview a worker to check its configured Astra mode");
                continue;
            }
            if let Some(id @ ("deepseek-api" | "openai-astra")) = lane["id"].as_str() {
                let setup = crate::direct_api::routing_setup(root, id);
                #[cfg(windows)]
                {
                    let quote = list.iter().find(|e| e.lane == id).and_then(|e| e.direct.as_ref());
                    let deepseek = id == "deepseek-api";
                    if deepseek {
                        lane["effort"] = json!("Non-thinking");
                    }
                    lane["supportsDirect"] = json!(true);
                    if let Some(q) = quote.filter(|q| setup["model"] == q.model && setup["private"] == true) {
                        lane["localReservationMicros"] = json!(q.ceiling_micros);
                        if lane["available"] == true {
                            lane["reason"] = json!("Confirm each request, model and local reservation at launch. Editing up to three text files requires project approval.");
                        }
                    } else {
                        lane["available"] = json!(false);
                        lane["reason"] = json!(if setup["private"] == true {
                            "No current local price reservation. Check the app version and date."
                        } else {
                            "No enforceable prepaid spending bound. Paid briefs require private text setup and separate approval."
                        });
                    }
                }
                lane["directSetup"] = setup;
                #[cfg(windows)]
                continue;
            }
            #[cfg(unix)]
            if lane["id"]=="native" {
                lane["model"]=json!("GPT-6.3 Astra");
                lane["provider"]=json!("ChatGPT via Codex");
                lane["effort"]=json!(PORTABLE_NATIVE_EFFORT);
            }
            if lane["available"] == true {
                if lane["id"] == "local-gguf" {
                    lane["reason"] = json!("Text only. Hashes, isolation and consent are checked at launch.");
                }
                continue;
            }
            let id = lane["id"].as_str().unwrap_or_default();
            if !list.iter().any(|e| e.lane == id) {
                lane["reason"] = json!(match id {
                    "local-gguf" => "Requires a verified local model for this project",
                    "google-neon" => "Google subscription payer unverified",
                    "deepseek-api" | "openai-astra" => "No enforceable request spending bound",
                    _ if cfg!(windows) => "Check ChatGPT allowance and model support",
                    _ => "Subscription coverage unconfirmed on this platform",
                });
            }
        }
    }
    Ok(row)
}

/// A login or model catalog alone does not establish remaining plan coverage.
/// The subscription lane is restricted to a personal ChatGPT login with fresh
/// native limit data and no metered fallback credit pool.
pub(crate) fn subscription(
    auth: &Value,
    limits: &Value,
    selectors: &[String],
    at: i64,
) -> (Vec<Evidence>, Value) {
    let bucket = &limits["rateLimits"];
    let user = &auth["account"];
    let plan = user["planType"].as_str().unwrap_or_default();
    let signed = user["type"] == "chatgpt"
        && matches!(plan, "plus" | "pro" | "free" | "go" | "prolite" | "promax")
        && bucket["limitId"] == "codex"
        && bucket["planType"] == plan;
    let mut windows = Vec::new();
    let mut exhausted = None;
    let mut valid = signed && !bucket["primary"].is_null();
    for k in ["primary", "secondary"] {
        let row = &bucket[k];
        if row.is_null() {
            continue;
        }
        let Some((used, reset)) = row["usedPercent"]
            .as_i64()
            .filter(|n| (0..=100).contains(n))
            .zip(
                row["resetsAt"]
                    .as_i64()
                    .and_then(|s| s.checked_mul(1000))
                    .filter(|n| *n > at),
            )
        else {
            valid = false;
            continue;
        };
        windows
            .push(json!({"key":k,"used":used,"reset":reset,"minutes":row["windowDurationMins"]}));
        if used == 100 {
            exhausted = Some(reset.max(exhausted.unwrap_or(0)))
        }
    }
    let credits = &bucket["credits"];
    let unmetered = credits["hasCredits"] == false
        && credits["unlimited"] == false
        && (credits["balance"].is_null()
            || credits["balance"].as_str().is_some_and(|amount| {
                let (whole, part) = amount.split_once('.').unwrap_or((amount, "0"));
                whole == "0" && !part.is_empty() && part.bytes().all(|v| v == b'0')
            }));
    let status = if !valid {
        "Unconfirmed sign-in or allowance"
    } else if exhausted.is_some() {
        "Plan limit reached"
    } else if !bucket["rateLimitReachedType"].is_null() {
        "Check the account limit before resuming"
    } else if !unmetered {
        "Cannot rule out use of extra credits"
    } else if selectors.is_empty() {
        "Native Astra modes unconfirmed"
    } else {
        "ChatGPT allowance available. Model execution remains unconfirmed until a receipt arrives."
    };
    let expiry = windows
        .iter()
        .filter_map(|w| w["reset"].as_i64())
        .min()
        .unwrap_or(at + 60000)
        .min(at + 60000);
    let mut out = Vec::new();
    let lanes = providers::astra_lanes();
    #[cfg(not(windows))]
    let lanes = lanes.chain(std::iter::once(("native", PORTABLE_NATIVE_EFFORT)));
    for (id, selector) in lanes {
        let mut e = Evidence::subscription(id, at, true, vec!["text".into(), "tools".into()]);
        e.valid_until = expiry;
        if !valid {
            e.status = Availability::Unknown
        } else if exhausted.is_some() {
            e.status = Availability::Exhausted;
            e.reset_at = exhausted
        } else if !bucket["rateLimitReachedType"].is_null() || !unmetered || selectors.is_empty() {
            e.status = Availability::Unknown
        } else if !selectors.iter().any(|s| s == selector) {
            e.status = Availability::Unavailable
        }
        out.push(e);
    }
    (
        out,
        json!({"checkedAt":at,"windows":windows,"status":status,"signedIn":signed}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_plan_variants_need_an_exact_bucket_match_and_no_extra_funds() {
        let auth = json!({"account":{"type":"chatgpt","planType":"promax"}});
        let mut limits = json!({"rateLimits":{"limitId":"codex","planType":"promax","primary":{"usedPercent":10,"resetsAt":500},"credits":{"hasCredits":false,"unlimited":false,"balance":"0.0"}}});
        let eligible = |input: &Value| {
            subscription(&auth, input, &["medium".to_string()], 1).0[0].status
                == Availability::Ready
        };
        assert!(eligible(&limits));
        limits["rateLimits"]["planType"] = json!("pro");
        assert!(!eligible(&limits));
        limits["rateLimits"]["planType"] = json!("promax");
        for amount in ["0.01", "-0", "", "0.0.", "unconfirmed"] {
            limits["rateLimits"]["credits"]["balance"] = json!(amount);
            assert!(!eligible(&limits))
        }
    }
    #[test]
    fn coverage_needs_account_plan_and_fresh_quota_without_extra_credit() {
        let auth = json!({"account":{"type":"chatgpt","planType":"pro"}});
        let mut limits = json!({"rateLimits":{"limitId":"codex","planType":"pro","primary":{"usedPercent":42,"resetsAt":110},"credits":{"hasCredits":false,"unlimited":false}}});
        let status = |auth: &Value, limits: &Value, at| {
            subscription(auth, limits, &["medium".into()], at).0[0].status
        };
        assert!(status(&auth, &limits, 100000) == Availability::Ready);
        assert!(status(&auth, &limits, 110000) == Availability::Unknown);
        assert!(
            status(&json!({"account":{"type":"apiKey"}}), &limits, 100000) == Availability::Unknown
        );
        limits["rateLimits"]["credits"] = Value::Null;
        assert!(status(&auth, &limits, 100000) == Availability::Unknown);
        limits["rateLimits"]["credits"] = json!({"hasCredits":true,"unlimited":false});
        assert!(status(&auth, &limits, 100000) == Availability::Unknown);
        limits["rateLimits"]["secondary"] = json!({"usedPercent":100,"resetsAt":180});
        assert!(status(&auth, &limits, 100000) == Availability::Exhausted);
    }
}
