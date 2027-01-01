//! Synthetic transport only. No desktop prompts, OS keychain or HTTP calls.
use super::*;
use std::collections::VecDeque;
struct Fake {
    calls: Vec<wire::Request>,
    replies: VecDeque<Value>,
}
impl Fake {
    fn new(replies: Vec<Value>) -> Self {
        Self {
            calls: vec![],
            replies: replies.into(),
        }
    }
    fn verified(visibility: &str) -> Self {
        Self::new(vec![
            json!({"path":"universes/12","group":"groups/56","visibility":visibility,"displayName":"Test Experience","description":"private fixture description"}),
            json!({"path":"universes/12/places/34","displayName":"Test Place","root":true,"serverSize":20}),
        ])
    }
}
impl Api for Fake {
    fn send(&mut self, req: wire::Request) -> Result<Value> {
        self.calls.push(req);
        self.replies
            .pop_front()
            .context("Simulated loss of response")
    }
}
fn slot(env: Environment) -> Slot {
    Slot {
        env,
        target: Target {
            universe_id: "12".into(),
            place_id: "34".into(),
            owner_id: "56".into(),
            group: true,
        },
        scope: "scope".into(),
        grant: "grant".into(),
        binding: "binding".into(),
        active: true,
        last: None,
        saved: None,
    }
}
fn place() -> Upload {
    Upload::validate(
        "exports/example.rbxlx",
        Kind::Save,
        br#"<roblox version="4"></roblox>"#.to_vec(),
    )
    .unwrap()
}
fn completion(published: bool) -> Value {
    json!({"path":"operations/job-1","done":true,"response":{"path":"assets/34","revisionId":"99","isPublished":published}})
}
fn attempt(slot: &mut Slot, api: &mut Fake, kind: Kind) -> Result<()> {
    let file = place();
    let req = wire::Request::upload(&slot.target, kind, "", &file)?;
    workflow::submit(slot, api, kind, file.digest, req, |_, _| Ok(()))
}

#[test]
fn local_routes_cannot_supply_secrets_paths_or_release_fixture_operations() {
    for input in [
        json!({"environment":"development","key":"discard"}),
        json!({"environment":"development","path":"file.rbxl"}),
        json!({"environment":"development","op":"publish"}),
        json!({"environment":"invalid"}),
    ] {
        assert!(Action::parse("save", &input).is_err());
    }
    for (op, fields) in [
        (
            "message",
            json!({"environment":"release","topic":"updates","message":"hello"}),
        ),
        (
            "inspect",
            json!({"environment":"release","fixture":"alpha"}),
        ),
        ("upload", json!({"environment":"release","name":"Image"})),
    ] {
        assert!(Action::parse(op, &fields).is_err());
    }
    let (_, _, a) = Action::parse(
        "publish",
        &json!({"environment":"release","confirmation":"PUBLISH 34 v99"}),
    )
    .unwrap();
    for op in [
        Operation::Read,
        Operation::ConnectorRead,
        Operation::ConnectorWrite,
        Operation::Publish,
        Operation::Irreversible,
    ] {
        assert!(a.policy().contains(&op));
    }
    assert!(
        Action::Message {
            topic: "a".into(),
            message: "b".into()
        }
        .policy()
        .contains(&Operation::Announce)
    );
    for id in ["0", "-1", "01", "1.9", "a", "18446744073709551615"] {
        assert!(!decimal(id));
    }
    assert!(decimal("9007199254740993"));
}

#[test]
fn metadata_is_pinned_compact_and_visibility_is_fresh() -> Result<()> {
    let mut slot = slot(Environment::Development);
    let mut api = Fake::verified("PRIVATE");
    let value = wire::metadata(&mut api, slot.env, &slot.target)?;
    assert_eq!(api.calls[0].path, "/cloud/v2/universes/12");
    assert_eq!(api.calls[1].path, "/cloud/v2/universes/12/places/34");
    assert_eq!(value["matches"], true);
    assert!(!value.to_string().contains("fixture description"));
    for visibility in ["PUBLIC", "UNKNOWN"] {
        let mut changed = Fake::verified(visibility);
        assert!(attempt(&mut slot, &mut changed, Kind::Save).is_err());
        assert!(changed.calls.iter().all(|r| r.verb == "GET"));
        assert!(slot.last.is_none());
    }
    let mut moved = Fake::verified("PRIVATE");
    moved.replies[0]["group"] = json!("groups/999");
    assert!(wire::guard(&mut moved, slot.env, &slot.target).is_err());
    assert_eq!(moved.calls.len(), 1);
    let mut wrong = Fake::verified("PRIVATE");
    wrong.replies[1]["path"] = json!("universes/12/places/99");
    assert!(wire::guard(&mut wrong, slot.env, &slot.target).is_err());
    Ok(())
}

#[test]
fn only_one_scoped_synthetic_entry_has_a_bounded_preview() -> Result<()> {
    let slot = slot(Environment::Development);
    let path = "universes/12/data-stores/AgentHarnessDev/scopes/fixtures/entries/test-alpha";
    let mut entry = json!({"path":path,"id":"test-alpha","state":"ACTIVE",
        "value":{"score":42,"text":"hidden fixture body","userId":100,"gold":false,
            "123456789":100,"member123456789":true,"width":3},"attributes":{"hidden":true}});
    let mut api = Fake::new(vec![entry.clone()]);
    assert!(wire::inspect(&mut api, &slot.target, "bad name").is_err());
    assert!(api.calls.is_empty());
    let view = wire::inspect(&mut api, &slot.target, "alpha")?;
    assert_eq!(api.calls[0].verb, "GET");
    assert_eq!(api.calls[0].path, format!("/cloud/v2/{path}"));
    assert_eq!(view["preview"]["score"], 42);
    assert_eq!(view["preview"]["gold"], false);
    assert_eq!(view["preview"]["width"], 3);
    assert!(!view.to_string().contains("123456789"));
    assert!(!view.to_string().contains("hidden") && !view.to_string().contains("userId"));
    entry["users"] = json!(["123"]);
    assert!(wire::inspect(&mut Fake::new(vec![entry]), &slot.target, "alpha").is_err());
    Ok(())
}

#[test]
fn an_async_save_needs_its_own_confirmed_receipt_before_separate_publish() -> Result<()> {
    let mut slot = slot(Environment::Release);
    let mut api = Fake::verified("PUBLIC");
    assert!(attempt(&mut slot, &mut api, Kind::Publish).is_err());
    assert!(api.calls.is_empty());
    api.replies.push_back(json!({"path":"operations/job-1"}));
    attempt(&mut slot, &mut api, Kind::Save)?;
    let req = &api.calls[2];
    assert_eq!(req.verb, "PATCH");
    assert_eq!(req.path, "/assets/v1/assets/34");
    let body = std::str::from_utf8(&req.body)?;
    assert!(body.contains(r#""published":false"#) && body.contains("application/xml"));
    assert!(!body.contains("example.rbxlx"));
    assert!(slot.blocked() && slot.saved.is_none());
    assert!(attempt(&mut slot, &mut api, Kind::Save).is_err());
    api.replies.push_back(completion(false));
    let done = wire::check(&mut api, &slot.target, slot.pending()?)?;
    assert_eq!(api.calls[3].path, "/assets/v1/operations/job-1");
    slot.record(done);
    assert!(!slot.blocked());
    assert!(slot.publish_revision("PUBLISH 34 v98").is_err());
    assert_eq!(slot.publish_revision("PUBLISH 34 v99")?, "99");
    assert!(slot.verify_digest(Kind::Publish, &"0".repeat(64)).is_err());
    let mut publish = Fake::verified("PUBLIC");
    publish.replies.push_back(completion(true));
    attempt(&mut slot, &mut publish, Kind::Publish)?;
    assert!(std::str::from_utf8(&publish.calls[2].body)?.contains(r#""published":true"#));
    assert!(slot.saved.is_none());
    assert!(slot.publish_revision("PUBLISH 34 v99").is_err());
    Ok(())
}

#[test]
fn loss_of_response_never_replays_or_marks_an_upload_complete() -> Result<()> {
    let mut slot = slot(Environment::Development);
    let mut api = Fake::verified("PRIVATE");
    assert!(attempt(&mut slot, &mut api, Kind::Save).is_err());
    assert!(slot.blocked() && slot.saved.is_none());
    assert!(attempt(&mut slot, &mut api, Kind::Save).is_err());
    assert_eq!(api.calls.len(), 3);
    let job = slot.last.as_ref().unwrap();
    assert!(wire::receipt(&slot.target, job, &completion(true)).is_err());
    let mut mismatched = completion(false);
    mismatched["response"]["path"] = json!("assets/98");
    assert!(wire::receipt(&slot.target, job, &mismatched).is_err());
    let mut pending = job.clone();
    pending.operation = Some("job-2".into());
    assert!(wire::receipt(&slot.target, &pending, &completion(false)).is_err());
    assert!(wire::receipt(&slot.target, job, &json!({"path":"operations/not/a/job"})).is_err());
    let error = wire::receipt(
        &slot.target,
        job,
        &json!({"path":"operations/job-1","done":true,"error":{"message":"internal fixture"}}),
    )?;
    assert_eq!(error.receipt, Receipt::Failed);
    assert!(!serde_json::to_string(&error)?.contains("internal fixture"));
    Ok(())
}

#[test]
fn announcements_and_images_use_restricted_request_shapes() -> Result<()> {
    let mut slot = slot(Environment::Development);
    let mut api = Fake::verified("PRIVATE");
    api.replies.push_back(Value::Null);
    let req = wire::Request::message(&slot.target, "system", "Hello testers")?;
    assert_eq!(req.path, "/cloud/v2/universes/12:publishMessage");
    assert_eq!(
        serde_json::from_slice::<Value>(&req.body)?,
        json!({"topic":"AHDev-system","message":"Hello testers"})
    );
    assert!(wire::Request::message(&slot.target, "system", "first\nsecond").is_err());
    let mut ledger = vec![];
    workflow::submit(
        &mut slot,
        &mut api,
        Kind::Message,
        String::new(),
        req,
        |state, _| {
            ledger.push(state.last.as_ref().unwrap().receipt.clone());
            Ok(())
        },
    )?;
    assert_eq!(ledger, [Receipt::Unknown, Receipt::Sent]);
    assert!(!serde_json::to_string(&slot)?.contains("Hello testers"));
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2, 2).write_to(&mut png, image::ImageFormat::Png)?;
    let file = Upload::validate("local.png", Kind::Image, png.into_inner())?;
    let req = wire::Request::upload(&slot.target, Kind::Image, "Sprite", &file)?;
    assert_eq!(req.path, "/assets/v1/assets");
    let body = String::from_utf8_lossy(&req.body);
    assert!(
        body.contains(r#""assetPrivacy":"Restricted""#)
            && body.contains(r#""expectedPrice":0"#)
            && body.contains(r#""groupId":"56""#)
            && body.contains("image/png")
    );
    assert!(!body.contains("local.png"));
    assert!(Upload::validate("unknown.png", Kind::Image, vec![1, 2, 3]).is_err());
    Ok(())
}

#[test]
fn no_write_if_local_receipt_fails_and_no_server_body_in_error() -> Result<()> {
    let mut slot = slot(Environment::Development);
    let mut api = Fake::verified("PRIVATE");
    let file = place();
    let request = wire::Request::upload(&slot.target, Kind::Save, "", &file)?;
    assert!(
        workflow::submit(
            &mut slot,
            &mut api,
            Kind::Save,
            file.digest,
            request,
            |_, _| bail!("simulated disk limit")
        )
        .is_err()
    );
    assert_eq!(api.calls.len(), 2);
    let error = http::decode(403, b"private service detail", false).unwrap_err();
    assert!(error.is::<http::Rejected>() && !error.to_string().contains("private service detail"));
    assert!(http::decode(200, b"", true)?.is_null());
    assert!(http::decode(200, b"", false).is_err());
    assert!(http::decode(200, &vec![0; 256 * 1024 + 1], false).is_err());
    Ok(())
}
