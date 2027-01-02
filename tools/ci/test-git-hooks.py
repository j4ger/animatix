#!/usr/bin/env python3
"""Regression tests for tools/git-hooks/ layout, staged-blob isolation, and pr-job-filter routing."""
import importlib.util
import os
from pathlib import Path
import stat
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class GitHooksTests(unittest.TestCase):
    def test_retired_root_githooks_dir_is_absent_and_tools_git_hooks_are_executable(self):
        self.assertFalse((ROOT / '.githooks').exists(), '.githooks root directory must stay removed')
        for name in ('pre-commit', 'pre-push'):
            hook = ROOT / 'tools/git-hooks' / name
            self.assertTrue(hook.is_file(), f'missing {hook}')
            self.assertTrue(os.access(hook, os.X_OK), f'{hook} must be executable')

    def test_pr_job_filter_treats_tools_git_hooks_as_docs_only(self):
        spec = importlib.util.spec_from_file_location('filter_mod', ROOT / 'tools/ci/pr-job-filter.py')
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        self.assertIn('tools/git-hooks/', mod.DOCS_ONLY_PREFIXES)
        self.assertNotIn('.githooks/', mod.DOCS_ONLY_PREFIXES)

    def test_pre_commit_checks_staged_rust_blob_not_unstaged_working_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            fake_bin = base / 'bin'
            fake_bin.mkdir()
            fake_rustfmt = fake_bin / 'rustfmt'
            fake_rustfmt.write_text(
                '#!/usr/bin/env python3\n'
                'import sys\n'
                'if "--version" in sys.argv:\n'
                '    print("rustfmt 1.8.0-fake")\n'
                '    sys.exit(0)\n'
                'data = sys.stdin.read()\n'
                'sys.exit(1 if "UNFORMATTED" in data else 0)\n'
            )
            os.chmod(fake_rustfmt, os.stat(fake_rustfmt).st_mode | stat.S_IXUSR)

            clean_env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
            env = {**clean_env, 'PATH': f'{fake_bin}:{clean_env.get("PATH", "")}'}

            repo = base / 'repo'
            repo.mkdir()
            subprocess.run(['git', 'init', '-q'], cwd=repo, env=env, check=True)
            subprocess.run(['git', 'config', 'user.email', 'test@example.com'], cwd=repo, env=env, check=True)
            subprocess.run(['git', 'config', 'user.name', 'Test'], cwd=repo, env=env, check=True)
            (repo / 'rustfmt.toml').write_bytes((ROOT / 'rustfmt.toml').read_bytes())
            (repo / 'src').mkdir()
            rs = repo / 'src/lib.rs'

            # Stage a well-formatted blob, then dirty the working tree: must PASS because index blob is clean.
            rs.write_text('pub fn clean() -> i32 {\n    42\n}\n')
            subprocess.run(['git', 'add', 'rustfmt.toml', 'src/lib.rs'], cwd=repo, env=env, check=True)
            rs.write_text('pub fn UNFORMATTED() -> i32 { 42 }\n')
            ok = subprocess.run(['bash', str(ROOT / 'tools/git-hooks/pre-commit')], cwd=repo, env=env, capture_output=True, text=True)
            self.assertEqual(ok.returncode, 0, ok.stderr)

            # Stage the badly formatted blob and fix only the working tree: must FAIL on staged index blob!
            subprocess.run(['git', 'add', 'src/lib.rs'], cwd=repo, env=env, check=True)
            rs.write_text('pub fn clean() -> i32 {\n    42\n}\n')
            bad = subprocess.run(['bash', str(ROOT / 'tools/git-hooks/pre-commit')], cwd=repo, env=env, capture_output=True, text=True)
            self.assertNotEqual(bad.returncode, 0)
            self.assertIn('staged Rust file is not formatted: src/lib.rs', bad.stderr)


if __name__ == '__main__':
    unittest.main()
