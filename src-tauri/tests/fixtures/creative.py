"""Runtime checks for the entirely synthetic mixed-worker acceptance project."""
import math
import struct
import unittest
import wave
from collections import Counter
from pathlib import Path
from xml.etree import ElementTree as xml


class Delivery(unittest.TestCase):
    def test_closed_crystal(self):
        positions = []
        edges = Counter()
        faces = []
        for raw in Path("crystal.obj").read_text(encoding="utf8").splitlines():
            fields = raw.partition("#")[0].split()
            if not fields:
                continue
            if fields[0] == "v":
                point = tuple(map(float, fields[1:4]))
                self.assertEqual(len(point), 3)
                self.assertTrue(all(math.isfinite(x) for x in point))
                positions.append(point)
            elif fields[0] == "f":
                face = [int(item.split("/")[0]) for item in fields[1:]]
                face = [v - 1 if v > 0 else len(positions) + v for v in face]
                self.assertEqual(len(face), 3)
                self.assertEqual(len(set(face)), 3)
                faces.append(face)
                edges.update(zip(face, face[1:] + face[:1]))
        self.assertGreaterEqual(len(positions), 4)
        self.assertGreaterEqual(len(faces), 4)
        self.assertEqual(set(range(len(positions))), {v for f in faces for v in f})
        self.assertTrue(all(n == 1 and edges[b, a] == 1 for (a, b), n in edges.items()))
        self.assertEqual(len(positions) - len(edges) // 2 + len(faces), 2)

    def test_art(self):
        comet = xml.parse("comet.svg").getroot()
        self.assertTrue(comet.tag.endswith("svg"))
        for dimension in ("height", "width"):
            self.assertEqual(float(comet.attrib[dimension].removesuffix("px")), 64)
        tags = {v.tag.split("}")[-1] for v in comet.iter()}
        self.assertIn("path", tags)
        self.assertTrue({"linearGradient", "radialGradient"}.intersection(tags))
        self.assertFalse(tags.intersection({"script", "text", "image"}))
        original = '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" rx="4" fill="#117788"/></svg>'
        self.assertEqual(Path("approved.svg").read_text().strip(), original.replace("#117788", "#127788"))

    def test_tap(self):
        with wave.open("tap.wav") as wav:
            self.assertEqual((wav.getnchannels(), wav.getsampwidth(), wav.getframerate(), wav.getnframes()), (1, 2, 22050, 1764))
            samples = struct.unpack("<1764h", wav.readframes(1764))
        self.assertTrue(128 < max(map(abs, samples)) < 32767)
        self.assertGreater(sum(map(abs, samples[:441])), sum(map(abs, samples[-441:])))

    def test_helper(self):
        from helper import clamp01
        self.assertEqual([clamp01(x) for x in [-2, 0, 0.5, 1, 4]], [0, 0, 0.5, 1, 1])
