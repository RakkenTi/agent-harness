use anyhow::Result;
use serde_json::{Value, json};
use agent_workspace::{Harness, Request, context::*};

#[test]
fn measured_trigger_reserves_room_and_never_uses_billing_totals() {
    assert_eq!(
        trigger(Some(258400), Some(155039), 60, 0).unwrap(),
        Some(false)
    );
    assert_eq!(
        trigger(Some(258400), Some(155040), 60, 0).unwrap(),
        Some(true)
    );
    assert_eq!(
        trigger(Some(258400), Some(170000), 70, 10900).unwrap(),
        Some(true)
    );
    assert_eq!(trigger(None, Some(900000), 80, 0).unwrap(), None);
    assert_eq!(trigger(Some(258400), None, 80, 0).unwrap(), None);
    assert!(trigger(Some(258400), Some(200000), 100, 0).is_err());
}

fn call(h: &Harness, p: &Value, c: &str, action: Value) -> Result<Value> {
    let request: Request = serde_json::from_value(
        json!({"id":uuid::Uuid::new_v4(),"project":p,"chat":c,"branch":format!("branch-{c}"),"expected":0,"action":action}),
    )?;
    h.apply(request)
}
#[test]
fn corrected_memory_forget_undo_and_clean_reconstruction_are_scoped() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let h = Harness::open(&tmp.path().join("home"))?;
    let p = &h.snapshot()?["projects"][0]["id"];
    let second = tmp.path().join("other");
    std::fs::create_dir(&second)?;
    let q = &call(&h, p, "local", json!({"kind":"addProject","root":second}))?["project"];
    let entry = |text: &str| json!({"kind":"memory","op":"save","layer":"project","key":"Sky","text":text,"source":"design.md#sky","confirmed":true});
    call(&h, p, "local", entry("Red"))?;
    call(&h, p, "local", entry("Blue"))?;
    call(&h, q, "other", entry("Orange"))?;
    let m = &h.snapshot()?["memory"];
    assert_eq!(m[0]["status"], "superseded");
    assert_eq!(m[1]["previous"], m[0]["id"]);
    let recall = |p: &Value, c: &str| h.recall(p.as_str().unwrap(), c).unwrap().to_string();
    assert!(
        recall(p, "local").contains("Blue")
            && !recall(p, "local").contains("Red")
            && !recall(p, "local").contains("Orange")
    );
    assert!(!recall(q, "other").contains("Blue"));
    call(
        &h,
        p,
        "local",
        json!({"kind":"memory","op":"forget","entry":m[1]["id"]}),
    )?;
    assert!(!recall(p, "local").contains("Blue"));
    call(
        &h,
        p,
        "local",
        json!({"kind":"memory","op":"restore","entry":m[0]["id"]}),
    )?;
    assert!(recall(p, "local").contains("Red"));
    assert!(call(&h,p,"local",json!({"kind":"memory","op":"save","layer":"global","key":"Global","text":"Leak project material"})).is_err());
    Ok(())
}
#[test]
fn settings_are_versioned_scoped_and_cannot_lower_the_model_floor() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let h = Harness::open(tmp.path())?;
    let p = &h.snapshot()?["projects"][0]["id"];
    let set = |target: &str, key: &str, v: Value, version: i64| {
        call(
            &h,
            p,
            "local",
            json!({"kind":"configure","target":target,"key":key,"value":v,"version":version}),
        )
    };
    for (k, v) in [
        ("model", json!("other")),
        ("workers", json!(64)),
        ("threshold", json!(30)),
        ("effort", json!("low")),
        ("roleEffort", json!({"critic":"low"})),
        ("trusted", json!(true)),
    ] {
        assert!(set("global", k, v, 0).is_err());
    }
    set("global", "workers", json!(6), 0)?;
    assert!(set("global", "workers", json!(7), 0).is_err());
    set("project", "workers", json!(1), 0)?;
    set("project", "threshold", json!(65), 1)?;
    set("project", "denied", json!(["editor"]), 2)?;
    assert!(set("project", "denied", json!([]), 3).is_err());
    let snap = h.snapshot()?;
    assert_eq!(snap["projects"][0]["threshold"], 65);
    assert_eq!(snap["settings"][0]["workers"], 6);
    assert_eq!(snap["projects"][0]["workers"], 1);
    Ok(())
}
