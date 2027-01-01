//! Native controller tests. All accounts, authorizations and replies are local fixtures.
use super::*;
use std::cell::Cell;

const TOKEN: &str = "synthetic-test-token";
const SONG: &str = "bc9301ac-697a-4cfa-b8d6-09e8d6897219";
const OTHER: &str = "51a38d46-eb6e-4157-b2d8-fc116e03a31a";
const VOICE: &str = "ZZ21447syntheticABCD";

#[derive(Default)]
struct Service {
    calls: Cell<usize>,
    submissions: Cell<usize>,
    estimates: Cell<usize>,
    balance: Cell<u64>,
    deny: Cell<bool>,
    lose_answer: Cell<bool>,
    price: Cell<u64>,
}
impl Service {
    fn ready() -> Self {
        Self {
            balance: Cell::new(40),
            price: Cell::new(5),
            ..Self::default()
        }
    }
}

fn tool(name: &str, params: Value) -> Value {
    json!({"name":name,"inputSchema":{"type":"object","properties":params},"description":"remote provider text"})
}
fn catalog() -> Value {
    let text = json!({"type":"string"});
    let number = json!({"type":"integer"});
    let flag = json!({"type":"boolean"});
    json!({"tools":[
        tool("account-usage",json!({})),
        tool("library-list",json!({"limit":number})),
        tool("audio-create",json!({"instrumental":flag,"description":text,"idempotency_key":text})),
        tool("get_balance",json!({})),
        tool("list_tasks",json!({"page_size":number})),
        tool("creative_list_voices",json!({"page_size":number})),
        tool("creative_generate_speech",json!({"voice_id":text,"prompt":text,"model_id":text,"estimate_only":flag,"generations_count":number})),
        tool("plan_job",json!({"source":text,"ai_model":text,"quantity":number,"textured":flag,"purpose":text,"geometry_resolution":text})),
        tool("text_to_3d_preview",json!({"ai_model":text,"prompt":text,"request_id":text,"geometry_resolution":text}))
    ]})
}
impl Http for Service {
    fn request(
        &self,
        url: &str,
        body: Option<(&str, &str)>,
        headers: &[(&str, &str)],
    ) -> Outcome<Reply> {
        self.calls.set(self.calls.get() + 1);
        let make = |status, body: String| Reply {
            status,
            body,
            content_type: "application/json".into(),
            session: None,
        };
        let (mime, text) = body.unwrap();
        if url == oauth::metadata::site(Provider::Suno).revoke {
            assert_eq!(mime, "application/x-www-form-urlencoded");
            return Ok(make(200, String::new()));
        }
        assert_eq!(mime, "application/json");
        assert!(
            [Provider::Suno, Provider::ElevenLabs, Provider::Meshy]
                .iter()
                .any(|p| p.resource() == url)
        );
        assert!(headers.contains(&("Authorization", "Bearer synthetic-test-token")));
        if self.deny.get() {
            return Ok(make(401, format!("denied {TOKEN}")));
        }
        let v: Value = serde_json::from_str(text).unwrap();
        let result = match v["method"].as_str().unwrap() {
            "server/discover" => {
                json!({"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}})
            }
            "tools/list" => catalog(),
            "tools/call" => {
                let a = &v["params"]["arguments"];
                let price = self.price.get();
                let reply = match v["params"]["name"].as_str().unwrap() {
                    "account-usage" => {
                        json!({"suno_account":{"credits_remaining":self.balance.get()}})
                    }
                    "get_balance" => json!({"balance":self.balance.get()}),
                    "library-list" => {
                        json!({"items":[{"id":SONG,"title":"Overhead","status":"complete","private":TOKEN}]})
                    }
                    "creative_list_voices" => {
                        json!({"voices":[{"voice_id":VOICE,"category":"premade","name":"River"}]})
                    }
                    "creative_generate_speech" if a["estimate_only"] == true => {
                        self.estimates.set(self.estimates.get() + 1);
                        json!({"estimate":{"credits":price,"generations_count":1,"blocking_errors":[]}})
                    }
                    "plan_job" => {
                        self.estimates.set(self.estimates.get() + 1);
                        json!({"quantity":1,"status":"ready","total_credits":price,"max_total_credits":price,"enough_credits":true,
                            "balance":self.balance.get(),"not_available_here":null,"plan_limits":null,
                            "steps":[{"id":1,"credits":price,"tool":"text_to_3d_preview",
                                "arguments":{"ai_model":"meshy-t3","prompt":"{{prompt}}","request_id":"{{request_id}}"}}]})
                    }
                    kind @ ("audio-create" | "creative_generate_speech" | "text_to_3d_preview") => {
                        self.submissions.set(self.submissions.get() + 1);
                        if self.lose_answer.get() {
                            return Err("Mock provider did not respond.");
                        }
                        match kind {
                            "audio-create" => json!({"clip_ids":[SONG,OTHER]}),
                            "creative_generate_speech" => {
                                json!({"flow_id":"flow_000000001","session_ids":["take_000001"]})
                            }
                            _ => {
                                json!({"status":"CREATED","task_id":SONG,"task_type":"text-to-3d-preview"})
                            }
                        }
                    }
                    _ => panic!("unexpected tool invocation"),
                };
                json!({"structuredContent":reply})
            }
            _ => panic!("unexpected provider method"),
        };
        Ok(make(
            200,
            json!({"jsonrpc":"2.0","id":v["id"],"result":result}).to_string(),
        ))
    }
}

fn session(http: &Service, p: Provider, create: bool) -> Mutex<Slot> {
    let grant = if p == Provider::Suno {
        oauth::simulated_grant(TOKEN, create, false)
    } else {
        oauth::simulated_for(p, TOKEN, create, false)
    };
    let mut account = Account::new(grant, Region::Global);
    operations::verify(p, &mut account, http).unwrap();
    Mutex::new(Slot {
        revision: 3,
        active: Some(account),
        ..Slot::default()
    })
}

fn call(
    slot: &Mutex<Slot>,
    http: &Service,
    p: Provider,
    action: &str,
    extra: Value,
    approve: &dyn Fn(&str) -> bool,
) -> Outcome<Value> {
    let mut input = json!({"provider":p,"action":action});
    if !matches!(action, "status" | "cancel" | "connect") {
        input["session"] = json!(3)
    }
    input
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let request = serde_json::from_value(input).unwrap();
    let value = execute(
        slot,
        request,
        http,
        &|| true,
        &|_| panic!("unexpected browser launch"),
        &|id| {
            assert_eq!(id, SONG);
            Ok(())
        },
        approve,
    )?;
    for hidden in [
        TOKEN,
        "remote provider text",
        "synthetic-test-token",
        "Bearer ",
        "One test take",
    ] {
        assert!(!value.to_string().contains(hidden));
    }
    Ok(value)
}

fn never(_: &str) -> bool {
    panic!("must not ask for spending approval here")
}
fn create() -> Value {
    json!({"credits":10,"description":"A new original instrumental","instrumental":true})
}

#[test]
fn offline_status_cannot_read_an_account_or_send_arbitrary_arguments() {
    let p = Provider::Suno;
    let http = Service::ready();
    let slot = session(&http, p, false);
    let status = call(&slot, &http, p, "status", json!({}), &never).unwrap();
    assert_eq!(status["state"], "connected");
    assert_eq!(status["capabilities"]["create"], false);
    assert!(status["balance"].is_null() && status["songs"].is_null() && status["price"].is_null());
    assert!(!status.to_string().contains("audio-create"));
    assert!(
        serde_json::from_value::<Request>(json!({"provider":p,"action":"create","url":"invalid"}))
            .is_err()
    );
    for (action, extra) in [
        ("balance", json!({"session":4})),
        ("items", json!({})),
        ("connect", json!({"region":"in"})),
        ("status", json!({"id":"arbitrary"})),
    ] {
        assert!(call(&slot, &http, p, action, extra, &never).is_err());
    }
    call(&slot, &http, p, "create", create(), &never).unwrap();
    assert_eq!(http.calls.get(), 2);
}

#[test]
fn preview_requires_a_song_returned_to_this_session_and_disconnect_clears_it() {
    let p = Provider::Suno;
    let http = Service::ready();
    let slot = session(&http, p, false);
    assert!(
        call(&slot, &http, p, "preview", json!({"id":OTHER}), &never).unwrap()["message"]
            .as_str()
            .unwrap()
            .contains("not verified")
    );
    let list = call(&slot, &http, p, "library", json!({}), &never).unwrap();
    assert_eq!(list["songs"][0]["id"], SONG);
    assert!(!list.to_string().contains("private"));
    let result = call(&slot, &http, p, "preview", json!({"id":SONG}), &never).unwrap();
    assert!(result["message"].as_str().unwrap().contains("browser"));
    let cleared = call(&slot, &http, p, "disconnect", json!({}), &never).unwrap();
    assert_eq!(cleared["session"], 4);
    assert_eq!(cleared["state"], "disconnected");
    assert!(call(&slot, &http, p, "library", json!({}), &never).is_err());
    assert_eq!(http.calls.get(), 4);
}

#[test]
fn creation_rechecks_balance_and_exclusively_consumes_one_approval() {
    let p = Provider::Suno;
    let http = Service::ready();
    let slot = session(&http, p, true);
    let invoke =
        |a: &str, e: Value, f: &dyn Fn(&str) -> bool| call(&slot, &http, p, a, e, f).unwrap();
    invoke("create", create(), &never);
    assert_eq!(
        invoke("balance", json!({}), &never)["balance"]["remaining"],
        40
    );
    http.balance.set(32);
    invoke("create", create(), &never);
    invoke("balance", json!({}), &never);
    invoke("create", create(), &|_| false);
    invoke("create", create(), &never);
    assert_eq!(http.submissions.get(), 0);
    invoke("balance", json!({}), &never);
    let reply = invoke("create", create(), &|msg| {
        assert!(
            msg.contains("10 credits")
                && msg.contains("32")
                && msg.contains("original instrumental")
        );
        assert_eq!(invoke("status", json!({}), &never)["state"], "busy");
        assert_eq!(
            call(&slot, &http, p, "create", create(), &never).unwrap_err(),
            BUSY
        );
        true
    });
    assert_eq!(reply["songs"].as_array().unwrap().len(), 2);
    invoke("create", create(), &never);
    assert_eq!(http.submissions.get(), 1);
}

#[test]
fn uncertain_creation_and_denied_access_do_not_retry() {
    let p = Provider::Suno;
    let http = Service::ready();
    let slot = session(&http, p, true);
    call(&slot, &http, p, "balance", json!({}), &never).unwrap();
    http.lose_answer.set(true);
    let response = call(&slot, &http, p, "create", create(), &|_| true).unwrap();
    assert_eq!(response["state"], "unverified");
    assert!(response["message"].as_str().unwrap().contains("library"));
    call(&slot, &http, p, "create", create(), &never).unwrap();
    assert_eq!(http.submissions.get(), 1);
    http.deny.set(true);
    let response = call(&slot, &http, p, "verify", json!({}), &never).unwrap();
    assert_eq!(response["state"], "expired");
    assert!(slot.lock().unwrap().active.is_none());
}

#[test]
fn access_can_be_revoked_while_the_native_review_is_open() {
    let p = Provider::Suno;
    let http = Service::ready();
    let slot = session(&http, p, true);
    call(&slot, &http, p, "balance", json!({}), &never).unwrap();
    let mut body = create();
    body["provider"] = json!(p);
    body["action"] = json!("create");
    body["session"] = json!(3);
    let ok = Cell::new(true);
    let result = execute(
        &slot,
        serde_json::from_value(body).unwrap(),
        &http,
        &|| ok.get(),
        &|_| unreachable!(),
        &|_| unreachable!(),
        &|_| {
            ok.set(false);
            true
        },
    )
    .unwrap();
    assert!(result["songs"].is_null());
    assert_eq!(http.submissions.get(), 0);
}

#[test]
fn paid_tools_require_opt_in_and_a_current_matching_one_use_quote() {
    for p in [Provider::ElevenLabs, Provider::Meshy] {
        let http = Service::ready();
        let blocked = session(&http, p, false);
        let slot = session(&http, p, true);
        let call = |slot: &Mutex<Slot>, a: &str, e: Value, f: &dyn Fn(&str) -> bool| {
            call(slot, &http, p, a, e, f).unwrap()
        };
        assert_eq!(
            call(&blocked, "status", json!({}), &never)["capabilities"]["generate"],
            false
        );
        assert_eq!(
            call(&slot, "status", json!({}), &never)["capabilities"]["generate"],
            true
        );
        let mut input = json!({"description":"One test take","credits":7});
        if p == Provider::ElevenLabs {
            let voices = call(&slot, "items", json!({}), &never);
            assert_eq!(voices["items"][0]["choice"], VOICE);
            input["choice"] = json!(VOICE);
        }
        let quote = || call(&slot, "estimate", input.clone(), &never)["estimate"].clone();
        let submit = |q: &Value, f: &dyn Fn(&str) -> bool| {
            call(&slot, "generate", json!({"ticket":q["ticket"]}), f)
        };
        let first = quote();
        assert_eq!(first["credits"], 5);
        http.price.set(6);
        submit(&first, &never);
        http.price.set(20);
        assert!(quote().is_null());
        http.price.set(5);
        let next = quote();
        submit(&next, &|_| false);
        submit(&next, &never);
        assert_eq!(http.submissions.get(), 0);
        let last = quote();
        let receipt = submit(&last, &|message| {
            message.contains("5 credits") && message.contains("One test take")
        });
        assert!(receipt["receipt"]["id"].is_string(), "{p:?}: {receipt}");
        submit(&last, &never);
        assert_eq!(http.submissions.get(), 1);
    }
}

#[test]
fn expired_or_unverified_accounts_discard_available_actions() {
    let p = Provider::Suno;
    let http = Service::ready();
    let slot = session(&http, p, true);
    slot.lock()
        .unwrap()
        .active
        .as_mut()
        .unwrap()
        .verified
        .as_mut()
        .unwrap()
        .checked -= FRESH;
    let stale = call(&slot, &http, p, "status", json!({}), &never).unwrap();
    assert!(stale["state"] == "unverified" && stale["capabilities"].is_null());
    slot.lock().unwrap().active.as_mut().unwrap().grant = oauth::simulated_grant(TOKEN, true, true);
    let expired = call(&slot, &http, p, "status", json!({}), &never).unwrap();
    assert!(expired["state"] == "expired" && expired["capabilities"].is_null());
    assert!(slot.lock().unwrap().active.is_none());
    assert_eq!(http.calls.get(), 2);
}
