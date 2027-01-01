# Optional companion sources

Open **Settings → Plugins** in Agent Harness. Choose an individual tool and follow its guide. A browser workspace can open selected local files without a server or a provider account. Save work before closing a browser window.

| Tool | Start here | What changes |
| --- | --- | --- |
| [Studio](studio/README.md) | Open a model, media file, or scene report. Mark a frame or area and export feedback. | Saves a review file. Editor proposals require separate review in the editor. |
| [Game Wiki](wiki/README.md) | Import a snapshot or balance table. Compare revisions, check restrictions and approve pages. | Exports a local site or an archive. Publishing is separate. |
| [Blender](blender-live/README.md) | Save work and close Blender. In [Editor setup](editor-setup/README.md), choose the numbered Blender profile. | Installs the reviewed extension in the default repository after confirmation. Enable it in Blender preferences. |
| [Godot](godot-live/README.md) | Close the project and choose its `project.godot` in [Editor setup](editor-setup/README.md). | Installs the reviewed add-on after confirmation. Enable it under Project Settings → Plugins. |
| [ElevenLabs](voice-studio/VOICE_WINDOW.md) | Export a cue from [Voice Studio](voice-studio/README.md) and review it in the desktop window. | Online actions are optional. Generation needs a separate spending review. |
| [Meshy](meshy-prototypes/README.md) | Plan a batch in the browser. Export a proposal and select one item in the desktop window. | A proposal grants zero spending authority. Each submission requires fresh approval. |

Keep provider keys out of chats, browser pages, command lines and saved files. Use the masked desktop prompt only for the intended provider. Generation can incur charges. Local estimates and reservation checks cannot bind the provider's final debit. Review current pricing, account limits and rights before proceeding.

[Workspace](WORKSPACE.md) describes feedback sets and moving reviews between devices. [Change handoff](handoff/README.md) covers reviewing selected text files and keeping a reverse package.

## Build and check from the repository root

Use Python 3.11 or later. The builder needs only the standard library. Desktop source tests also need Tkinter. Choose a fresh, local output directory.

```sh
python -I -B companions/build.py out/companions
python -I -B companions/test_build.py -v
```

The builder writes **Workspace-** and **Tools-** directories suffixed with the first 16 hexadecimal characters of each manifest's SHA-256. It records both full digests in `pins.json` under `workspace` and `tools` and prints the same JSON. It refuses a nonempty destination. The workspace holds the browser files and both editor ZIPs. The tools directory holds only the desktop scripts and their manifest. The source lists in `creative_kit.py` and `desktop_kit.py` determine the exact contents. ZIP members have fixed timestamps, permissions and ordering.

The release packaging step adds the frozen runtime on Windows and macOS and recomputes the tools digest. These packages run without a separate Python installation. Linux uses system Python 3.11 or later with Tkinter (`python3-tk` on Ubuntu, `python3-tkinter` on Fedora) and `xdg-open`. For local MP3 playback in the Linux native window, install mpg123 or ffplay under `/usr/bin`, or attach the take in the browser. Windows uses the system audio device and macOS uses afplay.

The tests use temporary folders and simulated players and provider responses. They verify reproducible source builds, release hashes, both editor install and recovery workflows, platform launch paths, and rejected stale spending approvals. They require no game project or account. On headless Linux, run the test command under Xvfb to exercise the withdrawn Tk file chooser controls as well.

## Licensing

The [MIT license](LICENSE.txt) applies to the workspace, desktop helpers and Godot add-on. The separate optional [Blender extension](blender-live/extension/blender_manifest.toml) is distributed under [GPL-3.0-or-later](blender-live/extension/COPYING). Its entire source and the license text ship together in `agent_scene_bridge.zip`. The workspace uses local file handoffs with each editor. No editor binary, media player or provider SDK is included in the source kits.
