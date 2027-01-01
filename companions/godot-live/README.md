# Agent Scene for Godot

This optional Godot 4.8 editor dock uses the native EditorDock and scene undo history. Tested with the 4.8 stable Steam editor. Earlier Godot versions are unverified.

1. Close the project and use **Settings → Plugins** in Agent Harness to install Godot's add-on. Alternatively, extract `agent_scene.zip` into the project so `res://addons/agent_scene/plugin.cfg` exists. Reopen the project and enable **Agent Scene** in Project Settings → Plugins.
2. Open a saved scene. Choose **Inspect open scene**. Hover over a node for its path, local and world positions and project references. Double-click or press Enter to select it in Godot. If the scene has changed, inspect it again first.
3. Choose **Export JSON** and select a new file. Keep it outside the project if you want to avoid importing it. Check the node names and paths before sharing the report.
4. Open the file in Studio and prepare a position proposal. Paste its JSON in the dock. Choose **Review position change** and verify the scene, target and exact local coordinates. **Apply position** creates one scene undo action. Undo or save in Godot as usual.

## Run a local playtest

Use a **trusted** project and back up important game saves. **Playtest saved scene…** opens a review dialog. The separate game runs your actual scripts and autoloads with their usual permissions and can affect game data. The dock does not install an autoload, use a network listener or read instructions from a report.

1. Save the open scene as a `.tscn`. This version accepts ASCII letters, digits, spaces, hyphens and underscores in names. Select **Playtest saved scene…** and check the scene name, window size and duration. Choose 120 or 600 process frames with a 60 FPS cap.
2. Leave input off for manual play or choose a project action and an optional follow-up. The first press starts at gameplay frame 0 and the second at frame 30. Each lasts 15 process frames. Choose the same action twice to test repeated input. The game checks both actions before the first press and rechecks each just before use. A missing or already pressed action stops the sequence. Select **Require movement** to check whether a 2D or 3D node changes world position at any time during gameplay. Other game systems or manual input can also move the node.
3. Optionally choose **Then check UI at** and a different window size. Choose **Require visible bounds** to check a specific saved control at both sizes. The game resizes once after the final gameplay screenshot. Layout gets up to 12 extra process frames within the same time budget. The game continues running during the resize, without repeating the input sequence.
4. For a silent clip of the game viewport, select **Record silent WebM**. This choice and the resize choice reset on each review. Recording can slow the game. Leave it off for performance measurements.
5. Choose **Run saved scene**. Closing the game early can leave partial output. A missing report is inconclusive. The dock shows the new folder under the project's user data directory. Copy its path to open `report.json`, `before.png`, `after.png` and the optional `playtest.webm` and `layout.png` in Studio. Check files for sensitive information before sharing. Delete unwanted run folders manually when finished.

## Read the measurements

Choose **Review last playtest…** in the dock for the latest completed local run during this editor session. Resize the review window, read the reported checks and timing, and switch to **Screenshots** to compare gameplay and the resized layout. The viewer checks the scene and saved digest, then reads one bounded PNG at a time from the run folder and checks its dimensions and SHA-256 against the report. An empty screenshots tab is disabled. These checks detect mismatched files. They do not authenticate a game that controls its own output folder. Keep the folder for later review in Studio.

Open **Runtime scene** to inspect the final game hierarchy, including nodes spawned during play. Select a node to see its recorded path, transforms, scripts and resources. Drag the divider to resize the details area. References appear as text only and never open files or select objects in the editor. When the saved scene file changes, reopening the result labels it as historical. A failed run without a final tree still shows its checks.

A playtest exports an `agent-scene/1` report with read-only runtime nodes and an `agent-playtest/1` result in `playtest`. It includes the saved scene SHA-256, measured process frame intervals, object and node counts every 30 frames, check outcomes and screenshot receipts. Runtime errors fail the check, warnings are counted, and up to ten project script locations are recorded without raw log messages. Startup before the logger attaches and shutdown after report writing are outside the measurement. Changing scenes fails this single-scene test.

Compare `playtest.requestedActions` with `playtest.inputSteps` to see which simulated actions actually ran. The report records gameplay offsets, engine frame numbers, press and release checks, and the selected target's world position around each press. These positions also appear in the dock and in 30-frame samples. The game does not record a user's raw keyboard or controller input for this report.

The current source dock checks the reported actions and timing, movement target, frame count, requested and observed sizes, screenshot list and requested clip completion before displaying a pass. The checks are tied to that run's approved options. Failed runs can still show partial evidence. Use the source directory for these changes until the next packaged build.

Version 1.2 adds raw gameplay frame intervals in microseconds and nearest-rank p50, p95 and p99 in milliseconds. These include waiting, game work and capture overhead. They exclude the subsequent resize. Samples include Godot's available static memory, process and physics monitor readings and, during graphical rendering, draw calls, primitive counts and cumulative frames drawn. These monitors refresh on the engine's schedule and do not measure GPU time.

The current runner pairs each interval with its observed engine frame in `processFrames`. The dock identifies the slowest frame in a passing run. Open the report in Studio to inspect every interval or add feedback for a specific frame. Both readers check the frame order and timestamps against the 30-frame samples. The game checks the saved scene hash again on completion. A changed scene or a run exceeding the 30-second measurement limit fails inspection even if the last requested frame arrived.

When two sizes are selected, `playtest.layouts` records both requested and observed window sizes, logical viewport sizes, process frame numbers, control counts, up to 16 bounds issues per size and the required control's state. A size mismatch, unsettled resize or missing, hidden, empty, invalid, clipped or out-of-bounds required control fails the check. Other findings are informational because intentional clipping is common. The checks cover root viewport control geometry and clipping ancestors. They do not test opacity, occlusion, text readability or nested viewports. Stretch settings may keep the same logical size. The main playtest sizes describe gameplay, and the final node inspection reflects the last layout. Headless runs measure logical layouts, omit screenshots and reject video requests.

Each run uses a fresh folder. Each PNG is limited to 4,194,304 pixels, 4,096 pixels per edge and 16 MiB. Reports are limited to 2 MiB. The game stops after the chosen frame count or 30 seconds of measurements when responsive. An unresponsive game may need to be closed separately.

Video captures the initial viewport and every sixth process frame before the final screenshot. The clip uses actual sample times, at most 100 frames, a 640-pixel longest edge and a 16 MiB limit. Godot encodes the VP8 frames locally. No external executable is needed. The report's `playtest.video` receipt links the clip to the saved scene with its filename, SHA-256, byte count, dimensions, duration and process frame numbers with elapsed milliseconds. A missing render, viewport size change or exceeded limit fails the video check. If at least two frames were captured, a partial video may be saved with `complete` set to false. Closing the game before finalization can discard the buffered clip.

## Inspection and edit scope

Inspection reads the open editor tree on demand, including unsaved changes. It skips internal nodes. The limit is 1,024 nodes and 1 MiB of compact UTF-8 JSON. The report records project-relative script and built-in resource references, local transforms with rotation in radians, and global positions when available. Validation flags non-finite transforms and collapsed axes. It does not run the game, check resource contents or inspect project directories. The add-on opens no sockets and runs no code from proposals. Existing editor scripts in your project retain their usual Godot behavior.

A proposal is at most 8 KiB and specifies a single local position. Each coordinate must be finite and between −100000 and 100000 inclusive. Use two components for Node2D and three for Node3D. Only unlocked, unscripted nodes marked editable are eligible. Controls and linked instance roots are inspect-only. The dock rechecks the exported fields and live node identities before export, review and confirmation. Reinspect and regenerate a proposal after a mismatch.

The following proposal illustrates the file format. The SHA-256 digest covers the exact exported bytes, including any whitespace. Reformatting will break that binding.

```json
{
  "format": "agent-scene-edit/1",
  "engine": "godot",
  "version": "4.8-stable (steam)",
  "scene": "res://layout.tscn",
  "sourceSha256": "edc945e52acbf8f09e153042d15101960b07f033e35965d2de433286b7eb6094",
  "edits": [{"op": "position", "target": "Block", "value": [7, 8]}]
}
```
