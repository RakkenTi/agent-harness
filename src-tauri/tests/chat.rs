use serde_json::json;
use agent_workspace::{Harness, Request};

#[test]
fn submit_once_and_restore_an_isolated_conversation() -> anyhow::Result<()> {
    let profile = tempfile::tempdir()?;
    let h = Harness::open(profile.path())?;
    let state = h.snapshot()?;
    assert_eq!(state["chats"], json!([]));
    let req: Request = serde_json::from_value(json!({
        "id":"request-1","project":state["projects"][0]["id"],"chat":"a","branch":"b","expected":0,
        "action":{"kind":"send","text":"Remember the blue key"}
    }))?;
    let receipt = h.apply(req.clone())?;
    assert_eq!(h.apply(req.clone())?, receipt);
    drop(h);
    let h = Harness::open(profile.path())?;
    assert_eq!(h.apply(req)?, receipt);
    let state = h.snapshot()?;
    assert_eq!(state["chats"].as_array().unwrap().len(), 1);
    assert_eq!(state["chats"][0]["branch"], "b");
    assert_eq!(state["messages"][0]["text"], "Remember the blue key");
    assert_eq!(state["runs"][0]["status"], "queued");
    Ok(())
}
