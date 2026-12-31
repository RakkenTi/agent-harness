//! A bounded input schema derived from the signed package. Server discovery
//! cannot add fields, defaults, optional parameters or arbitrary UI widgets.
use super::*;

const INVALID: &str = "Review the signed input fields. Enter all required values, omit credentials and stay within 8 KiB.";

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Field {
    id: String,
    label: String,
    control: Control,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "camelCase")]
enum Control {
    Text { bytes: u16 },
    Choice { options: Vec<String> },
    Integer { minimum: i32, maximum: i32 },
    Boolean {},
}

fn clean(value: &str, max: usize) -> bool {
    usable(value, max) && crate::secrets::inspect(value.as_bytes()).is_ok()
}
fn label(value: &str, max: usize) -> bool {
    clean(value, max) && value.trim() == value && !value.chars().any(char::is_control)
}
fn ordinary_field(name: &str) -> bool {
    let folded = name.to_ascii_lowercase().replace([' ', '-', '_'], "");
    ![
        "password",
        "passphrase",
        "secret",
        "token",
        "apikey",
        "authorization",
        "credential",
        "privatekey",
        "accesskey",
        "bearer",
    ]
    .iter()
    .any(|word| folded.contains(word))
}

impl Tool {
    pub(super) fn valid_inputs(&self) -> bool {
        let mut ids = BTreeSet::new();
        let mut labels = BTreeSet::new();
        self.description.as_ref().is_none_or(|s| label(s, 320))
            && self.inputs.len() <= 8
            && self.inputs.iter().all(|field| {
                let key = field.id.to_ascii_lowercase();
                package::key(&field.id)
                    && key.as_bytes()[0].is_ascii_alphabetic()
                    && !matches!(key.as_str(), "prototype" | "constructor")
                    && ids.insert(key)
                    && ordinary_field(&field.id)
                    && label(&field.label, 80)
                    && labels.insert(field.label.to_lowercase())
                    && ordinary_field(&field.label)
                    && match &field.control {
                        Control::Text { bytes } => (1..=8192).contains(bytes),
                        Control::Choice { options } => {
                            let mut seen = BTreeSet::new();
                            (2..=16).contains(&options.len())
                                && options
                                    .iter()
                                    .all(|s| label(s, 80) && seen.insert(s.to_lowercase()))
                        }
                        Control::Integer { minimum, maximum } => minimum < maximum,
                        Control::Boolean {} => true,
                    }
            })
    }

    pub(super) fn schema(&self) -> Value {
        if self.inputs.is_empty() {
            return protocol::schema();
        }
        let mut properties = json!({});
        let mut required = Vec::new();
        for field in &self.inputs {
            required.push(&field.id);
            properties[&field.id] = match &field.control {
                Control::Text { .. } => json!({"type":"string"}),
                Control::Choice { options } => json!({"type":"string","enum":options}),
                Control::Integer { minimum, maximum } => {
                    json!({"type":"integer","minimum":minimum,"maximum":maximum})
                }
                Control::Boolean {} => json!({"type":"boolean"}),
            };
        }
        json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
    }

    pub(super) fn verify_arguments(&self, args: &Value) -> Result<()> {
        let values = args.as_object().context(INVALID)?;
        if self.inputs.is_empty() {
            ensure!(
                values.len() == 1 && args["text"].as_str().is_some_and(|s| usable(s, 8192)),
                INVALID
            );
            return Ok(());
        }
        ensure!(
            values.len() == self.inputs.len()
                && self.inputs.iter().all(|field| {
                    let v = &args[&field.id];
                    match &field.control {
                        Control::Text { bytes } => {
                            v.as_str().is_some_and(|s| clean(s, *bytes as usize))
                        }
                        Control::Choice { options } => options.iter().any(|choice| v == choice),
                        Control::Integer { minimum, maximum } => v
                            .as_i64()
                            .is_some_and(|n| (*minimum as i64..=*maximum as i64).contains(&n)),
                        Control::Boolean {} => v.is_boolean(),
                    }
                })
                && clean(&serde_json::to_string(args)?, 8192),
            INVALID
        );
        Ok(())
    }
    pub(super) fn arguments(&self, r: &Request) -> Result<Value> {
        ensure!(r.values.is_empty(), INVALID);
        let args = if self.inputs.is_empty() {
            ensure!(r.arguments.is_none(), INVALID);
            json!({"text":r.text})
        } else {
            ensure!(r.text.is_empty(), INVALID);
            r.arguments.clone().context(INVALID)?
        };
        self.verify_arguments(&args)?;
        Ok(args)
    }
    pub(super) fn accepts_choices(&self, values: &BTreeMap<String, String>) -> bool {
        self.inputs
            .iter()
            .any(|field| matches!(&field.control, Control::Choice { .. }))
            && values.iter().all(|(id, value)| {
                self.inputs.iter().any(|field| {
                    field.id == *id
                        && matches!(&field.control, Control::Choice {options} if options.contains(value))
                })
            })
    }
}

pub(super) fn selected<'a>(m: &'a Manifest, s: &State, r: &Request) -> Result<&'a Tool> {
    ensure!(
        s.enabled && !s.revoked && !s.runtime.quarantined() && s.grants.contains(&r.tool),
        "Enable the extension and grant this tool first."
    );
    m.tools
        .iter()
        .find(|tool| tool.id == r.tool && !tool.inputs.is_empty())
        .context(STALE)
}
pub(super) fn form(host: &impl Host, r: &Request) -> Result<Value> {
    let (m, state, signer) = host.with(r, |db| load(db, r))?;
    selected(&m, &state, r)?;
    health::require_current(host, r, &m, &signer)?;
    // Signature verification runs outside the transaction. Recheck the live
    // grant, revision and package identity before releasing saved choices.
    host.with(r, |db| {
        let (current, state, pinned) = load(db, r)?;
        ensure!(current == m && pinned == signer, STALE);
        let tool = selected(&current, &state, r)?;
        let defaults = state
            .tool_defaults
            .get(&r.tool)
            .filter(|values| tool.accepts_choices(values));
        Ok(json!({"tool":tool.id,"digest":r.digest,"inputs":tool.inputs,"defaults":defaults}))
    })
}
