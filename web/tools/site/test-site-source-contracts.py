#!/usr/bin/env python3
"""Unit tests for site-rest-check.py canonical scene discovery and CLI fallback."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('rest', Path(__file__).with_name('site-rest-check.py'))
rest = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rest)


class Sources(unittest.TestCase):
    def test_resting_check_discovers_canonical_content_scenes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'content/scenes').mkdir(parents=True)
            source = root / 'content/scenes/current.amx'
            source.write_text('config { duration: 1s }')
            previous = rest.ROOT
            try:
                rest.ROOT = root
                self.assertEqual(rest.players(), [source])
                source.unlink()
                self.assertEqual(rest.players(), [])
            finally:
                rest.ROOT = previous

    def test_timeline_info_falls_back_to_source_duration_when_cli_unavailable(self):
        with tempfile.TemporaryDirectory() as directory:
            scene = Path(directory) / 'fallback.amx'
            scene.write_text('config { duration: 1500ms }\n#0s\n  a: Rect((10, 10))\n')
            previous_bin = rest.BIN
            try:
                rest.BIN = Path(directory) / 'missing-animatix-bin'
                dur, scenes = rest.timeline_info(scene)
                self.assertAlmostEqual(dur, 1.5)
                self.assertEqual(scenes, [])
            finally:
                rest.BIN = previous_bin


if __name__ == '__main__':
    unittest.main()
