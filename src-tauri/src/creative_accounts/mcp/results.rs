//! Project only bounded display data. In particular, no provider descriptions,
//! instructions, lyrics, prompts, media, account IDs or URLs leave this layer.
use super::*;
use std::collections::HashSet;

pub(super) fn count(v: &Value) -> Outcome<u64> {
    v.as_u64()
        .filter(|n| *n <= 9_007_199_254_740_991)
        .ok_or(INVALID)
}

fn amount(fields: &[&Value]) -> Outcome<Option<u64>> {
    let mut result = None;
    for field in fields.iter().filter(|v| !v.is_null()) {
        let n = count(field)?;
        if result.is_some_and(|prior| prior != n) {
            return Err(INVALID);
        }
        result = Some(n);
    }
    Ok(result)
}

pub(super) fn balance(provider: Provider, v: &Value) -> Outcome<Balance> {
    match provider {
        Provider::Meshy => Ok(Balance {
            remaining: Some(count(&v["balance"])?),
            limit: None,
            unit: "credits".into(),
        }),
        Provider::Suno => {
            // account-usage also reports unrelated feature, download and
            // Visuals limits. Never infer a song balance from any of those.
            let account = &v["suno_account"];
            if !account.is_object() {
                return Err(INVALID);
            }
            let mut balances = vec![
                &account["credits_remaining"],
                &account["song_credits_remaining"],
                &account["credit_balance"],
                &account["song_credit_balance"],
                &account["remaining_credits"],
                &account["credits_left"],
            ];
            let mut limits = vec![&account["credit_limit"], &account["song_credit_limit"]];
            for kind in ["song_credits", "credits"] {
                let field = &account[kind];
                if field.is_object() {
                    balances.extend([&field["remaining"], &field["balance"]]);
                    limits.push(&field["limit"]);
                } else if !field.is_null() {
                    balances.push(field);
                }
            }
            let remaining = amount(&balances)?;
            let limit = amount(&limits)?;
            Ok(Balance {
                remaining,
                limit,
                unit: "song credits".into(),
            })
        }
        Provider::ElevenLabs => Err(UNAVAILABLE),
    }
}

fn label(text: &Value, fallback: &str, token: &str, session: Option<&str>) -> String {
    let s = text.as_str().unwrap_or_default().trim();
    let plain = |s: &str| {
        s.chars()
            .all(|c| c.is_alphanumeric() || " -_'’(),!&+–—".contains(c))
    };
    if s.is_empty()
        || s.len() > 384
        || s.chars().count() > 96
        || !plain(s)
        || s.contains(token)
        || session.is_some_and(|id| s.contains(id))
        || s.split_whitespace().any(|part| part.len() >= 40)
        || Uuid::parse_str(s).is_ok()
    {
        return fallback.into();
    }
    let lower = s.to_ascii_lowercase();
    if [
        "bearer ",
        "api key",
        "api_key",
        "password",
        "sk_",
        "sk-",
        "msy_",
        "ignore previous",
        "ignore all",
        "system prompt",
        "instructions",
        "click here",
        "authorization",
        "http",
    ]
    .iter()
    .any(|flag| lower.contains(flag))
    {
        return fallback.into();
    }
    s.into()
}

fn rows<'a>(v: &'a Value, keys: &[&str]) -> Outcome<&'a [Value]> {
    let mut found = keys.iter().filter_map(|key| v.get(*key));
    let list = found.next().and_then(Value::as_array).ok_or(INVALID)?;
    if found.next().is_some() || list.len() > 100 {
        return Err(INVALID);
    }
    Ok(list)
}

fn song_id(v: &Value, token: &str, session: Option<&str>) -> Outcome<String> {
    let s = v.as_str().filter(|s| s.len() == 36).ok_or(INVALID)?;
    let id = Uuid::parse_str(s).map_err(|_| INVALID)?;
    let canonical = id.to_string();
    if id.is_nil()
        || !s.eq_ignore_ascii_case(&canonical)
        || canonical.eq_ignore_ascii_case(token)
        || session.is_some_and(|v| canonical.eq_ignore_ascii_case(v))
    {
        return Err(INVALID);
    }
    Ok(canonical)
}

pub(super) fn songs(
    v: &Value,
    created: bool,
    token: &str,
    session: Option<&str>,
) -> Outcome<Vec<Song>> {
    if created
        && matches!(
            v["status"].as_str(),
            Some("failed" | "error" | "canceled" | "cancelled")
        )
    {
        return Err(INVALID);
    }
    let ids = if created {
        v.get("clip_ids")
            .map(|list| {
                let [a, b] = list.as_array().ok_or(INVALID)?.as_slice() else {
                    return Err(INVALID);
                };
                Ok([song_id(a, token, session)?, song_id(b, token, session)?])
            })
            .transpose()?
    } else {
        None
    };
    let keys = ["items", "clips", "songs", "data"];
    if let Some([a, b]) = &ids {
        if a == b {
            return Err(INVALID);
        }
        if keys.iter().all(|k| v.get(*k).is_none()) {
            return Ok([a, b]
                .into_iter()
                .map(|id| Song {
                    id: id.clone(),
                    title: "Untitled".into(),
                    status: "submitted".into(),
                })
                .collect());
        }
    }
    let entries = rows(v, &keys)?;
    if created && entries.len() != 2 {
        return Err(INVALID);
    }
    let mut seen = HashSet::new();
    let mut songs = vec![];
    for (i, entry) in entries.iter().take(PAGE_SIZE).enumerate() {
        let id = song_id(entry.get("id").unwrap_or(&entry["clip_id"]), token, session)?;
        if entry.get("clip_id").is_some() && song_id(&entry["clip_id"], token, session)? != id {
            return Err(INVALID);
        }
        if !seen.insert(id.clone()) || ids.as_ref().is_some_and(|ids| ids[i] != id) {
            return Err(INVALID);
        }
        let title = entry.get("title").unwrap_or(&entry["metadata"]["title"]);
        let status = match entry["status"].as_str() {
            Some("failed" | "error" | "canceled" | "cancelled") if created => return Err(INVALID),
            Some(
                s @ ("queued" | "pending" | "processing" | "submitted" | "streaming" | "complete"
                | "error" | "failed" | "canceled"),
            ) => s,
            None if created => "submitted",
            _ => "unknown",
        };
        songs.push(Song {
            id,
            title: label(title, "Untitled", token, session),
            status: status.into(),
        });
    }
    Ok(songs)
}

pub(super) fn items(
    tool: &str,
    v: &Value,
    token: &str,
    session: Option<&str>,
) -> Outcome<Vec<Item>> {
    let tasks = tool == "list_tasks";
    if tasks && v.get("tasks") == Some(&Value::Null) && v["total"] == 0 {
        return Ok(vec![]);
    }
    let entries = if tasks {
        rows(v, &["tasks"])?
    } else {
        rows(v, &["voices", "items"])?
    };
    let mut out = vec![];
    let mut choices = HashSet::new();
    for (i, entry) in entries.iter().take(PAGE_SIZE).enumerate() {
        if !entry.is_object() {
            return Err(INVALID);
        }
        let (label, status) = if tasks {
            let kind = match entry["task_type"].as_str() {
                Some("text-to-3d-preview") => "Text to 3D preview",
                Some("text-to-3d-refine") => "Text to 3D refinement",
                Some("image-to-3d") => "Image to 3D",
                Some("retexture") => "Retexture",
                Some("text-to-image") => "Text to image",
                Some("image") => "Image",
                _ => "Model",
            };
            let state = match entry["status"].as_str() {
                Some("CREATING") => "creating",
                Some("PENDING") => "pending",
                Some("IN_PROGRESS") => "in progress",
                Some("SUCCEEDED") => "succeeded",
                Some("FAILED") => "failed",
                Some("CANCELED") => "canceled",
                _ => "unknown",
            };
            (format!("{} · {kind}", i + 1), state)
        } else {
            if !entry["name"].is_string() {
                return Err(INVALID);
            }
            let display = label(&entry["name"], &format!("Voice {}", i + 1), token, session);
            let state = match entry["category"].as_str() {
                _ if entry["needs_verification"] == true => "needs verification",
                Some(s @ ("premade" | "cloned" | "generated" | "professional" | "library")) => s,
                _ => "listed",
            };
            (display, state)
        };
        // Only a stock or public library voice returned by this exact
        // inventory call may be selected for speech. A workspace's own
        // voices can be listed but never used as a source of render IDs.
        let choice = entry["voice_id"].as_str().filter(|id| {
            tool == "creative_list_voices"
                && matches!(status, "premade" | "library")
                && [
                    "needs_verification",
                    "is_private",
                    "private",
                    "disabled",
                    "is_disabled",
                    "is_owner",
                ]
                .iter()
                .all(|k| entry.get(*k).is_none_or(|v| v == false))
                && entry.get("visibility").is_none_or(|v| v == "public")
                && [
                    "available",
                    "is_public",
                    "public",
                    "verified",
                    "is_verified",
                ]
                .iter()
                .all(|k| entry.get(*k).is_none_or(|v| v == true))
                && id.len() == 20
                && id.bytes().all(|c| c.is_ascii_alphanumeric())
                && !id.contains(token)
                && !session.is_some_and(|s| id.contains(s))
                && !label.contains(*id)
        });
        if choice.is_some_and(|id| !choices.insert(id)) {
            return Err(INVALID);
        }
        out.push(Item {
            label,
            status: status.into(),
            choice: choice.map(str::to_owned),
        })
    }
    Ok(out)
}
