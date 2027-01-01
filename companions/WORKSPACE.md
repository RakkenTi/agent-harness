# Creative workspace

Open **Settings → Plugins** to choose a tool. In a standalone workspace, open **index.html** in a desktop browser and keep the included directories together. The browser never asks for keys or submits paid requests. Use the separate Voice Studio and Meshy desktop windows to review exported files and approve online actions. Read each guide before connecting an account. Only selected components appear in a custom build. Studio's `mesh.js` and `glb.js` are required for Meshy even when the full Studio is absent.

- **Studio** reviews scene reports, recorded playtests, models and media. Export proposed changes for review inside the editor.
- **Voice** organizes character voices, cues and existing takes. Save a session and keep audio files separately.
- **Meshy** plans geometry requests against separate limits and reviews existing GLBs. No live generation or spending.
- **Game Wiki** maintains local drafts and a reviewed site export. No publishing.

Switch tabs to keep in-memory work open. Save changes inside each tool before closing or reloading the workspace. Native editor add-ons are optional, separate archives. Follow their included README files and install only reviewed code in a trusted test project. The web workspace does not install or execute them.

## Review a change

1. Choose **Scenes**, **Models**, **Media** or **Interactive**. Use **Open files** inside Studio. Try **Interactive** for local 2D Godot previews, particles, canvas color fragments and reconstructed HTML controls. When editor add-ons are included, **Editor add-ons** links to each installation guide and ZIP.
2. Compare two versions or mark a node, pose, frame, position or playback time. Add a note. Return to **Workspace** to switch review views without closing Studio.
3. Choose **Feedback**. Edit the wording and check the notes for one recipient. **Export selected notes** saves a JSON batch. **Export by version** groups checked notes by file digest into one private review set. Filtering never changes checkboxes. Unchecked notes stay in memory. Export them separately before closing. No feedback is sent automatically.

## Move a review between devices

1. Save reports, proposals, feedback or sessions in each tool. Return to **Workspace** and choose **Add files**. Select only JSON documents you want included. Check the displayed types, counts and digest prefixes.
2. Choose **Save set**. The private JSON includes every listed document exactly as supplied. It can contain private writing, approvals, source references or unpublished material. Keep it off public sites. Original media, provider connections and project folders stay separate.
3. Use **Add files** to reopen the saved set. An exact duplicate appears once. **Save file** restores a document under a neutral name. **Go to** switches tools. Open that file through the tool's normal picker. Each tool applies its own validation. No automatic import, approval or project changes.

A set permits 24 documents and 16 MiB including JSON encoding. Limits per document are 8 MiB for wiki data, 4 MiB for voice sessions, 2 MiB for scenes, render history and feedback, 1 MiB for editor proposals and 512 KiB for Meshy. A set checks structure and byte integrity. It cannot prove ownership, authenticity, completeness or the absence of sensitive content.

## Local kit verification

`contents.json` records the selected tools, files and SHA-256 digests. A modified manifest can lie. Compare the original kit to trusted source files with `creative_kit.py verify` before use. The kit is a local portable collection and contains no installer, signing keys or automatic update feed.

From the source directory, select one or more of `studio voice meshy wiki`. Optionally add `--editors blender godot` or choose just one editor. Repeat the same component selection for all three commands. Inspect the listed files and source changes, then replace REVIEWED_SHA256 with the reported digest.

```text
python -I -B creative_kit.py list --tools studio meshy --editors blender
python -I -B creative_kit.py build kit.zip --tools studio meshy --editors blender --reviewed REVIEWED_SHA256
python -I -B creative_kit.py verify kit.zip --tools studio meshy --editors blender --reviewed REVIEWED_SHA256
```

Only named runtime files and instructions are bundled. Samples, project data, development scripts and other directory contents stay out. Use a new local ZIP path. Rebuild from the same source bytes for identical output. Verification compares every byte against the trusted sources without unpacking the supplied ZIP.
