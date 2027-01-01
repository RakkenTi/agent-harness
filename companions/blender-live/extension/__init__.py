# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (c) 2026 RakkenTi
# Scene Bridge is free software distributed without warranty. See COPYING.
"""An offline Blender extension. All file I/O follows an explicit operator."""
import bpy
import json
import uuid
from bpy.app.handlers import persistent
from bpy_extras.io_utils import ExportHelper, ImportHelper
from . import background, bridge, timing

_stamp = _pending = None
_labels = {"meshScale": "Mesh vertices × XYZ around local origin", "scale": "Object scale",
           "activeCamera": "Scene camera", "lens": "Lens · mm", "orthoScale": "Orthographic scale",
           "shift": "Lens shift · X, Y", "clip": "Clipping · near, far",
           "useDOF": "Depth of field", "focusDistance": "Manual focus distance", "fStop": "Aperture · f-stop",
           "baseColor": "Principled base color · linear RGBA", "metallic": "Principled metallic",
           "roughness": "Principled roughness", "lightColor": "Light color · linear RGB",
           "locationKeys": "Location · linear XYZ keys",
           "rotationKeys": "Rotation · linear XYZ Euler keys in radians",
           "radius": "Light radius", "color": "Viewport color · linear RGBA"}


@persistent
def reset(_=None):
    global _stamp, _pending
    _stamp = _pending = None


def failure(operator, exc):
    message = str(exc) if type(exc) is ValueError else "Check the JSON, scene and local file permissions."
    if isinstance(exc, FileExistsError):
        message = "A report already exists. Choose a new filename."
    operator.report({"WARNING"}, message)
    return {"CANCELLED"}


class SCENEBRIDGE_OT_export(bpy.types.Operator, ExportHelper):
    bl_idname = "scene_bridge.export_report"
    bl_label = "Export New Scene Report"
    bl_description = "Write names, transforms and selected metadata to a new local JSON file"
    filename_ext = ".json"
    filter_glob: bpy.props.StringProperty(default="*.json", options={"HIDDEN"})
    check_existing: bpy.props.BoolProperty(default=False, options={"HIDDEN"})

    def execute(self, context):
        global _stamp
        reset()
        try:
            _stamp = bridge.export(context, self.filepath)
        except Exception as exc:
            return failure(self, exc)
        self.report({"INFO"}, "Scene report exported. No scene changes.")
        return {"FINISHED"}


class SCENEBRIDGE_OT_review(bpy.types.Operator, ImportHelper):
    bl_idname = "scene_bridge.review"
    bl_label = "Review Proposed Edits"
    bl_description = "Validate the selected local edit file without changing the scene"
    filename_ext = ".json"
    filter_glob: bpy.props.StringProperty(default="*.json", options={"HIDDEN"})

    def execute(self, context):
        global _pending
        _pending = None
        try:
            request = bridge.read(self.filepath)
            preview = bridge.plan(context, _stamp, request)
        except Exception as exc:
            return failure(self, exc)
        _pending = request, preview, uuid.uuid4().hex, _stamp
        self.report({"INFO"}, "Proposal ready for review in the Scene Bridge sidebar.")
        return {"FINISHED"}


def selected(context, types):
    obj = context.active_object
    if (obj and obj.type in types and obj.mode == "OBJECT" and obj.select_get()
            and context.scene.objects.get(obj.name) == obj):
        return obj
    return None


def load_settings(operator, context, obj, fields):
    bridge.check(obj and _pending is None, "Check the active selection and finish pending edits first.")
    raw, operator._source = bridge.snapshot(context)
    report = json.loads(raw)
    node = operator._node = next(n for n in report["nodes"] if n["name"] == obj.name)
    operator._request = dict(format="agent-scene-edit/1", sourceSha256=operator._source[0],
                             engine="blender", scene=report["scene"], version=report["version"])
    operator._properties = [k for k in fields if k in node["ops"]]
    for key in operator._properties:
        if key in node:
            setattr(operator, key, node[key])


def stage_settings(operator, context, obj):
    global _pending
    try:
        bridge.check(hasattr(operator, "_request") and obj and obj.name == operator._node["name"]
                     and _pending is None, "Select the same object and reopen its settings.")
        edits = []
        for key in operator._properties:
            if key == "color" and key not in operator._node and not operator.createMaterial:
                continue
            value = getattr(operator, key)
            if key in bridge.VECTORS:
                value = list(value)
            if value != operator._node.get(key):
                edits.append(dict(op=key, target=obj.name, value=value))
        bridge.check(edits, "No settings changed.")
        request = dict(operator._request, edits=edits)
        preview = bridge.plan(context, operator._source, request)
        _pending = request, preview, uuid.uuid4().hex, operator._source
    except Exception as exc:
        return failure(operator, exc)
    operator.report({"INFO"}, "Edits staged. Confirm or discard in the sidebar.")
    return {"FINISHED"}


class SCENEBRIDGE_OT_camera(bpy.types.Operator):
    bl_idname = "scene_bridge.stage_camera"
    bl_label = "Stage Camera Settings"
    bl_description = "Prepare edits to the selected camera for separate confirmation"

    activeCamera: bpy.props.BoolProperty(name="Use as scene camera")
    lens: bpy.props.FloatProperty(name="Focal length (mm)", soft_min=1, soft_max=500)
    orthoScale: bpy.props.FloatProperty(name="Orthographic scale", soft_min=.001, soft_max=100000)
    shift: bpy.props.FloatVectorProperty(size=2, soft_min=-2, soft_max=2, precision=4)
    clip: bpy.props.FloatVectorProperty(size=2, soft_min=.0001, soft_max=1000000, precision=5)
    useDOF: bpy.props.BoolProperty(name="Depth of field")
    focusDistance: bpy.props.FloatProperty(name="Focus distance", soft_min=.001, soft_max=100000)
    fStop: bpy.props.FloatProperty(name="F-stop", soft_min=.1, soft_max=128)

    @classmethod
    def poll(cls, context):
        return _pending is None and context.mode == "OBJECT" and selected(context, {"CAMERA"}) is not None

    def invoke(self, context, event):
        try:
            load_settings(self, context, selected(context, {"CAMERA"}),
                          ("activeCamera", "lens", "orthoScale", "shift", "clip", *bridge.DOF))
            bridge.check("clip" in self._node["ops"],
                         "Choose a local single-user perspective or orthographic camera without animation or constraints.")
        except Exception as exc:
            return failure(self, exc)
        return context.window_manager.invoke_props_dialog(self, width=450)

    def draw(self, context):
        layout = self.layout
        layout.label(text=self._node["name"], translate=False)
        if "activeCamera" in self._properties:
            layout.prop(self, "activeCamera")
        layout.prop(self, "lens" if "lens" in self._properties else "orthoScale")
        for key, labels in [("shift", ("Shift X", "Shift Y")), ("clip", ("Near", "Far"))]:
            row = layout.row(align=True)
            for index, label in enumerate(labels):
                row.prop(self, key, index=index, text=label)
        if "useDOF" in self._properties:
            layout.prop(self, "useDOF")
            row = layout.row(align=True)
            row.prop(self, "focusDistance")
            row.prop(self, "fStop")
        elif self._node.get("manualFocus") is False:
            layout.label(text="A focus object controls depth of field.")
        layout.label(text="Review and confirm the changes in the sidebar.")

    def execute(self, context):
        return stage_settings(self, context, selected(context, {"CAMERA"}))


class SCENEBRIDGE_OT_appearance(bpy.types.Operator):
    bl_idname = "scene_bridge.stage_appearance"
    bl_label = "Stage Mesh, Material or Light"
    bl_description = "Prepare changes to the active mesh or light for separate confirmation"

    meshScale: bpy.props.FloatVectorProperty(name="Multiply vertices by", size=3, soft_min=.001, soft_max=1000)
    createMaterial: bpy.props.BoolProperty(name="Create a local material", options={"SKIP_SAVE"})
    color: bpy.props.FloatVectorProperty(name="Viewport color", subtype="COLOR", size=4,
                                         soft_min=0, soft_max=1)
    baseColor: bpy.props.FloatVectorProperty(name="Base color", subtype="COLOR", size=4,
                                             soft_min=0, soft_max=1)
    metallic: bpy.props.FloatProperty(name="Metallic", soft_min=0, soft_max=1)
    roughness: bpy.props.FloatProperty(name="Roughness", soft_min=0, soft_max=1)
    energy: bpy.props.FloatProperty(name="Energy", soft_min=0, soft_max=1000000)
    lightColor: bpy.props.FloatVectorProperty(name="Light color", subtype="COLOR", size=3,
                                              soft_min=0, soft_max=1)
    radius: bpy.props.FloatProperty(name="Radius", soft_min=0, soft_max=10000)

    @classmethod
    def poll(cls, context):
        return (_pending is None and context.mode == "OBJECT"
                and selected(context, {"MESH", "LIGHT"}) is not None)

    def invoke(self, context, event):
        try:
            load_settings(self, context, selected(context, {"MESH", "LIGHT"}),
                          ("meshScale", "color", *bridge.SURFACE, "energy", "lightColor", "radius"))
            bridge.check(self._properties, "No eligible settings. Check sharing, animation, locks and shader links.")
            if "color" in self._properties and "color" not in self._node:
                self.createMaterial = False
                self.color = (.8, .8, .8, 1)
        except Exception as exc:
            return failure(self, exc)
        return context.window_manager.invoke_props_dialog(self, width=450)

    def draw(self, context):
        layout = self.layout
        layout.label(text=self._node["name"], translate=False)
        for key in self._properties:
            if key == "meshScale":
                layout.label(text="Scales source vertices around the local origin.")
            if key == "color" and "color" not in self._node:
                layout.prop(self, "createMaterial")
                if not self.createMaterial:
                    continue
            layout.prop(self, key)
        if self._node["type"] == "MESH" and not any(k in self._properties for k in ("color", *bridge.SURFACE)):
            layout.label(text="Material read-only. Check sharing and shader links.")
        layout.label(text="Review and confirm the changes in the sidebar.")

    def execute(self, context):
        return stage_settings(self, context, selected(context, {"MESH", "LIGHT"}))


class SCENEBRIDGE_OT_discard(bpy.types.Operator):
    bl_idname = "scene_bridge.discard"
    bl_label = "Discard Proposal"

    def execute(self, context):
        global _pending
        _pending = None
        return {"FINISHED"}


def review_pages(request, preview):
    pages = [[]]
    for edit, (target, op, before, after) in zip(request["edits"], preview, strict=True):
        title = _labels.get(op, op)
        if op == "color" and before == "new material":
            title = "New local material · viewport and default shader color"
        lines = [f"{target}   /   {title}"]
        if op in bridge.TRACKS:
            lines.append(f"Before   {before}")
            lines.extend(f"Frame {frame}   →   {xyz}" for frame, *xyz in edit["value"])
        else:
            lines.append(f"{before}   →   {after}")
        block = [line[i:i + 56] for line in lines for i in range(0, len(line), 56)]
        if pages[-1] and len(pages[-1]) + len(block) > 18:
            pages.append([])
        pages[-1].extend(block)
    return pages


class SCENEBRIDGE_OT_apply(bpy.types.Operator):
    bl_idname = "scene_bridge.apply"
    bl_label = "Confirm Scene Edits"
    bl_description = "Review changes and apply in memory as one undoable operation"
    bl_options = {"UNDO"}
    approved: bpy.props.BoolProperty(name="I reviewed all targets and values", options={"SKIP_SAVE"})
    reviewed: bpy.props.StringProperty(options={"HIDDEN", "SKIP_SAVE"})
    page: bpy.props.IntProperty(name="Review page", min=1, max=16, default=1, options={"SKIP_SAVE"})
    checked: bpy.props.BoolVectorProperty(name="I reviewed this page", size=16, options={"SKIP_SAVE"})

    @classmethod
    def poll(cls, context):
        return _pending is not None and context.mode == "OBJECT"

    def invoke(self, context, event):
        self.approved = False
        self.page = 1
        self.checked = (False,) * 16
        self.reviewed = _pending[2]
        return context.window_manager.invoke_props_dialog(self, width=720)

    def check(self, context):
        if _pending and self.reviewed == _pending[2]:
            self.page = min(self.page, len(review_pages(_pending[0], _pending[1])))
        return True

    def draw(self, context):
        layout = self.layout
        if not _pending or self.reviewed != _pending[2]:
            layout.label(text="The reviewed proposal changed. Cancel and reopen.")
            return
        layout.label(text="Changes apply in memory. Use Undo to revert the batch.")
        if any(op == "keyframe" for _, op, _, _ in _pending[1]):
            layout.label(text="Location keyframes use the final proposed location.")
        pages = review_pages(_pending[0], _pending[1])
        if len(pages) > 1:
            layout.prop(self, "page", text=f"Review page (1–{len(pages)})")
        if self.page > len(pages):
            layout.label(text="Choose a page within the indicated range.")
            return
        for line in pages[self.page - 1]:
            layout.label(text=line, translate=False)
        if self.page < len(pages):
            layout.prop(self, "checked", index=self.page - 1, text="I reviewed this page")
        elif all(self.checked[:len(pages) - 1]):
            layout.prop(self, "approved")
        else:
            layout.label(text="Review and check each earlier page before confirming.")

    def execute(self, context):
        if not self.approved or not _pending or self.reviewed != _pending[2]:
            return {"CANCELLED"}
        request, preview, _, stamp = _pending
        count = len(review_pages(request, preview))
        if self.page != count or not all(self.checked[:count - 1]):
            return {"CANCELLED"}
        try:
            bridge.apply(context, stamp, request, preview)
        except RuntimeError as exc:
            reset()
            if str(exc).startswith("Rollback incomplete"):
                # Ensure Blender records an undo step for a partial failure.
                self.report({"WARNING"}, str(exc))
                return {"FINISHED"}
            return failure(self, exc)
        except Exception as exc:
            reset()
            return failure(self, exc)
        reset()
        self.report({"INFO"}, "Applied in memory. Use Undo to restore the previous scene.")
        return {"FINISHED"}


class SCENEBRIDGE_PT_panel(bpy.types.Panel):
    bl_label = "Scene Bridge"
    bl_idname = "SCENEBRIDGE_PT_panel"
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Scene Bridge"

    def draw(self, context):
        layout = self.layout
        scene = context.scene
        layout.label(text=scene.name, icon="SCENE_DATA", translate=False)
        layout.label(text=f"Frame {scene.frame_current} · {len(scene.objects)} objects")
        obj = selected(context, {"CAMERA", "LIGHT", "MESH"})
        if context.mode != "OBJECT":
            layout.label(text="Switch to Object Mode to stage edits.")
        elif not obj:
            layout.label(text="Select a mesh, light or camera.")
        elif obj.type == "CAMERA":
            box = layout.box()
            box.label(text=obj.name, icon="CAMERA_DATA", translate=False)
            data = obj.data
            if data.type == "PERSP":
                box.label(text=f"Perspective · {data.lens:g} mm")
            elif data.type == "ORTHO":
                box.label(text=f"Orthographic · scale {data.ortho_scale:g}")
            box.label(text=f"Clipping · {data.clip_start:g} to {data.clip_end:g}")
            box.label(text="Scene camera" if scene.camera == obj else "Inactive camera")
            if not _pending:
                box.operator(SCENEBRIDGE_OT_camera.bl_idname)
        else:
            box = layout.box()
            data = obj.data
            box.label(text=obj.name, icon=obj.type + "_DATA", translate=False)
            if obj.type == "MESH":
                box.label(text=f"{len(data.vertices):,} vertices · {len(data.polygons):,} faces")
                box.label(text=obj.active_material.name if obj.active_material else "No active material",
                          icon="MATERIAL", translate=False)
                title = "Stage Mesh and Material"
            else:
                box.label(text=f"{data.type.title()} · Energy {data.energy:g}")
                title = "Stage Light Settings"
            if not _pending:
                box.operator(SCENEBRIDGE_OT_appearance.bl_idname, text=title)
        if _pending:
            layout.label(text=f"{len(_pending[1])} proposed edits")
            for edit, (target, op, _, after) in zip(_pending[0]["edits"], _pending[1], strict=True):
                box = layout.box()
                box.label(text=target, translate=False)
                if op in bridge.TRACKS:
                    keys = edit["value"]
                    after = f"{len(keys)} keys, frames {keys[0][0]}–{keys[-1][0]}"
                box.label(text=f"{_labels.get(op, op)} → {after}", translate=False)
            layout.operator(SCENEBRIDGE_OT_apply.bl_idname)
            layout.operator(SCENEBRIDGE_OT_discard.bl_idname)
        elif context.mode == "OBJECT":
            box = layout.box()
            box.label(text="Studio · Offline JSON")
            box.label(text="Reports include scene and object names.")
            box.operator(SCENEBRIDGE_OT_export.bl_idname)
            if _stamp:
                box.label(text="Report " + _stamp[0][:16])
                box.operator(SCENEBRIDGE_OT_review.bl_idname)
        background.draw(layout)
        timing.draw(layout)


classes = (SCENEBRIDGE_OT_export, SCENEBRIDGE_OT_review, SCENEBRIDGE_OT_camera, SCENEBRIDGE_OT_appearance,
           SCENEBRIDGE_OT_discard,
           SCENEBRIDGE_OT_apply, SCENEBRIDGE_PT_panel)


def register():
    for cls in classes:
        bpy.utils.register_class(cls)
    bpy.app.handlers.load_pre.append(reset)
    background.register()
    timing.register()


def unregister():
    background.unregister()
    timing.unregister()
    reset()
    if reset in bpy.app.handlers.load_pre:
        bpy.app.handlers.load_pre.remove(reset)
    for cls in reversed(classes):
        bpy.utils.unregister_class(cls)
