#!/usr/bin/env python3
"""Unit tests for tools/ci/run-workspace-tests.py artifact parsing and thread tiers."""
import importlib.util
import json
import os
from pathlib import Path
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location(
    "run_workspace_tests", Path(__file__).with_name("run-workspace-tests.py")
)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)


class RunWorkspaceTestsUnitTests(unittest.TestCase):
    def test_parses_and_classifies_serial_vs_parallel_binaries(self):
        lines = [
            json.dumps({
                "reason": "compiler-artifact",
                "package_id": "path+file:///repo/crates/animatix-cli#0.1.0",
                "manifest_path": "/repo/crates/animatix-cli/Cargo.toml",
                "target": {"name": "integration"},
                "profile": {"test": True},
                "executable": "/repo/target/debug/deps/integration-abc",
            }),
            json.dumps({
                "reason": "compiler-artifact",
                "package_id": "path+file:///repo/crates/animatix-render#0.1.0",
                "manifest_path": "/repo/crates/animatix-render/Cargo.toml",
                "target": {"name": "animatix-render"},
                "profile": {"test": True},
                "executable": "/repo/target/debug/deps/animatix_render-def",
            }),
            json.dumps({
                "reason": "compiler-artifact",
                "package_id": "path+file:///repo/crates/animatix-web#animatix-web@0.1.0",
                "manifest_path": "",
                "target": {"name": "integration"},
                "profile": {"test": True},
                "executable": "/repo/target/debug/deps/animatix_web-ghi",
            }),
            json.dumps({
                "reason": "compiler-artifact",
                "package_id": "path+file:///repo/crates/animatix-cli#0.1.0",
                "manifest_path": "/repo/crates/animatix-cli/Cargo.toml",
                "target": {"name": "animatix"},
                "profile": {"test": False},
                "executable": "/repo/target/debug/animatix",
            }),
        ]
        parsed = mod.parse_test_artifacts(lines)
        self.assertEqual(len(parsed), 3)
        self.assertEqual(parsed[0]["package"], "animatix-cli")
        self.assertEqual(parsed[0]["package_version"], "0.1.0")
        self.assertEqual(parsed[0]["manifest_dir"], "/repo/crates/animatix-cli")
        self.assertEqual(mod.threads_for_binary(parsed[0], 4), 4)
        self.assertEqual(mod.threads_for_binary(parsed[0], 4, serial_lane_active=True), 3)
        self.assertEqual(parsed[1]["package"], "animatix-render")
        self.assertEqual(mod.threads_for_binary(parsed[1], 4), 1)
        self.assertEqual(mod.threads_for_binary(parsed[1], 4, serial_lane_active=True), 1)
        self.assertEqual(parsed[2]["package"], "animatix-web")
        self.assertEqual(mod.threads_for_binary(parsed[2], 4), 1)
        self.assertEqual(mod.threads_for_binary(parsed[2], 4, serial_lane_active=True), 1)

        serial, parallel = mod.partition_binaries(parsed)
        self.assertEqual([b["package"] for b in serial], ["animatix-render", "animatix-web"])
        self.assertEqual([b["package"] for b in parallel], ["animatix-cli"])

    def test_invalid_animatix_test_threads_returns_error_code(self):
        with mock.patch.dict(os.environ, {"ANIMATIX_TEST_THREADS": "not-a-number"}):
            self.assertEqual(mod.main(), 1)

    def test_doctests_run_in_single_unified_workspace_invocation(self):
        artifact_line = json.dumps({
            "reason": "compiler-artifact",
            "package_id": "path+file:///repo/crates/animatix-cli#0.1.0",
            "manifest_path": "/repo/crates/animatix-cli/Cargo.toml",
            "target": {"name": "integration"},
            "profile": {"test": True},
            "executable": "/repo/target/debug/deps/integration-abc",
        }) + "\n"
        fake_proc = mock.MagicMock()
        fake_proc.stdout = [artifact_line]
        fake_proc.wait.return_value = 0

        run_calls = []

        def fake_run(cmd, **kwargs):
            run_calls.append(cmd)
            res = mock.MagicMock()
            res.returncode = 0
            return res

        with (
            mock.patch.dict(os.environ, {"ANIMATIX_TEST_THREADS": "1"}),
            mock.patch.object(mod.subprocess, "Popen", return_value=fake_proc),
            mock.patch.object(mod.subprocess, "run", side_effect=fake_run),
        ):
            self.assertEqual(mod.main(), 0)

        doc_cmds = [cmd for cmd in run_calls if "--doc" in cmd]
        self.assertEqual(
            doc_cmds,
            [["cargo", "test", "--workspace", "--locked", "--doc", "--", "--test-threads=1"]],
        )


if __name__ == "__main__":
    unittest.main()
