"""Inspect a private read-only scene copy. No playback scripts or final rendering."""
import bpy
import json
import math
import sys
from pathlib import Path

args = sys.argv[sys.argv.index("--") + 1:]
out = Path(args[1])
if args[0] == "fixture":
    obj = bpy.context.active_object
    obj.keyframe_insert(data_path="location", frame=1)
    obj.location.x = 1
    obj.keyframe_insert(data_path="location", frame=24)
    bpy.context.scene.frame_end = 24
    bpy.ops.wm.save_as_mainfile(filepath=str(out / "sample.blend"))
    sys.exit(0)

if bpy.context.preferences.filepaths.use_scripts_auto_execute:
    raise RuntimeError("Automatic execution must remain disabled")
bpy.ops.wm.open_mainfile(filepath=args[0], load_ui=False, use_scripts=False)
scene = bpy.context.scene
if bpy.data.libraries or any(i.source in {"FILE", "MOVIE", "SEQUENCE"} and not i.packed_file and i.filepath for i in bpy.data.images):
    raise ValueError("Pack external data into the scene before verification")
if scene.frame_end < scene.frame_start:
    raise ValueError("Invalid timeline")
# Bound work even for instanced scenes. Project sampled surface and edge
# points from evaluated geometry, independent of any supplied camera or image.
from array import array
records = []
frames = sorted({scene.frame_start, (scene.frame_start+scene.frame_end)//2, scene.frame_end})
for frame in frames:
    scene.frame_set(frame)
    graph = bpy.context.evaluated_depsgraph_get()
    points = array('f')
    objects = faces = 0
    for inst in graph.object_instances:
        obj = inst.object
        if obj.hide_render or obj.type != 'MESH' or not len(obj.data.polygons):
            continue
        objects += 1
        mesh = obj.data
        faces += len(mesh.polygons)
        if objects > 20000 or len(points) > 4500000:
            raise ValueError("Preview geometry limit exceeded")
        matrix = inst.matrix_world
        stride = max(1, len(mesh.vertices)//16000)
        for index in range(0, len(mesh.vertices), stride):
            p = matrix @ mesh.vertices[index].co
            points.extend(p)
    if not faces or len(points) < 9 or not all(map(math.isfinite, points)):
        raise ValueError("No finite mesh surfaces")
    payload=points.tobytes()
    (out / f'{len(records)}.xyz').write_bytes(payload)
    records.append(dict(frame=frame,meshes=objects,faces=faces,points=len(points)//3))
(out / "proof.json").write_text(json.dumps(records), encoding='utf-8')
