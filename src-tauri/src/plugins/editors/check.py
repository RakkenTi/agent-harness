"""Exercise only the packaged bridge in a clean, background Blender session."""
import json
from pathlib import Path
import sys

import bpy

if not bpy.app.background or bpy.data.filepath or bpy.app.online_access:
    raise RuntimeError("Expected a factory session with online access disabled.")
base = Path(__file__).resolve().parent
sys.path.insert(0, str(base))
import agent_scene_bridge as addon

addon.register()
try:
    raw, _ = addon.bridge.snapshot(bpy.context)
    report = json.loads(raw)
    if report["format"] != "agent-scene/1" or report["engine"] != "blender" or not report["nodes"]:
        raise ValueError("Missing Blender scene report.")
finally:
    addon.unregister()
with (base / "bridge-check.txt").open("xb") as output:
    output.write(b"blender-bridge-ok")
