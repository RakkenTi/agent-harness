# Editor setup

Open **Settings → Plugins** and choose Blender or Godot. The launcher supplies the absolute extracted workspace directory and the SHA-256 of its contents.json from the trusted release. The script checks that pin, the selected ZIP, its exact file list, each member and the guide. The parent must authenticate both the script and the pin. A digest read from an unknown workspace is insufficient.

```text
python -I -B -S editor_setup.py --workspace WORKSPACE --manifest-sha256 TRUSTED_DIGEST
```

The optional `--editor blender` or `--editor godot` selects a guide. It never approves a change. For version transitions the parent may supply one additional trusted pair, `--previous-workspace DIRECTORY --previous-manifest-sha256 TRUSTED_PRIOR_DIGEST`.

## Try it

- Select **Blender** and review the files. Stop renders, save work, disable Agent Scene Bridge if present, save preferences and close all Blender windows. Choose **Install or update** and select the version folder inside Blender’s settings directory, such as `5.3`. Inspect the destination, version and digest. Declining creates nothing. **Verify** is read-only. Reopen Blender and enable the extension manually in Preferences → Add-ons. Press N in the 3D Viewport and open Scene Bridge.
- The wizard requires an existing numbered version folder and its config directory. It checks the package's Blender compatibility bounds for that entire minor release. Only `extensions/user_default/agent_scene_bridge` is managed. Generated Python bytecode is preserved in backups and excluded from restored packages. Keep generated backup names intact. If using a custom repository or portable installation, use **Show ZIP folder** and Blender's **Install from Disk** instead.
- In a disposable Godot 4.8 project, save your work, disable Agent Scene if present and close Godot. Choose **Godot → Install or update**, select project.godot and inspect the proposed change. **No** leaves everything unchanged. After installation enable Agent Scene under Project Settings → Plugins.
- For removal or updates, select a separate local backup folder on the same volume outside the Blender versions folder or Godot project. Keep the resulting folder and its name. **Restore backup** accepts only content matching a trusted pinned version and recognized side files. Unknown or edited installations stay untouched.
- **Verify** compares the files against the current bundle. When the version number stays the same, compare the current and incoming package hashes before approving a change. For other revisions, use a matching trusted launcher and bundle.

Blender’s default settings folder is `%APPDATA%\Blender Foundation\Blender` on Windows, `~/Library/Application Support/Blender` on macOS and `$XDG_CONFIG_HOME/blender` or `~/.config/blender` on Linux.

Only use private local folders where other processes cannot change files during setup. The launcher never edits project.godot or Blender preferences or starts the editor. Both editors use a staged folder and directory renames. If interrupted, keep the editor closed and check the backup location from the confirmation screen before retrying. If the add-on is absent, restore the reviewed backup. Inspect any leftover hidden staging directory manually. It is never used to resume an installation.
