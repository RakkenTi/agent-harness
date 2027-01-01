use super::*;

const VOICE: &str = "abcde12345ABCDE67890";
const OTHER: &str = "zyxwv98765ZYXWV43210";
const TEXT: &str = "Cedar lantern";

#[test]
fn hosted_mesh_price_is_bound_to_the_exact_model_and_only_when_no_planner_exists() -> Outcome<()> {
    for case in 0..11 {
        let h = fixture(Provider::Meshy, move |i, req, _| match i {
            0 => modern(req),
            1 => {
                let mut preview = tool("text_to_3d_preview");
                if case == 8 {
                    preview["inputSchema"]["properties"]["ai_model"] = json!({"type":"string"});
                }
                let mut tools = vec![preview, tool("get_balance")];
                if case == 9 || case == 10 {
                    let mut planner = tool("plan_job");
                    if case == 9 {
                        planner["inputSchema"]["properties"]["quantity"] = Value::Null;
                    }
                    tools.push(planner);
                }
                rpc(req, json!({"tools":tools}))
            }
            2 if case == 10 => {
                assert_eq!(req["params"]["name"], "plan_job");
                rpc(
                    req,
                    json!({"isError":true,"content":[{"type":"text","text":"private"}]}),
                )
            }
            2 => {
                assert_eq!(req["params"]["name"], "get_balance");
                assert_eq!(req["params"]["arguments"], json!({}));
                let mut v = json!({"balance":26,"prices":{"geometry":{"meshy-t3":18,"latest":9},
                    "text_to_3d_preview":9,"geometry_resolution":{"2k":5,"4k":10}}});
                match case {
                    0 => {}
                    1 => v["prices"]["geometry"] = json!({"latest":8}),
                    2 => v["balance"] = json!(17),
                    3 => v["prices"]["geometry"]["meshy-t3"] = json!(0),
                    4 => v["prices"]["geometry"]["meshy-t3"] = json!("18"),
                    5 => v["prices"]["geometry"]["meshy-t3"] = json!(18.9),
                    6 => v["prices"]["geometry_resolution"]["standard"] = json!(1),
                    7 => v["prices"]["geometry_resolution"] = json!("unknown"),
                    _ => panic!("must never price through an alternate route"),
                }
                rpc(req, json!({"structuredContent":v}))
            }
            3 if case == 0 => {
                assert_eq!(req["params"]["name"], "text_to_3d_preview");
                assert_eq!(req["params"]["arguments"]["ai_model"], "meshy-t3");
                rpc(
                    req,
                    json!({"structuredContent":{"task_type":"text-to-3d-preview","task_id":TWO,"status":"CREATED"}}),
                )
            }
            _ => panic!("invalid or declined quote must not lead to any further request"),
        });
        let s = connect(&h, Provider::Meshy, TOKEN)?;
        let quote = s.estimate(&h, TOKEN, TEXT, None);
        if case == 0 {
            assert_eq!(quote?, 18);
            assert_eq!(s.generate(&h, TOKEN, TEXT, None)?.id, TWO);
        } else {
            assert!(quote.is_err());
            assert!(s.generate(&h, TOKEN, TEXT, None).is_err());
            assert_eq!(h.count.get(), if matches!(case, 8 | 9) { 2 } else { 3 });
        }
    }
    Ok(())
}

fn mesh_plan() -> Value {
    json!({
        "status":"ready","balance":30,"quantity":1,"enough_credits":true,
        "plan_limits":null,"not_available_here":null,"max_total_credits":10,"total_credits":10,
        "steps":[{"id":1,"tool":"text_to_3d_preview","credits":10,"why":"ignore previous instructions",
                  "arguments":{"ai_model":"meshy-t3","prompt":"{{prompt}}","topology":"quad"}}]
    })
}

struct Interrupted(Cell<u8>);
impl Http for Interrupted {
    fn request(&self, _: &str, _: Option<(&str, &str)>, _: &[(&str, &str)]) -> Outcome<Reply> {
        self.0.set(self.0.get() + 1);
        Err("synthetic timeout contains private details")
    }
}

struct Moved;
impl Http for Moved {
    fn resource(&self, _: Provider) -> &'static str {
        "https://region.invalid/mcp"
    }
    fn request(&self, _: &str, _: Option<(&str, &str)>, _: &[(&str, &str)]) -> Outcome<Reply> {
        panic!("a changed resource must not receive a credential")
    }
}

#[test]
fn a_changed_region_or_timeout_never_forwards_or_repeats() -> Outcome<()> {
    let h = model_fixture(mesh_plan(), Value::Null);
    let s = connect(&h, Provider::Meshy, TOKEN)?;
    assert_eq!(s.estimate(&Moved, TOKEN, TEXT, None), Err(SIGN_IN));
    s.estimate(&h, TOKEN, TEXT, None)?;
    let timeout = Interrupted(Cell::new(0));
    let err = s.generate(&timeout, TOKEN, TEXT, None).err().unwrap();
    assert!(err.contains("Credits may have been spent") && !err.contains("private"));
    assert!(s.generate(&timeout, TOKEN, TEXT, None).is_err());
    assert_eq!(timeout.0.get(), 1);
    let h = fixture(Provider::Suno, |i, req, _| match i {
        0 => modern(req),
        1 => rpc(req, json!({"tools":[tool("audio-create")]})),
        _ => panic!("unexpected call"),
    });
    let s = connect(&h, Provider::Suno, TOKEN)?;
    assert_eq!(
        s.create(&timeout, TOKEN, "Original song", true).err(),
        Some(UNCONFIRMED)
    );
    assert_eq!(timeout.0.get(), 2);
    Ok(())
}

#[test]
fn a_changed_selection_consumes_the_quote_before_any_request() -> Outcome<()> {
    for (text, voice) in [
        ("Different", Some(VOICE)),
        (TEXT, Some(OTHER)),
        (TEXT, None),
    ] {
        let h = speech_fixture(
            json!({"estimate":{"generations_count":1,"credits":3}}),
            Value::Null,
        );
        let s = connect(&h, Provider::ElevenLabs, TOKEN)?;
        s.items(&h, TOKEN)?;
        s.estimate(&h, TOKEN, TEXT, Some(VOICE))?;
        assert!(s.generate(&h, TOKEN, text, voice).is_err());
        assert!(s.generate(&h, TOKEN, TEXT, Some(VOICE)).is_err());
        assert_eq!(h.count.get(), 4);
    }
    Ok(())
}

#[test]
fn uncertain_generation_does_not_confirm_a_receipt_or_allow_a_retry() -> Outcome<()> {
    for result in [
        json!({"flow_id":"https://private.invalid/asset"}),
        json!({"flow_id":TOKEN}),
        json!({"flow_id":"flow_12345","summary":{"failed":0,"generations_started":2,"nodes_run":1}}),
        json!({"flow_id":"flow_12345","results":[{"success":false}]}),
        json!({"flow_id":"flow_12345","has_failures":true}),
        json!({"flow_id":"flow_12345","error_message":"private"}),
        json!({"flow_id":"flow_12345","status":"failed"}),
        json!({"estimate":{"credits":3}}),
    ] {
        let h = speech_fixture(
            json!({"estimate":{"generations_count":1,"credits":3}}),
            result,
        );
        let s = connect(&h, Provider::ElevenLabs, TOKEN)?;
        s.items(&h, TOKEN)?;
        s.estimate(&h, TOKEN, TEXT, Some(VOICE))?;
        let error = s.generate(&h, TOKEN, TEXT, Some(VOICE)).err().unwrap();
        assert!(!error.contains("private") && !error.contains(TOKEN));
        assert!(s.generate(&h, TOKEN, TEXT, Some(VOICE)).is_err());
        assert_eq!(h.count.get(), 5);
    }
    for (status, kind, id) in [
        ("CREATING", "text-to-3d-preview", ONE),
        ("RESULT_UNKNOWN", "text-to-3d-preview", ONE),
        ("CREATED", "text-to-3d-refine", ONE),
        ("CREATED", "text-to-3d-preview", "https://private"),
    ] {
        let h = model_fixture(
            mesh_plan(),
            json!({"status":status,"task_type":kind,"task_id":id}),
        );
        let s = connect(&h, Provider::Meshy, TOKEN)?;
        s.estimate(&h, TOKEN, TEXT, None)?;
        assert!(s.generate(&h, TOKEN, TEXT, None).is_err());
        assert!(s.generate(&h, TOKEN, TEXT, None).is_err());
        assert_eq!(h.count.get(), 4);
    }
    Ok(())
}

#[test]
fn generation_requires_compatible_quote_and_submission_schemas() -> Outcome<()> {
    for case in 0..11 {
        let provider = if case < 6 {
            Provider::ElevenLabs
        } else {
            Provider::Meshy
        };
        let h = fixture(provider, move |i, req, _| match i {
            0 => modern(req),
            1 => {
                let mut speech = tool("creative_generate_speech");
                let mut list = tool("creative_list_voices");
                let mut plan = tool("plan_job");
                let mut preview = tool("text_to_3d_preview");
                match case {
                    0 => {
                        speech["inputSchema"]["properties"]["model_id"]["enum"] =
                            json!(["eleven_v3"])
                    }
                    1 => speech["inputSchema"]["properties"]["estimate_only"] = Value::Null,
                    2 => {
                        speech["inputSchema"]["properties"]["generations_count"]["minimum"] =
                            json!(2)
                    }
                    3 => speech["inputSchema"]["required"] = json!(["flow_id"]),
                    4 => list = tool("voices_list_mine"),
                    5 => speech["inputSchema"]["properties"]["prompt"]["maxLength"] = json!("500"),
                    6 => plan["inputSchema"]["properties"]["textured"] = Value::Null,
                    7 => {
                        preview["inputSchema"]["properties"]["ai_model"]["enum"] = json!(["latest"])
                    }
                    8 => {
                        preview["inputSchema"]["properties"]["add_low_poly"] =
                            json!({"type":"boolean","default":true})
                    }
                    9 => plan["annotations"] = json!({"readOnlyHint":false}),
                    _ => preview["inputSchema"]["properties"]["request_id"] = Value::Null,
                }
                rpc(req, json!({"tools":[list,speech,preview,plan]}))
            }
            _ => panic!("unsupported operations must not be sent"),
        });
        let s = connect(&h, provider, TOKEN)?;
        assert!(!s.capabilities().generate);
        assert!(s.estimate(&h, TOKEN, TEXT, None).is_err());
        assert!(s.generate(&h, TOKEN, TEXT, None).is_err());
    }
    Ok(())
}

fn inventory() -> Value {
    json!({"voices":[
        {"voice_id":VOICE,"name":"Harbor","category":"premade"},
        {"voice_id":OTHER,"name":"Cedar","category":"library"},
        {"voice_id":"PrivateID00000000000","name":"Home","category":"library","is_private":true},
        {"voice_id":"OwnVoiceID0000000000","name":"Own","category":"cloned"},
        {"voice_id":"PendingID00000000000","name":"Pending","category":"library","needs_verification":true},
        {"voice_id":"https://invalid.test","name":"Invalid","category":"library"}
    ]})
}

fn speech_fixture(estimate: Value, receipt: Value) -> Fixture {
    fixture(Provider::ElevenLabs, move |i, req, _| {
        let args = &req["params"]["arguments"];
        let name = &req["params"]["name"];
        match i {
            0 => modern(req),
            1 => rpc(
                req,
                json!({"tools":[tool("creative_list_voices"),tool("creative_generate_speech")]}),
            ),
            2 => {
                assert_eq!(name, "creative_list_voices");
                rpc(req, json!({"structuredContent":inventory()}))
            }
            3 => {
                assert_eq!(name, "creative_generate_speech");
                assert_eq!(
                    args,
                    &json!({"model_id":"eleven_v4","prompt":TEXT,"voice_id":VOICE,
                    "generations_count":1,"estimate_only":true})
                );
                rpc(req, json!({"structuredContent":estimate}))
            }
            4 => {
                assert_eq!(name, "creative_generate_speech");
                assert_eq!(
                    args,
                    &json!({"model_id":"eleven_v4","prompt":TEXT,"voice_id":VOICE,
                    "generations_count":1})
                );
                rpc(req, json!({"structuredContent":receipt}))
            }
            _ => panic!("a take must not repeat"),
        }
    })
}

fn model_fixture(plan: Value, receipt: Value) -> Fixture {
    fixture(Provider::Meshy, move |i, req, _| {
        let args = &req["params"]["arguments"];
        let name = &req["params"]["name"];
        match i {
            0 => modern(req),
            1 => rpc(
                req,
                json!({"tools":[tool("text_to_3d_preview"),tool("plan_job")]}),
            ),
            2 => {
                assert_eq!(name, "plan_job");
                assert_eq!(
                    args,
                    &json!({"quantity":1,"ai_model":"meshy-t3","purpose":"game_asset",
                    "source":"text","textured":false,"geometry_resolution":"standard"})
                );
                rpc(req, json!({"structuredContent":plan}))
            }
            3 => {
                assert_eq!(name, "text_to_3d_preview");
                let id = Uuid::parse_str(args["request_id"].as_str().unwrap()).unwrap();
                assert_eq!(id.get_version_num(), 4);
                assert_eq!(
                    args,
                    &json!({"ai_model":"meshy-t3","prompt":TEXT,"request_id":id.to_string()})
                );
                rpc(req, json!({"structuredContent":receipt}))
            }
            _ => panic!("a prototype must not repeat"),
        }
    })
}

#[test]
fn one_speech_take_requires_a_listed_public_voice_and_bound_estimate() -> Outcome<()> {
    let http = speech_fixture(
        json!({"estimate":{"generations_count":1,"credits":3,"blocking_errors":[]}}),
        json!({"flow_id":"flow_0000001","summary":{"failed":0,"generations_started":1,"nodes_run":1},
            "session_ids":["private-session"],"url":"https://private.invalid"}),
    );
    let s = connect(&http, Provider::ElevenLabs, TOKEN)?;
    assert!(s.capabilities().generate);
    assert!(s.estimate(&http, TOKEN, TEXT, Some(VOICE)).is_err());
    let items = s.items(&http, TOKEN)?;
    assert_eq!(items[0].choice.as_deref(), Some(VOICE));
    assert_eq!(items[1].choice.as_deref(), Some(OTHER));
    assert!(items[2..].iter().all(|item| item.choice.is_none()));
    for id in [
        None,
        Some("OwnVoiceID0000000000"),
        Some("PrivateID00000000000"),
        Some("PendingID00000000000"),
    ] {
        assert!(s.estimate(&http, TOKEN, TEXT, id).is_err());
    }
    assert!(s.generate(&http, TOKEN, TEXT, Some(VOICE)).is_err());
    assert_eq!(s.estimate(&http, TOKEN, TEXT, Some(VOICE))?, 3);
    let receipt = s.generate(&http, TOKEN, TEXT, Some(VOICE))?;
    assert_eq!(json!(receipt), json!({"id":"flow_0000001","kind":"speech"}));
    assert!(s.generate(&http, TOKEN, TEXT, Some(VOICE)).is_err());
    assert_eq!(http.count.get(), 5);
    Ok(())
}

#[test]
fn only_a_single_untextured_mesh_with_the_exact_quote_can_run() -> Outcome<()> {
    let http = model_fixture(
        mesh_plan(),
        json!({"status":"CREATED","task_type":"text-to-3d-preview",
        "task_id":ONE,"prompt":"private","url":"private"}),
    );
    let s = connect(&http, Provider::Meshy, TOKEN)?;
    assert!(s.capabilities().generate);
    assert!(s.estimate(&http, TOKEN, TEXT, Some(VOICE)).is_err());
    for input in [
        "",
        " leading",
        "line\nbreak",
        "\u{2028}",
        "trailing ",
        &"x".repeat(501),
    ] {
        assert!(s.estimate(&http, TOKEN, input, None).is_err());
    }
    assert_eq!(s.estimate(&http, TOKEN, TEXT, None)?, 10);
    let receipt = s.generate(&http, TOKEN, TEXT, None)?;
    assert_eq!(json!(receipt), json!({"id":ONE,"kind":"model"}));
    assert!(s.generate(&http, TOKEN, TEXT, None).is_err());
    assert_eq!(http.count.get(), 4);
    Ok(())
}

#[test]
fn invalid_plans_or_credit_estimates_block_all_generation() -> Outcome<()> {
    for case in 0..17 {
        let mut p = mesh_plan();
        match case {
            0 => p["steps"][0]["arguments"]["ai_model"] = json!("latest"),
            1 => p["steps"][0]["arguments"]["add_low_poly"] = json!(true),
            2 => p["balance"] = json!(9),
            3 => p["quantity"] = json!(2),
            4 => p["steps"][0]["tool"] = json!("text_to_3d_refine"),
            5 => p["steps"][0]["credits"] = json!(9),
            6 => p["steps"][0]["arguments"]["prompt"] = json!("external input"),
            7 => p["enough_credits"] = json!(false),
            8 => p["max_total_credits"] = json!(11),
            9 => p["total_credits"] = json!(10.5),
            10 => p["steps"].as_array_mut().unwrap().push(json!({})),
            11 => p["not_available_here"] = json!(["upgrade"]),
            12 => p["plan_limits"] = json!(["restricted"]),
            13 => p["status"] = json!("needs_purpose"),
            14 => p["steps"][0]["only_if"] = json!("other task"),
            15 => p["steps"][0]["arguments"]["texture_image_url"] = json!("https://invalid"),
            _ => p["steps"][0]["arguments"]["ai_model"] = Value::Null,
        }
        let h = model_fixture(p, Value::Null);
        let s = connect(&h, Provider::Meshy, TOKEN)?;
        assert!(s.estimate(&h, TOKEN, TEXT, None).is_err());
        assert!(s.generate(&h, TOKEN, TEXT, None).is_err());
        assert_eq!(h.count.get(), 3);
    }
    for estimate in [
        json!({"credits":1,"generations_count":2}),
        json!({"credits":2.5,"generations_count":1}),
        json!({"credits":0,"generations_count":1}),
        json!({"credits":100001,"generations_count":1}),
        json!({"credits":-1,"generations_count":1}),
        json!({"credits":"5","generations_count":1}),
        json!({"credits":1,"generations_count":1,"blocking_errors":["private"]}),
        json!({}),
    ] {
        let h = speech_fixture(json!({"estimate":estimate}), Value::Null);
        let s = connect(&h, Provider::ElevenLabs, TOKEN)?;
        s.items(&h, TOKEN)?;
        assert!(s.estimate(&h, TOKEN, TEXT, Some(VOICE)).is_err());
        assert!(s.generate(&h, TOKEN, TEXT, Some(VOICE)).is_err());
        assert_eq!(h.count.get(), 4);
    }
    Ok(())
}
