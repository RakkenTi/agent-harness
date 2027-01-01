"""Render a verified local copy in a fresh offline Blender process."""
import hashlib
import json
import os
from contextlib import closing, nullcontext
import stat
import struct
import tempfile
import zlib
from pathlib import Path
from time import monotonic

import bpy

MAX_SIZE = 128 * 1024 * 1024
MAX_FRAMES = 120
MAX_EDGE = 1024
TIMEOUT = 900


def identity(reviewed, start, end, edge, samples, size):
    # Only packed, standalone scenes can pass validate(). A new script or
    # Blender build changes the recipe even when the scene stays identical.
    source, scene, camera, sha = reviewed
    recipe = [str(source), sha, scene, camera, start, end, edge, samples, size,
              "CYCLES", "CPU", "PNG-RGB8", bpy.app.version, str(bpy.app.build_hash),
              digest(Path(__file__))]
    return hashlib.sha256(json.dumps(recipe, separators=(",", ":")).encode()).hexdigest()


def _name(key):
    if not isinstance(key, str) or len(key) != 64 or any(c not in "0123456789abcdef" for c in key):
        raise ValueError("Invalid preview identity.")
    return "Local\\SceneBridgePreview-" + key


def reserve(key):
    """Atomic, session-local reservation. The kernel drops it at last close."""
    if os.name != "nt":
        return None
    from multiprocessing.shared_memory import SharedMemory
    try:
        slot = SharedMemory(name=_name(key), create=True, size=16)
    except FileExistsError:
        raise ValueError(f"Preview {key[:12]} is reserved. Check Scene Bridge in other Blender windows.") from None
    try:
        slot.buf[:] = os.urandom(16)
        return slot
    except Exception:
        slot.close()
        raise


def join(job):
    # Acquire before opening the scene. A late child cannot join a different
    # owner's replacement reservation even if its scene and settings match.
    if os.name != "nt":
        return nullcontext()
    import mmap
    slot = mmap.mmap(-1, 16, tagname=_name(job["identity"]), access=mmap.ACCESS_READ)
    token = slot[:]
    if not any(token) or token.hex() != job.get("reservation"):
        slot.close()
        raise ValueError("Preview reservation changed.")
    return closing(slot)


def _png_bytes(image):
    info = image.lstat()
    if (not stat.S_ISREG(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400
            or info.st_nlink != 1 or not 45 <= info.st_size <= 5 * 1024 * 1024):
        raise ValueError("Invalid preview file.")
    with image.open("rb") as stream:
        if not os.path.samestat(info, os.fstat(stream.fileno())):
            raise ValueError("Preview changed while opening.")
        data = stream.read(info.st_size + 1)
    if (len(data) != info.st_size or not data.startswith(b"\x89PNG\r\n\x1a\n")
            or not os.path.samestat(info, image.lstat())):
        raise ValueError("Incomplete preview.")
    return data


def unchanged(image, verified):
    # A byte match with the already decoded frame avoids another potentially
    # expensive inflate for every frame while the dialog is open.
    return hashlib.sha256(_png_bytes(image)).hexdigest() == verified


def png_digest(image, size):
    """Bounded validation for the 8-bit non-interlaced RGB previews we request."""
    data = _png_bytes(image)
    width, height = size
    if not (4 <= width <= MAX_EDGE and 4 <= height <= MAX_EDGE):
        raise ValueError("Invalid preview size.")
    scan = 3 * width + 1
    offset = 8
    body = bytearray()
    for _ in range(4096):
        if len(data) - offset < 12:
            break
        length, kind = struct.unpack_from(">I4s", data, offset)
        stop = offset + length + 8
        if (stop + 4 > len(data) or zlib.crc32(data[offset + 4:stop]) !=
                struct.unpack_from(">I", data, stop)[0]):
            raise ValueError("Damaged preview chunk.")
        part = data[offset + 8:stop]
        if offset == 8:
            if kind != b"IHDR" or part != struct.pack(">II5B", width, height, 8, 2, 0, 0, 0):
                raise ValueError("Preview settings changed.")
        elif kind == b"IDAT":
            body.extend(part)
        elif kind == b"IEND":
            if length or stop + 4 != len(data):
                break
            try:
                decoder = zlib.decompressobj()
                raw = decoder.decompress(body, scan * height + 1)
            except zlib.error as exc:
                raise ValueError("Cannot decode preview.") from exc
            if (decoder.eof and not decoder.unused_data and len(raw) == scan * height
                    and all(v <= 4 for v in raw[::scan])):
                return hashlib.sha256(data).hexdigest()
            break
        elif kind[0] < 97 and kind != b"PLTE":
            break
        offset = stop + 4
    raise ValueError("Invalid preview image data.")


def digest(source, copy=None):
    size = 0
    sha = hashlib.sha256()
    with source.open("rb") as src:
        while chunk := src.read(1024 * 1024):
            size += len(chunk)
            if size > MAX_SIZE:
                raise ValueError("Save a scene smaller than 128 MiB.")
            sha.update(chunk)
            if copy is not None:
                copy.write(chunk)
    return sha.hexdigest()


def validate(scene, start, end, edge, samples):
    if not (1 <= end - start + 1 <= MAX_FRAMES and
            -1048574 <= start <= end <= 1048574 and
            16 <= edge <= MAX_EDGE and 1 <= samples <= 16):
        raise ValueError("Choose 1–120 frames, a 16–1024 px edge and 1–16 samples.")
    if not scene.camera or scene.animation_data or scene.library:
        raise ValueError("Use a local scene with a camera and unanimated scene settings.")
    if (bpy.data.libraries or bpy.data.texts or bpy.utils.blend_paths(absolute=True, packed=False, local=True)
            or bpy.data.volumes or bpy.data.cache_files or bpy.data.movieclips or bpy.data.sounds):
        raise ValueError("Use a standalone scene with packed textures and no scripts or caches.")
    if len(scene.objects) > 2048 or sum(len(mesh.polygons) for mesh in bpy.data.meshes) > 1000000:
        raise ValueError("Use at most 2,048 objects and 1 million source faces.")
    x, y = scene.render.resolution_x, scene.render.resolution_y
    scale = min(1, edge / max(x, y))
    return [max(4, round(axis * scale)) for axis in (x, y)]


def render():
    deadline = monotonic() + TIMEOUT
    if not bpy.app.background or bpy.app.online_access:
        raise RuntimeError("Expected an offline background process")
    work = Path.cwd()
    job = json.loads((work / "job.json").read_bytes())
    with join(job):
        _render(work, job, deadline)


def save_frame(work, index, image, scene):
    # Blender interprets # and {...} in render.filepath. Keep the selected
    # directory out of that template and use the image API's literal path.
    # Publish only the expected regular file, atomically, without replacement.
    target = work / f"{index}.png"
    if os.path.lexists(target):
        raise FileExistsError("Preview frame already exists.")
    with tempfile.TemporaryDirectory(prefix="frame-", dir=work) as folder:
        staged = Path(folder) / "image.png"
        image.save_render(str(staged), scene=scene)
        info = staged.lstat()
        if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1
                or getattr(info, "st_file_attributes", 0) & 0x400
                or not 45 <= info.st_size <= 5 * 1024 * 1024):
            raise ValueError("Invalid staged preview.")
        if os.name == "nt":
            staged.rename(target)
        else:
            os.link(staged, target)


def _render(work, job, deadline):
    source = work / "scene.blend"
    if digest(source) != job["digest"]:
        raise ValueError("Scene copy changed")
    if "FINISHED" not in bpy.ops.wm.open_mainfile(filepath=str(source), load_ui=False, use_scripts=False):
        raise ValueError("Cannot open scene copy")
    scene = bpy.data.scenes[job["scene"]]
    start, end, samples = job["start"], job["end"], job["samples"]
    size = validate(scene, start, end, job["edge"], samples)
    if size != job["size"] or scene.camera.name != job["camera"]:
        raise ValueError("Saved scene differs from review")
    settings = scene.render
    settings.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = samples
    scene.cycles.max_bounces = 2
    scene.cycles.use_denoising = False
    scene.cycles.time_limit = 0
    for layer in scene.view_layers:
        layer.samples = 0
    settings.threads_mode = "FIXED"
    settings.threads = 1
    settings.resolution_x, settings.resolution_y = size
    settings.resolution_percentage = 100
    settings.use_compositing = settings.use_sequencer = False
    settings.use_border = settings.use_multiview = settings.use_stamp = False
    settings.image_settings.file_format = "PNG"
    settings.image_settings.color_mode = "RGB"
    settings.image_settings.color_depth = "8"
    settings.filepath = "//preview.png"
    for i, frame in enumerate(range(start, end + 1)):
        before = monotonic()
        if before >= deadline:
            raise TimeoutError("Preview expired")
        scene.cycles.time_limit = deadline - before
        scene.frame_set(frame)
        if "FINISHED" not in bpy.ops.render.render(scene=scene.name, write_still=False):
            raise RuntimeError("Render failed")
        save_frame(work, i, bpy.data.images["Render Result"], scene)
        if monotonic() >= deadline:
            raise TimeoutError("Frame exceeded preview time limit")
        # Publish the receipt only after the PNG is closed.
        receipt = work / "next.tmp"
        receipt.write_text(str(round(monotonic() - before, 4)), encoding="ascii")
        receipt.rename(work / f"{i}.done")


if __name__ == "__main__":
    render()
