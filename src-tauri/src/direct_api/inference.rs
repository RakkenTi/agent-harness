//! Native-only overage path. A local reservation is never credit coverage.
//! Never expose this struct through the IPC deserializer.
//! https://developers.openai.com/api/reference/resources/responses/methods/create
//! https://api-docs.deepseek.com/api/create-chat-completion/
use super::*;
use protocol::{listed, request};

pub(crate) struct Text<'a> {
    pub lane: &'a str,
    pub model: &'a str,
    pub prompt: &'a str,
    pub private: bool,
    pub max_output_tokens: u32,
    pub max_micros: i64,
}
pub(crate) struct Reply {
    pub text: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    cached_input_tokens: Option<i64>,
    reasoning_output_tokens: Option<i64>,
    // Token counts do not establish the settled invoice. Keep the full hold.
    pub charge_micros: Option<i64>,
}
impl Reply {
    pub(crate) fn usage(&self) -> Value {
        let mut usage = json!({
            "input_tokens": self.input_tokens, "output_tokens": self.output_tokens,
            "total_tokens": self.input_tokens + self.output_tokens
        });
        if let Some(cached) = self.cached_input_tokens {
            usage["cached_input_tokens"] = json!(cached);
        }
        if let Some(reasoning) = self.reasoning_output_tokens {
            usage["reasoning_output_tokens"] = json!(reasoning);
        }
        usage
    }
}
const INVALID: &str = "The requested model, effort, finished text or usage could not be verified.";

fn subset(details: &Value, field: &str, maximum: i64) -> Result<Option<i64>> {
    ensure!(details.is_null() || details.is_object(), INVALID);
    if details[field].is_null() {
        return Ok(None);
    }
    let value = details[field].as_i64().context(INVALID)?;
    ensure!((0..=maximum).contains(&value), INVALID);
    Ok(Some(value))
}

fn parse(req: &Text<'_>, response: &Value, max_input: i64) -> Result<Reply> {
    ensure!(
        response["model"] == req.model && response["error"].is_null(),
        INVALID
    );
    let (answer, input, output) = if req.lane == OPENAI {
        ensure!(
            response["object"] == "response"
                && response["status"] == "completed"
                && response["reasoning"]["effort"] == "medium"
                && response["service_tier"] == "default"
                && response["incomplete_details"].is_null()
                && response["tools"].as_array().is_some_and(Vec::is_empty)
                && response["store"] == false,
            INVALID
        );
        let mut answer = String::new();
        for item in response["output"].as_array().context(INVALID)? {
            if item["type"] == "reasoning" {
                continue;
            }
            ensure!(
                item["type"] == "message"
                    && item["status"] == "completed"
                    && item["role"] == "assistant",
                INVALID
            );
            for part in item["content"].as_array().context(INVALID)? {
                ensure!(part["type"] == "output_text", INVALID);
                answer.push_str(part["text"].as_str().context(INVALID)?);
            }
        }
        (answer, "input_tokens", "output_tokens")
    } else {
        let choices = response["choices"].as_array().context(INVALID)?;
        ensure!(
            response["object"] == "chat.completion"
                && choices.len() == 1
                && choices[0]["finish_reason"] == "stop",
            INVALID
        );
        let message = &choices[0]["message"];
        ensure!(
            message["role"] == "assistant"
                && message["tool_calls"].is_null()
                && message["server_tool_calls"].is_null()
                && (message["reasoning_content"].is_null() || message["reasoning_content"] == "")
                && message["function_call"].is_null(),
            INVALID
        );
        (
            message["content"].as_str().context(INVALID)?.into(),
            "prompt_tokens",
            "completion_tokens",
        )
    };
    let usage = &response["usage"];
    let input_tokens = usage[input].as_i64().context(INVALID)?;
    let output_tokens = usage[output].as_i64().context(INVALID)?;
    let (details, max_reasoning) = if req.lane == OPENAI {
        ("output_tokens_details", output_tokens)
    } else {
        ("completion_tokens_details", 0)
    };
    ensure!(
        (1..=max_input).contains(&input_tokens)
            && (1..=i64::from(req.max_output_tokens)).contains(&output_tokens)
            && usage["total_tokens"].as_i64() == Some(input_tokens.checked_add(output_tokens).context(INVALID)?)
            && !answer.trim().is_empty()
            && !answer.contains('\0')
            && answer.len() <= 65536,
        INVALID
    );
    let reasoning_output_tokens = subset(&usage[details], "reasoning_tokens", max_reasoning)?;
    let cached_input_tokens = if req.lane == OPENAI {
        subset(&usage["input_tokens_details"], "cached_tokens", input_tokens)?
    } else {
        let hit = subset(usage, "prompt_cache_hit_tokens", input_tokens)?;
        let miss = subset(usage, "prompt_cache_miss_tokens", input_tokens)?;
        if let (Some(hit), Some(miss)) = (hit, miss) {
            ensure!(hit == input_tokens - miss, INVALID);
        }
        hit
    };
    // Never turn a redacted response into a syntactically valid replacement.
    ensure!(crate::secrets::redact(&answer) == answer, INVALID);
    Ok(Reply {
        text: answer,
        input_tokens,
        output_tokens,
        cached_input_tokens,
        reasoning_output_tokens,
        charge_micros: None,
    })
}
pub(super) fn execute(
    root: &Path,
    project: &str,
    req: Text<'_>,
    client: &impl Client,
    before_send: impl FnOnce() -> Result<()>,
    clock: impl Fn() -> u64,
) -> Result<Reply> {
    lane_name(req.lane)?;
    ensure!(
        (1..=100).contains(&project.len())
            && project
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        BAD
    );
    ensure!(
        !req.prompt.trim().is_empty()
            && req.prompt.len() <= 16384
            && !req
                .prompt
                .chars()
                .any(|ch| (ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
                    || matches!(ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            && crate::secrets::inspect(req.prompt.as_bytes()).is_ok()
            && crate::secrets::redact(req.prompt) == req.prompt
            && (16..=4096).contains(&req.max_output_tokens),
        "Provide a shorter text-only prompt without credentials."
    );
    let settings = receipt(root, req.lane)?.context("Configure the direct API account.")?;
    ensure!(
        settings.model == req.model && req.private && settings.allow_private,
        "Model or private text is not approved for this provider."
    );
    let tariff = pricing::rate(req.lane, req.model, clock())?;
    let quote = tariff.quote(req.model);
    ensure!(
        req.max_micros == quote.ceiling_micros && req.max_output_tokens == quote.max_output_tokens,
        BLOCKED
    );
    let usd = |micros: i64| format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000);
    let preview: String = req
        .prompt
        .chars()
        .take(400)
        .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
        .collect();
    confirm(
        client,
        true,
        &format!(
            "Approve ONE paid API request?\nProject ID · {project}\nProvider · {} · {}\nBilling · API overage. No prepaid guarantee.\nLocal reservation · USD {}. The provider can bill more. Prices, special terms and taxes can change your actual charge. Confirm only if public pricing applies. Unconfirmed charges retain the full reservation.\n\n2026-12-31 tariff · {}\nUp to {} input and {} output tokens. USD {} and {} per million respectively.\n\nChecks the account and sends private text only. No tools or retries.\n{} UTF-8 bytes · SHA-256 {:x}\nRequest preview (first 400 characters)\n{preview}\n\nApprove this single paid request?",
            lane_name(req.lane)?,
            settings.model,
            usd(quote.ceiling_micros),
            tariff.basis,
            tariff.max_input,
            quote.max_output_tokens,
            usd(tariff.input_cents * 10000),
            usd(tariff.output_cents * 10000),
            req.prompt.len(),
            Sha256::digest(req.prompt.as_bytes())
        ),
    )?;
    let secret = load(root, &settings, client)?;
    ensure!(!req.prompt.contains(&secret.key), BAD);
    ensure!(listed(client, &secret)?, "The exact model is unavailable.");
    let (endpoint, payload) = if req.lane == OPENAI {
        (
            Endpoint::Responses,
            json!({"model":settings.model,"reasoning":{"effort":"medium"},"service_tier":"default","prompt_cache_options":{"mode":"explicit"},"store":false,"input":req.prompt,"max_output_tokens":req.max_output_tokens,"tools":[],"stream":false}),
        )
    } else {
        (
            Endpoint::Chat,
            json!({"model":settings.model,"messages":[{"role":"user","content":req.prompt}],"thinking":{"type":"disabled"},"max_tokens":req.max_output_tokens,"stream":false}),
        )
    };
    let body = serde_json::to_vec(&payload)?;
    let recheck = || -> Result<()> {
        ensure!(
            receipt(root, req.lane)?.as_ref() == Some(&settings)
                && pricing::rate(req.lane, req.model, clock())?.quote(req.model) == quote,
            BLOCKED
        );
        Ok(())
    };
    recheck()?;
    // The supervisor must durably bind the exact live grant and budget hold
    // here. No paid call, redirect, alternate model or retry on any error.
    before_send()?;
    // A scheduler lock can outlive the price review or the profile receipt.
    recheck()?;
    let result = request(client, &secret, endpoint, &body)?;
    let reply = parse(&req, &result, tariff.max_input)?;
    ensure!(
        !reply.text.contains(&secret.key) && crate::secrets::inspect(reply.text.as_bytes()).is_ok(),
        INVALID
    );
    Ok(reply)
}

pub(crate) fn checked_text(
    root: &Path,
    project: &str,
    request: Text<'_>,
    before_send: impl FnOnce() -> Result<()>,
) -> Result<Reply> {
    ensure!(cfg!(all(windows, not(test))), BLOCKED);
    let _guard = GATE
        .try_read()
        .map_err(|_| anyhow::anyhow!("Finish the active API operation first."))?;
    execute(root, project, request, &Native, before_send, pricing::now)
}
