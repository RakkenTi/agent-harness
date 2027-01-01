use super::*;
use std::cell::Cell;

fn fixture() -> Result<(tempfile::TempDir, Harness, String)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Example project");
    std::fs::create_dir(&root)?;
    let h = Harness::open(&temp.path().join("Profile"))?;
    let id = h.write(|tx| crate::projects::add(tx, root.to_str().unwrap(), h.profile()))?;
    let project = id.as_str().unwrap().to_owned();
    h.set_trust(&project, 1, true)?;
    Ok((temp, h, project))
}
fn request(key: &str, action: &str, mode: &str) -> Value {
    json!({"op":"plan","plugin":key,"action":action,"mode":mode})
}
fn view<'a>(h: &'a Harness, project: &'a str) -> ContextView<'a> {
    ContextView {
        h,
        project,
        permission: 2,
        visible: &|| true,
    }
}
fn plan_for(ctx: &ContextView, key: &str, action: &str) -> Result<Value> {
    dispatch(
        ctx.h,
        ctx.project,
        ctx.permission,
        &request(key, action, "write"),
        ctx.visible,
    )
}
fn pending(ctx: &ContextView, key: &str, action: &str) -> Result<Ticket> {
    let plan = plan_for(ctx, key, action)?;
    assert!(
        yes(&plan, "requiresApproval") && yes(&plan, "available"),
        "{plan}"
    );
    assert!(!plan.to_string().contains("Example project"));
    take(ctx, s(&plan, "ticket"))
}
#[test]
fn local_inspection_is_read_only_scoped_cancelable_and_one_use() -> Result<()> {
    let (_temp, h, p) = fixture()?;
    let ctx = view(&h, &p);
    let before = h.project(&p)?;
    let input = request("files", "verify", "read");
    let run = |v: &Value| dispatch(&h, &p, 2, v, &|| true);
    let plan = run(&input)?;
    assert!(
        yes(&plan, "available") && !yes(&plan, "requiresApproval") && n(&plan, "expires") > now()
    );
    let apply = json!({"op":"apply","ticket":plan["ticket"]});
    assert!(dispatch(&h, &p, 3, &apply, &|| true).is_err());
    assert!(dispatch(&h, &p, 2, &apply, &|| false).is_err());
    assert!(dispatch(&h, "wrong", 2, &apply, &|| true).is_err());
    assert_eq!(run(&apply)?["status"]["verified"], "catalog checked");
    assert!(run(&apply).is_err());
    let cancel = run(&input)?;
    let token = s(&cancel, "ticket");
    assert_eq!(
        run(&json!({"op":"cancel","ticket":token}))?["cancelled"],
        true
    );
    assert!(take(&ctx, token).is_err());
    let expired = run(&input)?;
    let token = s(&expired, "ticket");
    TICKETS.lock().unwrap().get_mut(token).unwrap().deadline = Instant::now();
    assert!(take(&ctx, token).is_err());
    assert_eq!(before, h.project(&p)?);
    Ok(())
}

#[test]
fn renderer_cannot_supply_actions_paths_or_permissions() -> Result<()> {
    let (_temp, h, p) = fixture()?;
    let ctx = view(&h, &p);
    for input in [
        request("unknown", "verify", "read"),
        request("files", "installBinary", "write"),
        request("files", "setup", "approve"),
        json!({"op":"apply","ticket":"bogus","grant":true}),
        json!({"op":"inventory","path":"C:/ignored"}),
        json!({"op":"plan","plugin":"mcp","packageId":"../../tool","mode":"read","action":"verify"}),
        json!({"op":"plan","plugin":"files","mode":"write","action":"enable","path":"x"}),
        json!({"op":"plan","plugin":"files","mode":"write","action":"enable","packageId":"x"}),
    ] {
        assert!(dispatch(&h, &p, 2, &input, &|| true).is_err());
    }
    let plan = dispatch(&h, &p, 2, &request("files", "disable", "read"), &|| true)?;
    assert_eq!(plan["ticket"], "");
    assert!(!yes(&plan, "available") && !yes(&plan, "requiresApproval"));
    let missing = plan_for(&ctx, "godot", "setup")?;
    assert_eq!(missing["settings"], "projects");
    assert!(!yes(&missing, "available"));
    assert_eq!(
        dispatch(&h, &p, 2, &json!({"op":"inventory"}), &|| true)?,
        json!({"packages":[]})
    );
    let unrelated = plan_for(&ctx, "connector", "enable")?;
    assert!(!yes(&unrelated, "available"));
    Ok(())
}

#[test]
fn trust_maintenance_safe_mode_and_restrictions_are_current() -> Result<()> {
    let (_temp, h, p) = fixture()?;
    let ctx = view(&h, &p);
    let old = pending(&ctx, "files", "disable")?;
    let set = |key: &str, value: Value| {
        h.write(|tx| {
            let mut g = tx.get("settings", "global")?;
            g[key] = value;
            tx.put("settings", &g)
        })
    };
    for key in ["pluginSafeMode", "maintenancePending"] {
        set(key, json!(true))?;
        assert!(plan_for(&ctx, "files", "verify").is_err());
        set(key, json!(false))?;
    }
    set("denied", json!(["installLocal"]))?;
    assert!(!yes(&plan_for(&ctx, "files", "disable")?, "available"));
    assert!(
        Review {
            view: &ctx,
            ticket: &old
        }
        .fresh()
        .is_err()
    );
    set("denied", json!(["read"]))?;
    assert!(plan_for(&ctx, "files", "verify").is_err());
    set("denied", json!([]))?;
    h.set_trust(&p, 2, false)?;
    assert!(
        Review {
            view: &ctx,
            ticket: &old
        }
        .fresh()
        .is_err()
    );
    assert!(dispatch(&h, &p, 3, &request("files", "verify", "read"), &|| true).is_err());
    Ok(())
}

// Only this test uses the process-wide review slot. Its approval callbacks
// operate exclusively on the temporary profile and never open a native UI.
#[test]
fn changes_require_fresh_confirmation_and_keep_settings_and_dependencies() -> Result<()> {
    let (_temp, h, p) = fixture()?;
    let visible = Cell::new(true);
    let check = || visible.get();
    let ctx = ContextView {
        h: &h,
        project: &p,
        permission: 2,
        visible: &check,
    };
    let initial = h.project(&p)?;
    let declined = pending(&ctx, "files", "disable")?;
    assert!(apply(&ctx, declined, &|_, _| bail!("declined")).is_err());
    let hidden = pending(&ctx, "files", "disable")?;
    assert!(
        apply(&ctx, hidden, &|_, _| {
            visible.set(false);
            Ok(())
        })
        .is_err()
    );
    visible.set(true);
    assert_eq!(h.project(&p)?, initial);
    let stale = pending(&ctx, "files", "disable")?;
    assert!(
        apply(&ctx, stale, &|_, _| h.write(|tx| {
            let mut proj = tx.get("projects", &p)?;
            proj["plugins"] = json!({"blender":false});
            proj["preferencesRevision"] = json!(1);
            tx.put("projects", &proj)
        }))
        .is_err()
    );
    assert!(crate::plugins::enabled(&h.project(&p)?, "files"));
    let accepted = pending(&ctx, "files", "disable")?;
    let result = apply(&ctx, accepted, &|_, detail| {
        assert!(detail.contains("Example project"));
        Ok(())
    })?;
    assert_eq!(result["status"]["enabled"], "no");
    assert_eq!(
        h.project(&p)?["plugins"],
        json!({"blender":false,"files":false})
    );
    let dependency = pending(&ctx, "local.portable", "setup")?;
    apply(&ctx, dependency, &|_, text| {
        assert!(text.contains("local.inventory") && text.contains("local.portable"));
        Ok(())
    })?;
    let rows = h.write(|tx| Ok(tx.get("settings", "global")?["pluginPackages"].clone()))?;
    assert_eq!(rows["local.inventory"]["enabled"], false);
    assert_eq!(rows["local.portable"]["enabled"], false);
    assert!(!yes(
        &plan_for(&ctx, "local.portable", "enable")?,
        "available"
    ));
    for key in ["local.inventory", "local.portable"] {
        let ticket = pending(&ctx, key, "enable")?;
        apply(&ctx, ticket, &|_, _| Ok(()))?;
    }
    let ticket = pending(&ctx, "local.inventory", "disable")?;
    apply(&ctx, ticket, &|_, text| {
        assert!(text.contains("also disables"));
        Ok(())
    })?;
    assert_eq!(
        h.write(|tx| Ok(tx.get("settings", "global")?["pluginPackages"].clone()))?,
        rows
    );
    Ok(())
}

#[test]
fn changed_removed_and_explicitly_disabled_kits_are_preserved() -> Result<()> {
    let (_temp, h, p) = fixture()?;
    let mut scope = view(&h, &p).snapshot()?;
    scope.global["bundledToolsDisabled"] = json!(true);
    let inspect = |dir: &str, action: &str| {
        let t = Target::new("mesh".into(), action.into(), "write".into(), None).unwrap();
        companions::creative(
            &scope,
            &t,
            Some(json!({"workspace":"ready","tools":dir,"runtime":true})),
        )
    };
    for changed in ["changed", "conflict", "unknown"] {
        assert!(!inspect(changed, "repair").available());
        assert!(!inspect(changed, "enable").available());
    }
    assert!(!inspect("removed", "repair").available());
    assert!(matches!(
        inspect("removed", "enable").effect,
        Effect::Creative("enable")
    ));
    assert!(matches!(
        inspect("missing", "repair").effect,
        Effect::Creative("repair")
    ));
    assert_eq!(inspect("ready", "repair").status["enabled"], "no");
    assert!(!inspect("ready", "repair").approval());
    Ok(())
}
