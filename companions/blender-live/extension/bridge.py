"""Selection-free scene inspection and bounded, reviewable edit transactions."""
from array import array
import hashlib
import json
import math
from pathlib import Path
import stat

import bpy

MAX_FRAME = 1048574
MAX_MESH_ELEMENTS = 1_000_000
STALE = "Scene or source changed. Export again and review a fresh proposal."
SURFACE = {"baseColor": "Base Color", "metallic": "Metallic", "roughness": "Roughness"}
VECTORS = {"position": (3, -100000, 100000), "rotation": (3, -6.283185, 6.283185),
           "scale": (3, .001, 1000), "meshScale": (3, .001, 1000),
           "shift": (2, -2, 2), "clip": (2, .0001, 1000000),
           "color": (4, 0, 1), "baseColor": (4, 0, 1), "lightColor": (3, 0, 1)}
SCALARS = {"lens": (1, 500), "energy": (0, 1000000), "radius": (0, 10000),
           "orthoScale": (.001, 100000), "focusDistance": (.001, 100000), "fStop": (.1, 128),
           "metallic": (0, 1), "roughness": (0, 1)}
TRACKS = {"locationKeys": ("position", "location"), "rotationKeys": ("rotation", "rotation_euler")}
CAMERA_PAIRS = {"shift": ("shift_x", "shift_y"), "clip": ("clip_start", "clip_end")}
DOF = {"useDOF": "use_dof", "focusDistance": "focus_distance", "fStop": "aperture_fstop"}


def check(ok, reason="Invalid or unsupported edit."):
    if not ok:
        raise ValueError(reason)


def name(value):
    check(type(value) is str and value.strip() and value.isprintable()
          and len(value.encode()) <= 255 and not any(c in value for c in "/\\"),
          "Use printable names without file paths.")
    return value


def local(item):
    return (item is not None and not item.library and not item.override_library
            and not getattr(item, "animation_data", None) and item.is_editable)


def vec(values):
    return [float(x) for x in values]


def simple_shader(data, shader_type, output_type):
    tree = data.node_tree
    if (not local(tree) or len(tree.nodes) != 2 or len(tree.links) != 1
            or (bpy.app.version < (5, 0, 0) and not data.use_nodes)):
        return None
    link = tree.links[0]
    shader, output = link.from_node, link.to_node
    if (shader.type == shader_type and output.type == output_type and output.is_active_output
            and output.target == "ALL" and link.to_socket == output.inputs.get("Surface")
            and link.is_valid and not link.is_muted and not shader.mute and not output.mute):
        return shader
    return None


def principled(material):
    return simple_shader(material, "BSDF_PRINCIPLED", "OUTPUT_MATERIAL")


def mesh_values(items, prop, width=1, code="i"):
    result = array(code, [0]) * (len(items) * width)
    if result:
        items.foreach_get(prop, result)
    return result


def coordinates(mesh):
    return mesh_values(mesh.vertices, "co", 3, "f")


def geometry_digest(mesh):
    # Include connectivity as well as counts. A different mesh can have the
    # same bounds, transform and vertex count as the one that was reviewed.
    digest = hashlib.sha256()
    for items, prop, width, code in ((mesh.vertices, "co", 3, "f"),
                                     (mesh.edges, "vertices", 2, "i"),
                                     (mesh.loops, "vertex_index", 1, "i"),
                                     (mesh.polygons, "loop_start", 1, "i")):
        digest.update(len(items).to_bytes(4, "little"))
        digest.update(mesh_values(items, prop, width, code))
    return digest.hexdigest()


def mesh_size(mesh):
    return len(mesh.vertices) + len(mesh.edges) + len(mesh.loops) + len(mesh.polygons)


def camera_settings(node, obj, scene, editable):
    data = obj.data
    node.update(lens=float(data.lens), projection=data.type, activeCamera=scene.camera == obj)
    if data.type not in ("PERSP", "ORTHO"):
        return
    node.update(clip=[data.clip_start, data.clip_end], shift=[data.shift_x, data.shift_y])
    if data.type == "ORTHO":
        node["orthoScale"] = data.ortho_scale
    else:
        dof = data.dof
        node.update(useDOF=dof.use_dof, manualFocus=dof.focus_object is None,
                    focusDistance=dof.focus_distance, fStop=dof.aperture_fstop)
    if not editable:
        return
    node["ops"].extend(["lens" if data.type == "PERSP" else "orthoScale", "shift", "clip"])
    if node.get("manualFocus"):
        node["ops"].extend(DOF)
    if (scene.camera != obj and local(scene) and not scene.render.use_multiview
            and not any(marker.camera for marker in scene.timeline_markers)):
        node["ops"].append("activeCamera")


def describe(obj, scene, mesh_budget=True):
    editable = (scene.library is None and scene.override_library is None and local(obj)
                and obj.mode == "OBJECT" and len(obj.users_scene) == 1 and not obj.constraints)
    ops = []
    if editable:
        can_key = scene.frame_subframe == 0 and not scene.tool_settings.use_keyframe_insert_auto
        if not any(obj.lock_location):
            ops.append("position")
            if can_key:
                ops.append("keyframe")
                if scene.frame_current < MAX_FRAME:
                    ops.append("locationKeys")
        if not any(obj.lock_rotation) and obj.rotation_mode == "XYZ":
            ops.append("rotation")
            if can_key and scene.frame_current < MAX_FRAME:
                ops.append("rotationKeys")
        if not any(obj.lock_scale):
            ops.append("scale")
    node = dict(name=name(obj.name), type=obj.type, parent=name(obj.parent.name) if obj.parent else None,
                position=vec(obj.location), worldPosition=vec(obj.matrix_world.translation),
                scale=vec(obj.scale), rotation=vec(obj.rotation_euler if obj.rotation_mode == "XYZ"
                                                  else obj.matrix_basis.to_euler("XYZ")),
                editable="position" in ops, ops=ops)
    data = obj.data
    can_change = editable and local(data) and data.users == 1
    if obj.type == "CAMERA":
        camera_settings(node, obj, scene, can_change)
    elif obj.type == "LIGHT":
        node.update(energy=float(data.energy), lightType=data.type)
        if can_change and not getattr(data.node_tree, "animation_data", None):
            ops.append("energy")
            if not data.node_tree or simple_shader(data, "EMISSION", "OUTPUT_LIGHT"):
                node["lightColor"] = vec(data.color)
                ops.append("lightColor")
            if data.type in ("POINT", "SPOT"):
                node["radius"] = float(data.shadow_soft_size)
                ops.append("radius")
    elif obj.type == "MESH":
        mat = obj.active_material
        node.update(vertices=len(data.vertices), faces=len(data.polygons),
                    material=name(mat.name) if mat else None)
        if mat:
            node["color"] = vec(mat.diffuse_color)
        if (can_change and mesh_budget and mesh_size(data) <= MAX_MESH_ELEMENTS
                and data.vertices and not data.shape_keys and not data.has_custom_normals
                and not obj.modifiers and not any(obj.lock_scale) and not obj.rigid_body):
            node.update(meshScale=[1, 1, 1], meshSha256=geometry_digest(data))
            ops.append("meshScale")
        if can_change and not obj.material_slots:
            ops.append("color")
        elif (can_change and len(obj.material_slots) == 1 and local(mat) and mat.users == 1
              and obj.material_slots[0].link == "DATA"):
            if not mat.node_tree:
                ops.append("color")
            shader = principled(mat)
            if shader:
                for op, key in SURFACE.items():
                    socket = shader.inputs.get(key)
                    if socket and socket.enabled and not socket.is_linked:
                        node[op] = vec(socket.default_value) if op == "baseColor" else float(socket.default_value)
                        ops.append(op)
    return node


def identity(item):
    return None if item is None else (item.as_pointer(), getattr(item, "session_uid", None))


def edit_identity(obj, node):
    material = obj.active_material
    shader = None
    if any(op in node["ops"] for op in SURFACE):
        shader = principled(material)
    elif "lightColor" in node["ops"] and obj.data.node_tree:
        shader = simple_shader(obj.data, "EMISSION", "OUTPUT_LIGHT")
    return identity(obj), identity(obj.data), identity(material), identity(shader)


def snapshot(context):
    scene = context.scene
    check(context.mode == "OBJECT", "Switch to Object Mode first.")
    check(not bpy.app.is_job_running("RENDER"), "Wait for the foreground render to finish.")
    check(len(scene.objects) <= 2048 and len(scene.timeline_markers) <= 512,
          "Scene exceeds 2048 objects or 512 timeline markers.")
    context.view_layer.update()
    objects = sorted(scene.objects, key=lambda obj: obj.name)
    check(len({obj.name for obj in objects}) == len(objects), "Object names must be unique.")
    mesh_budget = sum(mesh_size(obj.data) for obj in objects if obj.type == "MESH") <= MAX_MESH_ELEMENTS
    nodes = [describe(obj, scene, mesh_budget) for obj in objects]
    markers = sorted((dict(name=name(m.name), frame=m.frame) for m in scene.timeline_markers),
                     key=lambda item: (item["frame"], item["name"]))
    report = dict(format="agent-scene/1", engine="blender",
                  version=".".join(map(str, bpy.app.version)), scene=name(scene.name),
                  ops=["marker"] if scene.is_editable and not scene.library
                  and not scene.override_library and len(markers) < 512 else [],
                  frame=scene.frame_current, subframe=scene.frame_subframe, nodes=nodes,
                  camera=name(scene.camera.name) if scene.camera else None, markers=markers,
                  totals=dict(nodes=len(nodes), markers=len(markers),
                              vertices=sum(n.get("vertices", 0) for n in nodes),
                              faces=sum(n.get("faces", 0) for n in nodes)))
    raw = json.dumps(report, sort_keys=True, separators=(",", ":"), allow_nan=False,
                     ensure_ascii=False).encode()
    check(len(raw) <= 1024 * 1024, "Report exceeds 1 MiB.")
    ids = (identity(scene), identity(scene.camera),
           tuple(edit_identity(obj, node) for obj, node in zip(objects, nodes)))
    return raw, (hashlib.sha256(raw).hexdigest(), ids)


def location(filename):
    path = Path(filename)
    check(path.is_absolute() and path.suffix.lower() == ".json"
          and not path.drive.startswith("\\") and ".." not in path.parts,
          "Choose a local absolute JSON path.")
    for folder in reversed(path.parents):
        check(folder.is_dir() and not folder.is_symlink() and
              not getattr(folder.lstat(), "st_file_attributes", 0) & 0x400, "No linked folders.")
    return path


def export(context, filename):
    raw, stamp = snapshot(context)
    with location(filename).open("xb") as dest:
        dest.write(raw)
    return stamp


def unique(pairs):
    check(len(dict(pairs)) == len(pairs), "Duplicate JSON key.")
    return dict(pairs)


def read(filename):
    path = location(filename)
    info = path.lstat()
    check(stat.S_ISREG(info.st_mode) and not getattr(info, "st_file_attributes", 0) & 0x400
          and info.st_size <= 32768, "Choose a regular edit JSON file up to 32 KiB.")
    with path.open("rb") as source:
        data = source.read(32769)
    check(len(data) <= 32768)
    return json.loads(data.decode("utf-8"), object_pairs_hook=unique)


def number(value, low, high):
    return type(value) in (int, float) and low <= value <= high and math.isfinite(value)


def check_track(op, rows, start):
    check(type(rows) is list and 2 <= len(rows) <= 8, "Choose 2 to 8 keys per track.")
    _, low, high = VECTORS[TRACKS[op][0]]
    previous = start - 1
    for row in rows:
        check(type(row) is list and len(row) == 4 and type(row[0]) is int
              and previous < row[0] <= min(start + 10000, MAX_FRAME)
              and all(number(n, low, high) for n in row[1:]),
              "Use increasing integer frames within 10000 frames and valid XYZ values.")
        previous = row[0]
    check(rows[0][0] == start, "The first key must be at the current frame.")


def plan(context, stamp, request):
    raw, current = snapshot(context)
    check(current == stamp, STALE)
    report = json.loads(raw)
    check(type(request) is dict and set(request) ==
          {"format", "engine", "version", "scene", "sourceSha256", "edits"})
    check(request["format"] == "agent-scene-edit/1" and request["sourceSha256"] == stamp[0]
          and all(request[k] == report[k] for k in ("engine", "version", "scene")), STALE)
    edits = request["edits"]
    check(type(edits) is list and 1 <= len(edits) <= 16, "Choose 1 to 16 edits.")
    scene = context.scene
    check(scene.library is None and scene.override_library is None and scene.is_editable)
    nodes = {item["name"]: item for item in report["nodes"]}
    seen = set()
    preview = []
    for edit in edits:
        check(type(edit) is dict and set(edit) == {"op", "target", "value"})
        op, target, value = edit["op"], name(edit["target"]), edit["value"]
        check(type(op) is str and (op, target) not in seen, "Duplicate edit.")
        seen.add((op, target))
        if op == "marker":
            check(type(value) is int and abs(value) <= MAX_FRAME and len(target.encode()) <= 63
                  and not scene.timeline_markers.get(target), "Choose a new marker name and valid frame.")
            before = "new marker"
        else:
            node = nodes.get(target)
            check(node and op in node["ops"], "Target or property is read-only. Check the report.")
            before = node.get(op, "new material" if op == "color" else "key location at frame")
            if op in VECTORS:
                size, lo, hi = VECTORS[op]
                check(type(value) is list and len(value) == size and all(number(v, lo, hi) for v in value))
                if op == "clip":
                    near, far = array("f", value)
                    check(near < far, "The far clipping plane must be beyond the near plane.")
            elif op == "activeCamera":
                check(value is True and sum(k == op for k, _ in seen) == 1,
                      "Choose just one scene camera.")
                before = report["camera"] or "No scene camera"
            elif op == "useDOF":
                check(type(value) is bool, "Use true or false for depth of field.")
            elif op == "keyframe":
                check(type(value) is int and value == scene.frame_current, "Key only the current frame.")
            elif op in TRACKS:
                check_track(op, value, scene.frame_current)
                before = node[TRACKS[op][0]]
            elif op in SCALARS:
                check(number(value, *SCALARS[op]))
            else:
                raise ValueError("Unsupported edit.")
        preview.append((target, op, str(before), target if op == "activeCamera" else str(value)))
    for op, target in seen:
        if op in TRACKS:
            check((TRACKS[op][0], target) not in seen
                  and not (op == "locationKeys" and ("keyframe", target) in seen),
                  "Choose one operation per animated channel.")
    check(len(scene.timeline_markers) + sum(op == "marker" for op, _ in seen) <= 512)
    return preview


def restore_action(obj):
    if obj.animation_data:
        action = obj.animation_data.action
        obj.animation_data_clear()
        if action and not action.users:
            bpy.data.actions.remove(action)


def set_coordinates(mesh, values):
    mesh.vertices.foreach_set("co", values)
    mesh.update()
    check(coordinates(mesh) == values, "Blender could not preserve the mesh coordinates.")


def scale_mesh(mesh, factors, rollback):
    old = coordinates(mesh)
    new = array("f", (x * factors[i % 3] for i, x in enumerate(old)))
    check(all(-1e6 <= x <= 1e6 for x in new), "Resulting mesh exceeds local coordinate limits.")
    rollback.append(lambda: set_coordinates(mesh, old))
    set_coordinates(mesh, new)


def verify_value(observed, requested):
    pairs = zip(observed, requested, strict=True) if type(requested) is list else [(observed, requested)]
    check(all(math.isclose(a, b, abs_tol=1e-6, rel_tol=1e-6) for a, b in pairs),
          "Blender could not preserve the requested values.")


def set_camera_pair(camera, op, values):
    first, last = CAMERA_PAIRS[op]
    # Move the far plane first when the new interval lies beyond the old one.
    if op == "clip" and values[0] >= camera.clip_end:
        setattr(camera, last, values[1])
        setattr(camera, first, values[0])
    else:
        setattr(camera, first, values[0])
        setattr(camera, last, values[1])
    verify_value([getattr(camera, first), getattr(camera, last)], values)


def insert_track(obj, op, rows, rollback):
    _, prop = TRACKS[op]
    original = tuple(getattr(obj, prop))
    rollback.append(lambda: setattr(obj, prop, original))
    rollback.append(lambda: restore_action(obj))
    for frame, *xyz in rows:
        setattr(obj, prop, xyz)
        check(obj.keyframe_insert(data_path=prop, frame=frame), "Could not insert keyframe.")

    # Each target started without animation. Inspect the new curves in place
    # without scrubbing the scene or invoking user frame-change handlers.
    anim = obj.animation_data
    action = anim.action
    if bpy.app.version >= (4, 4, 0):
        strip = action.layers[0].strips[0]
        curves = strip.channelbag(anim.action_slot).fcurves
    else:
        curves = action.fcurves
    channels = {c.array_index: c for c in curves if c.data_path == prop}
    check(set(channels) == {0, 1, 2}, "Missing animation channel.")
    for axis, curve in channels.items():
        check(len(curve.keyframe_points) == len(rows), "Unexpected keyframe count.")
        for point, row in zip(curve.keyframe_points, rows, strict=True):
            verify_value(point.co, [row[0], row[axis + 1]])
            point.interpolation = "LINEAR"
        curve.update()
    setattr(obj, prop, rows[0][1:])
    verify_value(getattr(obj, prop), rows[0][1:])


def apply(context, stamp, request, reviewed):
    check(plan(context, stamp, request) == reviewed, STALE)
    scene = context.scene
    rollback = []
    try:
        # Keyframes see the final location, independent of proposal ordering.
        for edit in sorted(request["edits"], key=lambda e: e["op"] == "keyframe" or e["op"] in TRACKS):
            op, target, value = edit["op"], edit["target"], edit["value"]
            if op == "marker":
                mark = scene.timeline_markers.new(target, frame=value)
                rollback.append(lambda m=mark: scene.timeline_markers.remove(m))
                check(mark.name == target and mark.frame == value)
                continue
            obj = scene.objects[target]
            if op == "activeCamera":
                rollback.append(lambda old=scene.camera: setattr(scene, "camera", old))
                scene.camera = obj
                check(scene.camera == obj, "Blender could not switch the scene camera.")
                continue
            if op in CAMERA_PAIRS:
                previous = [getattr(obj.data, key) for key in CAMERA_PAIRS[op]]
                rollback.append(lambda c=obj.data, k=op, v=previous: set_camera_pair(c, k, v))
                set_camera_pair(obj.data, op, value)
                continue
            if op == "meshScale":
                scale_mesh(obj.data, value, rollback)
                continue
            if op in TRACKS:
                insert_track(obj, op, value, rollback)
                continue
            if op == "keyframe":
                rollback.append(lambda o=obj: restore_action(o))
                check(obj.keyframe_insert(data_path="location", frame=value))
                continue
            if op == "color":
                if not obj.material_slots:
                    mat = bpy.data.materials.new("Bridge color")
                    rollback.append(lambda m=mat: bpy.data.materials.remove(m))
                    obj.data.materials.append(mat)
                    rollback.append(lambda o=obj: o.data.materials.clear())
                    shader = principled(mat)
                    if shader:
                        shader.inputs["Base Color"].default_value = value
                        verify_value(shader.inputs["Base Color"].default_value, value)
                owner, attr = obj.active_material, "diffuse_color"
            elif op in SURFACE:
                owner, attr = principled(obj.active_material).inputs[SURFACE[op]], "default_value"
            elif op in DOF:
                owner, attr = obj.data.dof, DOF[op]
            elif op == "orthoScale":
                owner, attr = obj.data, "ortho_scale"
            elif op in ("lens", "energy", "lightColor", "radius"):
                owner, attr = obj.data, {"lightColor": "color", "radius": "shadow_soft_size"}.get(op, op)
            else:
                owner = obj
                attr = {"position": "location", "rotation": "rotation_euler", "scale": "scale"}[op]
            old = getattr(owner, attr)
            if type(value) is list:
                old = tuple(old)
            rollback.append(lambda x=owner, a=attr, v=old: setattr(x, a, v))
            setattr(owner, attr, value)
            verify_value(getattr(owner, attr), value)
        context.view_layer.update()
    except Exception:
        failures = []
        for undo in reversed(rollback):
            try:
                undo()
            except Exception:
                failures.append(True)
        context.view_layer.update()
        try:
            check(snapshot(context)[1] == stamp)
        except Exception:
            failures.append(True)
        if failures:
            raise RuntimeError("Rollback incomplete. Use Undo and inspect the scene before saving.")
        raise
