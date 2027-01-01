use super::*;
use serde::{Deserialize, Deserializer, de};
use std::fmt;

// serde_json::Value normally gives the last occurrence of a key precedence.
// A duplicate id, error flag, scope or amount must invalidate the whole reply.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("bounded JSON")
            }
            fn visit_map<M: de::MapAccess<'de>>(self, mut src: M) -> Result<Unique, M::Error> {
                let mut obj = serde_json::Map::new();
                while let Some(k) = src.next_key::<String>()? {
                    if obj.len() >= 4096 || obj.contains_key(&k) {
                        return Err(de::Error::custom("invalid field"));
                    }
                    obj.insert(k, src.next_value::<Unique>()?.0);
                }
                Ok(Unique(Value::Object(obj)))
            }
            fn visit_seq<S: de::SeqAccess<'de>>(self, mut src: S) -> Result<Unique, S::Error> {
                let mut list = Vec::new();
                while let Some(item) = src.next_element::<Unique>()? {
                    if list.len() >= 4096 {
                        return Err(de::Error::custom("oversized list"));
                    }
                    list.push(item.0);
                }
                Ok(Unique(Value::Array(list)))
            }
            fn visit_unit<E>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_str<E>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(Value::from(v)))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(Value::from(v)))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(Value::from(v)))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Unique, E> {
                Ok(Unique(Value::from(v)))
            }
            fn visit_bool<E>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(Value::from(v)))
            }
        }
        d.deserialize_any(Visitor)
    }
}

pub(super) fn json(text: &str) -> Outcome<Value> {
    serde_json::from_str::<Unique>(text)
        .map(|v| v.0)
        .map_err(|_| INVALID)
}

fn stream(body: &str) -> Outcome<Value> {
    let mut data = String::new();
    let mut answer = None;
    let mut events = 0;
    // Only this POST's single response is accepted. Never reconnect on an
    // SSE retry directive, or follow links or server-to-client requests.
    let normalized = body
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    for (number, line) in normalized.split_terminator('\n').enumerate() {
        if number >= 16384 {
            return Err(INVALID);
        }
        if line.is_empty() {
            if data.trim().is_empty() {
                data.clear();
                continue;
            }
            events += 1;
            if events > 128 || answer.is_some() {
                return Err(INVALID);
            }
            let value = json(&data)?;
            data.clear();
            if value["jsonrpc"] == "2.0"
                && value.get("id").is_none()
                && value.get("result").is_none()
                && value.get("error").is_none()
                && matches!(
                    value["method"].as_str(),
                    Some("notifications/progress" | "notifications/message")
                )
            {
                continue;
            }
            answer = Some(value);
            continue;
        }
        let (key, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match key {
            "data" => {
                data.push_str(value);
                data.push('\n');
            }
            "" | "id" | "retry" => {}
            "event" if matches!(value, "" | "message") => {}
            _ => return Err(INVALID),
        }
    }
    if !data.is_empty() {
        return Err(INVALID);
    }
    answer.ok_or(INVALID)
}

pub(super) fn envelope(reply: &Reply, id: u64) -> Outcome<Value> {
    let value = match mime(reply).to_ascii_lowercase().as_str() {
        "application/json" => json(&reply.body)?,
        "text/event-stream" => stream(&reply.body)?,
        _ => return Err(INVALID),
    };
    if value["jsonrpc"] != "2.0"
        || value["id"].as_u64() != Some(id)
        || value.get("method").is_some()
        || value.get("result").is_some() == value.get("error").is_some()
    {
        return Err(INVALID);
    }
    Ok(value)
}

fn access(code: &Value) -> Option<&'static str> {
    match code.as_str()? {
        "insufficient_scope" | "scope_not_granted" | "forbidden" => Some(PERMISSION),
        "invalid_token" | "token_expired" | "unauthorized" => Some(SIGN_IN),
        _ => None,
    }
}

fn error(value: &Value) -> &'static str {
    let auth = &value["_meta"]["mcp/www_authenticate"];
    let challenge = auth.as_str().or_else(|| auth[0].as_str());
    if let Some(v) = challenge {
        return if v.contains("insufficient_scope") {
            PERMISSION
        } else {
            SIGN_IN
        };
    }
    for code in [
        &value["code"],
        &value["data"]["code"],
        &value["error"],
        &value["error"]["code"],
        &value["structuredContent"]["code"],
        &value["structuredContent"]["error"],
        &value["structuredContent"]["error"]["code"],
    ] {
        if let Some(message) = access(code) {
            return message;
        }
    }
    // Legacy tools sometimes encode a machine-readable failure in the
    // sole text block. Never interpret arbitrary prose or show that block.
    if let Some([entry]) = value["content"].as_array().map(Vec::as_slice)
        && entry["type"] == "text"
        && let Some(text) = entry["text"].as_str().filter(|s| s.len() <= 4096)
        && let Ok(object) = json(text)
    {
        for code in [&object["code"], &object["error"], &object["error"]["code"]] {
            if let Some(message) = access(code) {
                return message;
            }
        }
    }
    "The account service declined the operation."
}

pub(super) fn result(mut envelope: Value) -> Outcome<Value> {
    if let Some(err) = envelope.get("error") {
        return Err(error(err));
    }
    let result = envelope["result"].take();
    if !result.is_object()
        || result.get("inputRequests").is_some()
        || result.get("requestState").is_some()
    {
        return Err(INVALID);
    }
    Ok(result)
}

pub(super) fn payload(mut result: Value) -> Outcome<Value> {
    if result.get("isError").is_some_and(|v| v != false)
        || !result["error"].is_null()
        || !result["_meta"]["mcp/www_authenticate"].is_null()
    {
        return Err(error(&result));
    }
    let value = if let Some(v) = result.get_mut("structuredContent") {
        v.take()
    } else {
        let [item] = result["content"].as_array().ok_or(INVALID)?.as_slice() else {
            return Err(INVALID);
        };
        if item["type"] != "text" {
            return Err(INVALID);
        }
        json(item["text"].as_str().ok_or(INVALID)?)?
    };
    if !value.is_object() {
        return Err(INVALID);
    }
    if !value["error"].is_null() || value["success"] == false || value["isError"] == true {
        return Err(error(&value));
    }
    Ok(value)
}
