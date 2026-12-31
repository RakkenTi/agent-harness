use super::*;
use std::fs;
use tempfile::{TempDir, tempdir};

struct Scope(TempDir, Harness, Value);
impl Scope {
    fn new() -> Result<Self> {
        let root = tempdir()?;
        let h = Harness::open(&root.path().join("profile"))?;
        let folder = root.path().join("project");
        fs::create_dir(&folder)?;
        let p = h.write(|tx| crate::projects::add(tx, folder.to_str().unwrap(), h.profile()))?;
        h.write(|tx| {
            tx.put(
                "chats",
                &json!({"id":"main","project":p,"branch":"branch","revision":1}),
            )?;
            tx.put(
                "chats",
                &json!({"id":"other","project":p,"branch":"branch","revision":1}),
            )
        })?;
        Ok(Self(
            root,
            h,
            json!({"project":p,"permission":1,"chat":"main","branch":"branch","expected":1}),
        ))
    }
    fn call(&self, extra: Value) -> Result<Value> {
        let mut req = self.2.clone();
        req.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        dispatch(&self.1, req)
    }
}

#[test]
fn templates_are_exact_bounded_and_not_recursive() -> Result<()> {
    let s = Scope::new()?;
    let prompt=s.call(json!({"op":"save","scope":"chat","kind":"prompt","title":"Review","body":"Check {{topic}} and {{topic}}."}))?;
    assert_eq!(prompt["variables"], json!(["topic"]));
    let mut render = json!({"op":"render","id":prompt["id"],"digest":prompt["digest"],"values":{"topic":"{{literal}}" }});
    assert_eq!(
        s.call(render.clone())?["text"],
        "Check {{literal}} and {{literal}}."
    );
    for values in [
        json!({}),
        json!({"topic":" "}),
        json!({"topic":"ok","extra":"x"}),
        json!({"topic":"x".repeat(1025)}),
    ] {
        render["values"] = values;
        assert!(s.call(render.clone()).is_err());
    }
    for invalid in [
        "{{1bad}}",
        "{{bad name}}",
        "{{x",
        "bad}}",
        "{{__proto__}}",
        "{{a.b}}",
    ] {
        assert!(template(invalid, None).is_err());
    }
    assert!(
        template(
            &"{{x}}".repeat(12),
            Some(&BTreeMap::from([("x".into(), "a".repeat(800))]))
        )
        .is_err()
    );
    assert!(entry("skill", "Example", "password = \"a-private-value\"").is_err());
    assert!(
        s.call(json!({"op":"enable","id":prompt["id"],"digest":prompt["digest"]}))
            .is_err()
    );
    assert_eq!(
        s.call(json!({"op":"list","chat":"other"}))?["items"],
        json!([])
    );
    assert!(
        s.call(json!({"op":"remove","chat":"other","id":prompt["id"],"digest":prompt["digest"]}))
            .is_err()
    );
    assert!(s.call(json!({"op":"list","expected":2})).is_err());
    assert!(s.call(json!({"op":"list","branch":"different"})).is_err());
    Ok(())
}

#[test]
fn discovery_rejects_links_credentials_changes_and_overflow() -> Result<()> {
    let s = Scope::new()?;
    let base = s.0.path().join("project/.agents");
    let skills = base.join("skills/inspect");
    let prompts = base.join("prompts");
    fs::create_dir_all(&skills)?;
    fs::create_dir_all(&prompts)?;
    fs::write(skills.join("SKILL.md"), "Inspect the layout.")?;
    fs::write(prompts.join("outline.md"), "Outline {{topic}}")?;
    fs::write(prompts.join("old.md"), "client_secret = \"example-secret\"")?;
    fs::write(prompts.join("large.md"), "x".repeat(MAX_BODY + 1))?;
    let outside = s.0.path().join("outside.md");
    fs::write(&outside, "Unrelated")?;
    fs::hard_link(&outside, prompts.join("alias.md"))?;
    let found = s.call(json!({"op":"list"}))?;
    let rows = found["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(found["skipped"], true);
    assert!(!found.to_string().contains("Unrelated"));
    let skill = rows.iter().find(|item| item["kind"] == "skill").unwrap();
    let req = json!({"op":"render","id":skill["id"],"digest":skill["digest"]});
    assert_eq!(s.call(req.clone())?["text"], "Inspect the layout.");
    fs::write(skills.join("SKILL.md"), "Changed")?;
    assert!(s.call(req).is_err());
    assert!(
        s.call(json!({"op":"enable","id":skill["id"],"digest":skill["digest"]}))
            .is_err()
    );
    Ok(())
}

#[test]
fn project_skill_copies_pin_reviewed_sources_and_never_follow_changes() -> Result<()> {
    let mut scope = Scope::new()?;
    scope
        .1
        .set_trust(scope.2["project"].as_str().unwrap(), 1, true)?;
    scope.2["permission"] = json!(2);
    let source = scope
        .0
        .path()
        .join("project/.agent-harness/skills/check/SKILL.md");
    fs::create_dir_all(source.parent().unwrap())?;
    fs::write(&source, "Read the checklist.")?;
    let file = scope.call(json!({"op":"list"}))?["items"][0].clone();
    let mut save = json!({"op":"save","scope":"chat","kind":"skill","title":"Checklist","body":file["body"],
        "origin":{"id":file["id"],"digest":file["digest"]}});
    let saved = scope.call(save.clone())?;
    assert_eq!(saved["origin"]["source"], file["source"]);
    assert_eq!(saved["origin"]["digest"], file["digest"]);
    assert!(saved["shared"].is_null());
    let enabled = scope.call(json!({"op":"enable","id":saved["id"],"digest":saved["digest"]}))?;
    fs::write(&source, "Updated instructions.")?;
    assert!(scope.call(save.clone()).is_err());
    save["id"] = saved["id"].clone();
    save["digest"] = enabled["digest"].clone();
    assert!(scope.call(save.clone()).is_err());
    let catalog = scope.call(json!({"op":"list"}))?;
    let old = &catalog["items"][0];
    let new = &catalog["items"][1];
    assert_eq!(*old, enabled);
    assert_eq!(old["body"], "Read the checklist.");
    assert_ne!(old["origin"]["digest"], new["digest"]);
    assert_eq!(
        scope.call(json!({"op":"list","chat":"other"}))?["items"],
        json!([new])
    );
    save["origin"]["digest"] = new["digest"].clone();
    save["body"] = new["body"].clone();
    let edited = scope.call(save.clone())?;
    assert_eq!(edited["id"], saved["id"]);
    assert_eq!(edited["origin"]["digest"], new["digest"]);
    assert!(edited["shared"].is_null());
    assert_eq!(edited["revision"], 2);
    assert!(scope.call(save.clone()).is_err());
    save["digest"] = edited["digest"].clone();
    save["origin"]["source"] = json!("outside.md");
    assert!(scope.call(save.clone()).is_err());
    save["origin"] = Value::Null;
    save["body"] = json!("Local edits.");
    fs::remove_file(&source)?;
    let local = scope.call(save)?;
    assert_eq!(local["origin"], edited["origin"]);
    assert!(!source.exists());
    Ok(())
}

#[test]
fn grants_are_bounded_per_worker_and_revocable_after_permission_changes() -> Result<()> {
    let mut scope = Scope::new()?;
    let p = scope.2["project"].clone();
    let project = scope.1.set_trust(p.as_str().unwrap(), 1, true)?;
    scope.2["permission"] = json!(2);
    let grant = |chat: &str, area: &str, body: &str| -> Result<Value> {
        let saved = scope.call(json!({"op":"save","chat":chat,"scope":area,"kind":"skill","title":"Review","body":body}))?;
        scope.call(json!({"op":"enable","chat":chat,"id":saved["id"],"digest":saved["digest"]}))
    };
    let common = grant("main", "project", "Shared instructions.")?;
    for chat in ["main", "other"] {
        for _ in 0..3 {
            grant(chat, "chat", &chat.repeat(180))?;
        }
        assert!(grant(chat, "chat", "Overflow.").is_err());
    }
    assert!(grant("main", "project", "Overflow.").is_err());
    let r = json!({"id":"r","project":p,"chat":"main","branch":"branch","editing":true,"permission":2,"revision":1});
    let t = json!({"id":"t","project":p,"chat":"main","branch":"branch","run":"r","role":"implementer","revision":1});
    let (body, receipts) = scope.1.write(|tx| {
        tx.put("runs", &r)?;
        tx.put("tasks", &t)?;
        context(tx, &project, &r, &t)
    })?;
    assert_eq!(receipts.as_array().unwrap().len(), MAX_SKILLS);
    assert!(body.contains("Shared instructions."));
    assert!(body.contains("main") && !body.contains("other"));
    assert!(!body.contains("Overflow."));
    scope.1.set_trust(p.as_str().unwrap(), 2, false)?;
    scope.2["permission"] = json!(3);
    let cleared =
        scope.call(json!({"op":"disable","id":common["id"],"digest":common["digest"]}))?;
    assert!(cleared["shared"].is_null());
    assert!(
        scope
            .call(json!({"op":"enable","id":cleared["id"],"digest":cleared["digest"]}))
            .is_err()
    );
    Ok(())
}

#[test]
fn only_opted_in_revision_reaches_a_permitted_editor() -> Result<()> {
    let mut scope = Scope::new()?;
    let p = scope.2["project"].clone();
    let skill=scope.call(json!({"op":"save","scope":"chat","kind":"skill","title":"Naming","body":"Use descriptive identifiers."}))?;
    let enable = json!({"op":"enable","id":skill["id"],"digest":skill["digest"]});
    assert!(scope.call(enable.clone()).is_err());
    let project = scope.1.set_trust(p.as_str().unwrap(), 1, true)?;
    assert!(scope.call(enable.clone()).is_err());
    scope.2["permission"] = json!(2);
    let shared = scope.call(enable.clone())?;
    assert!(scope.call(enable).is_err());
    let r = json!({"id":"r","project":p,"chat":"main","branch":"branch","editing":true,"permission":2,"revision":1});
    let t = json!({"id":"t","project":p,"chat":"main","branch":"branch","run":"r","role":"implementer","revision":1});
    let sample = |r: &Value, t: &Value| {
        scope.1.write(|tx| {
            tx.put("runs", r)?;
            tx.put("tasks", t)?;
            context(tx, &project, r, t)
        })
    };
    let (text, receipts) = sample(&r, &t)?;
    assert!(text.contains("Use descriptive identifiers."));
    assert!(text.len() <= MAX_CONTEXT);
    assert_eq!(receipts[0]["digest"], shared["digest"]);
    for (key, value) in [
        ("editing", json!(false)),
        ("background", json!(true)),
        ("side", json!({})),
        ("permission", json!(1)),
    ] {
        let mut bad = r.clone();
        bad[key] = value;
        assert!(sample(&bad, &t)?.0.is_empty());
    }
    for (key, value) in [
        ("role", json!("critic")),
        ("denied", json!(["isolatedEdit"])),
        ("denied", json!(["read"])),
    ] {
        let mut bad = t.clone();
        bad[key] = value;
        assert!(sample(&r, &bad)?.0.is_empty());
    }
    let edit = json!({"op":"save","id":skill["id"],"digest":shared["digest"],"scope":"project","kind":"skill","title":"Naming","body":"z".repeat(MAX_CONTEXT)});
    let changed = scope.call(edit.clone())?;
    assert!(scope.call(edit).is_err());
    assert!(sample(&r, &t)?.0.is_empty());
    assert!(
        scope
            .call(json!({"op":"enable","id":changed["id"],"digest":changed["digest"]}))
            .is_err()
    );
    assert!(sample(&r, &t)?.0.is_empty());
    Ok(())
}
