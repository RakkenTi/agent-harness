# Agent Scene Bridge

Open **Settings → Plugins** in Agent Harness and choose Blender. You can also install `agent_scene_bridge.zip` with **Preferences → Get Extensions → Install from Disk**. Enable the extension and open the 3D Viewport sidebar with **N → Scene Bridge**. This optional extension requires Blender 4.2 or later. Its complete source and GPL-3.0-or-later license are inside the ZIP.

## Work in the open scene

In Object Mode, select one active mesh, light or camera. The Scene Bridge sidebar shows the current scene and frame, then the active object's settings. The direct controls work without a Studio export. They use the same validation, review and in-memory Undo as imported proposals.

1. Choose **Stage Mesh and Material** to scale source vertices around their local origin or adjust an eligible material. The object transform stays unchanged. For an empty material slot list, check **Create a local material** to request one. Shared or complex materials stay read-only.
2. For a light, choose **Stage Light Settings** to adjust energy, supported color and point or spot radius. Select a camera to open its framing controls.
3. Choose **Confirm Scene Edits** to compare old and new values. Check the approval box and confirm to apply, or choose **Discard Proposal**. If the scene has changed, stage again. Use Blender **Undo** to restore the previous state.

To work through Studio instead, use **Studio · Offline JSON** in the sidebar after finishing any pending review. The new mesh, material and light dialogs require Scene Bridge 1.5.0. Older downloads need a new build from source.

## Camera settings

Select a local camera in Object Mode and choose **Stage Camera Settings** in the Scene Bridge sidebar. Adjust framing, clipping and manual focus. For a second camera, **Use as scene camera** switches the scene assignment. No file exchange is needed. Check the old and proposed values in **Confirm Scene Edits** or choose **Discard Proposal**. Blender Undo restores the whole batch. Staging and confirming do not render or save a file.

Use a single-user perspective or orthographic camera without animation or constraints. A focus object makes manual depth-of-field settings unavailable. Camera cuts, multiview and animated scenes prevent camera switching. Shifts are relative to the camera frame. Clipping distances and focus distance are in scene units. The camera controls in version 1.4.0 are available directly in Blender, independently of which fields an external editor supports.

## Background previews

1. Save a trusted, standalone scene with a camera on a private local disk. Pack textures first. Keep the folder outside synced or shared locations. The preview needs room for a temporary copy beside the original and the output frames.
2. Choose **Review Background Preview**. Check the file, scene, camera, frame range, maximum image edge and samples. Confirm the checkbox to start one job. Edits made after confirmation stay outside that job. Edit proposals cannot request renders.
3. Watch the completed frame count in **Scene Bridge**. **Stop Background Preview** ends just that worker. The new `render-…` folder beside the saved file keeps completed PNGs and a Studio-compatible `timing.json`, including on interruption. Open the JSON in Studio to review recorded times. Loading another file or disabling the extension stops an active preview.

If the sidebar says **Waiting for renderer to exit**, the add-on keeps checking the same worker and holds its reservation. No further frames enter the preview. Once the worker exits, the add-on records the interruption and releases the reservation. Loading another file clears the old sidebar history even when cleanup finishes later.

Scene Bridge treats folder names containing `#` or braces literally. It saves each preview through Blender's image API and places it at the expected filename only if that name is still available. Ordinary Blender output templates are independent of this feature.

Previews use the current Blender executable, an isolated profile, offline mode, a digest-checked copy of the saved file, and disabled automatic scripts. They use Cycles CPU with one render thread, two bounces and no compositor, sequencer or denoising. Each job allows 1–120 consecutive frames, up to 1024 px on the long edge, 1–16 samples and 15 minutes. Source limits are 128 MiB, 2,048 scene objects and 1 million source faces. Linked libraries, script text, external files, some caches and animated scene settings are unsupported. These controls do not sandbox untrusted Blender files or impose a hard memory limit. A host crash may leave a temporary `.preview-…` folder.

## Render history

The sidebar shows the three most recent ordinary renders and background previews. **Export Render History** writes a local snapshot to a new JSON file. Open it in Studio with **Open files** and choose a recorded frame to add feedback. The export contains scene names, start times, engine, actual status, counts and timing, including up to 16 jobs and the latest 512 frame timings per job. Loading another file clears the sidebar history. Exporting history never sends or renders images.

## Working with a scene

1. In Object Mode, choose **Export New Scene Report**. Pick a new local JSON file. The report includes scene, object, material and marker names, transforms, selected numeric properties, geometry counts and available operations. Check names for sensitive information before sharing. No mesh payloads, scripts, custom properties or project paths are exported.
2. Open that exact report in Studio and save a separate edit JSON file. Keep the Blender session and scene open.
3. Select **Review Proposed Edits**. Verify every target and value. **Discard Proposal** clears it. **Confirm Scene Edits** opens a second review showing previous values and every proposed keyframe. For a long proposal, check each page and advance **Review page**. Approve the full batch on the last page. Cancelling makes no changes.
4. Changes apply in memory. Use Blender **Undo** to revert the batch. The extension never saves a blend file. Save a separate copy yourself if desired. Export again after edits, a file reload or any change that invalidates review.

The edit workflow uses no sockets, watchers, script requests or downloads. Only the explicitly selected local files are used. Choose a local disk and keep the two JSON files outside synced or remote folders. The input file is read once and retained as an in-memory proposal. Changing it on disk requires another review.

## File contract

The exact UTF-8 bytes of the `agent-scene/1` report determine its lowercase SHA-256 digest. For an `agent-scene-edit/1` proposal, copy the engine, scene and Blender version and supply `sourceSha256` and 1–16 edits. Use only `op`, `target` and `value`. Unknown properties, duplicate JSON keys, repeated operations on a target and out-of-range values fail the whole batch. The edit limit is 32 KiB. Reports are limited to 2,048 objects, 512 markers and 1 MiB.

| Operation | Target and value |
| --- | --- |
| position | Object name and local XYZ coordinates within ±100000 |
| rotation | XYZ Euler object and local radians within ±6.283185 |
| scale | Three local factors from 0.001 to 1000 |
| meshScale | Multiply mesh vertices around the local origin by three factors from 0.001 to 1000. The object transform stays unchanged |
| color | Simple single-user mesh material viewport RGBA from 0 to 1. With no slots, creates a local material and sets its default shader color when available |
| baseColor | Direct Principled BSDF base color, linear RGBA from 0 to 1 |
| metallic, roughness | Direct Principled BSDF scalar from 0 to 1 |
| lens | Perspective camera focal length in mm from 1 to 500 |
| orthoScale | Orthographic scale from 0.001 to 100000 |
| shift | Two lens shifts from −2 to 2, in X and Y order |
| clip | Near and far planes from 0.0001 to 1000000. The far plane must exceed the near plane after conversion to Blender precision |
| useDOF | Enable or disable depth of field with a Boolean |
| focusDistance, fStop | Perspective manual focus distance from 0.001 to 100000, or aperture from 0.1 to 128 |
| activeCamera | Select one camera by object name with value `true` |
| energy | Light energy from 0 to 1000000 |
| lightColor | Light color, linear RGB from 0 to 1 |
| radius | Point or spot light shadow radius from 0 to 10000 |
| keyframe | Unanimated object's location at the current integer frame. Uses the final proposed position |
| locationKeys, rotationKeys | Two to eight linear keys per track. Each row is `[frame, x, y, z]` using the position or XYZ Euler rotation bounds above |
| marker | New marker name up to 63 UTF-8 bytes and integer frame within ±1048574 |

Use each node's `ops` list. `editable` indicates permission for a position change. `worldPosition` is for layout only. Marker creation uses the report-level `ops` list. Existing animation, constraints, locks, shared data, indirect assets or overrides can restrict operations. Finish any foreground render before exporting or applying.

The first key must be at the current integer frame. Use strictly increasing frames ending within 10000 frames of the start and no later than frame 1048574. For example, `[[1,0,0,0],[25,2,0,0]]` moves an object two local units along X when proposed as `locationKeys` at frame 1. Location and rotation tracks may share a new action. Omit `position` and `keyframe` when supplying a location track on that object. Omit `rotation` when supplying a rotation track. Existing actions remain read-only.

Mesh scaling requires unlocked, single-user source geometry without modifiers, shape keys, rigid bodies or custom normals. It is unavailable above one million combined scene vertices, edges, loops and faces. Result coordinates must stay within ±1000000. Each editable mesh carries a `meshSha256` of its coordinates and connectivity so an intervening vertex edit invalidates the proposal. Material controls apply only to a single local material with a direct unanimated Principled shader and unlinked inputs. Revalidation compares the reported state and live identities. It does not cover arbitrary shader contents, UVs or the entire blend file.

### Reusing a preview

Review the same saved scene again to reuse its last completed background preview in this Blender session. The frame range, camera, image edge, sample count, scene contents and Blender build must match. The extension checks each output PNG before reusing it. Missing or altered frames stop reuse. Uncheck **Reuse last matching completed preview** to request a separate copy. A preview cannot satisfy final render requirements.

On Windows, Scene Bridge reserves an active preview across Blender processes in the same Windows session. If the same job is already reserved, match the displayed identifier to **Owns preview** in another window. Wait for it to finish, or stop it from its own window. Requesting a separate copy still respects an active reservation. Reservations live in memory and clear when the window releases the job and its worker exits. Completed previews stay local to the Blender window that produced them. External render commands and other Windows sessions are outside this coordination.
