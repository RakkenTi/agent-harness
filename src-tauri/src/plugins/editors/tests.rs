use super::*;
use installation::inspect as site;
use tempfile::tempdir;

fn package(editor: Editor) -> Package {
    let files = match editor {
        Editor::Blender => [
            ("__init__.py", "bridge"),
            ("bridge.py", "report"),
            ("blender_manifest.toml", "example"),
        ],
        Editor::Godot => [
            ("plugin.cfg", "plugin"),
            ("plugin.gd", "bridge"),
            ("scene_report.gd", "report"),
        ],
    };
    Package {
        files: files
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.as_bytes().to_owned()))
            .collect(),
        digest: hash(b"test"),
    }
}

#[test]
fn approved_setup_is_pinned_does_not_activate_and_ignores_no_edits() -> Result<()> {
    for editor in [Editor::Blender, Editor::Godot] {
        let dir = tempdir()?;
        let base = dir.path();
        let config = base.join("project.godot");
        if editor == Editor::Blender {
            fs::create_dir(base.join("config"))?;
        } else {
            fs::write(&config, "config_version=5\n")?;
        }
        let package = package(editor);
        let current = site(editor, base, &package)?;
        assert_eq!(current.state, State::Absent);
        let stopped = || -> Result<()> { bail!("cancelled") };
        assert!(installation::install(editor, &current, &package, None, &stopped).is_err());
        assert!(!current.target.exists());
        installation::install(editor, &current, &package, None, &|| Ok(()))?;
        assert_eq!(site(editor, base, &package)?.state, State::Ready);
        assert!(installation::install(editor, &current, &package, None, &|| Ok(())).is_err());
        if editor == Editor::Godot {
            assert_eq!(fs::read_to_string(&config)?, "config_version=5\n");
        }
        let first = current.target.join(package.files.keys().next().unwrap());
        fs::write(&first, "keep my edit")?;
        assert!(site(editor, base, &package).is_err());
        assert_eq!(fs::read_to_string(first)?, "keep my edit");
    }
    Ok(())
}

#[test]
fn missing_files_require_recovery_copy_and_preserve_ordinary_uid_sidecars() -> Result<()> {
    let dir = tempdir()?;
    let base = dir.path().join("project");
    let target = base.join("addons/agent_scene");
    fs::create_dir_all(&target)?;
    let config = base.join("project.godot");
    fs::write(&config, "config_version=5\n")?;
    fs::write(target.join("plugin.cfg"), b"plugin")?;
    fs::write(target.join("plugin.gd.uid"), "uid://y05\n")?;
    let package = package(Editor::Godot);
    let current = site(Editor::Godot, &base, &package)?;
    let backup = dir.path().join("recover");
    assert_eq!(current.state, State::Incomplete);
    let repair = |dest| installation::install(Editor::Godot, &current, &package, dest, &|| Ok(()));
    assert!(repair(None).is_err());
    assert!(!target.join("plugin.gd").exists());
    repair(Some(&backup))?;
    assert_eq!(fs::read_to_string(backup.join("plugin.cfg"))?, "plugin");
    assert_eq!(
        fs::read_to_string(backup.join("plugin.gd.uid"))?,
        "uid://y05\n"
    );
    assert_eq!(
        fs::read_to_string(target.join("plugin.gd.uid"))?,
        "uid://y05\n"
    );
    assert_eq!(site(Editor::Godot, &base, &package)?.state, State::Ready);
    drop(current);
    fs::write(target.join("extra"), "local work")?;
    assert!(site(Editor::Godot, &base, &package).is_err());
    assert_eq!(fs::read_to_string(target.join("extra"))?, "local work");
    Ok(())
}

#[test]
fn late_cancellation_active_configuration_and_replaced_targets_stop_publication() -> Result<()> {
    let dir = tempdir()?;
    let base = dir.path();
    let config = base.join("project.godot");
    fs::write(
        &config,
        "config_version=5\n[editor_plugins]\nenabled=PackedStringArray(\"res://addons/agent_scene/plugin.cfg\")\n",
    )?;
    let package = package(Editor::Godot);
    let current = site(Editor::Godot, base, &package)?;
    assert!(current.active);
    assert!(installation::install(Editor::Godot, &current, &package, None, &|| Ok(())).is_err());
    drop(current);
    fs::write(&config, "config_version=5\n")?;
    let current = site(Editor::Godot, base, &package)?;
    let first = std::cell::Cell::new(true);
    let check = || -> Result<()> {
        ensure!(first.replace(false), "cancelled");
        Ok(())
    };
    assert!(installation::install(Editor::Godot, &current, &package, None, &check).is_err());
    assert!(!base.join("addons").exists());
    fs::create_dir_all(&current.target)?;
    fs::write(current.target.join("original"), b"user")?;
    assert!(installation::install(Editor::Godot, &current, &package, None, &|| Ok(())).is_err());
    assert_eq!(fs::read(current.target.join("original"))?, b"user");
    Ok(())
}

#[test]
fn blender_generated_cache_is_preserved_but_never_accepted_as_source() -> Result<()> {
    let dir = tempdir()?;
    let base = dir.path().join("5.3");
    let target = base.join("extensions/user_default/agent_scene_bridge");
    fs::create_dir_all(target.join("__pycache__"))?;
    fs::create_dir(base.join("config"))?;
    fs::write(target.join("__init__.py"), b"bridge")?;
    let cache = target.join("__pycache__/bridge.cpython-313.pyc");
    fs::write(&cache, b"generated")?;
    let package = package(Editor::Blender);
    let backup = dir.path().join("backup");
    let current = site(Editor::Blender, &base, &package)?;
    installation::install(Editor::Blender, &current, &package, Some(&backup), &|| {
        Ok(())
    })?;
    assert_eq!(fs::read(cache)?, b"generated");
    assert_eq!(
        fs::read(backup.join("__pycache__/bridge.cpython-313.pyc"))?,
        b"generated"
    );
    assert_eq!(fs::read(target.join("bridge.py"))?, b"report");
    Ok(())
}
