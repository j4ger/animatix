#!/usr/bin/env python3
"""Inventory compatibility and diagnostic-runner contracts (no real renderer)."""
from contextlib import contextmanager
import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from audit_corpus import ROOT, inventory, scene_files

spec = importlib.util.spec_from_file_location('canonical', Path(__file__).with_name('audit-canonical.py'))
canonical = importlib.util.module_from_spec(spec)
spec.loader.exec_module(canonical)


CLEAN_REPORT = {'schema_version': 4, 'kind': 'audit',
                'summary': {'errors': 0, 'warnings': 0},
                'budget': {'exceeded': [], 'updated': False}}


@contextmanager
def collection_fixture():
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        binary = root / 'fake'
        binary.write_text('fake')
        with (patch.object(canonical, 'inventory', return_value=inventory()[:1]),
              patch.object(canonical.subprocess, 'check_output', return_value='test-sha\n'),
              patch.object(canonical.subprocess, 'run') as run):
            yield root, binary, run


class CorpusTests(unittest.TestCase):
    def test_public_entries_ignore_modules_and_retired_sources(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for name in ('web/content/scenes/live.amx', 'web/content/scenes/lib/module.amx',
                         'examples/old.amx', 'web/demos/old.amx'):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
            self.assertEqual(scene_files(root), [root / 'web/content/scenes/live.amx'])

    def test_missing_and_empty_fail_closed(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(ValueError): inventory(Path(d))
            (Path(d) / 'web/content/scenes').mkdir(parents=True)
            with self.assertRaises(ValueError): inventory(Path(d))

    def test_newline_paths_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            folder = root / 'web/content/scenes'
            folder.mkdir(parents=True)
            (folder / 'bad\nname.amx').touch()
            with self.assertRaisesRegex(ValueError, 'newline'):
                inventory(root)

    def test_timeout_preserves_partial_output(self):
        with collection_fixture() as (root, binary, run):
            output = root / 'run'
            run.side_effect = subprocess.TimeoutExpired(['fake'], 180, output=b'{partial', stderr=b'stuck')
            self.assertEqual(canonical.collect(binary, output), 1)
            self.assertEqual(next(output.glob('*.stderr.txt')).read_bytes(), b'stuck')
            self.assertEqual((output / '00-compose.json').read_bytes(), b'{partial')

    def test_zero_exit_is_not_zero_debt(self):
        mutations = [
            ('warning', {'summary': {'errors': 0, 'warnings': 1}}),
            ('missing-warning', {'summary': {'errors': 0}}),
            ('boolean-warning', {'summary': {'errors': 0, 'warnings': False}}),
            ('negative-warning', {'summary': {'errors': 0, 'warnings': -1}}),
            ('exceeded', {'budget': {'exceeded': [{'code': 'test'}], 'updated': False}}),
            ('missing-budget', {'budget': None}),
            ('missing-exceeded', {'budget': {'updated': False}}),
            ('updated', {'budget': {'exceeded': [], 'updated': True}}),
            ('missing-updated', {'budget': {'exceeded': []}}),
            ('clean', {}),
        ]
        with collection_fixture() as (root, binary, run):
            for name, mutation in mutations:
                with self.subTest(name=name):
                    run.return_value = subprocess.CompletedProcess([], 0, json.dumps(CLEAN_REPORT | mutation), '')
                    self.assertEqual(canonical.collect(binary, root / name), 0 if name == 'clean' else 1)

    def test_changed_source_or_binary_fails(self):
        for hashes in [('bin', 'src', 'changed', 'bin'), ('bin', 'src', 'src', 'changed')]:
            with self.subTest(hashes=hashes), collection_fixture() as (root, binary, run):
                run.return_value = subprocess.CompletedProcess([], 0, json.dumps(CLEAN_REPORT), '')
                with patch.object(canonical, 'sha256', side_effect=hashes):
                    self.assertEqual(canonical.collect(binary, root / 'run'), 1)

    def test_safe_progress_survives_interrupted_collection(self):
        with collection_fixture() as (root, binary, run):
            summary = root / 'summary.json'
            run.side_effect = KeyboardInterrupt
            with self.assertRaises(KeyboardInterrupt):
                canonical.collect(binary, root / 'raw', summary)
            data = json.loads(summary.read_text())
            self.assertFalse(data['complete'])
            self.assertEqual(data['expected'], 1)
            self.assertEqual(data['completed'], 0)
            self.assertEqual(set(data), {'schema_version', 'complete', 'expected',
                'completed', 'passed', 'binary_sha256', 'binary_unchanged'})
            self.assertNotIn(str(binary), summary.read_text())

    def test_missing_stdout_cannot_pass_and_summary_has_no_raw_diagnostics(self):
        with collection_fixture() as (root, binary, run):
            summary = root / 'summary.json'
            run.return_value = subprocess.CompletedProcess([], 0, '', 'secret diagnostic')
            self.assertEqual(canonical.collect(binary, root / 'raw', summary), 1)
            data = json.loads(summary.read_text())
            self.assertTrue(data['complete'])
            self.assertEqual(data['passed'], 0)
            self.assertNotIn('secret', summary.read_text())

    def test_ci_upload_is_only_public_summary(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        start = workflow.index('      - name: Upload canonical audit counters')
        end = workflow.index('      - name:', start + 10)
        block = workflow[start:end]
        self.assertIn('path: target/ci/canonical-audit/*/summary.json', block)
        self.assertNotIn('/raw', block)
        self.assertIn("if: always()", block)

    def test_collection_keeps_failure_and_never_updates_budget(self):
        payloads = ['{', '[]', json.dumps({'schema_version': 4, 'kind': 'audit', 'summary': {'errors': 1}})]
        with collection_fixture() as (root, binary, run):
            for index, payload in enumerate(payloads):
                with self.subTest(payload=payload):
                    output = root / f'run-{index}'
                    run.return_value = subprocess.CompletedProcess([], 1, payload, 'real diagnostic')
                    self.assertEqual(canonical.collect(binary, output), 1)
                    data = json.loads((output / 'manifest.json').read_text())
                    self.assertNotIn('--update-budget', data['records'][0]['command'])
                    self.assertEqual(json.loads((output / 'zero-budget.json').read_text())['files'], {})
                    self.assertEqual(next(output.glob('*.stderr.txt')).read_text(), 'real diagnostic')
                    with self.assertRaises(FileExistsError):
                        canonical.collect(binary, output)


if __name__ == '__main__': unittest.main()
