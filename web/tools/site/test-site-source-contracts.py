#!/usr/bin/env python3
"""Source selection and development assets survive the old HTML retirement."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
spec = importlib.util.spec_from_file_location('rest', Path(__file__).with_name('site-rest-check.py'))
rest = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rest)


class Sources(unittest.TestCase):
    def test_resting_check_uses_canonical_sources_not_legacy_html(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'content/scenes').mkdir(parents=True)
            source = root / 'content/scenes/current.amx'
            source.write_text('config { duration: 1 }')
            (root / 'legacy.amx').write_text('')
            (root / 'index.html').write_text('<amx-player src="legacy.amx">')
            previous = rest.ROOT
            try:
                rest.ROOT = root
                self.assertEqual(rest.players(), [source])
                source.unlink()
                self.assertEqual(rest.players(), [])
            finally:
                rest.ROOT = previous

    def test_beats_resolves_absolute_relative_and_relative_end_cues(self):
        with tempfile.TemporaryDirectory() as directory:
            scene = Path(directory) / 'relative.amx'
            scene.write_text(
                '\n'.join([
                    'config { canvas: (640, 360), tail: 1s }',
                    '#0s',
                    '  a: Rect((20, 20)), at: (100, 100)',
                    '  a.at = (200, 100) [0.7s]',
                    '#+500ms',
                    '  a.opacity = 0.5 [0.5s]',
                    '#>0.2s [0.4s]',
                    '  a.scale = 1.5',
                    '#>',
                    '  a.scale = 1.0 [0.3s, delay: 0.1s]',
                    '#>-0.2s',
                    '  a.opacity = 1 [0.2s]',
                ])
            )
            # #0s -> 0.0 (ends 0.7), #+500ms -> 0.5 (ends 1.0), #>0.2s [0.4s] -> 1.2 (ends 1.6),
            # #> -> 1.6 (ends 2.0 via 0.3s + 0.1s delay), #>-0.2s -> 1.8.
            self.assertEqual(rest.beats(scene), [0.0, 0.5, 1.2, 1.6, 1.8])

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
