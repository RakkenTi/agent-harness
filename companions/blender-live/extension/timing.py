"""Keep only real Blender job and frame notifications for this file session."""
from collections import deque
from datetime import datetime, timezone
import json
from time import monotonic
import bpy
from bpy.app.handlers import persistent
from bpy_extras.io_utils import ExportHelper
from . import bridge

# Render handlers can run on another thread. Never change scene or UI data
# here. Each appended event is immutable. The UI reads a bounded snapshot.
from threading import Lock
_history = deque(maxlen=16)
_lock = Lock()
_foreground = None
_start = None
_frame_start = None


@persistent
def clear(*_):
    global _foreground, _start, _frame_start
    with _lock:
        _history.clear()
        _foreground = _start = _frame_start = None


def new_job(name, engine):
    return {"scene": name, "started": datetime.now(timezone.utc).isoformat(),
            "engine": engine, "status": "running", "elapsed": 0.0,
            "count": 0, "frames": deque(maxlen=512)}


def record_background(job):
    with _lock:
        _history.append(job)


def update_background(job, elapsed, status, frames):
    with _lock:
        job["frames"].extend(frames)
        job.update(elapsed=round(elapsed, 4), status=status, count=job["count"] + len(frames))


@persistent
def begin(scene, *_):
    global _foreground, _start, _frame_start
    at = monotonic()
    job = new_job(scene.name, scene.render.engine)
    with _lock:
        if _foreground is not None:
            _foreground["status"] = "interrupted"
        _foreground = job
        _history.append(job)
        _start = at
        _frame_start = None


@persistent
def pre(scene, *_):
    global _frame_start
    with _lock:
        if _start is not None:
            _frame_start = (scene.frame_current, monotonic())


@persistent
def post(scene, *_):
    global _frame_start
    with _lock:
        if _start is None or _frame_start is None:
            return
        frame, start = _frame_start
        _frame_start = None
        now = monotonic()
        job = _foreground
        job["count"] += 1
        job["frames"].append({"frame": frame, "seconds": round(now - start, 4)})
        job["elapsed"] = round(now - _start, 4)


def finish(status):
    global _foreground, _start, _frame_start
    with _lock:
        if _start is not None:
            _foreground.update(status=status, elapsed=round(monotonic()-_start, 4))
        _foreground = _start = _frame_start = None


@persistent
def complete(*_):
    finish("complete")


@persistent
def cancel(*_):
    finish("cancelled")


def snapshot():
    with _lock:
        return [dict(job, frames=list(job["frames"])) for job in reversed(_history)]


def write_snapshot(path, jobs):
    raw = json.dumps({"format": "agent-renders/1", "jobs": jobs}, allow_nan=False).encode()
    with path.open("xb") as out:
        out.write(raw)


def draw(layout):
    jobs = snapshot()
    if not jobs:
        return
    box = layout.box()
    box.label(text="Render history")
    for job in jobs[:3]:
        box.label(text=job["scene"] + " · " + job["status"])
        box.label(text=f'{job["count"]} finished frames · {job["elapsed"]:.2f} s')
        if job["frames"]:
            f = job["frames"][-1]
            box.label(text=f'Last frame {f["frame"]} · {f["seconds"]:.2f} s')
    box.operator(SCENEBRIDGE_OT_timing.bl_idname)


class SCENEBRIDGE_OT_timing(bpy.types.Operator, ExportHelper):
    bl_idname = "scene_bridge.export_timing"
    bl_label = "Export Render History"
    filename_ext = ".json"
    filter_glob: bpy.props.StringProperty(default="*.json", options={"HIDDEN"})
    check_existing: bpy.props.BoolProperty(default=False, options={"HIDDEN"})

    def execute(self, context):
        jobs = snapshot()
        if not jobs:
            self.report({"WARNING"}, "No render notifications in this file session.")
            return {"CANCELLED"}
        try:
            write_snapshot(bridge.location(self.filepath), jobs)
        except (OSError, ValueError):
            self.report({"WARNING"}, "Choose a new local JSON file.")
            return {"CANCELLED"}
        self.report({"INFO"}, "Saved render history.")
        return {"FINISHED"}


hooks = (("load_pre", clear), ("render_init", begin), ("render_pre", pre),
         ("render_post", post), ("render_cancel", cancel), ("render_complete", complete))


def register():
    bpy.utils.register_class(SCENEBRIDGE_OT_timing)
    for name, callback in hooks:
        getattr(bpy.app.handlers, name).append(callback)


def unregister():
    for name, callback in hooks:
        handlers = getattr(bpy.app.handlers, name)
        if callback in handlers:
            handlers.remove(callback)
    clear()
    bpy.utils.unregister_class(SCENEBRIDGE_OT_timing)
