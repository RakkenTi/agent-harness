//! Offline only. No OS vault, dialogs, curl, WinHTTP or real API calls.
use super::*;
#[cfg(windows)]
#[path = "edit_tests.rs"]
mod editing;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
};
#[derive(Default)]
struct Fake {
    accept: Cell<bool>,
    #[cfg(windows)]
    review: Cell<bool>,
    actions: RefCell<Vec<String>>,
    prompts: RefCell<Vec<String>>,
    store: RefCell<HashMap<String, Vec<u8>>>,
    calls: RefCell<Vec<(Endpoint, Value)>>,
    answers: RefCell<VecDeque<(u32, Value)>>,
}
impl Fake {
    fn new() -> Self {
        Self {
            accept: Cell::new(true),
            ..Default::default()
        }
    }
    fn answer(&self, status: u32, value: Value) {
        self.answers.borrow_mut().push_back((status, value));
    }
    fn list(&self, model: &str) {
        self.answer(
            200,
            json!({"object":"list","data":[{"id":model,"object":"model"}]}),
        );
    }
    fn check(&self, root: &Path, lane: &str) -> Result<Value> {
        process(
            root,
            Request::Check {
                lane: lane.into(),
                consent: true,
            },
            self,
        )
    }
}
impl Client for Fake {
    #[cfg(windows)]
    fn review_changes(&self, _pages: usize) -> Result<bool> {
        Ok(self.review.get())
    }
    fn confirm(&self, message: &str) -> bool {
        self.prompts.borrow_mut().push(message.to_string());
        self.accept.get()
    }
    fn vault(&self, action: &str, id: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
        self.actions.borrow_mut().push(action.into());
        match action {
            "lookup" => return self.store.borrow().get(id).cloned().context("No fixture"),
            "store" => {
                self.store.borrow_mut().insert(id.into(), bytes);
            }
            "clear" => {
                self.store.borrow_mut().remove(id);
            }
            _ => panic!("unexpected vault action"),
        }
        Ok(Vec::new())
    }
    fn send(&self, endpoint: Endpoint, _key: &str, body: &[u8]) -> Result<(u32, Vec<u8>)> {
        self.calls.borrow_mut().push((
            endpoint,
            if body.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(body)?
            },
        ));
        let (status, answer) = self
            .answers
            .borrow_mut()
            .pop_front()
            .expect("unexpected network request");
        if status == 0 { bail!("Synthetic transport failure {}", fake_key()) }
        Ok((status, serde_json::to_vec(&answer)?))
    }
}
fn fake_key() -> String {
    "fixture".repeat(5)
}
fn save(lane: &str, balance: bool) -> Request {
    Request::Save {
        lane: lane.into(),
        model: if lane == OPENAI {
            "gpt-6.3-astra"
        } else {
            "deepseek-flash"
        }
        .into(),
        key: fake_key(),
        consent: true,
        allow_private: false,
        allow_balance: balance,
    }
}
fn ask(lane: &'static str) -> Text<'static> {
    Text {
        lane,
        model: if lane == OPENAI {
            "gpt-6.3-astra"
        } else {
            "deepseek-flash"
        },
        prompt: "Fixture prompt",
        private: true,
        max_output_tokens: 4096,
        max_micros: if lane == OPENAI { 16_497_536 } else { 319_488 },
    }
}

fn grant(lane: &str) -> Request {
    let mut request = save(lane, false);
    if let Request::Save { allow_private, .. } = &mut request {
        *allow_private = true;
    }
    request
}
fn run_text(root: &Path, req: Text<'_>, io: &Fake) -> Result<Reply> {
    inference::execute(
        root,
        "fixture-project",
        req,
        io,
        || Ok(()),
        || pricing::VALID_FROM,
    )
}

#[test]
fn routing_uses_only_local_model_receipts_and_never_enables_billing() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let io = Fake::new();
    let db = rusqlite::Connection::open_in_memory()?;
    let route = || -> Result<Value> {
        let view = crate::provider_host::settings(root, &db, json!({"op":"get"}))?;
        Ok(view["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|lane| lane["id"] == DEEPSEEK)
            .unwrap()
            .clone())
    };
    assert_eq!(route()?["directSetup"]["status"], "missing");
    let mut account = save(DEEPSEEK, true);
    if let Request::Save { model, .. } = &mut account {
        *model = "deepseek-v4-pro".into();
    }
    process(root, account, &io)?;
    let saved = route()?;
    assert_eq!(saved["available"], false);
    assert_eq!(
        saved["directSetup"],
        json!({"model":"deepseek-v4-pro","private":false,"status":"saved"})
    );
    assert!(saved["reason"].as_str().unwrap().contains("spending bound"));
    assert!(!saved.to_string().contains(&fake_key()));
    fs::write(root.join("direct-deepseek-api.json"), fake_key())?;
    let invalid = route()?;
    assert_eq!(invalid["directSetup"], json!({"status":"invalid"}));
    assert!(!invalid.to_string().contains(&fake_key()));
    assert_eq!(&*io.actions.borrow(), &["store"]);
    assert!(io.calls.borrow().is_empty());
    Ok(())
}

#[test]
fn strict_settings_no_overrides_or_paid_ipc() {
    for value in [
        json!({"op":"local","url":"https://example.invalid"}),
        json!({"op":"save","lane":"openai-astra","key":"unknown","model":"gpt-6.3-astra"}),
        json!({"op":"check","lane":"deepseek-api","consent":true,"allowBalance":true}),
        json!({"op":"text","lane":"deepseek-api","maxMicros":500}),
    ] {
        assert!(serde_json::from_value::<Request>(value).is_err());
    }
    assert_eq!(Endpoint::OpenModels.host(), "api.openai.com");
    assert_eq!(Endpoint::OpenModels.path(), "/v1/models");
    assert_eq!(Endpoint::DeepModels.host(), "api.deepseek.com");
    assert_eq!(Endpoint::DeepModels.path(), "/models");
    assert_eq!(Endpoint::Balance.path(), "/user/balance");
    assert_eq!(Endpoint::Responses.path(), "/v1/responses");
    assert_eq!(Endpoint::Chat.path(), "/chat/completions");
    for lane in [OPENAI, DEEPSEEK] {
        assert!(
            checked_text(Path::new(""), "fixture", ask(lane), || panic!(
                "native send"
            ))
            .is_err()
        );
    }
}
#[test]
fn local_has_no_secret_reads_consent_is_required_including_replace_and_forget() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let io = Fake::new();
    assert!(process(root, save("chatgpt-astra", false), &io).is_err());
    assert!(process(root, save(OPENAI, true), &io).is_err());
    let mut invalid = save(OPENAI, false);
    if let Request::Save { key, .. } = &mut invalid {
        key.push('\n');
    }
    assert!(process(root, invalid, &io).is_err());
    assert!(io.prompts.borrow().is_empty());
    let setup = process(root, save(OPENAI, false), &io)?;
    assert_eq!(setup["accounts"][0]["configured"], true);
    assert_eq!(process(root, Request::Local {}, &io)?, setup);
    assert!(!setup.to_string().contains(&fake_key()));
    assert!(!fs::read_to_string(root.join("direct-openai-astra.json"))?.contains(&fake_key()));
    assert!(
        process(
            root,
            Request::Check {
                lane: OPENAI.into(),
                consent: false
            },
            &io
        )
        .is_err()
    );
    io.accept.set(false);
    assert!(process(root, save(OPENAI, false), &io).is_err());
    assert!(io.check(root, OPENAI).is_err());
    assert!(
        process(
            root,
            Request::Forget {
                lane: OPENAI.into(),
                consent: true
            },
            &io
        )
        .is_err()
    );
    assert_eq!(&*io.actions.borrow(), &["store"]);
    assert!(io.calls.borrow().is_empty());
    assert!(!io.prompts.borrow().join("").contains(&fake_key()));
    io.accept.set(true);
    let removed = process(
        root,
        Request::Forget {
            lane: OPENAI.into(),
            consent: true,
        },
        &io,
    )?;
    assert_eq!(removed["accounts"][0]["configured"], false);
    assert!(io.store.borrow().is_empty());
    Ok(())
}
#[test]
fn profile_and_provider_receipts_cannot_grant_more_access() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let io = Fake::new();
    process(root, save(DEEPSEEK, false), &io)?;
    let mut cfg = receipt(root, DEEPSEEK)?.unwrap();
    cfg.allow_balance = true;
    fs::write(
        root.join("direct-deepseek-api.json"),
        serde_json::to_vec(&cfg)?,
    )?;
    assert!(io.check(root, DEEPSEEK).is_err());
    let other = tempfile::tempdir()?;
    process(other.path(), save(OPENAI, false), &io)?;
    let saved = io.store.borrow()[&scope(root, DEEPSEEK)].clone();
    io.store
        .borrow_mut()
        .insert(scope(other.path(), OPENAI), saved);
    assert!(io.check(other.path(), OPENAI).is_err());
    assert!(io.calls.borrow().is_empty());
    Ok(())
}
#[test]
fn model_health_is_explicit_and_balance_is_separately_permissioned() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let io = Fake::new();
    process(root, save(DEEPSEEK, false), &io)?;
    io.list("deepseek-v4-pro");
    let view = io.check(root, DEEPSEEK)?;
    assert_eq!(view["modelAvailable"], false);
    assert_eq!(view["balanceStatus"], "not-permitted");
    process(root, save(DEEPSEEK, true), &io)?;
    for (currency, amount, micros) in [
        ("USD", "3.000015", Some(3000015)),
        ("CNY", "12.00", None),
        ("USD", "3.0000001", None),
    ] {
        io.list("deepseek-flash");
        io.answer(200,json!({"is_available":true,"balance_infos":[{"currency":currency,"total_balance":amount,"extra":fake_key()}]}));
        let view = io.check(root, DEEPSEEK)?;
        assert_eq!(view["balanceMicros"], json!(micros));
        assert_eq!(view["balances"][0]["total"], amount);
        assert_eq!(view["modelAvailable"], true);
        assert_eq!(view["available"], false);
        assert_eq!(view["hardLimit"], false);
        assert!(!view.to_string().contains(&fake_key()));
    }
    io.list("deepseek-flash");
    io.answer(403, json!({"error":fake_key()}));
    let view = io.check(root, DEEPSEEK)?;
    assert_eq!(view["balanceStatus"], "unavailable");
    assert!(view["balanceMicros"].is_null());
    let mut account = save(DEEPSEEK, true);
    let digits = "3".repeat(20);
    if let Request::Save { key, .. } = &mut account {
        *key = digits.clone();
    }
    process(root, account, &io)?;
    io.list("deepseek-flash");
    io.answer(
        200,
        json!({"is_available":true,"balance_infos":[{"currency":"USD","total_balance":digits}]}),
    );
    assert!(io.check(root, DEEPSEEK).is_err());
    assert!(
        io.calls
            .borrow()
            .iter()
            .all(|(e, b)| e.verb() == "GET" && b.is_null())
    );
    process(root, save(OPENAI, false), &io)?;
    io.answer(302, json!({"error":fake_key()}));
    assert!(
        !io.check(root, OPENAI)
            .unwrap_err()
            .to_string()
            .contains(&fake_key())
    );
    assert_eq!(io.calls.borrow().last().unwrap().0, Endpoint::OpenModels);
    Ok(())
}
#[test]
fn only_reviewed_prices_cover_the_full_input_and_output() -> Result<()> {
    use pricing::{EXPIRES, VALID_FROM, rate};
    for (lane, model, amount) in [
        (OPENAI, "gpt-6.3-astra", 16_497_536),
        (DEEPSEEK, "deepseek-flash", 319_488),
        (DEEPSEEK, "deepseek-v4-pro", 1_400_341),
    ] {
        let q = rate(lane, model, VALID_FROM)?.quote(model);
        assert_eq!(q.ceiling_micros, amount);
        assert_eq!(q.max_output_tokens, 4096);
        assert!(rate(lane, model, VALID_FROM - 1).is_err());
        assert!(rate(lane, model, EXPIRES).is_err());
        assert!(rate(lane, "other", VALID_FROM).is_err());
    }
    assert!(rate(OPENAI, "deepseek-v4-pro", VALID_FROM).is_err());
    Ok(())
}
#[test]
fn rate_and_billing_refusals_are_scoped_redacted_and_never_retried() -> Result<()> {
    use Refusal::*;
    let tmp = tempfile::tempdir()?;
    let io = Fake::new();
    for lane in [OPENAI, DEEPSEEK] {
        process(tmp.path(), grant(lane), &io)?;
    }
    let cases = [
        (OPENAI, 429, "credit_balance_exhausted", Balance),
        (OPENAI, 429, "organization_spend_limit_exceeded", OrganizationSpend),
        (OPENAI, 429, "project_spend_limit_exceeded", ProjectSpend),
        (OPENAI, 429, "api_key_spend_limit_exceeded", KeySpend),
        (OPENAI, 429, "organization_usage_limit_exceeded", OrganizationUsage),
        (OPENAI, 429, "rate_limit_exceeded", Rate),
        (OPENAI, 429, "insufficient_quota", UnspecifiedLimit),
        (OPENAI, 403, "credit_balance_exhausted", Access),
        (DEEPSEEK, 402, "unknown", Balance),
        (DEEPSEEK, 429, "credit_balance_exhausted", Rate),
    ];
    for (lane, status, code, expected) in cases {
        let before = io.calls.borrow().len();
        io.list(ask(lane).model);
        io.answer(status, json!({"error":{"code":code,"message":fake_key()}}));
        let err = run_text(tmp.path(), ask(lane), &io).err().unwrap();
        assert_eq!(err.downcast_ref::<Refusal>(), Some(&expected), "{code}");
        assert!(!format!("{err:#}").contains(&fake_key()));
        assert_eq!(io.calls.borrow().len(), before + 2);
    }
    io.list(ask(OPENAI).model);
    io.answer(429, json!({"error":{"code":"credit_balance_exhausted","message":"x".repeat(8192)}}));
    let err = run_text(tmp.path(), ask(OPENAI), &io).err().unwrap();
    assert_eq!(err.downcast_ref::<Refusal>(), Some(&UnspecifiedLimit));
    assert_eq!(Endpoint::Responses.read_limit(429), 8192);
    assert_eq!(Endpoint::Responses.read_limit(302), 0);
    assert_eq!(Endpoint::Chat.read_limit(429), 0);
    assert_eq!(Endpoint::Chat.read_limit(200), MAX_RESPONSE);
    Ok(())
}

#[test]
fn explicit_project_consent_and_last_lock_are_both_required_without_retry() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let io = Fake::new();
    process(root, grant(OPENAI), &io)?;
    io.accept.set(false);
    assert!(run_text(root, ask(OPENAI), &io).is_err());
    assert_eq!(&*io.actions.borrow(), &["store"]);
    assert!(io.calls.borrow().is_empty());
    let prompt = io.prompts.borrow().last().unwrap().clone();
    for expected in [
        "fixture-project",
        "16.497536",
        "2026-12-31",
        "gpt-6.3-astra",
        "API overage",
        "OpenAI",
        "Fixture prompt",
    ] {
        assert!(prompt.contains(expected));
    }
    assert!(!prompt.contains(&fake_key()));
    io.accept.set(true);
    let model = ask(OPENAI).model;
    io.list(model);
    let result = inference::execute(
        root,
        "fixture",
        ask(OPENAI),
        &io,
        || bail!("Hold revoked"),
        || pricing::VALID_FROM,
    );
    assert_eq!(result.err().unwrap().to_string(), "Hold revoked");
    assert_eq!(io.calls.borrow().len(), 1);
    assert_eq!(io.calls.borrow()[0].0, Endpoint::OpenModels);
    io.list(model);
    io.answer(429, json!({"error":fake_key()}));
    let result = run_text(root, ask(OPENAI), &io);
    assert!(!result.err().unwrap().to_string().contains(&fake_key()));
    assert_eq!(io.calls.borrow().len(), 3);
    assert_eq!(io.calls.borrow()[2].0, Endpoint::Responses);
    io.list(model);
    io.answer(0, Value::Null);
    let error = run_text(root, ask(OPENAI), &io).err().unwrap();
    assert!(error.is::<TransportFailure>());
    assert!(!error.to_string().contains(&fake_key()));
    assert_eq!(io.calls.borrow().len(), 5);
    Ok(())
}
#[test]
fn expired_or_revoked_setup_never_sends_after_waiting_for_the_budget_lock() -> Result<()> {
    for expire in [false, true] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let io = Fake::new();
        process(root, grant(DEEPSEEK), &io)?;
        io.list(ask(DEEPSEEK).model);
        let now = Cell::new(pricing::VALID_FROM);
        let result = inference::execute(
            root,
            "project",
            ask(DEEPSEEK),
            &io,
            || {
                if expire {
                    now.set(pricing::EXPIRES);
                } else {
                    process(root, save(DEEPSEEK, false), &io)?;
                }
                Ok(())
            },
            || now.get(),
        );
        assert!(result.is_err());
        assert_eq!(io.calls.borrow().len(), 1);
        assert_eq!(io.calls.borrow()[0].0, Endpoint::DeepModels);
    }
    Ok(())
}
#[test]
fn charge_and_privacy_guards_stop_before_credential_read_or_network() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let io = Fake::new();
    for lane in [OPENAI, DEEPSEEK] {
        process(root, save(lane, false), &io)?;
        assert!(run_text(root, ask(lane), &io).is_err());
        process(root, grant(lane), &io)?;
        for max_micros in [0, 35, i64::MAX] {
            assert!(
                run_text(
                    root,
                    Text {
                        max_micros,
                        ..ask(lane)
                    },
                    &io
                )
                .is_err()
            );
        }
        assert!(
            run_text(
                root,
                Text {
                    private: false,
                    ..ask(lane)
                },
                &io
            )
            .is_err()
        );
        assert!(
            run_text(
                root,
                Text {
                    prompt: "password = 'test value'",
                    ..ask(lane)
                },
                &io
            )
            .is_err()
        );
    }
    assert_eq!(&*io.actions.borrow(), &["store", "store", "store", "store"]);
    assert!(io.calls.borrow().is_empty());
    Ok(())
}
#[test]
fn simulated_typed_text_only_rejects_substitution_missing_effort_and_truncation() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let io = Fake::new();
    for lane in [OPENAI, DEEPSEEK] {
        process(root, grant(lane), &io)?;
        let model = ask(lane).model;
        let mut answer = if lane == OPENAI {
            json!({"object":"response","model":model,"store":false,"tools":[],"service_tier":"default","reasoning":{"effort":"medium"},"status":"completed","output":[{"type":"reasoning","summary":"excluded"},{"type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":"ok"}]}],"usage":{"input_tokens":3,"output_tokens":2,"total_tokens":5}})
        } else {
            json!({"object":"chat.completion","model":model,"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"ok"}}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}})
        };
        io.list(model);
        io.answer(200, answer.clone());
        let result = run_text(root, ask(lane), &io)?;
        assert_eq!(result.charge_micros, None);
        assert_eq!(result.text, "ok");
        assert_eq!((result.input_tokens, result.output_tokens), (3, 2));
        assert_eq!(result.usage(), json!({"input_tokens":3,"output_tokens":2,"total_tokens":5}));
        let (path, body) = io.calls.borrow().last().unwrap().clone();
        assert_eq!(body["model"], model);
        let mut invalid_usage = answer.clone();
        let details = if lane == OPENAI {
            "output_tokens_details"
        } else {
            "completion_tokens_details"
        };
        let mut metered = answer.clone();
        let reasoning = if lane == OPENAI { 1 } else { 0 };
        metered["usage"][details] = json!({"reasoning_tokens": reasoning});
        let cache = if lane == OPENAI {
            metered["usage"]["input_tokens_details"] = json!({"cached_tokens":2});
            "/usage/input_tokens_details/cached_tokens"
        } else {
            metered["usage"]["prompt_cache_hit_tokens"] = json!(2);
            metered["usage"]["prompt_cache_miss_tokens"] = json!(1);
            "/usage/prompt_cache_hit_tokens"
        };
        io.list(model);
        io.answer(200, metered.clone());
        let result = run_text(root, ask(lane), &io)?;
        assert_eq!(result.charge_micros, None);
        assert_eq!(result.usage(), json!({
            "input_tokens":3, "cached_input_tokens":2, "output_tokens":2,
            "reasoning_output_tokens":reasoning, "total_tokens":5
        }));
        for bad in [json!(-1), json!(4), json!(1.5), json!("2"), json!(false)] {
            let mut broken = metered.clone();
            *broken.pointer_mut(cache).unwrap() = bad;
            io.list(model);
            io.answer(200, broken);
            assert!(run_text(root, ask(lane), &io).is_err());
        }
        if lane == OPENAI {
            metered["usage"]["input_tokens_details"] = json!([]);
        } else {
            metered["usage"]["prompt_cache_miss_tokens"] = json!(2);
        }
        io.list(model);
        io.answer(200, metered);
        assert!(run_text(root, ask(lane), &io).is_err());
        invalid_usage["usage"][details] = json!({"reasoning_tokens":3});
        io.list(model);
        io.answer(200, invalid_usage);
        assert!(run_text(root, ask(lane), &io).is_err());
        if lane == OPENAI {
            assert_eq!(path, Endpoint::Responses);
            assert_eq!(body["store"], false);
            assert_eq!(body["service_tier"], "default");
            assert_eq!(body["prompt_cache_options"]["mode"], "explicit");
            assert_eq!(body["tools"], json!([]));
            assert_eq!(body["reasoning"]["effort"], "medium");
            answer["reasoning"]["effort"] = Value::Null;
        } else {
            assert_eq!(path, Endpoint::Chat);
            assert_eq!(body["thinking"]["type"], "disabled");
            assert_eq!(body["messages"][0]["content"], ask(lane).prompt);
            answer["choices"][0]["finish_reason"] = json!("length");
        }
        io.list(model);
        io.answer(200, answer.clone());
        assert!(run_text(root, ask(lane), &io).is_err());
        answer["model"] = json!("other");
        answer["reasoning"] = json!({"effort":"medium"});
        if lane == DEEPSEEK {
            answer["choices"][0]["finish_reason"] = json!("stop");
        }
        io.list(model);
        io.answer(200, answer);
        assert!(run_text(root, ask(lane), &io).is_err());
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn test_message_requires_approval_and_never_returns_model_text() -> Result<()> {
    for lane in [DEEPSEEK,OPENAI] {
        let dir=tempfile::tempdir()?;
        let io=Fake::new();
        process(dir.path(),save(lane,false),&io)?;
        let send=||process(dir.path(),Request::TestMessage{lane:lane.into(),consent:true},&io);
        io.accept.set(false);
        assert!(send().is_err());
        assert!(io.calls.borrow().is_empty());
        io.accept.set(true);
        io.answer(200,json!({"choices":[{"message":{"content":"private"}}],"output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"private"}]}]}));
        assert_eq!(send()?,json!({"result":"reply"}));
        let calls=io.calls.borrow();
        assert_eq!(calls.len(),1);
        let body=&calls[0].1;
        assert_eq!(body[if lane==OPENAI {"max_output_tokens"}else{"max_tokens"}],16);
        assert!(body.to_string().contains("Reply only with OK."));
    }
    Ok(())
}
