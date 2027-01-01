# Roblox Studio projects with Rojo

The Windows Roblox workspace can inspect a local project, build a place or model with a selected Rojo executable, and share a reviewed copy with Studio. Script edits use local Git checkpoints. Opening this panel does not launch Rojo, start Studio, or publish anything.

## Try Beacon Walk

1. Copy [the minimal example](../roblox-studio/examples/minimal) to a new folder outside your existing projects. Keep the manifest and `src` together.
2. Open that copy as a project, review the folder, and enable the Roblox integration. Use a trusted folder with the appropriate project permissions.
3. In **Rojo project**, select `default.project.json`. Expand **Studio hierarchy** and **Review mapped inputs**. The example has one server Script, one LocalScript and one shared ModuleScript.
4. Click **Choose rojo.exe** and select the installed standalone binary. Check the path and SHA-256 in the native prompt. If you use Rokit, select a specific installed version in its tool storage. Package-manager launchers cannot be selected.
5. Choose **Build place**. Copy the resulting path from **Last build** and open that new file in Studio. Start a local playtest. Walk to Mint, Amber and Sky in order. The guide updates separately for each player. Repeated and out-of-order touches do not advance the count.

The sample needs no published experience, cloud credentials, HTTP requests, data store or downloaded models. Its source also works with the standalone Rojo CLI. From a fresh copy, pick a new output filename and run the [documented build command](https://rojo.space/docs/v7/getting-started/new-game/).

```sh
rojo build default.project.json -o BeaconWalk.rbxlx
```

## Inspect files and mappings

**Refresh files** reads the selected folder again. Select the relevant manifest when more than one is available. Place files (`.rbxl`, `.rbxlx`) and model files (`.rbxm`, `.rbxmx`, `.model.json`) appear separately from editable script sources. The panel does not extract scripts from saved places.

The hierarchy follows the manifest's [instance tree and relative paths](https://rojo.space/docs/v7/project-format/). File mappings support Lua and Luau, server and client suffixes, directory init scripts, nested projects and optional paths. A folder containing `init.luau` maps to the module itself. The [Rojo sync details](https://rojo.space/docs/v7/sync-details/) describe the file conventions and differences between building and live synchronization.

The scan stops at 6,000 entries or 24 directory levels. A partial scan blocks building and serving. Each project manifest must be valid JSON up to 512 KiB. A `.project.jsonc` file is accepted when it contains plain JSON. Custom sync rules and custom server hosts require manual review outside this panel. If the manifest uses `globIgnorePaths`, the panel lists candidate mappings. Rojo applies those globs when processing the copy.

Mapped inputs are limited to 8 MiB per file and 48 MiB in total. Hidden paths, private files, links, redirections, traversal and ambiguous mappings are excluded or refused. Keep mapped sources in ordinary subfolders inside the selected project. Check the input list before approving a build.

## Connect Studio to a local copy

1. Review the target place and the configured place IDs. Use a saved test copy first. The Studio Rojo plugin is a separate [installation](https://rojo.space/docs/v7/getting-started/installation/).
2. Choose **Serve on localhost**. Confirm the selected manifest, file count, snapshot digest, executable and port. The app uses the project's port or 34872 and forces IPv4 loopback. Local clients can access the served copy. See [Rojo's server options](https://github.com/rojo-rbx/rojo/blob/master/src/cli/serve.rs).
3. Connect from the Rojo plugin in Studio. Verify the place and inspect the Studio changes before accepting. **Serving locally** means the managed process reported its listener. The desktop cannot confirm a Studio connection or acceptance.
4. After a script edit, choose **Refresh files**. **Sync changed scripts** asks for native confirmation before forwarding up to 32 modified scripts to the running copy. A connected Studio client may apply these changes immediately. A changed file list, mapping or asset requires stopping and serving a new copy.
5. Choose **Stop server** when finished. Disconnecting the project or quitting the desktop also ends the managed session.

Builds produce new XML files in the app profile. No existing output is replaced. Serving uses a disposable snapshot. Changes to that copy do not flow back into project files. If a served script diverges, synchronization stops. Inspect connected clients before retrying because part of a multi-script update may already have reached Studio.

## Review an edit or restore one script

Select an existing script of up to 128 KiB. Drafts stay in memory while the project workspace remains open. Save or copy a draft before leaving the project, changing permissions or closing the desktop.

**Preview changes** shows the changed region, full versions and hashes. **Apply and checkpoint** asks for native approval. A review lasts ten minutes and can be used once. If the file changes, keep the draft, choose **Compare with disk**, merge the versions manually, then review again. A replaced file or a file held by another writer requires a fresh review.

Applying requires Git for Windows under Program Files. A temporary bare repository creates a private Git bundle containing the exact before and after text, file identity and project binding. The desktop keeps the bundle and receipt under `Roblox/Rojo/<project scope>/checkpoints` in its profile. Existing repository branches, staging, remotes, hooks and unrelated edits are left alone. Treat the profile as private because it contains reviewed source.

Under **Local Git checkpoints**, choose **Preview rollback** beside the intended script. The desktop validates the bundle and checks that the original file still contains the expected result. Inspect the proposed restoration, then choose **Restore and checkpoint**. That restoration creates its own checkpoint. A conflicting newer edit blocks automatic restoration. Do not reset the repository to recover one script.

If the desktop was interrupted during a write, keep the project and profile intact. The bundle is saved before the script is written. Compare the checkpoint's `before` and `after` blobs with the current file in a separate temporary folder. The app refuses to overwrite an unexpected partial result.
