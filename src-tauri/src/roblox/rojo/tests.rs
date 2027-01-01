use super::*;
use std::{
    fs,
    net::{Ipv4Addr, TcpListener},
};

struct Fixture {
    _home: tempfile::TempDir,
    root: PathBuf,
    profile: PathBuf,
}

const MANIFEST: &str = "default.project.json";
const SCRIPT: &str = "src/server/Start.server.luau";
const ORIGINAL: &str = "print('hello')\r\n";
const EDITED: &str = "print('ready')\r\n";

impl Fixture {
    fn new() -> Result<Self> {
        let home = tempfile::tempdir()?;
        let folder = home.path().canonicalize()?;
        let root = folder.join("Sample place");
        let profile = folder.join("App");
        fs::create_dir(&root)?;
        fs::create_dir(&profile)?;
        let f = Self {
            _home: home,
            root,
            profile,
        };
        for (name, text) in [
            (SCRIPT, ORIGINAL),
            ("src/client/Boot.client.lua", "print('client')\n"),
            ("src/modules/Score/init.luau", "return {}\n"),
            ("src/modules/Score/Format.lua", "return function() end"),
            ("other/Idle.lua", "return 2"),
            ("Sample.rbxlx", "<roblox/>"),
            ("assets/Planet.rbxm", "model"),
        ] {
            files::write_new(&f.root, name, text.as_bytes())?;
        }
        f.manifest(json!({"name":"Synthetic","tree":{"$className":"DataModel",
            "ReplicatedStorage":{"Shared":{"$path":"src/modules"}},
            "StarterPlayer":{"StarterPlayerScripts":{"$path":"src/client"}},
            "ServerScriptService":{"$path":"src/server"}},"servePlaceIds":[12,15]}))?;
        Ok(f)
    }
    fn manifest(&self, body: Value) -> Result<()> {
        fs::write(self.root.join(MANIFEST), serde_json::to_vec_pretty(&body)?)?;
        Ok(())
    }
    fn plan(&self) -> Result<mapping::Snapshot> {
        let info = mapping::inspect(&self.root, MANIFEST)?;
        mapping::Snapshot::reviewed(&self.root, MANIFEST, s(&info["plan"], "revision"))
    }
    fn edit(&self) -> Result<Edit> {
        review(
            &self.root,
            &json!({"path":SCRIPT,"base":hash(ORIGINAL),"content":EDITED}),
        )
    }
}

#[test]
fn discovers_places_maps_init_and_lists_unmapped_sources() -> Result<()> {
    let f = Fixture::new()?;
    assert!(detect(&f.root));
    assert!(!detect(&f.profile));
    let info = mapping::inspect(&f.root, "")?;
    assert_eq!(info["places"], json!(["Sample.rbxlx"]));
    assert_eq!(info["models"], json!(["assets/Planet.rbxm"]));
    assert_eq!(info["plan"]["allowedPlaces"], json!(["12", "15"]));
    assert_eq!(info["plan"]["port"], 34872);
    assert_eq!(info["plan"]["files"], 5);
    assert!(
        info["plan"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["instance"] == "game/ServerScriptService"
                && node["source"] == "src/server")
    );
    let find = |path: &str| {
        info["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["path"] == path)
            .unwrap()
    };
    assert_eq!(
        find(SCRIPT)["instances"][0]["instance"],
        "game/ServerScriptService/Start"
    );
    assert_eq!(find("src/client/Boot.client.lua")["kind"], "LocalScript");
    assert_eq!(
        find("src/modules/Score/init.luau")["instances"][0],
        json!({"instance":"game/ReplicatedStorage/Shared/Score","kind":"ModuleScript"})
    );
    assert_eq!(find("other/Idle.lua")["instances"], json!([]));
    assert!(fs::read_dir(&f.profile)?.next().is_none());
    Ok(())
}

#[test]
fn nested_projects_preserve_instance_names_and_detect_ambiguous_init() -> Result<()> {
    let f = Fixture::new()?;
    files::write_new(
        &f.root,
        "src/modules/default.project.json",
        br#"{"name":"Nested","tree":{"$className":"Folder","Scores":{"$path":"Score"}}}"#,
    )?;
    let info = mapping::inspect(&f.root, MANIFEST)?;
    let row = info["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["path"] == "src/modules/Score/init.luau")
        .unwrap();
    assert_eq!(
        row["instances"][0]["instance"],
        "game/ReplicatedStorage/Shared/Scores"
    );
    files::write_new(&f.root, "src/modules/Score/init.client.lua", b"print(1)")?;
    assert!(f.plan().is_err());
    Ok(())
}

#[test]
fn rejects_traversal_circular_projects_hard_links_and_private_text() -> Result<()> {
    let f = Fixture::new()?;
    for path in [
        "../outside.lua",
        "/outside.lua",
        "C:/temp/out.lua",
        r"src\..\outside.lua",
        "foo:bar.lua",
        ".git/hidden.lua",
        "src/CON.lua",
        "x./a.lua",
        "default.project.json",
    ] {
        f.manifest(json!({"name":"Check","tree":{"$path":path}}))?;
        assert!(f.plan().is_err(), "{path}");
    }
    f.manifest(json!({"tree":{"$path":{"optional":"../sibling.luau"}}}))?;
    assert!(f.plan().is_err());
    f.manifest(json!({"tree":{"$path":"src/server"}}))?;
    fs::hard_link(f.root.join(SCRIPT), f.profile.join("link"))?;
    assert!(f.plan().is_err());
    assert!(files::source(&f.root, SCRIPT).is_err());
    assert!(
        files::change(&f.root, SCRIPT, ORIGINAL, EDITED, || panic!(
            "no checkpoint"
        ))
        .is_err()
    );
    assert_eq!(fs::read_to_string(f.profile.join("link"))?, ORIGINAL);
    assert!(files::validate_text("local password = 'synthetic-placeholder'").is_err());
    Ok(())
}

#[test]
fn reviewed_inputs_are_scoped_and_stale_snapshots_are_rejected() -> Result<()> {
    let f = Fixture::new()?;
    let first = f.plan()?;
    first.materialize(&f.profile)?;
    assert!(!f.profile.join("other/Idle.lua").exists());
    assert!(!f.profile.join("Sample.rbxlx").exists());
    assert!(first.materialize(&f.profile).is_err());
    fs::write(f.root.join("other/Idle.lua"), "return 42")?;
    assert_eq!(f.plan()?.revision, first.revision);
    fs::write(f.root.join(SCRIPT), EDITED)?;
    assert!(mapping::Snapshot::reviewed(&f.root, MANIFEST, &first.revision).is_err());
    let second = f.plan()?;
    assert_eq!(first.changed_scripts(&second)?, vec![SCRIPT]);
    first.replace_scripts(&f.profile, &second)?;
    assert_eq!(fs::read_to_string(f.profile.join(SCRIPT))?, EDITED);
    fs::write(f.profile.join(SCRIPT), "independent edit")?;
    assert!(second.replace_scripts(&f.profile, &first).is_err());
    assert_eq!(
        fs::read_to_string(f.profile.join(SCRIPT))?,
        "independent edit"
    );
    files::write_new(&f.root, "src/server/New.lua", b"return 3")?;
    assert!(second.changed_scripts(&f.plan()?).is_err());
    Ok(())
}

#[test]
fn preview_is_single_use_and_concurrent_edit_or_checkpoint_failure_prevents_writes() -> Result<()> {
    let f = Fixture::new()?;
    let mut state = State::default();
    let preview = state.preview(f.edit()?);
    let ticket = s(&preview, "ticket");
    assert!(state.take("wrong").is_err());
    let edit = state.take(ticket)?;
    assert!(state.take(ticket).is_err());
    assert!(
        files::change(&f.root, SCRIPT, &edit.before, &edit.after, || bail!(
            "synthetic checkpoint failure"
        ))
        .is_err()
    );
    assert_eq!(fs::read_to_string(f.root.join(SCRIPT))?, ORIGINAL);
    fs::write(f.root.join(SCRIPT), "external save")?;
    assert!(f.edit().is_err());
    assert!(
        files::change(&f.root, SCRIPT, &edit.before, &edit.after, || panic!(
            "no checkpoint"
        ))
        .is_err()
    );
    assert_eq!(fs::read_to_string(f.root.join(SCRIPT))?, "external save");
    Ok(())
}

#[test]
fn replacement_with_identical_bytes_invalidates_an_existing_review() -> Result<()> {
    let f = Fixture::new()?;
    let edit = f.edit()?;
    fs::rename(f.root.join(SCRIPT), f.root.join("original.luau"))?;
    files::write_new(&f.root, SCRIPT, ORIGINAL.as_bytes())?;
    let result = files::change_bound(
        &f.root,
        SCRIPT,
        &edit.before,
        &edit.after,
        Some(&edit.identity),
        || panic!("A replaced file must never reach the checkpoint step."),
    );
    assert!(
        result
            .err()
            .is_some_and(|e| e.to_string().contains("replaced"))
    );
    assert_eq!(fs::read_to_string(f.root.join(SCRIPT))?, ORIGINAL);
    Ok(())
}

#[test]
fn git_bundle_round_trip_preserves_staging_and_rejects_changed_files() -> Result<()> {
    if !checkpoints::available() {
        ensure!(
            std::env::var_os("HARNESS_TEST_ROJO").is_none(),
            "The opt-in desktop acceptance run requires Git for Windows."
        );
        eprintln!("Git for Windows is not installed.");
        return Ok(());
    }
    let f = Fixture::new()?;
    fs::create_dir(f.root.join(".git"))?;
    fs::write(f.root.join(".git/index"), "synthetic staged bytes")?;
    let scope = "Roblox/Rojo/fixture";
    let edit = f.edit()?;
    let commit = files::change(&f.root, SCRIPT, &edit.before, &edit.after, || {
        checkpoints::save(&f.profile, scope, &edit)
    })?;
    assert_eq!(fs::read_to_string(f.root.join(SCRIPT))?, EDITED);
    assert_eq!(checkpoints::list(&f.profile, scope)?[0]["commit"], commit);
    assert!(checkpoints::rollback(&f.profile, "Roblox/Rojo/other", &f.root, &commit).is_err());
    fs::write(f.root.join(SCRIPT), "newer")?;
    assert!(checkpoints::rollback(&f.profile, scope, &f.root, &commit).is_err());
    fs::write(f.root.join(SCRIPT), EDITED)?;
    let undo = checkpoints::rollback(&f.profile, scope, &f.root, &commit)?;
    files::change(&f.root, SCRIPT, &undo.before, &undo.after, || {
        checkpoints::save(&f.profile, scope, &undo)
    })?;
    assert_eq!(fs::read_to_string(f.root.join(SCRIPT))?, ORIGINAL);
    assert_eq!(
        fs::read_to_string(f.root.join(".git/index"))?,
        "synthetic staged bytes"
    );
    assert_eq!(
        fs::read_to_string(f.root.join("other/Idle.lua"))?,
        "return 2"
    );
    assert_eq!(checkpoints::list(&f.profile, scope)?.len(), 2);
    fs::write(f.root.join(SCRIPT), EDITED)?;
    fs::write(
        f.profile
            .join(scope)
            .join("checkpoints")
            .join(format!("{commit}.bundle")),
        b"changed",
    )?;
    let damaged = checkpoints::rollback(&f.profile, scope, &f.root, &commit);
    assert!(
        damaged
            .err()
            .is_some_and(|err| err.to_string().contains("bundle changed"))
    );
    assert_eq!(fs::read_to_string(f.root.join(SCRIPT))?, EDITED);
    eprintln!(
        "Confirmed Git bundle round trip, selective rollback, unchanged staging and tamper checks."
    );
    Ok(())
}

#[test]
fn disconnect_forgets_previews_and_closes_a_scope() -> Result<()> {
    let p = json!({"id":id(),"folderId":id()});
    let scope = session(&p)?;
    disconnect(s(&p, "id"));
    assert!(scope.live().is_err());
    assert!(scope.state().is_err());
    Ok(())
}

#[test]
fn real_rojo_on_a_disposable_project_when_explicitly_enabled() -> Result<()> {
    let Some(exe) = std::env::var_os("HARNESS_TEST_ROJO") else {
        eprintln!(
            "Optional native live CLI exercise requires HARNESS_TEST_ROJO and HARNESS_TEST_ROJO_SHA256."
        );
        return Ok(());
    };
    let f = Fixture::new()?;
    let tool = tools::Tool::inspect(Path::new(&exe), &f.root)?;
    ensure!(
        tool.public()["digest"] == std::env::var("HARNESS_TEST_ROJO_SHA256")?,
        "Wrong binary for the approved synthetic test."
    );
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port();
    let mut manifest: Value = serde_json::from_slice(&fs::read(f.root.join(MANIFEST))?)?;
    manifest["servePort"] = json!(port);
    f.manifest(manifest)?;
    let plan = f.plan()?;
    let result = tools::build(&f.profile, &tool, &plan, || Ok(()))?;
    let output = fs::read_to_string(s(&result, "file"))?;
    assert!(
        output.contains("ServerScriptService")
            && output.contains("hello")
            && output.contains("ModuleScript")
    );
    let mut server = tools::Server::start(&f.profile, &tool, plan, || Ok(()))?;
    assert!(server.alive());
    assert_eq!(server.status()["port"], port);
    fs::write(f.root.join(SCRIPT), EDITED)?;
    server.sync(f.plan()?)?;
    assert_eq!(server.status()["revision"], f.plan()?.revision);
    drop(server);
    drop(TcpListener::bind((Ipv4Addr::LOCALHOST, port))?);
    eprintln!("Confirmed pinned Rojo build, loopback serve, script sync and stop.");
    Ok(())
}
