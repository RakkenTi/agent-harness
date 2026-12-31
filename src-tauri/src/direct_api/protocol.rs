//! Closed endpoint set. No paths, hosts, provider IDs or tool definitions from IPC.
//! https://developers.openai.com/api/reference/resources/models/methods/list
//! https://api-docs.deepseek.com/api/list-models/
//! https://api-docs.deepseek.com/api/get-user-balance/
use super::*;

#[derive(Copy, Clone, PartialEq, Debug)]
pub(super) enum Endpoint {
    OpenModels,
    DeepModels,
    Balance,
    Responses,
    Chat,
}
impl Endpoint {
    pub fn models(settings: &Settings) -> Self {
        if settings.lane == OPENAI {
            Self::OpenModels
        } else {
            Self::DeepModels
        }
    }
    pub fn host(self) -> &'static str {
        match self {
            Self::OpenModels | Self::Responses => "api.openai.com",
            Self::DeepModels | Self::Chat | Self::Balance => "api.deepseek.com",
        }
    }
    pub fn path(self) -> &'static str {
        match self {
            Self::OpenModels => "/v1/models",
            Self::DeepModels => "/models",
            Self::Balance => "/user/balance",
            Self::Responses => "/v1/responses",
            Self::Chat => "/chat/completions",
        }
    }
    pub fn paid(self) -> bool {
        matches!(self, Self::Responses | Self::Chat)
    }
    pub fn verb(self) -> &'static str {
        if self.paid() { "POST" } else { "GET" }
    }

    pub(super) fn read_limit(self, status: u32) -> usize {
        match status {
            200 => MAX_RESPONSE,
            429 if matches!(self, Self::OpenModels | Self::Responses) => 8192,
            _ => 0,
        }
    }
}

// Retain only known categories. Error messages may include prompts, account
// identifiers or keys. A refusal never authorizes a retry or releases a hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Access,
    Balance,
    OrganizationSpend,
    ProjectSpend,
    KeySpend,
    OrganizationUsage,
    Rate,
    UnspecifiedLimit,
}

impl Refusal {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Access => "Provider refused access. Check the key and its permissions.",
            Self::Balance => "The provider reported an exhausted API balance. Check the paying account before continuing.",
            Self::OrganizationSpend => "The API organization reached its spending limit.",
            Self::ProjectSpend => "The API project reached its spending limit.",
            Self::KeySpend => "The API key reached its spending limit.",
            Self::OrganizationUsage => "The API organization reached its usage limit.",
            Self::Rate => "The provider reported a request rate limit.",
            Self::UnspecifiedLimit => "Provider rate or usage limit reached.",
        }
    }
}
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}
impl std::error::Error for Refusal {}

// https://developers.openai.com/api/docs/guides/error-codes
// https://api-docs.deepseek.com/quick_start/error_codes/
fn refusal(endpoint: Endpoint, status: u32, bytes: &[u8]) -> Option<Refusal> {
    use Refusal::*;
    match status {
        401 | 403 => Some(Access),
        402 if endpoint.host() == "api.deepseek.com" => Some(Balance),
        429 if endpoint.host() == "api.deepseek.com" => Some(Rate),
        429 => {
            #[derive(Deserialize)]
            struct Envelope {
                error: Details,
            }
            #[derive(Deserialize)]
            struct Details {
                code: Option<String>,
                #[serde(rename = "type")]
                kind: Option<String>,
            }
            let details = (bytes.len() <= endpoint.read_limit(status))
                .then(|| serde_json::from_slice::<Envelope>(bytes).ok())
                .flatten()
                .map(|r| r.error);
            Some(match details.as_ref().and_then(|e| e.code.as_deref()) {
                Some("credit_balance_exhausted") => Balance,
                Some("organization_spend_limit_exceeded") => OrganizationSpend,
                Some("project_spend_limit_exceeded") => ProjectSpend,
                Some("api_key_spend_limit_exceeded") => KeySpend,
                Some("organization_usage_limit_exceeded") => OrganizationUsage,
                Some("rate_limit_exceeded") => Rate,
                None if details.as_ref().and_then(|e| e.kind.as_deref()) == Some("rate_limit_error") => Rate,
                _ => UnspecifiedLimit,
            })
        }
        _ => None,
    }
}
pub(super) fn request(
    client: &impl Client,
    secret: &Secret,
    endpoint: Endpoint,
    body: &[u8],
) -> Result<Value> {
    let same = Endpoint::models(&secret.settings).host() == endpoint.host();
    ensure!(
        same && valid_key(&secret.key)
            && endpoint.paid() == !body.is_empty()
            && body.len() <= 131072
            && (endpoint != Endpoint::Balance || secret.settings.allow_balance),
        BAD
    );
    let (status, bytes) = client
        .send(endpoint, &secret.key, body)
        .map_err(|_| TransportFailure)?;
    if let Some(reason) = refusal(endpoint, status, &bytes) {
        return Err(reason.into());
    }
    ensure!(status == 200, "Provider check failed. No redirect or retry was attempted.");
    ensure!(
        bytes.len() <= MAX_RESPONSE,
        "Provider response exceeded the size limit."
    );
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("Invalid provider response."))
}

pub(super) fn listed(client: &impl Client, secret: &Secret) -> Result<bool> {
    let settings = &secret.settings;
    let response = request(client, secret, Endpoint::models(settings), &[])?;
    ensure!(response["object"] == "list", "Invalid model catalog.");
    let models = response["data"]
        .as_array()
        .context("Missing model catalog.")?;
    let mut matches = models.iter().filter(|v| v["id"] == settings.model);
    let Some(model) = matches.next() else {
        return Ok(false);
    };
    ensure!(
        matches.next().is_none() && model["object"] == "model",
        "Ambiguous model catalog."
    );
    for name in ["input_modalities", "output_modalities"] {
        if let Some(values) = model.get(name)
            && !values
                .as_array()
                .is_some_and(|list| list.iter().any(|v| v == "text"))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

const INVALID: &str = "Invalid provider balance.";
// Decimal strings only. Never round a currency amount, combine currencies,
// or treat a reported balance as an authorization to spend.
fn balance_rows(value: &Value) -> Result<(bool, Vec<Value>, Option<i64>)> {
    let available = value["is_available"].as_bool().context(INVALID)?;
    let rows = value["balance_infos"].as_array().context(INVALID)?;
    ensure!((1..=2).contains(&rows.len()), INVALID);
    let mut result: Vec<Value> = vec![];
    let mut micros = None;
    for row in rows {
        let currency = row["currency"].as_str().context(INVALID)?;
        ensure!(
            matches!(currency, "USD" | "CNY") && !result.iter().any(|v| v["currency"] == currency),
            INVALID
        );
        let total = row["total_balance"].as_str().context(INVALID)?;
        let decimal = total.strip_prefix('-').unwrap_or(total);
        let (whole, fraction) = decimal.split_once('.').unwrap_or((decimal, ""));
        ensure!(
            !whole.is_empty()
                && !total.ends_with('.')
                && total.len() <= 32
                && whole
                    .bytes()
                    .chain(fraction.bytes())
                    .all(|b| b.is_ascii_digit()),
            INVALID
        );
        result.push(json!({"currency":currency,"total":total}));
        if currency == "USD" && !total.starts_with('-') && fraction.len() <= 6 {
            micros = format!("{whole}{fraction:0<6}")
                .parse::<i64>()
                .ok()
                .filter(|n| *n <= 9_007_199_254_740_991);
        }
    }
    Ok((available, result, micros))
}

pub(super) fn health(client: &impl Client, secret: &Secret) -> Result<Value> {
    let settings = &secret.settings;
    let mut view = settings.view(true);
    let model = listed(client, secret)?;
    view["modelAvailable"] = json!(model);
    view["balanceMicros"] = Value::Null;
    view["balances"] = json!([]);
    if !model {
        view["reason"] = json!(
            "The exact requested text model was not verified in the returned catalog. Paid requests are disabled."
        );
    }
    let status = if settings.lane == OPENAI {
        "not-supported"
    } else if !settings.allow_balance {
        "not-permitted"
    } else if let Ok((available, rows, micros)) =
        request(client, secret, Endpoint::Balance, &[]).and_then(|v| balance_rows(&v))
    {
        view["balanceMicros"] = json!(micros);
        view["balances"] = json!(rows);
        if available {
            "available"
        } else {
            "insufficient"
        }
    } else {
        "unavailable"
    };
    view["balanceStatus"] = json!(status);
    // Even a syntactically valid numeric balance must not echo the bearer.
    ensure!(!view.to_string().contains(&secret.key), INVALID);
    Ok(view)
}
