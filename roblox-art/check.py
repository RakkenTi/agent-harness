"""Offline integration check. Run with Python 3.11+ and one local Blender executable."""
import hashlib
import json
import math
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import zipfile

HERE = Path(__file__).resolve().parent


def fixture():
    import bpy
    assert bpy.app.background and not bpy.data.filepath and not bpy.app.online_access
    assert (Path.cwd() / "fixture").read_text() == "disposable"
    bpy.ops.wm.read_factory_settings(use_empty=True)
    module = runpy.run_path(str(HERE / "prepare.py"))
    module["register"]()
    module["register"]()
    review, export = module["review"], module["export_bundle"]
    context = bpy.context

    # A tapered square signal marker, modeled from scratch in metres.
    points = [(x * s, y * s, z) for z, s in [(0, 0.4), (2, 0.17)]
              for x, y in [(-1, -1), (1, -1), (1, 1), (-1, 1)]]
    faces = [(0, 3, 2, 1), (4, 5, 6, 7)]
    faces += [(i, (i+1) % 4, (i+1) % 4+4, i+4) for i in range(4)]
    mesh = bpy.data.meshes.new("Signal")
    mesh.from_pydata(points, [], faces)
    mesh.update()
    before = [tuple(vertex.co) for vertex in mesh.vertices]
    obj = bpy.data.objects.new("Signal", mesh)
    context.collection.objects.link(obj)
    obj.select_set(True)
    context.view_layer.objects.active = obj
    context.view_layer.update()
    assert bpy.ops.agent_harness.check_roblox() == {"FINISHED"}

    def refused(budget=20000):
        try:
            review(context, 4, budget)
        except ValueError:
            return
        raise AssertionError("An invalid selection passed")

    refused(10)
    obj.scale.x = 2
    context.view_layer.update()
    refused()
    obj.scale.x = 1
    context.view_layer.update()
    dest = Path.cwd() / "signal.zip"
    model = export(context, dest, 4, 12)
    assert model["triangles"] == [12] and model["bones"] == 0
    assert math.isclose(model["scale"], 0.56)
    original = dest.read_bytes()
    try:
        export(context, dest, 4, 12)
        raise AssertionError("Overwrote previous export")
    except ValueError:
        assert dest.read_bytes() == original

    context.scene.unit_settings.system = "METRIC"
    context.scene.unit_settings.scale_length = 0.01
    metric = export(context, Path.cwd() / "metric.zip", 4, 12)
    assert math.isclose(metric["scale"], 56, rel_tol=1e-5)
    context.scene.unit_settings.scale_length = 1

    armature = bpy.data.armatures.new("Mast")
    rig = bpy.data.objects.new("Mast", armature)
    context.collection.objects.link(rig)
    rig.select_set(True)
    context.view_layer.objects.active = rig
    bpy.ops.object.mode_set(mode="EDIT")
    parent = armature.edit_bones.new("Root")
    parent.head, parent.tail = (0, 0, 0), (0, 0, 0.2)
    bone = armature.edit_bones.new("Signal")
    bone.head, bone.tail, bone.parent = (0, 0, 0.2), (0, 0, 2), parent
    bpy.ops.object.mode_set(mode="OBJECT")
    obj.parent = rig
    obj.modifiers.new("Bind", "ARMATURE").object = rig
    context.view_layer.update()
    refused()
    root = obj.vertex_groups.new(name="Root")
    root.add(list(range(8)), 1, "REPLACE")
    refused()
    obj.vertex_groups.remove(root)
    obj.vertex_groups.new(name="Signal").add(list(range(8)), 1, "REPLACE")
    rigged = export(context, Path.cwd() / "rigged.zip", 4, 12)
    assert rigged["bones"] == 2
    assert [tuple(v.co) for v in mesh.vertices] == before
    assert {o.name for o in context.selected_objects} == {obj.name, rig.name}
    for name, expected in [("signal", model), ("metric", metric), ("rigged", rigged)]:
        with zipfile.ZipFile(name + ".zip") as archive:
            assert set(archive.namelist()) == {"asset.fbx", "review.obj", "asset-review.json"}
            assert json.loads(archive.read("asset-review.json")) == expected
            for member, digest in expected["sha256"].items():
                assert hashlib.sha256(archive.read(member)).hexdigest() == digest
            fbx = Path.cwd() / (name + ".fbx")
            fbx.write_bytes(archive.read("asset.fbx"))
        bpy.ops.wm.read_factory_settings(use_empty=True)
        assert bpy.ops.import_scene.fbx(filepath=str(fbx)) == {"FINISHED"}
        bpy.context.view_layer.update()
        restored = [o for o in bpy.context.scene.objects if o.type == "MESH"]
        assert len(restored) == 1
        longest = max(restored[0].dimensions)
        assert math.isclose(longest, 4 * 0.28, abs_tol=0.001), (name, longest)
        assert sum(len(a.bones) for a in bpy.data.armatures) == expected["bones"]
        if name == "rigged":
            assert restored[0].find_armature() is not None
            assert all(len(vertex.groups) == 1 for vertex in restored[0].data.vertices)
    print("PASS rigid and skinned FBX, scale, selection, refusal cases and ZIP digests")


def run(executable):
    blender = Path(executable).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="roblox-art-check-") as tmp:
        root = Path(tmp)
        (root / "fixture").write_text("disposable")
        for script in ("prepare.py", "check.py"):
            shutil.copyfile(HERE / script, root / script)
        env = {k: os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "COMSPEC", "LANG", "PATH",
               "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "PROCESSOR_ARCHITECTURE",
               "NUMBER_OF_PROCESSORS", "PATHEXT") if k in os.environ}
        env.update({k: tmp for k in ("HOME", "TMP", "TEMP", "TMPDIR", "USERPROFILE", "APPDATA",
                    "LOCALAPPDATA", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME",
                    "BLENDER_USER_RESOURCES", "BLENDER_USER_CONFIG", "BLENDER_USER_SCRIPTS",
                    "BLENDER_USER_DATAFILES", "BLENDER_USER_CACHE", "BLENDER_USER_EXTENSIONS")})
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        probe = subprocess.run([str(blender), "--background", "--factory-startup", "--disable-autoexec",
                        "--offline-mode", "--threads", "1", "--python-exit-code", "19",
                        "--python", str(root / "check.py"), "--", "disposable-fixture"],
                       cwd=root, env=env, timeout=90, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        output = probe.stdout.decode("utf8", "replace")
        for path in (str(root), str(root).replace("\\", "\\\\")):
            output = output.replace(path, "[fixture]")
        print(output, flush=True)
        if probe.returncode:
            raise SystemExit(probe.returncode)
        parser = HERE.parent / "companions" / "studio" / "mesh.js"
        for file in ("signal.zip", "metric.zip", "rigged.zip"):
            with zipfile.ZipFile(root / file) as archive:
                source = archive.read("review.obj")
            subprocess.run(["node", "-e",
                "require(process.argv[1]);const mesh=globalThis.meshPreview.parse("
                "require('node:fs').readFileSync(0,'utf8'));"
                "if(mesh.triangles!==12)throw Error('Studio rejected mesh')", str(parser)],
                input=source, check=True, cwd=root, env=env, timeout=20)
        print("PASS all review previews open in the bundled Studio parser")


if __name__ == "__main__":
    if sys.argv[-2:] == ["--", "disposable-fixture"]:
        fixture()
    elif len(sys.argv) == 2:
        run(sys.argv[1])
    else:
        raise SystemExit("Usage: python -I -B check.py <absolute path to Blender>")
