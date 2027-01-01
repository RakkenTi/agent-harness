//! Match only operations supported by this app. No schema URL is ever
//! resolved. An incompatible tool is omitted without hiding the other tools.
use super::*;
use std::{collections::HashSet, ops::RangeInclusive};

#[derive(Default)]
pub(super) struct Tools {
    pub(super) balance: Option<&'static str>,
    pub(super) library: Option<&'static str>,
    pub(super) items: Option<&'static str>,
    pub(super) create: Option<(&'static str, RangeInclusive<usize>)>,
    pub(super) generate: Option<(&'static str, RangeInclusive<usize>)>,
    pub(super) plan: bool,
    priced_model: bool,
}

impl Tools {
    pub(super) fn capabilities(&self) -> Capabilities {
        let tools = [
            self.balance,
            self.library,
            self.items,
            self.create.as_ref().map(|v| v.0),
            self.plan.then_some("plan_job"),
            self.generate.as_ref().map(|v| v.0),
        ]
        .into_iter()
        .flatten()
        .map(str::to_owned)
        .collect();
        Capabilities {
            balance: self.balance.is_some(),
            library: self.library.is_some(),
            items: self.items.is_some(),
            create: self.create.is_some(),
            generate: self.generate.is_some(),
            tools,
        }
    }

    fn accept(&mut self, provider: Provider, name: &str, entry: &Value) {
        let schema = &entry["inputSchema"];
        let list = json!({"limit":PAGE_SIZE});
        let page = json!({"page_size":PAGE_SIZE});
        let empty = json!({});
        if entry["execution"]["taskSupport"] == "required"
            || entry["annotations"]["destructiveHint"] == true
        {
            return;
        }
        let write = matches!(
            name,
            "audio-create" | "creative_generate_speech" | "text_to_3d_preview"
        );
        if entry["annotations"]
            .get("readOnlyHint")
            .is_some_and(|hint| hint != !write)
        {
            return;
        }
        match (provider, name) {
            (Provider::Meshy, "get_balance") if accepts(schema, &empty) => {
                self.balance = Some("get_balance")
            }
            (Provider::Meshy, "list_tasks") if accepts(schema, &page) => {
                self.items = Some("list_tasks")
            }
            (Provider::Meshy, "plan_job") if accepts(schema, &generation::plan_args()) => {
                self.plan = true
            }
            (Provider::Meshy, "text_to_3d_preview") => {
                let props = &schema["properties"];
                if ["add_low_poly", "auto_size", "should_remesh"]
                    .iter()
                    .any(|k| {
                        props[*k]
                            .get("default")
                            .is_some_and(|v| !v.is_null() && v != false)
                    })
                    || props["geometry_resolution"]
                        .get("default")
                        .is_some_and(|v| !v.is_null() && v != "standard")
                {
                    return;
                }
                if let Some(limits) = prompt_limits(schema) {
                    let args = generation::preview_args(
                        &"s".repeat(*limits.start()),
                        "123e4567-e89b-42d3-a456-426614174000",
                    );
                    if accepts(schema, &args) {
                        self.generate = Some(("text_to_3d_preview", limits));
                        self.priced_model = shape(&props["ai_model"], "string")
                            .and_then(|s| s["enum"].as_array())
                            .is_some_and(|models| {
                                models.iter().any(|model| model == generation::MESH)
                            });
                    }
                }
            }
            (Provider::ElevenLabs, "creative_generate_speech") => {
                if schema["properties"]["estimate_only"]
                    .get("default")
                    .is_some_and(|v| !v.is_null() && v != false)
                {
                    return;
                }
                if let Some(limits) = prompt_limits(schema) {
                    let prompt = "s".repeat(*limits.start());
                    if [true, false].iter().all(|e| {
                        accepts(
                            schema,
                            &generation::speech_args(&prompt, "0123456789ABCDEFghij", *e),
                        )
                    }) {
                        self.generate = Some(("creative_generate_speech", limits));
                    }
                }
            }
            (Provider::ElevenLabs, "creative_list_voices") if accepts(schema, &page) => {
                self.items = Some("creative_list_voices")
            }
            (Provider::ElevenLabs, "voices_list_mine")
                if self.items.is_none() && accepts(schema, &list) =>
            {
                self.items = Some("voices_list_mine")
            }
            (Provider::Suno, "account-usage") if accepts(schema, &empty) => {
                self.balance = Some("account-usage")
            }
            (Provider::Suno, "library-list") if accepts(schema, &list) => {
                self.library = Some("library-list")
            }
            (Provider::Suno, "audio-create") => {
                let props = &schema["properties"];
                if props["max_mode"]
                    .get("default")
                    .is_some_and(|v| !v.is_null() && v != false)
                    || entry["annotations"]["readOnlyHint"] == true
                {
                    return;
                }
                let Some(desc) = shape(&props["description"], "string") else {
                    return;
                };
                let min = desc["minLength"].as_u64().unwrap_or(1).max(1);
                let max = desc["maxLength"].as_u64().unwrap_or(500).min(500);
                if min > max {
                    return;
                }
                let mut sample = json!({
                    "description":"s".repeat(min as usize),
                    "instrumental":false,
                    "idempotency_key":"123e4567-e89b-42d3-a456-426614174000"
                });
                if !accepts(schema, &sample) {
                    return;
                }
                sample["instrumental"] = json!(true);
                if accepts(schema, &sample) {
                    self.create = Some(("audio-create", min as usize..=max as usize));
                }
            }
            _ => {}
        }
    }
}

fn prompt_limits(schema: &Value) -> Option<RangeInclusive<usize>> {
    let prop = shape(&schema["properties"]["prompt"], "string")?;
    let min = prop["minLength"].as_u64().unwrap_or(1).max(1);
    let max = prop["maxLength"].as_u64().unwrap_or(500).min(500);
    (min <= max).then_some(min as usize..=max as usize)
}

fn unsupported(schema: &Value) -> bool {
    [
        "$ref",
        "allOf",
        "oneOf",
        "not",
        "if",
        "dependentRequired",
        "dependentSchemas",
        "pattern",
        "x-mcp-header",
    ]
    .iter()
    .any(|key| schema.get(*key).is_some())
}

fn shape<'a>(prop: &'a Value, expected: &str) -> Option<&'a Value> {
    if unsupported(prop) {
        return None;
    }
    let prop = if let Some(branches) = prop.get("anyOf") {
        let branches = branches.as_array()?;
        if branches.len() != 2 || !branches.iter().any(|b| b["type"] == "null") {
            return None;
        }
        branches.iter().find(|b| b["type"] != "null")?
    } else {
        prop
    };
    if unsupported(prop) || prop.get("const").is_some() {
        return None;
    }
    let valid = |v: &Value| v == expected || (expected == "integer" && v == "number");
    let t = &prop["type"];
    (valid(t)
        || t.as_array()
            .is_some_and(|a| a.len() == 2 && a.iter().any(valid) && a.iter().any(|v| v == "null")))
    .then_some(prop)
}

fn accepts(schema: &Value, args: &Value) -> bool {
    if schema["type"] != "object"
        || unsupported(schema)
        || schema.get("anyOf").is_some()
        || schema.get("properties").is_some_and(|v| !v.is_object())
    {
        return false;
    }
    if let Some(required) = schema.get("required") {
        let Some(keys) = required.as_array() else {
            return false;
        };
        if !keys
            .iter()
            .all(|k| k.as_str().is_some_and(|k| args.get(k).is_some()))
        {
            return false;
        }
    }
    let Some(obj) = args.as_object() else {
        return false;
    };
    obj.iter().all(|(key, value)| {
        let prop = &schema["properties"][key];
        // Only fixed protocol literals may be selected from an enum. Prompts,
        // voice choices and fresh request IDs remain client-owned.
        let compatible = |p: &Value| {
            p.get("enum").is_none_or(|e| {
                matches!(
                    key.as_str(),
                    "source" | "purpose" | "ai_model" | "geometry_resolution" | "model_id"
                ) && e.as_array().is_some_and(|a| a.contains(value))
            })
        };
        if !compatible(prop) {
            return false;
        }
        match value {
            Value::Bool(_) => shape(prop, "boolean").is_some_and(compatible),
            Value::String(v) => shape(prop, "string").is_some_and(|p| {
                let len = v.chars().count() as u64;
                compatible(p)
                    && p.get("minLength")
                        .is_none_or(|v| v.as_u64().is_some_and(|n| n <= len))
                    && p.get("maxLength")
                        .is_none_or(|v| v.as_u64().is_some_and(|n| n >= len))
                    && (p.get("format").is_none()
                        || (matches!(key.as_str(), "idempotency_key" | "request_id")
                            && p["format"] == "uuid"))
            }),
            Value::Number(n) => shape(prop, "integer").is_some_and(|p| {
                let x = n.as_f64().unwrap_or_default();
                compatible(p)
                    && ["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum"]
                        .iter()
                        .all(|k| p.get(*k).is_none_or(Value::is_number))
                    && p["minimum"].as_f64().unwrap_or(f64::NEG_INFINITY) <= x
                    && p["maximum"].as_f64().unwrap_or(f64::INFINITY) >= x
                    && p["exclusiveMinimum"].as_f64().unwrap_or(f64::NEG_INFINITY) < x
                    && p["exclusiveMaximum"].as_f64().unwrap_or(f64::INFINITY) > x
            }),
            _ => false,
        }
    })
}

pub(super) fn discover(client: &wire::Client, http: &dyn Http, token: &str) -> Outcome<Tools> {
    let started = std::time::Instant::now();
    let mut tools = Tools::default();
    let mut names = HashSet::new();
    let mut cursors = HashSet::new();
    let mut cursor = None;
    let mut total = 0;
    for _ in 0..16 {
        if started.elapsed().as_secs() >= 60 {
            return Err("Tool discovery timed out. Verify access again.");
        }
        let (page, bytes) = client.list(http, token, cursor.as_deref())?;
        total += bytes;
        let entries = page["tools"].as_array().ok_or(INVALID)?;
        if total > 8 * 1024 * 1024 || names.len() + entries.len() > 1024 {
            return Err(INVALID);
        }
        for entry in entries {
            let name = entry["name"].as_str().ok_or(INVALID)?;
            if !(1..=128).contains(&name.len()) || !names.insert(name.to_owned()) {
                return Err(INVALID);
            }
            tools.accept(client.provider, name, entry);
        }
        match page.get("nextCursor") {
            None | Some(Value::Null) => {
                match client.provider {
                    Provider::ElevenLabs if tools.items != Some("creative_list_voices") => {
                        tools.generate = None
                    }
                    Provider::Meshy
                        if tools.generate.is_none()
                            || (!tools.plan
                                && (names.contains("plan_job")
                                    || tools.balance.is_none()
                                    || !tools.priced_model)) =>
                    {
                        tools.plan = false;
                        tools.generate = None;
                    }
                    _ => {}
                }
                return Ok(tools);
            }
            Some(Value::String(c))
                if (1..=2048).contains(&c.len())
                    && !c.chars().any(char::is_control)
                    && cursors.insert(c.clone()) =>
            {
                cursor = Some(c.clone())
            }
            _ => return Err(INVALID),
        }
    }
    Err(INVALID)
}
