use serde_json::json;
use agent_workspace::verification::*;

#[test]
fn no_acceptance_for_missing_stale_inaccessible_contradictory_or_unreviewed_work() {
    let requirements = required(
        &[
            "ui/icon.png".into(),
            "motion/dash.gd".into(),
            "sound.ogg".into(),
        ],
        "multiplayer animation with synchronized audio",
        &[],
    );
    for kind in [
        "visual",
        "motion",
        "audio",
        "multiplayer",
        "audiovisual",
        "parser",
        "runtime",
    ] {
        assert!(requirements.iter().any(|x| x == kind), "required {kind}");
    }
    let tree = "c".repeat(40);
    let mut evidence = vec![];
    for k in &requirements {
        evidence.push(json!({"id":k,"kind":k,"status":"passed","revision":3,"tree":tree,"fingerprint":"fresh","observed":"Measured result from requested scenario","environment":"Windows","artifacts":["evidence"],"accessible":true}));
    }
    let review = json!({"tree":tree,"revision":3,"critic":"reviewer","verdict":"accept","observations":"Saw each required scene, motion, multiplayer and synchronized audio in the tested build.","checks":requirements,"issues":[]});
    let test = |e: &[serde_json::Value], r: &serde_json::Value| {
        decide(&requirements, e, r, 3, &tree, "fresh", &["author".into()])
    };
    assert!(test(&evidence, &review).is_ok());
    assert!(test(&evidence[1..], &review).is_err());
    for (k, bad) in [
        ("accessible", json!(false)),
        ("status", json!("failed")),
        ("fingerprint", json!("old")),
        ("tree", json!("moved")),
        ("revision", json!(2)),
        ("observed", json!("OK")),
    ] {
        let mut copy = evidence.clone();
        copy[0][k] = bad;
        assert!(test(&copy, &review).is_err(), "bad {k}");
    }
    for (k, bad) in [
        ("verdict", json!("reject")),
        ("checks", json!([])),
        ("critic", json!("author")),
        ("observations", json!("looks good")),
        ("issues", json!(["still broken"])),
    ] {
        let mut r = review.clone();
        r[k] = bad;
        assert!(test(&evidence, &r).is_err(), "bad {k}");
    }
    let mut negative = evidence[0].clone();
    negative["status"] = json!("failed");
    evidence.push(negative);
    assert!(test(&evidence, &review).is_err());
}
