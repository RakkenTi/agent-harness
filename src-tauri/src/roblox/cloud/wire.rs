//! The only remote operations exposed by the panel. Resource names are
//! constructed here from a bound target. No URL, header or body passthrough.
use super::{Environment, Job, Kind, Receipt, Target, Upload, clean_token, decimal};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

pub(super) struct Request {
    pub verb: &'static str,
    pub path: String,
    pub content_type: String,
    pub body: Vec<u8>,
}
impl Request {
    fn get(path: String) -> Self {
        Self {
            verb: "GET",
            path,
            content_type: String::new(),
            body: Vec::new(),
        }
    }

    pub fn message(target: &Target, topic: &str, message: &str) -> Result<Self> {
        ensure!(
            clean_token(topic, 40) && crate::secrets::redact(topic) == topic,
            "Use up to 40 letters, digits, dashes or underscores for the topic."
        );
        // Keep the actual message legible in the native review dialog.
        ensure!(
            (1..=256).contains(&message.len())
                && message.trim() == message
                && message
                    .chars()
                    .all(|c| c.is_alphanumeric() || " .,;:?!'()+-_/".contains(c))
                && crate::secrets::redact(message) == message
                && crate::secrets::inspect(message.as_bytes()).is_ok(),
            "Use a single short test announcement without links, commands or credentials."
        );
        Ok(Self {
            verb: "POST",
            path: format!("/cloud/v2/universes/{}:publishMessage", target.universe_id),
            content_type: "application/json".into(),
            body: serde_json::to_vec(&json!({"topic":format!("AHDev-{topic}"),"message":message}))?,
        })
    }

    pub fn upload(target: &Target, kind: Kind, label: &str, file: &Upload) -> Result<Self> {
        let (verb, path, metadata) = match kind {
            Kind::Image => {
                ensure!(
                    file.extension == "png"
                        && (1..=50).contains(&label.len())
                        && label.trim() == label
                        && label
                            .chars()
                            .all(|c| c.is_alphanumeric() || " ._-".contains(c))
                        && crate::secrets::redact(label) == label,
                    "Use a short plain image name."
                );
                let creator = if target.group {
                    json!({"groupId":target.owner_id})
                } else {
                    json!({"userId":target.owner_id})
                };
                (
                    "POST",
                    "/assets/v1/assets".into(),
                    json!({
                        "assetType":"Image","displayName":label,"description":"Development image",
                        "creationContext":{"creator":creator,"expectedPrice":0,"assetPrivacy":"Restricted"}
                    }),
                )
            }
            Kind::Save | Kind::Publish => {
                ensure!(
                    matches!(file.extension, "rbxl" | "rbxlx"),
                    "Choose a Studio place export."
                );
                (
                    "PATCH",
                    format!("/assets/v1/assets/{}", target.place_id),
                    json!({
                        "assetType":"Place","assetId":target.place_id.parse::<u64>()?,
                        "published":kind==Kind::Publish
                    }),
                )
            }
            Kind::Message => bail!("Choose a place or image."),
        };
        let boundary = format!("harness-{}", crate::store::id());
        let mut body = format!(
            "--{boundary}\r\n\
             Content-Disposition: form-data; name=\"request\"\r\n\
             Content-Type: application/json\r\n\r\n{metadata}\r\n\
             --{boundary}\r\n\
             Content-Disposition: form-data; name=\"fileContent\"; filename=\"upload.{}\"\r\n\
             Content-Type: {}\r\n\r\n",
            file.extension, file.content_type
        )
        .into_bytes();
        body.extend_from_slice(&file.bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        Ok(Self {
            verb,
            path,
            content_type: format!("multipart/form-data; boundary={boundary}"),
            body,
        })
    }
}

pub(super) trait Api {
    fn send(&mut self, request: Request) -> Result<Value>;
}

const TARGET: &str = "Roblox returned a different experience, owner or place. Check the binding in Creator Dashboard.";
const RESULT: &str = "Roblox did not confirm the expected result. Check Creator Dashboard before taking further action.";
fn label(v: &Value) -> String {
    let label = v.as_str().unwrap_or_default();
    if label.len() <= 128
        && !label.is_empty()
        && label
            .chars()
            .all(|c| c.is_alphanumeric() || " .,-_()!?+&'".contains(c))
        && crate::secrets::redact(label) == label
    {
        label.to_owned()
    } else {
        "Name unavailable".into()
    }
}

// Display only inert fields. Neither descriptions nor service error messages
// are returned to a model, persisted, or used in subsequent requests.
pub(super) fn metadata(api: &mut impl Api, env: Environment, target: &Target) -> Result<Value> {
    let universe = format!("universes/{}", target.universe_id);
    let place = format!("{universe}/places/{}", target.place_id);
    let u = api.send(Request::get(format!("/cloud/v2/{universe}")))?;
    let (kind, other) = if target.group {
        ("group", "user")
    } else {
        ("user", "group")
    };
    let owner = format!("{kind}s/{}", target.owner_id);
    ensure!(
        u["path"] == universe
            && (u[kind] == owner || u[kind] == target.owner_id)
            && (u[other].is_null() || u[other] == ""),
        TARGET
    );
    let p = api.send(Request::get(format!("/cloud/v2/{place}")))?;
    ensure!(p["path"] == place, TARGET);
    let visibility = match u["visibility"].as_str() {
        Some("PUBLIC") => "PUBLIC",
        Some("PRIVATE") => "PRIVATE",
        _ => "UNKNOWN",
    };
    Ok(json!({
        "experience":label(&u["displayName"]), "place":label(&p["displayName"]),
        "visibility":visibility,"matches":visibility==env.visibility(),
        "root":p["root"].as_bool(),"serverSize":p["serverSize"].as_u64()
    }))
}

pub(super) fn guard(api: &mut impl Api, env: Environment, target: &Target) -> Result<()> {
    ensure!(
        metadata(api, env, target)?["matches"] == true,
        "The current visibility does not match the selected environment. No operation was sent."
    );
    Ok(())
}

pub(super) fn entry_path(target: &Target, fixture: &str) -> Result<String> {
    ensure!(
        clean_token(fixture, 40) && crate::secrets::redact(fixture) == fixture,
        "Enter a fixture name using 1–40 letters, digits, underscores or dashes."
    );
    Ok(format!(
        "universes/{}/data-stores/AgentHarnessDev/scopes/fixtures/entries/test-{fixture}",
        target.universe_id
    ))
}

// Keep structure and small test counters useful without returning player IDs,
// string contents, credential fields, attributes or user associations.
fn preview(v: &Value, depth: usize) -> Value {
    match v {
        Value::Number(n)
            if n.as_i64()
                .is_some_and(|x| (-999_999..=999_999).contains(&x)) =>
        {
            v.clone()
        }
        Value::Number(_) => json!("[number]"),
        Value::String(s) => json!(format!("[text · {} bytes]", s.len())),
        Value::Object(m) if depth < 3 => {
            let mut out = serde_json::Map::new();
            let mut hidden = 0;
            for (key, value) in m {
                let lower = key.to_ascii_lowercase();
                if out.len() >= 12
                    || !clean_token(key, 24)
                    || !key.as_bytes()[0].is_ascii_alphabetic()
                    || key.bytes().filter(u8::is_ascii_digit).count() > 5
                    || lower == "id"
                    || lower.ends_with("_id")
                    || key.ends_with("Id")
                    || key.ends_with("ID")
                    || [
                        "token", "secret", "password", "user", "auth", "key", "session", "email",
                        "player", "account", "cookie", "phone", "address",
                    ]
                    .iter()
                    .any(|term| lower.contains(term))
                    || crate::secrets::redact(key) != *key
                {
                    hidden += 1;
                } else {
                    out.insert(key.clone(), preview(value, depth + 1));
                }
            }
            if hidden > 0 {
                out.insert("[omitted]".into(), json!(hidden));
            }
            Value::Object(out)
        }
        Value::Array(a) if depth < 3 => {
            let mut out: Vec<_> = a.iter().take(8).map(|v| preview(v, depth + 1)).collect();
            if a.len() > 8 {
                out.push(json!(format!("[{} more]", a.len() - 8)));
            }
            Value::Array(out)
        }
        Value::Array(a) => json!(format!("[{} items]", a.len())),
        Value::Object(m) => json!(format!("[{} fields]", m.len())),
        Value::Bool(_) | Value::Null => v.clone(),
    }
}

pub(super) fn inspect(api: &mut impl Api, target: &Target, fixture: &str) -> Result<Value> {
    let path = entry_path(target, fixture)?;
    let v = api.send(Request::get(format!("/cloud/v2/{path}")))?;
    ensure!(
        v["path"] == path
            && v["id"] == format!("test-{fixture}")
            && v["state"] == "ACTIVE"
            && (v["users"].is_null() || v["users"].as_array().is_some_and(Vec::is_empty))
            && v.get("value").is_some(),
        "Only active test fixtures without user associations can be inspected."
    );
    let view = preview(&v["value"], 0);
    ensure!(
        serde_json::to_vec(&view)?.len() <= 8192,
        "This fixture exceeds the preview limit."
    );
    Ok(json!({"entry":format!("test-{fixture}"),"preview":view}))
}

fn operation(value: &Value) -> Result<&str> {
    let op = value["path"]
        .as_str()
        .and_then(|p| p.strip_prefix("operations/"))
        .context(RESULT)?;
    ensure!(
        clean_token(op, 200) && (value["operationId"].is_null() || value["operationId"] == op),
        RESULT
    );
    Ok(op)
}

pub(super) fn check(api: &mut impl Api, target: &Target, job: &Job) -> Result<Job> {
    let id = job
        .operation
        .as_deref()
        .context("No pending upload to check.")?;
    ensure!(clean_token(id, 200), RESULT);
    let result = api.send(Request::get(format!("/assets/v1/operations/{id}")))?;
    receipt(target, job, &result)
}

pub(super) fn receipt(target: &Target, job: &Job, value: &Value) -> Result<Job> {
    let id = operation(value)?;
    ensure!(
        job.kind != Kind::Message && job.operation.as_ref().is_none_or(|expected| expected == id),
        RESULT
    );
    let mut next = job.clone();
    next.operation = Some(id.to_owned());
    if !value["error"].is_null() {
        ensure!(value["done"] == true && value["response"].is_null(), RESULT);
        next.receipt = Receipt::Failed;
    } else if value["done"] == true {
        let result = &value["response"];
        let asset = result["path"]
            .as_str()
            .and_then(|p| p.strip_prefix("assets/"))
            .filter(|id| decimal(id))
            .context(RESULT)?;
        ensure!(
            result["assetId"].is_null() || result["assetId"] == asset,
            RESULT
        );
        let revision = result["revisionId"]
            .as_str()
            .filter(|id| decimal(id))
            .context(RESULT)?;
        if job.kind == Kind::Image {
            ensure!(result["assetType"] == "Image", RESULT);
        } else {
            ensure!(
                asset == target.place_id
                    && (result["assetType"].is_null() || result["assetType"] == "Place")
                    && result["isPublished"] == (job.kind == Kind::Publish),
                RESULT
            );
        }
        next.receipt = Receipt::Complete {
            asset: asset.into(),
            revision: revision.into(),
        };
    } else {
        ensure!(
            (value["done"] == false || value["done"].is_null()) && value["response"].is_null(),
            RESULT
        );
        next.receipt = Receipt::Pending;
    }
    Ok(next)
}
