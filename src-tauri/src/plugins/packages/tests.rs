use super::*;
#[test]
fn image_packages_match_their_pinned_identities() -> Result<()> {
    for &(id, version, _, _) in INDEX {
        package(id, version)?;
    }
    assert!(package("arbitrary", "1.0.0").is_err());
    assert!(package(INVENTORY, "2.0.0").is_err());
    Ok(())
}

fn change(obj: &mut Value, op: &str, key: &str, version: &str) -> Result<()> {
    let target = if matches!(op, "deny" | "inherit") {
        "project"
    } else {
        "global"
    };
    let mut next = obj.clone();
    edit(
        &mut next,
        &parse(target, &json!({"api":1,"op":op,"id":key,"version":version}))?,
    )?;
    *obj = next;
    Ok(())
}

#[test]
fn contract_rejects_cycles_conflicts_unknown_fields_and_incompatible_hosts() -> Result<()> {
    let mut a = package(INVENTORY, "1.0.0")?.0;
    let b = package(PATHS, "1.0.0")?.0;
    let graph =
        |a: Manifest| BTreeMap::from([(INVENTORY.to_owned(), a), (PATHS.to_owned(), b.clone())]);
    resolve(&graph(a.clone()))?;
    a.dependencies.insert(PATHS.into(), "*".into());
    assert!(
        resolve(&graph(a.clone()))
            .unwrap_err()
            .to_string()
            .contains("cycle")
    );
    a.dependencies.clear();
    a.conflicts.push(PATHS.into());
    assert!(resolve(&graph(a.clone())).is_err());
    a.api = [2, 3];
    assert!(a.compatible().is_err());
    let mut code: Value = serde_json::from_str(INDEX[0].3)?;
    code["script"] = json!("arbitrary");
    assert!(serde_json::from_value::<Manifest>(code).is_err());
    assert!(parse("project", &json!({"api":1,"op":"enable","id":INVENTORY})).is_err());
    assert!(
        parse(
            "global",
            &json!({"api":2,"op":"install","id":INVENTORY,"version":"1.0.0"})
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn lifecycle_preserves_denials_and_restores_version_and_data() -> Result<()> {
    let mut state = json!({});
    let mut p = json!({"id":"one"});
    assert!(change(&mut state, "install", PATHS, "1.0.0").is_err());
    change(&mut state, "install", INVENTORY, "1.0.0")?;
    assert_eq!(effective(&state, &p)?, json!({}));
    change(&mut state, "enable", INVENTORY, "")?;
    change(&mut state, "install", PATHS, "1.0.0")?;
    change(&mut state, "enable", PATHS, "")?;
    assert!(change(&mut state, "uninstall", INVENTORY, "").is_err());
    state[KEY][INVENTORY]["limit"] = json!(25);
    change(&mut state, "update", INVENTORY, "1.1.0")?;
    assert_eq!(state[KEY][INVENTORY]["limit"], 25);
    change(&mut state, "reset", INVENTORY, "")?;
    assert_eq!(state[KEY][INVENTORY]["limit"], 10);
    change(&mut state, "revert", INVENTORY, "1.0.0")?;
    assert_eq!(state[KEY][INVENTORY]["limit"], 25);
    assert_eq!(state[KEY][INVENTORY]["version"], "1.0.0");
    change(&mut p, "deny", INVENTORY, "")?;
    assert_eq!(effective(&state, &p)?, json!({}));
    assert!(effective(&state, &json!({"id":"two"}))?[PATHS].is_object());
    assert!(change(&mut p, "inherit", PATHS, "").is_err());
    let mut damaged = state.clone();
    damaged[KEY][INVENTORY]["digest"] = json!("changed");
    assert!(effective(&damaged, &json!({})).is_err());
    change(&mut damaged, "safe", "", "")?;
    assert_eq!(effective(&damaged, &json!({}))?, json!({}));
    change(&mut state, "uninstall", PATHS, "")?;
    change(&mut state, "uninstall", INVENTORY, "")?;
    assert_eq!(state[KEY], json!({}));
    Ok(())
}

#[test]
fn candidate_checks_all_installed_and_rollback_slots_and_safe_mode_allows_repair() -> Result<()> {
    let mut state = json!({});
    compatible_profile(&state)?;
    for key in [INVENTORY, PATHS] {
        change(&mut state, "install", key, "1.0.0")?;
        change(&mut state, "enable", key, "")?;
    }
    change(&mut state, "update", INVENTORY, "1.1.0")?;
    change(&mut state, "disable", INVENTORY, "")?;
    assert_eq!(effective(&state, &json!({}))?, json!({}));
    change(&mut state, "enable", INVENTORY, "")?;
    assert_eq!(state[KEY][PATHS]["enabled"], false);
    compatible_profile(&state)?;
    state[KEY][INVENTORY]["previous"]["digest"] = json!("mismatch");
    assert!(compatible_profile(&state).is_err());
    state[KEY][PATHS]["digest"] = json!("mismatch");
    change(&mut state, "safe", "", "")?;
    assert!(compatible_profile(&state).is_err());
    assert!(change(&mut state, "resume", "", "").is_err());
    assert!(change(&mut state, "uninstall", INVENTORY, "").is_err());
    change(&mut state, "uninstall", PATHS, "")?;
    change(&mut state, "uninstall", INVENTORY, "")?;
    change(&mut state, "resume", "", "")?;
    compatible_profile(&state)
}

#[test]
fn pinned_verifier_requires_named_evidence_and_bounds_work() -> Result<()> {
    let mut state = json!({});
    for key in [INVENTORY, PATHS] {
        change(&mut state, "install", key, "1.0.0")?;
        change(&mut state, "enable", key, "")?;
    }
    let run = json!({"pluginPin":{"packages":effective(&state,&json!({}))?}});
    let mut checks = BTreeSet::new();
    requirements(&run, &mut checks);
    assert!(checks.contains(PORTABLE));
    verify_paths(&run, &["good/a.txt".into()])?;
    assert!(verify_paths(&run, &["A.txt".into(), "a.txt".into()]).is_err());
    assert!(verify_paths(&run, &["x".repeat(201)]).is_err());
    assert!(verify_paths(&run, &[]).is_err());
    assert!(verify_paths(&run, &vec!["a".to_string(); 4097]).is_err());
    assert!(verify_paths(&json!({}), &["file".into()]).is_err());
    let tree = "b".repeat(40);
    let review = json!({"critic":"review","tree":tree,"checks":[PORTABLE],"revision":1,"verdict":"accept","observations":"All aspects look correct.","issues":[]});
    assert!(
        crate::verification::decide(
            &[PORTABLE.into()],
            &[],
            &review,
            1,
            &tree,
            "fingerprint",
            &[]
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn management_requires_consent_drains_and_revokes_across_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = crate::Harness::open(dir.path())?;
    h.write(|tx| {
        let mut global = tx.get("settings", "global")?;
        let mut p = json!({"id":"project","kind":"Godot"});
        tx.put("projects", &p)?;
        let install = json!({"api":1,"op":"install","id":INVENTORY,"version":"1.0.0"});
        assert!(manage(tx, &mut global, "global", &install, false).is_err());
        manage(tx, &mut global, "global", &install, true)?;
        tx.put("settings", &global)?;
        manage(
            tx,
            &mut global,
            "global",
            &json!({"api":1,"op":"enable","id":INVENTORY}),
            true,
        )?;
        tx.put("settings", &global)?;
        let r =
            json!({"id":"run","project":"project","pluginPin":pin_for(tx,&p)?,"status":"working"});
        tx.put("runs", &r)?;
        recheck(tx, &p, &r)?;
        let update = json!({"api":1,"op":"update","id":INVENTORY,"version":"1.1.0"});
        assert!(
            prompt("global", &update)?
                .unwrap()
                .contains("artifact-metadata")
        );
        assert!(manage(tx, &mut global, "global", &update, true).is_err());
        manage(
            tx,
            &mut p,
            "project",
            &json!({"api":1,"op":"deny","id":INVENTORY}),
            false,
        )?;
        tx.put("projects", &p)?;
        assert!(recheck(tx, &p, &r).is_err());
        Ok(())
    })?;
    drop(h);
    crate::Harness::open(dir.path())?.write(|tx| {
        let p = tx.get("projects", "project")?;
        assert!(pin_for(tx, &p)?["packages"].is_null());
        assert!(recheck(tx, &p, &tx.get("runs", "run")?).is_err());
        Ok(())
    })
}
