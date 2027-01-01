# Roblox Studio on Windows

Start with [Beacon Walk](../roblox-studio/examples/minimal), a small place built from local files. It has a server script, a client guide and a shared Luau module. It needs no paid assets, API credentials or publication.

## Connect one project and one place

1. Copy the example to an empty folder. Open that folder in Agent Harness and review its trust and permissions. A place, model, Rojo project or Luau source can identify the folder as a Roblox project. Refresh project files after adding one.
2. Choose **Roblox Studio controls** in the chat header. Open **Rojo** and follow [Build Beacon Walk](roblox-rojo.md) to create the local place. If you have an existing local test place, open that file directly in Studio.
3. Follow Roblox’s [Studio MCP instructions](https://create.roblox.com/docs/studio/mcp) to enable Studio as an MCP server. Use a current official Windows installation. The desktop checks the local helper’s publisher and lists available windows after you approve **Connect Studio**.
4. Choose **Select place** beside the correct window. Check its name, local or cloud status and window ID in the native confirmation. Avoid testing in a production place. Use **Refresh Studio connection** if the mode or list changes.
5. Choose **Open Explorer**. Navigate to **Workspace → Deck**, then inspect **ReplicatedStorage → Trail** and select **Read Luau**. The editor keeps the preview in the current workspace. Reading a script does not submit its contents to a model.

A local installation, a running helper and a verified selection are different states. A new place, changed project access or expired session can invalidate a previous review. Return to **Connect** to disconnect or select a different window. If Studio drops a connection during a Luau edit, copy the retained draft before discarding it and reopening the script.

## Make and reverse a small edit

**Explorer** shows direct children, a descendant search and asset references. Select an item for supported properties. Each change has a preview and a final confirmation. If the original value changed, refresh the object and review it again. Studio changes may affect Team Create collaborators. Save your place separately when ready.

| Goal | Where to work |
| --- | --- |
| Move a model or change a Part | Inspect the model pivot, Part position, material or color. Review the new value. |
| Build scenery or effects | Create a supported child under its intended parent. Inspect Lighting, lights, attachments, beams or particle emitters. Terrain fills are limited to a small empty region. |
| Check a UI layout | Inspect a GuiObject and expand **Phone, tablet and desktop layout**. The calculation uses its size, position and anchor. Check the real result in Studio’s emulator, especially for nested constraints and insets. |
| Work with rigs | Inspect a Motor6D or Bone. Create a KeyframeSequence with Keyframes and Poses. In Play, inspect an Animator to load, pause, seek, change speed or stop a track. |
| Organize assets | Search **Asset references** and review moving a supported leaf into a storage folder. Check scripts that refer to the old path separately. |
| Change code | Read a Script, LocalScript or ModuleScript in Edit mode. Review the source diff and apply only after checking it. Use Rojo for larger files. |

For reversible edits, expand **Recent property and script changes** and select **Review reversal**. The desktop checks the current value before restoring the earlier one. This history belongs to the selected session. Use Studio Undo or a saved copy for new instances, terrain or moves. [Rojo checkpoints and selective restoration](roblox-rojo.md) cover filesystem changes separately.

## Test and diagnose

**Play & debug** provides Studio state, Output, local play, client input, screenshots and short recordings with game audio. Available controls follow the tools Studio advertises. Approve a playtest only after checking the scripts and external services it may call. Switch Explorer between Client and Server during Play. Stop the simulation before editing. Save a capture before replacing it or disconnecting.

For a four-client scenario, open [Multiplayer](roblox-playtest.md). The optional Studio plugin can run an unpublished copy, report input events, measure client and server phases, test a mid-match exit and verify rewards. Compare runs with the same seed and relevant checks. Unavailable metrics remain unavailable. Use Studio’s profiler for deeper attribution.

## Other workflows

* [Art and media](roblox-creative.md) covers Blender export, Meshy briefs, voice and sound cues, Game Wiki and visual review.
* [Roblox team](roblox-team.md) offers eight specialties. Choose it explicitly for larger work.
* [Open Cloud](roblox-cloud.md) is optional. Secure setup, development access, versioned deployment and publishing have separate controls. A local connection never grants publication.
* [Plugin setup from chat](plugin-setup-in-chat.md) can review requirements before opening an editor. Chat workers cannot silently select windows, run arbitrary Studio commands, spend credits or publish.
