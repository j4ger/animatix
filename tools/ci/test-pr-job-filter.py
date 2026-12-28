#!/usr/bin/env python3
"""Unit tests for tools/ci/pr-job-filter.py."""
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location(
    "pr_job_filter",
    Path(__file__).with_name("pr-job-filter.py"),
)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

ALL_JOBS = [
    {"id": "fast-checks"},
    {"id": "docs-policy"},
    {"id": "security-audit"},
    {"id": "check-lint"},
    {"id": "audits-features"},
    {"id": "native-build-smoke"},
    {"id": "workspace-tests"},
    {"id": "examples-eparts"},
    {"id": "eparts-windows"},
    {"id": "web-build"},
]
ALL_IDS = {j["id"] for j in ALL_JOBS}


class PrJobFilterTests(unittest.TestCase):
    def select(self, paths, event="pull_request"):
        jobs, reason = mod.filter_matrix_jobs(
            ALL_JOBS,
            event=event,
            repo_root=".",
            changed_override=paths,
        )
        return {j["id"] for j in jobs}, reason

    def test_non_pr_events_always_run_full_matrix(self):
        for event in ("push", "workflow_call", "workflow_dispatch"):
            ids, reason = self.select(["docs/cli.md"], event=event)
            self.assertEqual(ids, ALL_IDS)
            self.assertIn("full-matrix", reason)

    def test_pure_docs_and_plugin_manifests_run_only_docs_policy(self):
        ids, _ = self.select([
            "docs/cli.md",
            "README.md",
            "AGENTS.md",
            ".claude-plugin/plugin.json",
            "install.sh",
        ])
        self.assertEqual(ids, {"docs-policy"})

    def test_embedded_skills_trigger_cli_build_and_tests(self):
        ids, _ = self.select([".agents/skills/animatix-scene/SKILL.md"])
        self.assertEqual(
            ids,
            {"docs-policy", "fast-checks", "native-build-smoke", "workspace-tests"},
        )

    def test_skill_amx_assets_add_examples_eparts_and_cli_tests(self):
        ids, _ = self.select([".agents/skills/animatix-scene/assets/starter.amx"])
        self.assertEqual(
            ids,
            {
                "docs-policy",
                "fast-checks",
                "native-build-smoke",
                "workspace-tests",
                "examples-eparts",
            },
        )

    def test_cli_or_narration_pr_skips_web_build_and_cross_os_eparts(self):
        ids, _ = self.select([
            "crates/animatix-cli/src/commands/render.rs",
            "crates/animatix-narration/src/config.rs",
        ])
        self.assertNotIn("web-build", ids)
        self.assertNotIn("eparts-windows", ids)
        self.assertNotIn("security-audit", ids)
        self.assertTrue({
            "docs-policy",
            "fast-checks",
            "check-lint",
            "audits-features",
            "native-build-smoke",
            "workspace-tests",
            "examples-eparts",
        }.issubset(ids))

    def test_mcp_pr_is_classified_as_native_leaf_without_web_or_windows(self):
        ids, reason = self.select(["crates/animatix-mcp/src/server.rs"])
        self.assertIn("path-filtered", reason)
        self.assertNotIn("web-build", ids)
        self.assertNotIn("eparts-windows", ids)
        self.assertNotIn("security-audit", ids)
        self.assertTrue({
            "docs-policy",
            "fast-checks",
            "check-lint",
            "audits-features",
            "native-build-smoke",
            "workspace-tests",
            "examples-eparts",
        }.issubset(ids))

    def test_web_sdk_pr_includes_audits_features_native_smoke_and_examples(self):
        for path in ("crates/animatix-web/src/host/prepare.rs", "web/embed/src/player.ts"):
            ids, reason = self.select([path])
            self.assertIn("path-filtered", reason)
            self.assertTrue({
                "docs-policy",
                "fast-checks",
                "check-lint",
                "audits-features",
                "native-build-smoke",
                "workspace-tests",
                "examples-eparts",
                "web-build",
            }.issubset(ids), path)
            self.assertNotIn("eparts-windows", ids)
            self.assertNotIn("security-audit", ids)

    def test_crate_cargo_toml_change_adds_security_and_dependency_gates(self):
        ids, _ = self.select(["crates/animatix-cli/Cargo.toml"])
        self.assertIn("security-audit", ids)
        self.assertIn("check-lint", ids)
        self.assertIn("audits-features", ids)
        self.assertIn("examples-eparts", ids)

    def test_astro_web_app_only_runs_web_and_fast_checks(self):
        ids, _ = self.select(["web/app/src/pages/index.astro", "web/content/scene-notes.md"])
        self.assertEqual(ids, {"docs-policy", "fast-checks", "web-build"})

    def test_eparts_runs_cross_os_eparts_and_native_gui_without_web_build(self):
        ids, _ = self.select(["crates/eparts/src/widget/button.rs"])
        self.assertIn("eparts-windows", ids)
        self.assertIn("workspace-tests", ids)
        self.assertNotIn("web-build", ids)

    def test_core_engine_runs_native_and_web_without_cross_os_eparts(self):
        ids, _ = self.select(["crates/animatix/src/timeline/scene_eval/render.rs"])
        self.assertIn("web-build", ids)
        self.assertIn("workspace-tests", ids)
        self.assertNotIn("eparts-windows", ids)

    def test_xtask_runs_ubuntu_suite_without_cross_os_eparts(self):
        ids, _ = self.select(["tools/xtask/src/sync_docs/skills.rs"])
        self.assertTrue({
            "docs-policy",
            "fast-checks",
            "check-lint",
            "audits-features",
            "native-build-smoke",
            "workspace-tests",
            "examples-eparts",
            "web-build",
        }.issubset(ids))
        self.assertNotIn("eparts-windows", ids)
        self.assertNotIn("security-audit", ids)

        cargo_ids, _ = self.select(["tools/xtask/Cargo.toml"])
        self.assertIn("security-audit", cargo_ids)
        self.assertNotIn("eparts-windows", cargo_ids)

    def test_ci_or_root_config_triggers_full_matrix(self):
        for trigger in ("Cargo.lock", "flake.nix", "tools/ci/ci.sh", ".github/workflows/ci.yml"):
            ids, reason = self.select([trigger])
            self.assertEqual(ids, ALL_IDS, trigger)
            self.assertIn("full-matrix-trigger", reason)

    def test_unknown_path_fails_closed_to_full_matrix(self):
        ids, reason = self.select(["mystery_dir/new_subsystem.foo"])
        self.assertEqual(ids, ALL_IDS)
        self.assertIn("unclassified-path-fallback", reason)


    def test_should_publish_web_skips_docs_and_native_only_pushes(self):
        for paths in (
            ["docs/cli.md", "README.md"],
            ["crates/animatix-cli/src/main.rs"],
            ["crates/animatix-mcp/src/lib.rs"],
            ["crates/eparts/src/widget/button.rs"],
        ):
            publish, _ = mod.should_publish_web(".", "", "HEAD", ALL_IDS, changed_override=paths)
            self.assertFalse(publish, paths)

    def test_should_publish_web_triggers_for_web_core_examples_and_unknown_paths(self):
        for paths in (
            ["web/app/public/_headers"],
            ["crates/animatix-web/src/lib.rs"],
            ["crates/animatix/src/lib.rs"],
            ["examples/showcase/attention.amx"],
            ["Cargo.lock"],
            ["mystery_dir/new_subsystem.foo"],
        ):
            publish, _ = mod.should_publish_web(".", "", "HEAD", ALL_IDS, changed_override=paths)
            self.assertTrue(publish, paths)

if __name__ == "__main__":
    unittest.main()
