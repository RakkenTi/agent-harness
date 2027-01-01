"""Agent Harness · check selected Blender meshes and export a new Roblox art ZIP.

Review this file, then run it in Blender's Scripting workspace. In Object Mode
open the 3D Viewport sidebar → Roblox. No startup preferences are saved.
"""
import hashlib
import json
import math
from pathlib import Path
import tempfile
import zipfile

import bmesh
import bpy
from bpy.props import FloatProperty, IntProperty, StringProperty
from bpy_extras.io_utils import ExportHelper

METRES_PER_STUD = 0.28


def require(ok, message):
    if not ok:
        raise ValueError(message)


def unit_transform(matrix):
    return max(abs(matrix[r][c] - (r == c)) for r in range(4) for c in range(4)) < 1e-5


def rig_check(rig):
    bones = rig.data.bones
    roots = [bone for bone in bones if bone.parent is None]
    require(len(roots) == 1, "Use one root bone for the selected armature.")
    require((rig.matrix_world @ roots[0].head_local).length < 1e-5,
            "Place the root bone at the world origin.")
    require(all(unit_transform(bone.matrix_basis) and not bone.constraints
                for bone in rig.pose.bones), "Clear pose transforms and constraints on a copy.")
    return roots[0].name


def weights_check(obj, rig, root):
    group = {g.index: g.name for g in obj.vertex_groups if g.name in rig.data.bones}
    for vertex in obj.data.vertices:
        active = [a for a in vertex.groups if a.group in group and a.weight > 0]
        label = f"{obj.name}, vertex {vertex.index}"
        require(1 <= len(active) <= 4, f"{label} needs one to four bone weights.")
        require(all(group[a.group] != root for a in active), f"{label} has a root weight.")
        require(all(rig.data.bones[group[a.group]].use_deform for a in active),
                f"{label} uses a non-deforming bone.")
        require(abs(sum(a.weight for a in active) - 1) < 1e-4,
                f"Normalize the weights on {label}.")


def review(context, studs, budget):
    require(context.mode == "OBJECT", "Switch to Object Mode and select the asset.")
    require(0.01 <= studs <= 10000 and 4 <= budget <= 20000, "Check size and triangle budget.")
    objects = list(context.selected_objects)
    meshes = [o for o in objects if o.type == "MESH"]
    rigs = [o for o in objects if o.type == "ARMATURE"]
    require(1 <= len(meshes) <= 64 and len(rigs) <= 1 and len(objects) == len(meshes) + len(rigs),
            "Select 1–64 meshes and at most one armature. Deselect lights and other objects.")
    for obj in objects:
        require(obj.parent is None or obj.parent in objects, f"Select {obj.name}’s parent too.")
        require(not obj.constraints and obj.instance_type == "NONE",
                f"Resolve constraints or instances on a copy of {obj.name}.")
        require(all(math.isfinite(value) for row in obj.matrix_world for value in row)
                and obj.matrix_world.to_3x3().determinant() > 0
                and all(abs(a - 1) < 1e-5 for a in obj.matrix_world.to_scale())
                and abs(obj.matrix_world.to_quaternion().w) > 0.999999,
                f"Apply rotation and scale on a copy of {obj.name}, then recheck.")
    rig = rigs[0] if rigs else None
    root = rig_check(rig) if rig else None
    points, faces, counts = [], [], []
    unwrapped = True
    for obj in meshes:
        mesh = obj.data
        require(0 < len(mesh.polygons) <= budget and len(points) + len(mesh.vertices) <= 120000,
                f"Reduce {obj.name} or split the selection. Check for an empty mesh.")
        require(not mesh.shape_keys, f"Make a base mesh copy of {obj.name} without shape keys.")
        if rig:
            require(len(obj.modifiers) == 1 and obj.modifiers[0].type == "ARMATURE"
                    and obj.modifiers[0].object == rig and obj.modifiers[0].show_viewport
                    and obj.modifiers[0].use_vertex_groups and not obj.modifiers[0].use_bone_envelopes,
                    f"Bind {obj.name} to the selected armature with one vertex group modifier.")
            weights_check(obj, rig, root)
        else:
            require(not obj.modifiers, f"Apply modifiers on a copy of {obj.name} or select its rig.")
        mesh.calc_loop_triangles()
        count = len(mesh.loop_triangles)
        require(0 < count <= budget, f"{obj.name} has {count:,} triangles. Budget is {budget:,}.")
        require(len(faces) + count <= 120000, "Split the asset into smaller review batches.")
        require(all(len(poly.vertices) <= 4 for poly in mesh.polygons),
                f"Split n-gons on {obj.name} into quads or triangles.")
        check = bmesh.new()
        try:
            check.from_mesh(mesh)
            require(all(edge.is_manifold and edge.is_contiguous for edge in check.edges)
                    and all(v.is_manifold for v in check.verts)
                    and all(f.calc_area() > 0 for f in check.faces)
                    and check.calc_volume(signed=True) > 0,
                    f"Repair open edges, loose geometry or inverted normals on {obj.name}.")
        finally:
            check.free()
        offset = len(points) + 1
        points.extend(tuple(obj.matrix_world @ vertex.co) for vertex in mesh.vertices)
        faces.extend(tuple(offset + i for i in tri.vertices) for tri in mesh.loop_triangles)
        counts.append(count)
        unwrapped = unwrapped and bool(mesh.uv_layers)
    require(all(math.isfinite(v) for point in points for v in point), "Repair invalid coordinates.")
    span = max(max(axis) - min(axis) for axis in zip(*points))
    units = context.scene.unit_settings
    metres = span * (units.scale_length if units.system != "NONE" else 1)
    require(metres > 0, "The asset has no measurable extent.")
    scale = studs * METRES_PER_STUD / metres
    require(0.001 <= scale <= 1000, "Check scene units or choose a closer target size.")
    # Geometry-only preview, oriented Y-up. Never include a texture path.
    factor = studs / span
    rows = [f"v {x * factor:.9g} {z * factor:.9g} {-y * factor:.9g}" for x, y, z in points]
    rows.extend(f"f {a} {b} {c}" for a, b, c in faces)
    preview = ("\n".join(rows) + "\n").encode("ascii")
    require(len(preview) <= 12 * 1024 * 1024, "Split this selection for Studio review.")
    report = dict(format="roblox-art/1", targetStuds=round(studs, 4), scale=scale,
                  budget=budget, triangles=counts, vertices=len(points),
                  bones=len(rig.data.bones) if rig else 0, hasUV=unwrapped)
    return report, preview


def export_bundle(context, destination, studs, budget):
    path = Path(destination)
    require(path.is_absolute() and path.suffix.lower() == ".zip", "Choose a new ZIP file.")
    require(not path.exists() and not path.is_symlink(), "Choose a new file name. Files stay intact.")
    report, preview = review(context, studs, budget)
    with tempfile.TemporaryDirectory(prefix="roblox-art-") as tmp:
        fbx = Path(tmp) / "asset.fbx"
        result = bpy.ops.export_scene.fbx(
            filepath=str(fbx), check_existing=False, use_selection=True,
            object_types={"MESH", "ARMATURE"}, apply_unit_scale=True,
            global_scale=report["scale"], apply_scale_options="FBX_SCALE_UNITS",
            use_mesh_modifiers=False, add_leaf_bones=False, bake_anim=False,
            use_custom_props=False, path_mode="STRIP", embed_textures=False,
        )
        require(result == {"FINISHED"} and fbx.is_file(), "Blender could not export the FBX.")
        require(0 < fbx.stat().st_size <= 64 * 1024 * 1024, "Split the asset into smaller exports.")
        files = {"asset.fbx": fbx.read_bytes(), "review.obj": preview}
        report["sha256"] = {name: hashlib.sha256(data).hexdigest() for name, data in files.items()}
        files["asset-review.json"] = json.dumps(report, indent=2).encode("utf-8")
        with path.open("xb") as output, zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
            for name, data in files.items():
                archive.writestr(name, data)
    return report


def summary(report):
    return (f"{sum(report['triangles']):,} tris · {report['bones']} bones · "
            f"{report['targetStuds']:g} studs · {report['scale']:.4g}×"
            + ("" if report["hasUV"] else " · Check UVs"))


class AGENT_HARNESS_OT_check_roblox(bpy.types.Operator):
    bl_idname = "agent_harness.check_roblox"
    bl_label = "Check Roblox Selection"

    def execute(self, context):
        wm = context.window_manager
        try:
            report, _ = review(context, wm.ah_roblox_studs, wm.ah_roblox_budget)
            wm.ah_roblox_status = summary(report)
        except (RuntimeError, ValueError) as exc:
            wm.ah_roblox_status = "Review the selection and check again."
            self.report({"ERROR"}, str(exc))
            return {"CANCELLED"}
        return {"FINISHED"}


class AGENT_HARNESS_OT_export_roblox(bpy.types.Operator, ExportHelper):
    bl_idname = "agent_harness.export_roblox"
    bl_label = "Export Checked Roblox ZIP"
    filename_ext = ".zip"
    filter_glob: StringProperty(default="*.zip", options={"HIDDEN"})

    def execute(self, context):
        wm = context.window_manager
        try:
            report = export_bundle(context, bpy.path.abspath(self.filepath),
                                   wm.ah_roblox_studs, wm.ah_roblox_budget)
            wm.ah_roblox_status = summary(report)
        except (RuntimeError, ValueError, OSError) as exc:
            wm.ah_roblox_status = "Export interrupted. Check the destination."
            self.report({"ERROR"}, str(exc))
            return {"CANCELLED"}
        self.report({"INFO"}, "Exported asset.fbx, review.obj and asset-review.json.")
        return {"FINISHED"}


class AGENT_HARNESS_PT_roblox(bpy.types.Panel):
    bl_label = "Roblox asset"
    bl_idname = "AGENT_HARNESS_PT_roblox"
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Roblox"

    def draw(self, context):
        wm = context.window_manager
        box = self.layout
        box.prop(wm, "ah_roblox_studs")
        box.prop(wm, "ah_roblox_budget")
        box.operator(AGENT_HARNESS_OT_check_roblox.bl_idname)
        if wm.ah_roblox_status:
            box.label(text="Last check")
            for part in wm.ah_roblox_status.split(" · "):
                box.label(text=part)
        box.operator(AGENT_HARNESS_OT_export_roblox.bl_idname)
        box.label(text="Rechecks selection at export.")
        box.label(text="Base mesh and rig only.")


def register():
    classes = (AGENT_HARNESS_OT_check_roblox, AGENT_HARNESS_OT_export_roblox, AGENT_HARNESS_PT_roblox)
    for cls in classes:
        previous = getattr(bpy.types, cls.__name__, None)
        if previous is not None:
            require(getattr(previous, "_harness_roblox_export", False),
                    "Another Blender extension has already registered these controls.")
            bpy.utils.unregister_class(previous)
        cls._harness_roblox_export = True
        bpy.utils.register_class(cls)
    wm = bpy.types.WindowManager
    wm.ah_roblox_studs = FloatProperty(name="Longest side (studs)", default=4,
                                      min=0.01, max=10000, options={"SKIP_SAVE"})
    wm.ah_roblox_budget = IntProperty(name="Triangles per mesh", default=20000,
                                     min=4, max=20000, options={"SKIP_SAVE"})
    wm.ah_roblox_status = StringProperty(options={"SKIP_SAVE"})


if __name__ == "__main__":
    register()
