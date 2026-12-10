#!/usr/bin/env python3
"""Self-tests for the repair-rounds benchmark (stdlib unittest only)."""

from __future__ import annotations

import json
import subprocess
import unittest
from pathlib import Path
from unittest import mock

import run


class InjectionTests(unittest.TestCase):
    def test_every_case_is_deterministic_and_changes_the_scene(self) -> None:
        for case in run.build_cases():
            with self.subTest(case=case.case_id):
                clean = (run.SCENES_DIR / case.scene).read_text()
                first = case.inject(clean)
                second = case.inject(clean)
                self.assertEqual(first, second)
                self.assertNotEqual(first, clean)

    def test_all_required_defect_classes_are_covered(self) -> None:
        required = {
            "syntax.error",
            "prop.undefined",
            "build.never-revealed",
            "text.overflow",
            "actor.clipped",
            "text.occluded",
            "overlap.undeclared",
            "frame.blank",
            "actor.opacity-never-positive",
        }
        covered = {case.defect_type for case in run.build_cases()}
        self.assertEqual(covered, required)

    def test_injection_anchor_must_be_unique(self) -> None:
        with self.assertRaises(run.BenchmarkError):
            run._replace_once("abc", "zzz", "yyy", "unit")

    def test_scene_files_exist_and_are_self_contained(self) -> None:
        for name in run.SCENE_FILES:
            source = (run.SCENES_DIR / name).read_text()
            self.assertNotIn("import ", source)
            self.assertNotIn("use ", source)


class NormalizationTests(unittest.TestCase):
    def test_normalize_replaces_run_specific_paths(self) -> None:
        raw = {
            "run_dir": "/tmp/abc/runs",
            "receipt_path": "/tmp/abc/receipt.json",
            "storyboard": "/tmp/abc/story.html",
            "best_round": {"source_snapshot": "/tmp/abc/round-1/source"},
            "keep": "value",
        }
        text = run.normalize_brief_text(raw)
        self.assertNotIn("/tmp/abc", text)
        self.assertEqual(text.count("<tmp>"), 4)
        self.assertEqual(text, run.normalize_brief_text(raw))

    def test_normalize_is_key_sorted_and_compact(self) -> None:
        text = run.normalize_brief_text({"b": 1, "a": 2})
        self.assertEqual(text, '{"a":2,"b":1}')


class RepairHelperTests(unittest.TestCase):
    SCENE = (
        "scene demo {\n"
        "  config { canvas: (960, 540) }\n"
        "  actors {\n"
        "    label: Text(\"hello\"), at: (100, 200), font_size: 20, text_max_width: 80\n"
        "  }\n"
        "#0s\n"
        "  label.opacity = 1 [100ms]\n"
        "}\n"
    )

    def test_edit_at_moves_declaration(self) -> None:
        edited = run._edit_at(self.SCENE, "label", 5.0, -8.0)
        self.assertIsNotNone(edited)
        self.assertIn("at: (105, 192)", edited)

    def test_edit_text_width_raises_minimum(self) -> None:
        edited = run._edit_text_width(self.SCENE, "label", 240)
        self.assertIn("text_max_width: 242", edited)

    def test_edit_text_width_inserts_missing_property(self) -> None:
        source = self.SCENE.replace(", text_max_width: 80", "")
        edited = run._edit_text_width(source, "label", 100)
        self.assertIn("text_max_width: 102", edited)

    def test_fix_overlap_amplifies_brief_offset(self) -> None:
        anchor = {
            "fix": {
                "snippet": "move `label` by offset: (12, -6) to separate",
            }
        }
        edited = run._fix_overlap(self.SCENE, anchor)
        self.assertIn(
            f"at: ({100 + 12 * run.OVERLAP_CLEARANCE_SCALE:.0f}, "
            f"{200 - 6 * run.OVERLAP_CLEARANCE_SCALE:.0f})",
            edited,
        )

    def test_fix_overlap_returns_none_without_offset(self) -> None:
        self.assertIsNone(run._fix_overlap(self.SCENE, {"fix": {"snippet": "nope"}}))

    def test_marker_comment_normalises_prefix_and_reason(self) -> None:
        self.assertEqual(run._marker_comment("// overlap <reason>"), "// overlap declared layout")
        self.assertEqual(run._marker_comment("overlap"), "// overlap")

    def test_insert_marker_skips_duplicate(self) -> None:
        once = run._insert_marker(self.SCENE, "label", "overlap")
        self.assertIn("// overlap\n", once)
        self.assertIsNone(run._insert_marker(once, "label", "overlap"))

    def test_unhide_opacity_strips_zero(self) -> None:
        source = self.SCENE.replace('font_size: 20', 'font_size: 20, opacity: 0')
        edited = run._unhide_opacity(source)
        self.assertNotIn("opacity: 0", edited)

    def test_drop_assignment_removes_only_matching_line(self) -> None:
        source = self.SCENE + "  label.bogus = 3 [100ms]\n"
        edited = run._drop_assignment(source, "label", "bogus")
        self.assertNotIn("bogus", edited)
        self.assertIn("label.opacity = 1", edited)

    def test_fix_build_error_repairs_double_brace(self) -> None:
        source = self.SCENE.replace("config {", "config {{")
        message = "expected property, found '{'"
        self.assertEqual(run._fix_build_error(source, message), self.SCENE)

    def test_insert_reveal_after_later_keyframe_declaration(self) -> None:
        source = (
            "#0s\n"
            '  title: Text("Three beats"), at: (480, 128), font_size: 34\n'
            "#>0.5s\n"
            "  finish_dot: Circle(14), at: (740, 300), opacity: 0\n"
            '  caption: Text("Done"), at: (480, 372), font_size: 18\n'
        )
        snippet = "fade_in(target: finish_dot, duration: 400ms)"
        edited = run._insert_reveal_after_declaration(source, "finish_dot", snippet)
        self.assertIsNotNone(edited)
        needle = f"  {snippet}\n"
        self.assertIn(needle, edited)
        self.assertGreater(edited.index(needle), edited.index("finish_dot:"))
        self.assertLess(edited.index(needle), edited.index("caption:"))
        self.assertIsNone(run._insert_reveal_after_declaration(edited, "finish_dot", snippet))
        self.assertIsNone(
            run._insert_reveal_after_declaration(source, "throughput_bar_label_0", snippet)
        )

    def test_apply_rules_repairs_opacity_with_a_declaration_local_reveal(self) -> None:
        source = (
            "#0s\n"
            '  title: Text("Three beats"), at: (480, 128), font_size: 34\n'
            "#>0.5s\n"
            "  finish_dot: Circle(14), at: (740, 300), opacity: 0\n"
        )
        snippet = "fade_in(target: finish_dot, duration: 400ms)"
        brief = make_brief(
            anchors=[
                {
                    "code": "actor.opacity-never-positive",
                    "severity": "warning",
                    "target": "finish_dot",
                    "source_line": 4,
                    "fix": {
                        "kind": "add_reveal",
                        "target": "finish_dot",
                        "applicability": "machine",
                        "snippet": snippet,
                    },
                }
            ]
        )
        edited, consumed, message_derived = run.apply_rules(brief, source)
        self.assertIn(f"  {snippet}\n", edited)
        self.assertEqual(
            consumed,
            [
                {
                    "code": "actor.opacity-never-positive",
                    "target": "finish_dot",
                    "kind": "add_reveal",
                    "applicability": "machine",
                }
            ],
        )
        self.assertEqual(message_derived, [])
        again, consumed_again, _ = run.apply_rules(brief, edited)
        self.assertEqual(again, edited)
        self.assertEqual(consumed_again, [])

    def test_repair_relevance_ignores_waived_anchors(self) -> None:
        brief = make_brief(
            anchors=[
                {"code": "text.occluded", "severity": "warning", "waived_by": "info:overlap"}
            ]
        )
        self.assertFalse(run._repair_relevant(brief, ("text.occluded",)))
        unwaived = make_brief(
            anchors=[{"code": "text.occluded", "severity": "warning"}]
        )
        self.assertTrue(run._repair_relevant(unwaived, ("text.occluded",)))


class MetricTests(unittest.TestCase):
    @staticmethod
    def case(**overrides: object) -> dict:
        base = {
            "case_id": "c",
            "scene": "scenes/01_flow_pipeline.amx",
            "defect_type": "syntax.error",
            "first_round_exposed": True,
            "round_failed": 1,
            "late_discovery": False,
            "surface_repair_findings": 1,
            "actionable_fix_count": 1,
            "message_derived_fix_count": 0,
            "brief_bytes": 100,
            "estimated_tokens": 25,
            "converged": True,
            "rounds_to_converge": 1,
        }
        base.update(overrides)
        return base

    def test_rates_and_means(self) -> None:
        cases = [
            self.case(case_id="a"),
            self.case(
                case_id="b",
                first_round_exposed=False,
                round_failed=2,
                late_discovery=True,
                surface_repair_findings=2,
                actionable_fix_count=1,
                converged=False,
                rounds_to_converge=None,
                defect_type="text.overflow",
            ),
        ]
        metrics = run.compute_metrics(cases)
        self.assertEqual(metrics["total_cases"], 2)
        self.assertEqual(metrics["first_round_exposure_rate"], 0.5)
        self.assertEqual(metrics["late_discovery_rate"], 0.5)
        self.assertEqual(metrics["rule_actionability_rate"], round(2 / 3, 4))
        self.assertEqual(metrics["convergence_rate"], 0.5)
        self.assertEqual(metrics["mean_convergence_rounds"], 1.0)
        self.assertEqual(metrics["max_rounds"], run.MAX_ROUNDS)
        token = metrics["observable_token_cost"]
        self.assertEqual(token["total_brief_bytes"], 200)
        self.assertEqual(token["total_estimated_tokens"], 50)
        self.assertEqual(token["mean_brief_bytes_per_case"], 100.0)
        self.assertEqual(metrics["defect_coverage"], {"syntax.error": 1, "text.overflow": 1})

    def test_zero_denominators_are_safe(self) -> None:
        metrics = run.compute_metrics([self.case(surface_repair_findings=0, actionable_fix_count=0, converged=False, rounds_to_converge=None, round_failed=None)])
        self.assertEqual(metrics["rule_actionability_rate"], 0.0)
        self.assertEqual(metrics["mean_convergence_rounds"], 0.0)
        self.assertEqual(metrics["late_discovery_rate"], 0.0)

    def test_baseline_is_sorted_and_pathless(self) -> None:
        baseline = run.build_baseline([self.case(case_id="z"), self.case(case_id="a")])
        self.assertEqual([c["case_id"] for c in baseline["cases"]], ["a", "z"])
        text = json.dumps(baseline, sort_keys=True)
        self.assertNotIn("/tmp", text)
        self.assertIn("<tmp>", text)
        self.assertEqual(baseline["defect_classes"], ["syntax.error"])


def make_brief(anchors: list[dict] | None = None, summary: dict | None = None) -> run.Brief:
    raw = {
        "tier": "deep",
        "passed": not anchors,
        "summary": summary or {"errors": len(anchors or []), "warnings": 0},
        "anchors": anchors or [],
    }
    return run.Brief(
        raw=raw,
        brief_bytes=len(run.normalize_brief_text(raw)),
        stdout_bytes=len(run.normalize_brief_text(raw)),
        estimated_tokens=0,
        stdout="",
        stderr="",
        returncode=0,
    )


class MockedAuditRepeatabilityTests(unittest.TestCase):
    """Exercise the full measure_suite path with a fake deterministic audit."""

    @staticmethod
    def fake_audit(*args: object, **kwargs: object) -> subprocess.CompletedProcess:
        command = args[0]
        scene = Path(command[2])
        brief = {
            "tier": "deep",
            "failed_stage": None,
            "passed": False,
            "summary": {"errors": 1, "warnings": 0},
            "run_dir": str(kwargs.get("run_dir")),
            "anchors": [
                {
                    "code": "synthetic.unfixable",
                    "severity": "error",
                    "source_line": 1,
                    "message": "synthetic finding",
                }
            ],
            "scene": scene.name,
        }
        stdout = json.dumps(brief, indent=2, sort_keys=True)
        return subprocess.CompletedProcess(args=list(args), returncode=1, stdout=stdout, stderr="")

    def test_suite_metrics_are_identical_across_runs(self) -> None:
        binary = Path("/nonexistent/animatix")
        with mock.patch.object(run.subprocess, "run", side_effect=self.fake_audit):
            first = run.measure_suite(binary)
            second = run.measure_suite(binary)
        self.assertEqual(
            json.dumps(first, sort_keys=True), json.dumps(second, sort_keys=True)
        )
        self.assertEqual(first["metrics"]["converged_cases"], 0)
        self.assertEqual(first["metrics"]["total_cases"], len(run.build_cases()))
        for case in first["cases"]:
            self.assertEqual(case["final_status"], "failed")


class CleanSceneTests(unittest.TestCase):
    """Validate the shipped scenes when a built binary is available."""

    BINARY = run.REPO_ROOT / "target" / "debug" / "animatix"

    @unittest.skipUnless(BINARY.is_file(), "target/debug/animatix is not built")
    def test_all_scenes_pass_deep_audit(self) -> None:
        import tempfile

        with tempfile.TemporaryDirectory(prefix="animatix-scene-test-") as temp:
            root = Path(temp)
            for name in run.SCENE_FILES:
                with self.subTest(scene=name):
                    brief = run.run_audit(
                        self.BINARY,
                        run.SCENES_DIR / name,
                        root / name,
                        normalize_root=root,
                    )
                    self.assertTrue(brief.passed, msg=json.dumps(brief.raw.get("summary")))
                    self.assertEqual(brief.errors, 0)
                    self.assertEqual(brief.warnings, 0)


if __name__ == "__main__":
    unittest.main()
