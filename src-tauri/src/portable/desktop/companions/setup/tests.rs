use super::*;
use crate::portable::desktop::companions::tests::fixture;
use std::fs;

fn job(action: Goal) -> Job {
    Job {
        plugin: "studio".into(),
        action,
        mode: Access::Write,
        package_id: None,
    }
}
fn session() -> Scope {
    Scope {
        project: "local".into(),
        folder: String::new(),
        identity: String::new(),
    }
}
fn choice() -> Decision {
    Decision {
        title: "Verify Studio".into(),
        steps: vec!["Check the local package.".into()],
        status: json!({}),
        settings: "plugins",
        effect: Some(Effect::Inspect),
        revision: Value::Null,
    }
}

#[test]
fn review_tickets_are_private_single_use_cancelable_and_expire() -> Result<()> {
    let _change = guard().unwrap();
    let queue = Reviews::default();
    let offer = || {
        queue.offer(session(), job(Goal::Verify), choice()).unwrap()["ticket"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let name = offer();
    assert!(queue.claim("wrong", &name).is_err());
    assert!(!queue.remove("wrong", &name).unwrap());
    let first = queue.claim("local", &name).unwrap();
    assert!(queue.claim("local", &name).is_err());
    assert!(queue.remove("local", &name).unwrap());
    assert!(queue.consume(&first).is_err());
    let next = queue.claim("local", &offer()).unwrap();
    queue.consume(&next).unwrap();
    assert!(queue.consume(&next).is_err());
    let expired = offer();
    queue.0.lock().unwrap()[0].expires = now() - 1;
    assert!(queue.claim("local", &expired).is_err());
    let changed = queue.claim("local", &offer()).unwrap();
    invalidate();
    assert!(queue.consume(&changed).is_err());
    let denied = Decision::denied("Blocked".into(), "Not supported", "plugins");
    let view = queue.offer(session(), job(Goal::Enable), denied).unwrap();
    assert_eq!(view["ticket"], "");
    assert_eq!(view["available"], false);
    Ok(())
}

#[test]
fn ipc_is_closed_to_paths_commands_and_cross_target_package_ids() {
    assert!(serde_json::from_value::<Input>(json!({"op":"inventory"})).is_ok());
    let mut good = json!({"op":"plan","plugin":"godot","action":"setup","mode":"write"});
    assert!(serde_json::from_value::<Input>(good.clone()).is_ok());
    good["path"] = json!("/tmp/app");
    assert!(serde_json::from_value::<Input>(good).is_err());
    for item in [
        json!({"op":"apply","ticket":"test","command":"anything"}),
        json!({"op":"plan","plugin":"godot","action":"install","mode":"write"}),
        json!({"op":"inventory","text":"unexpected"}),
    ] {
        assert!(serde_json::from_value::<Input>(item).is_err());
    }
    let mut local = job(Goal::Setup);
    local.package_id = Some("example".into());
    assert!(local.validate().is_err());
    local.plugin = "mcp".into();
    local.validate().unwrap();
    local.package_id = Some("../unsafe".into());
    assert!(local.validate().is_err());
    for key in ["studio", "wiki", "blender", "godot", "mesh", "voice"] {
        assert!(routes::target(key).is_some());
    }
    assert!(routes::target("roblox").is_none());
}

#[test]
fn chat_preserves_opt_out_and_existing_files_and_holds_only_the_selected_route() -> Result<()> {
    let _change = guard().unwrap();
    fixture(|desk, base, kits| {
        let queue = Reviews::default();
        let route = routes::target("studio").unwrap();
        let another = routes::target("wiki").unwrap();
        let inspect = |goal| routes::inspect(desk, base, kits, &job(goal), route);
        let apply = |goal| -> Result<Value> {
            let decision = inspect(goal)?;
            let view = queue.offer(session(), job(goal), decision).unwrap();
            let approval = queue
                .claim("local", view["ticket"].as_str().unwrap())
                .unwrap();
            queue.consume(&approval).unwrap();
            routes::execute(desk, base, kits, &approval, || Ok(()))
        };
        assert!(Scope::read(desk, base.path, "unknown").is_err());
        assert!(Scope::read(desk, base.path, "local")? == session());
        preference(desk, Some(true))?;
        assert!(inspect(Goal::Setup)?.effect.is_none());
        assert!(inspect(Goal::Enable)?.effect.is_none());
        assert!(matches!(
            inspect(Goal::Repair)?.effect,
            Some(Effect::Restore)
        ));
        apply(Goal::Repair)?;
        assert!(blocked(desk, route)? && blocked(desk, another)?);
        assert_eq!(states(base, kits)?, [Status::Ready; 2]);
        assert!(!inspect(Goal::Verify)?.approval());
        assert_eq!(
            apply(Goal::Verify)?["status"]["enabled"],
            "All creative tools disabled"
        );
        preference(desk, Some(false))?;
        apply(Goal::Disable)?;
        assert!(blocked(desk, route)? && !blocked(desk, another)?);
        assert!(blocked(desk, Launch::Browser(None))?);
        assert!(inspect(Goal::Setup)?.effect.is_none());
        assert_eq!(holds(desk)?, vec!["studio"]);
        let file = kits[0].root(base).join("studio/index.html");
        let original = fs::read(&file)?;
        fs::write(&file, b"local customization")?;
        for goal in [
            Goal::Verify,
            Goal::Repair,
            Goal::Setup,
            Goal::Configure,
            Goal::Enable,
        ] {
            assert!(inspect(goal)?.effect.is_none());
        }
        assert_eq!(fs::read(&file)?, b"local customization");
        fs::write(&file, original)?;
        kits[0].relocate(base, true)?;
        assert!(inspect(Goal::Repair)?.effect.is_none());
        kits[0].relocate(base, false)?;
        assert!(blocked(desk, route)?);
        apply(Goal::Enable)?;
        assert!(!blocked(desk, route)? && !blocked(desk, another)?);
        Ok(())
    })
}

#[test]
fn creative_account_reviews_do_not_launch_or_change_held_routes() -> Result<()> {
    use sha2::{Digest, Sha256};
    let _change = guard().unwrap();
    fixture(|desk, base, bundled| {
        let script = b"fixture, never run";
        let hash = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        let manifest = serde_json::to_vec(&json!({"files":{
            "desktop.pyw":hash(script),
            "voice-studio/voice_window.py":hash(script),
            "meshy-prototypes/mesh_window.py":hash(script),
        }}))?;
        let pin = hash(&manifest);
        let pair = [
            Kit { ..bundled[0] },
            Kit {
                pin: &pin,
                files: &[
                    ("contents.json", &manifest),
                    ("desktop.pyw", script),
                    ("voice-studio/voice_window.py", script),
                    ("meshy-prototypes/mesh_window.py", script),
                ],
                ..bundled[1]
            },
        ];
        pair[1].validate()?;
        assert!(routes::target("suno").is_none());
        assert_eq!(routes::suno(desk, base, &pair)?.settings, "creative-suno");
        kits::restore(base, &pair, false)?;
        let suno = routes::suno(desk, base, &pair)?;
        assert!(matches!(suno.effect, Some(Effect::Inspect)));
        assert_eq!(suno.settings, "creative-suno");
        for (plugin, settings) in [("voice","creative-elevenlabs"), ("mesh","creative-meshy")] {
            let route = routes::target(plugin).unwrap();
            let inspect = |action| routes::inspect(desk, base, &pair, &Job {
                plugin:plugin.into(), ..job(action)
            },route);
            for action in [Goal::Setup, Goal::Configure, Goal::Repair, Goal::Verify] {
                let review = inspect(action)?;
                assert!(!review.approval() && matches!(review.effect, Some(Effect::Inspect)));
                assert_eq!(review.settings, settings);
            }
            desk.db.execute("INSERT INTO companion_route_holds(route) VALUES(?)", [plugin])?;
            let held = inspect(Goal::Repair)?;
            assert!(held.effect.is_none() && held.settings == "plugins");
            assert!(blocked(desk, route)?);
        }
        preference(desk, Some(true))?;
        assert!(routes::suno(desk, base, &pair)?.effect.is_none());
        assert!(preference(desk, None)?);
        Ok(())
    })
}

#[test]
fn a_replaced_project_cannot_reuse_an_earlier_identity() -> Result<()> {
    fixture(|desk, base, _| {
        let temp = tempfile::tempdir()?;
        let folder = temp.path().join("disposable");
        fs::create_dir(&folder)?;
        let (path, identity) = runner::folder(&folder, base.path)?;
        desk.db.execute(
            "INSERT INTO projects VALUES('project-test',?1,?2)",
            [path, identity],
        )?;
        let registered = Scope::read(desk, base.path, "project-test")?;
        assert!(!registered.folder.is_empty());
        fs::rename(&folder, temp.path().join("old"))?;
        fs::create_dir(&folder)?;
        assert!(Scope::read(desk, base.path, "project-test").is_err());
        Ok(())
    })
}
