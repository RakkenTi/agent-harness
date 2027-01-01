# Prepare art and audio for Roblox

Open **Art & media** in a trusted Roblox project. Each step uses local files you select. The panel keeps drafts in memory until you leave it or project access changes. Save the files you need first. The tools open separately and receive no project paths, prompts or credentials from their launch buttons.

The six creative tools ship with the desktop app. Check **Settings → Plugins** if a tool is unavailable. The [companion guides](../companions/README.md) explain the editor setup and offline browser tools.

## 1. Plan one asset

In **3D asset**, enter an original description, a target length for the longest side in studs and a triangle budget for each mesh. For example, try a four-stud dock marker with a tapered brass body and a lamp, capped at 720 triangles. **Add model brief to draft** puts the description and targets in your chat draft. Review the draft before sending.

If you already have a model you can use, start with a duplicate. For an optional prototype, expand **Prototype or optimize a Meshy model**.

- **Plan in Meshy** opens the [offline workbench](../companions/meshy-prototypes/README.md). Enter the prompt, set topology and target faces, then save the batch. A quad can become two triangles. Check the actual triangles in Blender.
- Only for a purchase you intend to make, import a recent price snapshot, set a reserve and credit limits, review one draft and export a proposal. **Review Meshy proposal** opens the separate desktop tool. Opening the proposal is local. Any provider access or submission requires its own review.
- For a model you obtained separately, import the GLB in Blender. Isolate the mesh, preserve a high-detail copy and try a Decimate modifier on a duplicate. Inspect the silhouette, seams, normals and hard edges. Apply the result on the duplicate. Rebuild weights if you changed topology after rigging.

## 2. Check and export in Blender

1. Choose **Save Blender script** and select a new file. Review [the script](../roblox-art/prepare.py) before using it. **Set up Blender** is a separate, optional editor bridge for scene reports. The export script works independently.
2. In Blender, open a working copy. In **Scripting**, open the saved script and choose **Run Script**. The controls last for the current Blender session.
3. In **Object Mode**, select only the meshes and optional armature for one asset. Open the 3D Viewport sidebar with **N**, then select **Roblox**. Enter the same longest side and triangle budget as in the panel. The script uses [Roblox’s standard 28 cm per stud](https://create.roblox.com/docs/physics/units) and your scene units to calculate a uniform export scale. It leaves the source transforms unchanged.
4. Choose **Check Roblox Selection**. Resolve the first issue shown and repeat. Work on a copy when applying rotation, scale or modifiers. Review UVs and materials manually. A missing UV layer is a warning.
5. Choose **Export Checked Roblox ZIP** and give it a new local filename. The script rechecks the selection. Extract the ZIP to a new folder.

| File | Use |
| --- | --- |
| `asset.fbx` | Import through Roblox Studio’s 3D importer in a private test place. Check the scale against a known reference, pivot, collision, materials and rig deformation. Keep texture files separately. |
| `review.obj` | Open in Game Studio’s **Mesh** view to inspect the triangulated base geometry. It omits textures, skinning and animation. |
| `asset-review.json` | Load under **Media review** to see the requested size, triangle counts, vertices, bones and UV status. Select either or both exported models to compare their SHA-256 digests with this report. A match identifies the bytes relative to this editable report. |

This workflow targets ordinary rigid props and simple skinned meshes. It checks per-mesh budget, topology, closed edges, winding, transforms and normalized weights. A rig must have one root at the origin, no root weights and at most four weighted bones per vertex. Select one armature and bind each mesh through a single armature modifier. Resolve constraints, instances, shape keys and other modifiers on a copy. Keep within 64 meshes and 120,000 total vertices and triangles for the review viewer. The script exports the base model without animation, generated leaf bones or embedded textures.

Check [Roblox’s general mesh and rig requirements](https://create.roblox.com/docs/art/modeling/specifications) and [Blender FBX settings](https://create.roblox.com/docs/art/modeling/export-requirements). Avatar bodies, accessories, cages and animation clips have separate requirements. The local checks cannot guarantee importer acceptance. Review object names and material references before sharing an FBX.

## 3. Record dialogue and effects

Under **Dialogue & SFX**, add up to 32 ordered cues. For example, add a line for a guide and a 1.5-second brass latch sound. Remove the first dialogue row for an effects-only script. Choose **Save cue sheet**. The UTF-8 TSV holds speaker and dialogue, or `@sfx`, duration and effect description. Avoid tabs, newlines, leading formula characters and private information.

**Open Voice Studio** opens the [local cue editor](../companions/voice-studio/README.md). For dialogue, import a voice list and assign each speaker first. Choose **Import TSV**, attach recordings you have rights to use and compare takes. Save the session and audio separately.

For optional paid generation, export the current cue from Voice Studio. **Review in ElevenLabs** opens the desktop companion. Inspect the exact cue, estimate and credit limit before any approval. No key belongs in a cue sheet, chat or Wiki page. Import the chosen take into Roblox Studio separately and check playback levels and timing in a test place.

## 4. Track balance and review changes

**Game Wiki** shares the asset title, description, type and model targets. Set a stable lowercase ID such as `dock-marker`, choose a version such as `v1`, then add balance stats such as **Beacon radius** or **Cooldown seconds**. Use a different ID for every distinct asset in the same archive.

**Save private snapshot** creates a `game-wiki/1` draft marked private and unreleased. **Open Game Wiki** and choose **Import snapshot**. Keep the ID stable and change the version before importing revised stats. Compare versions under **Patch history**. Save the private archive before closing. See the [Wiki import guide](../companions/wiki/README.md).

In **Media review**, **Open Game Studio** launches the [offline review tool](../companions/studio/README.md). Use **Mesh** for the OBJ preview, or **Media** for local image, audio and video comparisons. Mark the relevant position or timestamp. Export feedback for a detailed review, or type a short note and choose **Add review to draft**. Neither action sends feedback, publishes an asset or changes the Roblox place.

For an existing Godot prototype you own, **Use a Godot scene as reference** opens optional setup for the [Godot editor add-on](../companions/godot-live/README.md). Choose **Export JSON** from the editor and inspect the scene report in Game Studio. Use the node positions as reference when rebuilding in Roblox. This step does not convert the project.

## Reproduce the offline check

With Blender 5.3, Python 3.11+ and Node.js installed, run this from the repository root. Supply the path to the Blender executable on your machine.

```sh
python -I -B roblox-art/check.py "/path/to/blender"
```

The check creates a temporary home and preferences, starts Blender in background factory mode with online access and automatic script execution disabled, and builds an original mesh from coordinates. It exports rigid and skinned versions, reimports both FBXs, verifies scale, weights and digests, then parses both previews through Game Studio. It never opens a user project or contacts a provider.
