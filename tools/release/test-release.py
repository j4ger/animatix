#!/usr/bin/env python3
"""Unit and local HTTP integration tests for tools/release/release.py and install.sh."""
from __future__ import annotations

import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import io
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import threading
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
RELEASE_PY = REPO_ROOT / "tools/release/release.py"
INSTALL_SH = REPO_ROOT / "tools/release/install.sh"


def load_release_module():
    spec = importlib.util.spec_from_file_location("animatix_release", RELEASE_PY)
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


release = load_release_module()


def git_run(cwd: Path, *args: str) -> str:
    return subprocess.check_output(["git", *args], cwd=cwd, stderr=subprocess.PIPE).decode().strip()


class ReleasePyTests(unittest.TestCase):
    def make_repo(self, tmp: Path, pkg_version: str = "0.1.0") -> Path:
        repo = tmp / "repo"
        repo.mkdir()
        git_run(repo, "init")
        git_run(repo, "config", "user.name", "Test Bot")
        git_run(repo, "config", "user.email", "test@example.com")
        (repo / "Cargo.toml").write_text(
            f'[workspace]\nmembers = []\n\n[workspace.package]\nversion = "{pkg_version}"\n',
            encoding="utf-8",
        )
        git_run(repo, "add", "Cargo.toml")
        git_run(repo, "commit", "-m", "feat: initial workspace setup")
        # Non-SemVer tags must never be treated as release base tags.
        git_run(repo, "tag", "nightly")
        git_run(repo, "tag", "cf-pages-0001")
        return repo

    def test_prepare_same_version_skips_bump_and_ignores_non_semver_tags(self):
        with tempfile.TemporaryDirectory() as raw:
            repo = self.make_repo(Path(raw), pkg_version="0.1.0")
            # Commit starting with DRAFT to verify commit summary sanitizer avoids placeholder trigger.
            (repo / "README.md").write_text("hello\n", encoding="utf-8")
            git_run(repo, "add", "README.md")
            git_run(repo, "commit", "-m", "DRAFT: polish onboarding flow")

            result = release.prepare(repo, "v0.1.0")
            self.assertEqual(result["tag"], "v0.1.0")
            self.assertEqual(result["package_version"], "0.1.0")
            self.assertIsNone(result["base_tag"])
            self.assertFalse(result["bumped"])
            self.assertTrue(result["notes_created"])
            notes_path = repo / "docs/releases/v0.1.0.md"
            self.assertTrue(notes_path.is_file())

            # Re-running prepare on existing clean notes is idempotent and does not overwrite edits.
            notes_path.write_text("# Animatix v0.1.0\n\nCurated user-facing release notes.\n", encoding="utf-8")
            second = release.prepare(repo, "0.1.0")
            self.assertFalse(second["notes_created"])
            self.assertIn("Curated user-facing release notes.", notes_path.read_text(encoding="utf-8"))

            # Commit notes, create annotated tag, and verify resolve/verify/notes pass.
            git_run(repo, "add", "docs/releases/v0.1.0.md")
            git_run(repo, "commit", "-m", "Prepare release v0.1.0")
            head_sha = git_run(repo, "rev-parse", "HEAD")
            git_run(repo, "tag", "-a", "v0.1.0", head_sha, "-m", "Animatix v0.1.0")

            resolved = release.resolve(repo, "v0.1.0", expected_commit=head_sha)
            self.assertEqual(resolved["commit"], head_sha)
            self.assertEqual(resolved["version"], "v0.1.0")

            # Subsequent prepare for 0.2.0 (with skip_bump=True in minimal repo) picks v0.1.0 as base_tag.
            (repo / "README.md").write_text("hello v0.2\n", encoding="utf-8")
            git_run(repo, "add", "README.md")
            git_run(repo, "commit", "-m", "feat: next milestone feature")
            next_res = release.prepare(repo, "0.2.0", skip_bump=True)
            self.assertEqual(next_res["base_tag"], "v0.1.0")

    def test_placeholder_lines_rejected_in_notes(self):
        for bad in (
            "# Animatix v0.1.0\n\n- TODO: fill highlights\n",
            "# Animatix v0.1.0\n\nDRAFT release summary\n",
            "# Animatix v0.1.0\n\n<!-- TBD before tag -->\nReal line\n",
        ):
            with self.assertRaises(ValueError):
                release.validate_notes_text(bad)

    def test_draft_fallback_without_git_cliff(self):
        with tempfile.TemporaryDirectory() as raw:
            repo = self.make_repo(Path(raw))
            out_path = Path(raw) / "draft.md"
            orig_which = release.shutil.which
            try:
                release.shutil.which = lambda _cmd: None
                info = release.draft(repo, "0.1.0", out_path)
            finally:
                release.shutil.which = orig_which
            self.assertEqual(info["tag"], "v0.1.0")
            self.assertTrue(out_path.is_file())
            self.assertIn("initial workspace setup", out_path.read_text(encoding="utf-8"))

    def test_rewrite_release_notes_links_handles_code_labels_fences_and_escapes(self):
        with tempfile.TemporaryDirectory() as raw:
            repo = self.make_repo(Path(raw))
            (repo / "LICENSE").write_text("MIT\n", encoding="utf-8")
            (repo / "docs/releases").mkdir(parents=True)
            (repo / "docs/assets").mkdir(parents=True)
            (repo / "docs/primitives.md").write_text("# Primitives\n", encoding="utf-8")
            (repo / "docs/spec.md").write_text("# Spec\n", encoding="utf-8")
            (repo / "docs/assets/logo.png").write_bytes(b"png")
            notes_md = (
                "# Animatix v0.1.0\n\n"
                "See [`primitives.md`](../primitives.md), [Spec](../spec.md#actors), "
                "[Assets](../assets/), [MIT License](../../LICENSE), "
                "[Site](https://amx.j4ger.dev), [Sec](#top), and `[fake](../nope.md)`.\n\n"
                "![Logo](../assets/logo.png)\n\n"
                "```markdown\n"
                "[ignored](../missing.md)\n"
                "```\n"
                "~~~\n"
                "[ignored-tilde](../../missing2.md)\n"
                "~~~\n"
            )
            (repo / "docs/releases/v0.1.0.md").write_text(notes_md, encoding="utf-8")
            git_run(repo, "add", ".")
            git_run(repo, "commit", "-m", "docs: add release notes with relative links")
            commit = git_run(repo, "rev-parse", "HEAD")

            rewritten = release.rewrite_release_notes_links(
                notes_md, "docs/releases/v0.1.0.md", "v0.1.0", "j4ger/animatix", commit, repo
            )
            self.assertIn(
                "[`primitives.md`](https://github.com/j4ger/animatix/blob/v0.1.0/docs/primitives.md)",
                rewritten,
            )
            self.assertIn(
                "[Spec](https://github.com/j4ger/animatix/blob/v0.1.0/docs/spec.md#actors)",
                rewritten,
            )
            self.assertIn(
                "[Assets](https://github.com/j4ger/animatix/tree/v0.1.0/docs/assets)",
                rewritten,
            )
            self.assertIn(
                "[MIT License](https://github.com/j4ger/animatix/blob/v0.1.0/LICENSE)",
                rewritten,
            )
            self.assertIn(
                "![Logo](https://raw.githubusercontent.com/j4ger/animatix/v0.1.0/docs/assets/logo.png)",
                rewritten,
            )
            self.assertIn("[Site](https://amx.j4ger.dev)", rewritten)
            self.assertIn("[Sec](#top)", rewritten)
            self.assertIn("`[fake](../nope.md)`", rewritten)
            self.assertIn("[ignored](../missing.md)", rewritten)
            self.assertIn("[ignored-tilde](../../missing2.md)", rewritten)

            # Repo-root escape and missing target must fail loudly.
            for bad in (
                "# Animatix v0.1.0\n\n[Escape](../../../etc/passwd)\n",
                "# Animatix v0.1.0\n\n[Missing](../does-not-exist.md)\n",
            ):
                with self.assertRaises(ValueError):
                    release.rewrite_release_notes_links(
                        bad, "docs/releases/v0.1.0.md", "v0.1.0", "j4ger/animatix", commit, repo
                    )


def build_fake_cli_tarball(version_str: str) -> bytes:
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
        for name, script in (
            ("animatix", f"#!/bin/sh\necho 'animatix {version_str}'\n"),
            ("animatix-lsp", f"#!/bin/sh\necho 'animatix-lsp {version_str}'\n"),
        ):
            data = script.encode("utf-8")
            ti = tarfile.TarInfo(name=name)
            ti.size = len(data)
            ti.mode = 0o755
            tf.addfile(ti, io.BytesIO(data))
    return buf.getvalue()


class InstallShRedirectTests(unittest.TestCase):
    def detect_host_target(self) -> str:
        uname_s = subprocess.check_output(["uname", "-s"]).decode().strip()
        uname_m = subprocess.check_output(["uname", "-m"]).decode().strip()
        os_triple = "unknown-linux-gnu" if uname_s == "Linux" else "apple-darwin"
        arch_triple = "aarch64" if uname_m in ("aarch64", "arm64") else "x86_64"
        return f"{arch_triple}-{os_triple}"

    def run_installer_against_mock(self, latest_redirect_path: str, api_status: int = 403):
        target = self.detect_host_target()
        stable_tar = build_fake_cli_tarball("0.1.0")
        stable_sha = hashlib.sha256(stable_tar).hexdigest()
        stable_name = f"animatix-v0.1.0-{target}.tar.gz"

        nightly_tar = build_fake_cli_tarball("0.1.0-nightly")
        nightly_sha = hashlib.sha256(nightly_tar).hexdigest()
        nightly_name = f"animatix-nightly-{target}.tar.gz"

        api_hits = []

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_args):
                return

            def do_HEAD(self):
                self._handle(head_only=True)

            def do_GET(self):
                self._handle(head_only=False)

            def _send(self, code: int, body: bytes = b"", headers: dict[str, str] | None = None, head_only: bool = False):
                self.send_response(code)
                for k, v in (headers or {}).items():
                    self.send_header(k, v)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                if not head_only and body:
                    self.wfile.write(body)

            def _handle(self, head_only: bool):
                base = f"http://127.0.0.1:{self.server.server_port}"
                if self.path == "/j4ger/animatix/releases/latest":
                    self._send(302, headers={"Location": f"{base}{latest_redirect_path}"}, head_only=head_only)
                elif self.path.startswith("/j4ger/animatix/releases"):
                    if self.path == f"/j4ger/animatix/releases/download/v0.1.0/SHA256SUMS.txt":
                        self._send(200, f"{stable_sha}  {stable_name}\n".encode(), head_only=head_only)
                    elif self.path == f"/j4ger/animatix/releases/download/v0.1.0/{stable_name}":
                        self._send(200, stable_tar, head_only=head_only)
                    elif self.path == f"/j4ger/animatix/releases/download/nightly/SHA256SUMS.txt":
                        self._send(200, f"{nightly_sha}  {nightly_name}\n".encode(), head_only=head_only)
                    elif self.path == f"/j4ger/animatix/releases/download/nightly/{nightly_name}":
                        self._send(200, nightly_tar, head_only=head_only)
                    else:
                        self._send(200, b"ok", head_only=head_only)
                elif self.path == "/repos/j4ger/animatix/releases/latest":
                    api_hits.append(self.path)
                    self._send(api_status, b'{"message":"rate limit or not found"}', head_only=head_only)
                else:
                    self._send(404, b"not found", head_only=head_only)

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as raw:
                bin_dir = Path(raw) / "bin"
                base_url = f"http://127.0.0.1:{server.server_port}"
                env = os.environ.copy()
                env.update({
                    "ANIMATIX_GITHUB_URL": base_url,
                    "ANIMATIX_GITHUB_API_URL": base_url,
                    "ANIMATIX_INSTALL_DIR": str(bin_dir),
                    "ANIMATIX_NO_MODIFY_PATH": "1",
                })
                proc = subprocess.run(
                    ["sh", str(INSTALL_SH)],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=True,
                )
                version_out = subprocess.check_output([str(bin_dir / "animatix"), "--version"], text=True).strip()
                return version_out, api_hits, proc.stdout + proc.stderr
        finally:
            server.shutdown()
            server.server_close()

    def test_302_tag_redirect_installs_stable_with_zero_api_calls(self):
        version_out, api_hits, _logs = self.run_installer_against_mock(
            latest_redirect_path="/j4ger/animatix/releases/tag/v0.1.0",
            api_status=403,
        )
        self.assertEqual(version_out, "animatix 0.1.0")
        self.assertEqual(api_hits, [])

    def test_302_bare_releases_redirect_falls_back_cleanly_to_nightly(self):
        version_out, api_hits, logs = self.run_installer_against_mock(
            latest_redirect_path="/j4ger/animatix/releases",
            api_status=404,
        )
        self.assertEqual(version_out, "animatix 0.1.0-nightly")
        self.assertEqual(len(api_hits), 1)
        self.assertIn("falling back to rolling 'nightly' channel", logs)


if __name__ == "__main__":
    unittest.main()
