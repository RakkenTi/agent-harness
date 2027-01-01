"""User-confirmed preview jobs. No commands or paths come from proposals."""
import atexit
import json
import math
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
from time import monotonic

import bpy
from bpy.app.handlers import persistent
from . import bridge, preview, timing

_active = _last = None


def source_info(context):
    scene = context.scene
    source = Path(bpy.data.filepath)
    bridge.check(bpy.data.is_saved and not bpy.data.is_dirty and source.suffix.lower() == ".blend",
                 "Save the reviewed scene locally before rendering.")
    if os.name == "nt":
        import ctypes
        bridge.check(not source.drive.startswith("\\") and
                     ctypes.windll.kernel32.GetDriveTypeW(source.anchor) == 3,
                     "Use a local fixed drive.")
    bridge.location(source.with_suffix(".json"))
    bridge.check(source.is_file() and not source.is_symlink() and
                 not getattr(source.lstat(), "st_file_attributes", 0) & 0x400,
                 "Use an ordinary local blend file.")
    preview.validate(scene, 1, 1, 320, 1)
    return source.resolve(strict=True), bridge.name(scene.name), bridge.name(scene.camera.name)


def review(context):
    info = source_info(context)
    return (*info, preview.digest(info[0]))


def launch(work):
    binary = Path(bpy.app.binary_path)
    bridge.check(binary.is_absolute() and binary.is_file(), "Use a standalone Blender installation.")
    env = {k: os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "LANG") if k in os.environ}
    env["PATH"] = os.pathsep.join([str(binary.parent), os.defpath])
    for key in ("HOME", "TMP", "TEMP", "TMPDIR", "USERPROFILE", "APPDATA", "LOCALAPPDATA",
                "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "BLENDER_USER_RESOURCES",
                "BLENDER_USER_CONFIG", "BLENDER_USER_SCRIPTS", "BLENDER_USER_DATAFILES"):
        env[key] = str(work)
    args = [binary, "--background", "--factory-startup", "--disable-autoexec", "--offline-mode",
            "--threads", "1", "--python-exit-code", "1", "--python", Path(preview.__file__).resolve()]
    return subprocess.Popen(args, shell=False, cwd=work, env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))


class Render:
    stopping = None
    discard = False

    def __init__(self, context, reviewed, start, end, edge, samples):
        source, scene, camera, digest = reviewed
        size = preview.validate(context.scene, start, end, edge, samples)
        bridge.check(source_info(context) == reviewed[:3], "Saved scene changed. Review again.")
        self.start, self.total, self.size = start, end - start + 1, size
        self.identity = preview.identity(reviewed, start, end, edge, samples, size)
        self.fingerprints = {}
        self.note = ""
        needed = preview.MAX_SIZE + self.total * (size[0] * size[1] * 4 + 65536)
        bridge.check(shutil.disk_usage(source.parent).free >= needed, "Free more disk space first.")
        self.slot = preview.reserve(self.identity)
        self.scratch = None
        try:
            self.scratch = tempfile.TemporaryDirectory(prefix=".preview-", dir=source.parent)
            self.work = Path(self.scratch.name)
            with (self.work / "scene.blend").open("xb") as copy:
                bridge.check(preview.digest(source, copy) == digest, "Scene changed during staging.")
            job = dict(scene=scene, camera=camera, digest=digest, start=start, end=end,
                       edge=edge, samples=samples, size=size)
            if self.slot is not None:
                job.update(identity=self.identity, reservation=bytes(self.slot.buf).hex())
            (self.work / "job.json").write_text(json.dumps(job), encoding="ascii")
            self.output = Path(tempfile.mkdtemp(prefix="render-", dir=source.parent))
            self.output_id = self.output.lstat()
            self.work_id = self.work.lstat()
            self.job = timing.new_job(scene, "CYCLES")
            self.started = monotonic()
            self.process = launch(self.work)
        except Exception:
            self.release()
            if self.scratch is not None:
                self.scratch.cleanup()
            raise
        timing.record_background(self.job)

    def release(self):
        if self.slot is not None:
            self.slot.close()
            self.slot = None

    def check_output(self):
        bridge.location(self.output / "timing.json")
        bridge.check(os.path.samestat(self.output_id, self.output.lstat()), "Output folder changed.")

    def collect(self):
        bridge.check(os.path.samestat(self.work_id, self.work.lstat()), "Work folder changed.")
        for i in range(self.job["count"], self.total):
            receipt = self.work / f"{i}.done"
            if not receipt.exists():
                break
            info = receipt.lstat()
            bridge.check(stat.S_ISREG(info.st_mode) and info.st_size <= 32, "Invalid frame timing.")
            seconds = float(receipt.read_bytes())
            bridge.check(math.isfinite(seconds) and seconds >= 0, "Invalid frame timing.")
            image = self.work / f"{i}.png"
            fingerprint = preview.png_digest(image, self.size)
            frame = self.start + i
            self.check_output()
            # Same volume, atomic, fails if the destination already exists.
            target = self.output / f"frame-{frame:06d}.png"
            if os.name == "nt":
                image.rename(target)
            else:
                os.link(image, target)
            self.fingerprints[frame] = fingerprint
            timing.update_background(self.job, monotonic() - self.started, "running",
                                     [dict(frame=frame, seconds=seconds)])

    def step(self, cancel=False):
        code = self.process.poll()
        status = self.stopping or "running"
        if not self.stopping:
            if code is None and (cancel or monotonic() - self.started >= preview.TIMEOUT):
                status = "cancelled" if cancel else "interrupted"
                self.note = "Stopped by request." if cancel else "Time limit reached."
            try:
                self.collect()
            except (OSError, ValueError):
                status = "interrupted"
                self.note = "Cannot verify or save frame."
        if code is not None and status == "running":
            if code == 0 and self.job["count"] == self.total:
                status = "complete"
            else:
                status = "interrupted"
                self.note = "Check saved scene and disk space."
        if status != "running" and code is None:
            # Termination can be asynchronous. Keep the original verdict,
            # ownership and staged scene until this exact worker has exited.
            self.stopping = status
            try:
                self.process.kill()
                self.process.wait(timeout=0.1)
            except (subprocess.TimeoutExpired, OSError):
                if self.process.poll() is None:
                    return False
        self.stopping = None
        timing.update_background(self.job, monotonic() - self.started, status, [])
        if status == "running":
            return False
        self.release()
        try:
            self.scratch.cleanup()
        except OSError:
            self.note = "Temporary scene copy remains."
        try:
            self.check_output()
            timing.write_snapshot(self.output / "timing.json", [dict(self.job, frames=list(self.job["frames"]))])
        except (OSError, ValueError):
            self.note = "Export history manually."
        return True

    def recheck(self):
        self.check_output()
        bridge.check(self.job["status"] == "complete" and self.job["count"] == self.total
                     and len(self.fingerprints) == self.total, "Incomplete preview.")
        for frame in range(self.start, self.start + self.total):
            path = self.output / f"frame-{frame:06d}.png"
            bridge.check(preview.unchanged(path, self.fingerprints.get(frame)),
                         "Preview changed. Review again to render a new copy.")
        self.check_output()


def advance(cancel=False):
    global _active, _last
    if _active and _active.step(cancel):
        _last, _active = None if _active.discard else _active, None


def poll():
    discard = _active and _active.discard
    advance()
    if discard:
        return 0.5 if _active else None
    for window in bpy.context.window_manager.windows:
        for area in window.screen.areas:
            if area.type == "VIEW_3D":
                for region in area.regions:
                    if region.type == "UI" and region.width > 1:
                        region.tag_redraw()
    return 0.5 if _active else None


def cancel():
    advance(cancel=True)
    if not _active and bpy.app.timers.is_registered(poll):
        bpy.app.timers.unregister(poll)


@persistent
def stop(*_):
    global _last
    if _active:
        _active.discard = True
    cancel()
    _last = None


class SCENEBRIDGE_OT_render(bpy.types.Operator):
    bl_idname = "scene_bridge.render_preview"
    bl_label = "Review Background Preview"
    start: bpy.props.IntProperty(name="First frame", min=-1048574, max=1048574)
    end: bpy.props.IntProperty(name="Last frame", min=-1048574, max=1048574)
    edge: bpy.props.IntProperty(name="Max edge (px)", min=16, max=preview.MAX_EDGE, default=320)
    samples: bpy.props.IntProperty(name="Max samples", min=1, max=16, default=2)
    reuse: bpy.props.BoolProperty(name="Reuse last matching completed preview after checking frames",
                                  default=True, options={"SKIP_SAVE"})
    approved: bpy.props.BoolProperty(name="I trust and reviewed the saved scene", options={"SKIP_SAVE"})

    @classmethod
    def poll(cls, context):
        return _active is None and not bpy.app.is_job_running("RENDER")

    def invoke(self, context, event):
        try:
            self.reviewed = review(context)
        except (ValueError, OSError) as exc:
            self.report({"WARNING"}, str(exc) if isinstance(exc, ValueError) else "Check scene access.")
            return {"CANCELLED"}
        self.start = self.end = context.scene.frame_current
        self.approved = False
        return context.window_manager.invoke_props_dialog(self, width=580)

    def draw(self, context):
        source, scene, camera, digest = self.reviewed
        layout = self.layout
        layout.label(text=f"{source.name}  /  {scene}  /  {camera}")
        layout.label(text=f"SHA-256 {digest[:16]} · PNGs beside this file")
        layout.label(text="Cycles · 1 CPU thread · 120 frames max · 15 minute limit")
        layout.label(text="Compositor and sequencer disabled. Save edits before review.")
        row = layout.row()
        row.prop(self, "start")
        row.prop(self, "end")
        row = layout.row()
        row.prop(self, "edge")
        row.prop(self, "samples")
        if _last and _last.job["status"] == "complete":
            layout.prop(self, "reuse")
            layout.label(text="Different settings start a new preview. Uncheck to force a new copy.")
        layout.prop(self, "approved")

    def execute(self, context):
        global _active
        if not self.approved or not getattr(self, "reviewed", None) or not self.poll(context):
            return {"CANCELLED"}
        if self.reuse and _last and _last.job["status"] == "complete":
            try:
                size = preview.validate(context.scene, self.start, self.end, self.edge, self.samples)
                key = preview.identity(self.reviewed, self.start, self.end, self.edge, self.samples, size)
                if key == _last.identity:
                    _last.recheck()
                    bridge.check(review(context) == self.reviewed, "Saved scene changed. Review again.")
                    _last.note = "Reused verified preview. No new render."
                    self.report({"INFO"}, f"Reused {_last.output.name}")
                    return {"FINISHED"}
            except (ValueError, OSError):
                self.report({"WARNING"}, "Saved scene or preview changed. Review again or request a new copy.")
                return {"CANCELLED"}
        try:
            # A failed timer registration must never leave a child unsupervised.
            bpy.app.timers.register(poll, first_interval=0.25, persistent=True)
            _active = Render(context, self.reviewed, self.start, self.end, self.edge, self.samples)
        except Exception as exc:
            cancel()
            self.report({"WARNING"}, str(exc) if isinstance(exc, ValueError) else "Cannot start local preview.")
            return {"CANCELLED"}
        return {"FINISHED"}


class SCENEBRIDGE_OT_cancel_render(bpy.types.Operator):
    bl_idname = "scene_bridge.cancel_preview"
    bl_label = "Stop Background Preview"

    def execute(self, context):
        if _active:
            cancel()
        return {"FINISHED"}


def draw(layout):
    box = layout.box()
    if not _active:
        box.operator(SCENEBRIDGE_OT_render.bl_idname)
    item = _active or _last
    if item:
        box.label(text=item.output.name)
        box.label(text=f"{item.job['scene']} · frames {item.start}–{item.start + item.total - 1} · {item.size[0]}×{item.size[1]}")
        box.label(text=f'{item.job["count"]}/{item.total} frames · {item.job["status"]}')
        if item.note:
            box.label(text=item.note)
    if _active:
        if item.slot is not None:
            box.label(text=f"Owns preview {item.identity[:12]}")
        if item.stopping:
            box.label(text="Waiting for renderer to exit.")
        else:
            box.operator(SCENEBRIDGE_OT_cancel_render.bl_idname)


def register():
    bpy.utils.register_class(SCENEBRIDGE_OT_render)
    bpy.utils.register_class(SCENEBRIDGE_OT_cancel_render)
    bpy.app.handlers.load_pre.append(stop)
    atexit.register(advance, True)


def unregister():
    stop()
    atexit.unregister(advance)
    bpy.app.handlers.load_pre.remove(stop)
    bpy.utils.unregister_class(SCENEBRIDGE_OT_cancel_render)
    bpy.utils.unregister_class(SCENEBRIDGE_OT_render)
