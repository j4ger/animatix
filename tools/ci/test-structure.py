#!/usr/bin/env python3
"""Policy tests for tools/quality/structure.sh thin-mod.rs ratchet."""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
STRUCTURE_SH = ROOT / "tools" / "quality" / "structure.sh"


def make_lines(count: int) -> str:
    return "".join(f"// line {i}\n" for i in range(1, count + 1))


def init_fixture_repo(tmpdir: Path) -> Path:
    repo = tmpdir / "repo"
    (repo / "tools" / "quality").mkdir(parents=True)
    shutil.copy2(STRUCTURE_SH, repo / "tools" / "quality" / "structure.sh")
    (repo / "tools" / "quality" / "function-size-allowlist.tsv").write_text(
        "# path<TAB>fn_name<TAB>max_lines\n", encoding="utf-8"
    )
    (repo / "tools" / "quality" / "mod-size-allowlist.tsv").write_text(
        "# path<TAB>max_lines\n", encoding="utf-8"
    )
    (repo / "src").mkdir(parents=True)
    (repo / "src" / "lib.rs").write_text("pub fn ok() {}\n", encoding="utf-8")

    subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
    subprocess.run(["git", "config", "user.email", "test@example.com"], cwd=repo, check=True)
    subprocess.run(["git", "config", "user.name", "Test"], cwd=repo, check=True)
    subprocess.run(["git", "add", "."], cwd=repo, check=True)
    return repo


def run_structure(repo: Path, *args: str, env_overrides: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env.pop("BASH_ENV", None)
    if env_overrides:
        env.update(env_overrides)
    return subprocess.run(
        ["bash", "tools/quality/structure.sh", *args],
        cwd=repo,
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )


class StructureModRatchetTests(unittest.TestCase):
    def test_unallowlisted_mod_rs_101_lines_fails(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            repo = init_fixture_repo(Path(td))
            mod_path = repo / "src" / "new_mod" / "mod.rs"
            mod_path.parent.mkdir(parents=True)
            mod_path.write_text(make_lines(101), encoding="utf-8")

            res = run_structure(repo)
            self.assertNotEqual(res.returncode, 0, res.stdout + res.stderr)
            self.assertIn("FAIL src/new_mod/mod.rs: 101 lines > max 100", res.stderr)
            self.assertIn("thin facade", res.stderr)

    def test_unallowlisted_mod_rs_100_lines_passes(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            repo = init_fixture_repo(Path(td))
            mod_path = repo / "src" / "ok_mod" / "mod.rs"
            mod_path.parent.mkdir(parents=True)
            mod_path.write_text(make_lines(100), encoding="utf-8")

            res = run_structure(repo)
            self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
            self.assertIn("structure: ok", res.stdout)

    def test_allowlisted_mod_rs_growth_fails(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            repo = init_fixture_repo(Path(td))
            mod_path = repo / "src" / "legacy" / "mod.rs"
            mod_path.parent.mkdir(parents=True)
            mod_path.write_text(make_lines(120), encoding="utf-8")
            (repo / "tools" / "quality" / "mod-size-allowlist.tsv").write_text(
                "# path<TAB>max_lines\nsrc/legacy/mod.rs\t120\n",
                encoding="utf-8",
            )

            ok = run_structure(repo)
            self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)

            mod_path.write_text(make_lines(121), encoding="utf-8")
            grown = run_structure(repo)
            self.assertNotEqual(grown.returncode, 0, grown.stdout + grown.stderr)
            self.assertIn("FAIL src/legacy/mod.rs: 121 lines > max 120", grown.stderr)
            self.assertIn("allowlist frozen at 120", grown.stderr)

    def test_allowlisted_mod_rs_shrunk_to_100_fails_stale(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            repo = init_fixture_repo(Path(td))
            mod_path = repo / "src" / "legacy" / "mod.rs"
            mod_path.parent.mkdir(parents=True)
            mod_path.write_text(make_lines(100), encoding="utf-8")
            (repo / "tools" / "quality" / "mod-size-allowlist.tsv").write_text(
                "# path<TAB>max_lines\nsrc/legacy/mod.rs\t120\n",
                encoding="utf-8",
            )

            res = run_structure(repo)
            self.assertNotEqual(res.returncode, 0, res.stdout + res.stderr)
            self.assertIn("FAIL stale row tools/quality/mod-size-allowlist.tsv:2: src/legacy/mod.rs", res.stderr)
            self.assertIn("at or under threshold 100", res.stderr)

    def test_allowlisted_mod_rs_missing_fails_stale(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            repo = init_fixture_repo(Path(td))
            (repo / "tools" / "quality" / "mod-size-allowlist.tsv").write_text(
                "# path<TAB>max_lines\nsrc/deleted/mod.rs\t150\n",
                encoding="utf-8",
            )

            res = run_structure(repo)
            self.assertNotEqual(res.returncode, 0, res.stdout + res.stderr)
            self.assertIn("FAIL stale row tools/quality/mod-size-allowlist.tsv:2: src/deleted/mod.rs", res.stderr)
            self.assertIn("file is gone", res.stderr)


if __name__ == "__main__":
    unittest.main()
