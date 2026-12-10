from __future__ import annotations

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

import harness


def write_fake_animatix(path: Path) -> None:
    path.write_text(
        """#!/usr/bin/env python3
import json
import pathlib
import sys

args = sys.argv[1:]
if not args:
    raise SystemExit(2)
if args[0] == "audit":
    run_dir = pathlib.Path(args[args.index("--run-dir") + 1])
    storyboard = run_dir / "round-1" / "storyboard.png"
    storyboard.parent.mkdir(parents=True, exist_ok=True)
    storyboard.write_bytes(b"fake-storyboard")
    print(json.dumps({
        "schema_version": 5,
        "kind": "audit.brief",
        "passed": True,
        "failed_stage": None,
        "tier": "deep",
        "requested_tier": "deep",
        "gpu_unavailable": False,
        "round": 1,
        "summary": {"errors": 0, "warnings": 0, "infos": 0, "suppressed": 0},
        "storyboard": str(storyboard),
        "target": {"duration_s": 7.0, "canvas_size": [1280, 720]},
        "anchors": [],
        "omitted": 0,
        "next_action": "pass"
    }))
    raise SystemExit(0)
if args[0] == "render":
    output = pathlib.Path(args[args.index("-o") + 1])
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(b"fake-delivery")
    raise SystemExit(0)
raise SystemExit(2)
""",
        encoding="utf-8",
    )
    path.chmod(0o755)


def write_trace_target(path: Path) -> None:
    path.write_text(
        """#!/usr/bin/env python3
import sys

sys.stdout.buffer.write(b"\\x00\\xffout\\n")
sys.stderr.buffer.write(b"trace-target-err\\n")
if "--brief" in sys.argv[1:]:
    sys.stdout.buffer.write(b'{"receipt_path": ".animatix-runs/run/round-1/receipt.json"}')
raise SystemExit(7)
""",
        encoding="utf-8",
    )
    path.chmod(0o755)


def all_narrative_checks(spec: dict) -> dict:
    return {
        "status": "passed",
        "checks": [
            {
                "id": element["id"],
                "status": "passed",
                "evidence": f"Verified {element['id']} in the rendered evidence.",
            }
            for element in spec["required_elements"]
        ],
    }


class PackageTests(unittest.TestCase):
    def test_package_rewrites_escaping_paths_and_manifest_hashes(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            repo = root / "repo"
            skills = repo / ".agents" / "skills"
            skill_dir = skills / "animatix-scene"
            skill_dir.mkdir(parents=True)
            (repo / "docs").mkdir()
            (repo / "docs" / "spec.md").write_text("# Packaged spec\n", encoding="utf-8")
            (skill_dir / "SKILL.md").write_text(
                "# Scene\n\n"
                "[spec](../../../docs/spec.md)\n"
                "[missing](../../../missing/private.md)\n"
                f"workspace={repo}\n",
                encoding="utf-8",
            )
            output = root / "package"

            manifest = harness.package_skills(output, repo_root=repo, skills_source=skills)

            packaged = (output / "skills" / "animatix-scene" / "SKILL.md").read_text(encoding="utf-8")
            self.assertNotIn("../../../", packaged)
            self.assertNotIn(str(repo), packaged)
            self.assertIn("_reference/docs/spec.md", packaged)
            self.assertTrue((output / "skills" / "_reference" / "docs" / "spec.md").is_file())
            self.assertEqual(manifest["isolation"]["escaping_relative_paths"], 0)
            self.assertEqual(manifest["isolation"]["leaked_workspace_paths"], 0)
            actual_files = sorted(
                path.relative_to(output).as_posix()
                for path in output.rglob("*")
                if path.is_file() and path.name != "manifest.json"
            )
            self.assertEqual(manifest["file_count"], len(actual_files))
            self.assertEqual(actual_files, [row["path"] for row in manifest["files"]])
            self.assertEqual(len(manifest["aggregate_sha256"]), 64)

    def test_zero_leak_scan_rejects_a_dev_workspace_path(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            skills = root / "skills"
            skills.mkdir()
            leaked = skills / "SKILL.md"
            leaked.write_text(f"workspace: {root}/private\n", encoding="utf-8")
            with self.assertRaises(harness.HarnessError):
                harness.scan_isolated_tree(skills, [root])

    def test_package_refuses_a_destination_inside_the_repository(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            repo = Path(temporary) / "repo"
            skills = repo / ".agents" / "skills" / "animatix-scene"
            skills.mkdir(parents=True)
            (skills / "SKILL.md").write_text("# Scene skill\n", encoding="utf-8")
            with self.assertRaises(harness.HarnessError):
                harness.package_skills(repo / "package", repo_root=repo, skills_source=repo / ".agents" / "skills")

    def test_prepare_prompts_uses_only_package_inputs(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            repo = root / "repo"
            skills = repo / ".agents" / "skills" / "animatix-scene"
            skills.mkdir(parents=True)
            (skills / "SKILL.md").write_text("# Scene skill\n", encoding="utf-8")
            binary = root / "animatix"
            binary.write_bytes(b"binary")
            package = root / "package"
            harness.package_skills(package, binary=binary, repo_root=repo, skills_source=repo / ".agents" / "skills")

            prompts = harness.prepare_prompts(package, root / "work", "model-a")

            self.assertEqual(len(prompts), 5)
            for prompt in prompts:
                text = prompt.read_text(encoding="utf-8")
                self.assertIn(str(package), text)
                self.assertNotIn(".agents", text)
                self.assertNotIn(str(repo), text)
                self.assertIn("skills/animatix-scene/SKILL.md", text)
                self.assertIn("out.png", text)

    def test_package_trace_wrapper_records_commands_and_respects_disable(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            repo = root / "repo"
            skills = repo / ".agents" / "skills" / "animatix-scene"
            skills.mkdir(parents=True)
            (skills / "SKILL.md").write_text("# Scene skill\n", encoding="utf-8")
            binary = root / "animatix-real"
            write_trace_target(binary)
            package = root / "package"

            manifest = harness.package_skills(
                package,
                binary=binary,
                repo_root=repo,
                skills_source=repo / ".agents" / "skills",
                trace_bin=True,
            )

            wrapper = package / "bin" / "animatix"
            self.assertTrue(wrapper.is_file())
            self.assertTrue((package / "bin" / "animatix.real").is_file())
            self.assertTrue(os.access(wrapper, os.X_OK))
            self.assertTrue(manifest["has_binary"])
            self.assertTrue(manifest["trace_enabled"])
            self.assertEqual(manifest["isolation"]["escaping_relative_paths"], 0)
            self.assertEqual(manifest["isolation"]["leaked_workspace_paths"], 0)
            wrapper_text = wrapper.read_text(encoding="utf-8")
            self.assertNotIn(str(repo), wrapper_text)
            self.assertNotIn(str(skills), wrapper_text)

            workspace = root / "workspace"
            workspace.mkdir()
            (workspace / ".omf-trace").touch()
            environment = os.environ.copy()
            environment.pop("ANIMATIX_TRACE_LOG", None)
            environment.pop("ANIMATIX_TRACE_DISABLE", None)
            argv = [str(wrapper), "audit", "scene.amx", "--brief", "--format", "json"]
            completed = subprocess.run(
                argv, cwd=workspace, env=environment, capture_output=True, check=False
            )

            self.assertEqual(completed.returncode, 7)
            self.assertEqual(
                completed.stdout,
                b'\x00\xffout\n{"receipt_path": ".animatix-runs/run/round-1/receipt.json"}',
            )
            self.assertEqual(completed.stderr, b"trace-target-err\n")
            trace_path = workspace / "trace.jsonl"
            records = [json.loads(line) for line in trace_path.read_text(encoding="utf-8").splitlines()]
            self.assertEqual(len(records), 1)
            record = records[0]
            self.assertEqual(record["cwd"], str(workspace))
            self.assertEqual(record["argv"], ["audit", "scene.amx", "--brief", "--format", "json"])
            self.assertEqual(record["returncode"], 7)
            self.assertEqual(record["stdout_bytes"], len(completed.stdout))
            self.assertEqual(record["stderr_bytes"], len(completed.stderr))
            self.assertEqual(record["estimated_stdout_tokens"], (len(completed.stdout) + 3) // 4)
            self.assertTrue(record["is_audit"])
            self.assertTrue(record["used_brief"])
            self.assertTrue(record["used_json"])
            self.assertEqual(
                record["receipt_path_emitted"], ".animatix-runs/run/round-1/receipt.json"
            )

            environment["ANIMATIX_TRACE_DISABLE"] = "1"
            disabled = subprocess.run(
                argv, cwd=workspace, env=environment, capture_output=True, check=False
            )
            self.assertEqual(disabled.returncode, 7)
            self.assertEqual(
                len(trace_path.read_text(encoding="utf-8").splitlines()),
                1,
                "ANIMATIX_TRACE_DISABLE must not append a record",
            )

            explicit_log = root / "logs" / "explicit.jsonl"
            environment.pop("ANIMATIX_TRACE_DISABLE")
            environment["ANIMATIX_TRACE_LOG"] = str(explicit_log)
            subprocess.run(argv, cwd=workspace, env=environment, capture_output=True, check=False)
            self.assertTrue(explicit_log.is_file())
            self.assertEqual(len(explicit_log.read_text(encoding="utf-8").splitlines()), 1)

    def test_prepare_prompts_trace_creates_marker_and_documents_env(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            repo = root / "repo"
            skills = repo / ".agents" / "skills" / "animatix-scene"
            skills.mkdir(parents=True)
            (skills / "SKILL.md").write_text("# Scene skill\n", encoding="utf-8")
            binary = root / "animatix"
            write_fake_animatix(binary)
            package = root / "package"
            harness.package_skills(
                package,
                binary=binary,
                repo_root=repo,
                skills_source=repo / ".agents" / "skills",
                trace_bin=True,
            )

            prompts = harness.prepare_prompts(package, root / "work", "model-a", trace=True)

            self.assertEqual(len(prompts), 5)
            for prompt in prompts:
                workspace = prompt.parent
                self.assertTrue((workspace / ".omf-trace").is_file())
                self.assertTrue((workspace / "trace.jsonl").is_file())
                text = prompt.read_text(encoding="utf-8")
                self.assertIn("## Command tracing", text)
                self.assertIn("ANIMATIX_TRACE_LOG", text)
                self.assertIn(str(workspace / "trace.jsonl"), text)
                self.assertNotIn(str(repo), text)


class GateTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        self.spec = harness.task_spec_map()["01_flow_2d"]
        board_dir = self.root / "round-1"
        board_dir.mkdir()
        self.storyboard = board_dir / "storyboard.png"
        self.storyboard.write_bytes(b"storyboard")

    def tearDown(self) -> None:
        self.temporary.cleanup()

    def audit_report(self, **overrides: object) -> dict:
        report = {
            "schema_version": 5,
            "passed": True,
            "failed_stage": None,
            "tier": "deep",
            "gpu_unavailable": False,
            "summary": {"errors": 0, "warnings": 0, "suppressed": 0},
            "storyboard": str(self.storyboard),
            "anchors": [],
        }
        report.update(overrides)
        return report

    def test_missing_visual_review_is_skipped_and_never_usable(self) -> None:
        narrative = harness.evaluate_narrative(self.spec, all_narrative_checks(self.spec))
        audit = harness.evaluate_audit_deep(self.audit_report())
        visual = harness.evaluate_visual(None)

        self.assertEqual(narrative["status"], "passed")
        self.assertEqual(audit["status"], "passed")
        self.assertEqual(visual["status"], "skipped")
        self.assertFalse(
            harness.first_pass_usable(narrative["status"], audit["status"], visual["status"])
        )

    def test_gpu_unavailable_fails_deep_audit_even_with_zero_errors(self) -> None:
        audit = harness.evaluate_audit_deep(self.audit_report(gpu_unavailable=True))
        self.assertEqual(audit["status"], "failed")
        self.assertTrue(any("gpu_unavailable" in reason for reason in audit["reasons"]))

    def test_all_three_explicit_passes_are_usable(self) -> None:
        narrative = harness.evaluate_narrative(self.spec, all_narrative_checks(self.spec))
        audit = harness.evaluate_audit_deep(self.audit_report())
        visual = harness.evaluate_visual(
            {
                "status": "passed",
                "reviewer": "independent-reviewer",
                "notes": "The stages, connectors, reveal, and hold are all legible.",
                "image_sha256": "0" * 64,
            }
        )
        self.assertEqual(narrative["status"], "passed")
        self.assertEqual(audit["status"], "passed")
        self.assertEqual(visual["status"], "passed")
        self.assertTrue(
            harness.first_pass_usable(narrative["status"], audit["status"], visual["status"])
        )

    def test_narrative_requires_every_checklist_element(self) -> None:
        document = all_narrative_checks(self.spec)
        document["checks"] = document["checks"][:-1]
        narrative = harness.evaluate_narrative(self.spec, document)
        self.assertEqual(narrative["status"], "failed")
        self.assertTrue(any("settled_hold" in reason for reason in narrative["reasons"]))

    def test_audit_requires_storyboard_and_zero_warnings(self) -> None:
        missing = harness.evaluate_audit_deep(
            self.audit_report(storyboard=str(self.root / "missing" / "storyboard.png"))
        )
        warned = harness.evaluate_audit_deep(
            self.audit_report(summary={"errors": 0, "warnings": 1, "suppressed": 0})
        )
        self.assertEqual(missing["status"], "failed")
        self.assertEqual(warned["status"], "failed")

    def test_failure_cluster_prioritizes_gpu_and_skipped_visual(self) -> None:
        skipped = harness.classify_failure(
            "passed",
            "passed",
            "skipped",
            self.audit_report(),
            {"schema_version": 5},
        )
        gpu = harness.classify_failure(
            "passed",
            "failed",
            "passed",
            self.audit_report(gpu_unavailable=True),
            {"schema_version": 5},
        )
        self.assertEqual(skipped, "visual_review_skipped")
        self.assertEqual(gpu, "gpu_unavailable")

    def test_failure_cluster_reports_a_failed_audit_without_json_as_build_error(self) -> None:
        cluster = harness.classify_failure(
            "skipped",
            "failed",
            "skipped",
            None,
            {"exit_code": 2, "command_error": None, "parse_error": None, "schema_version": None},
        )
        self.assertEqual(cluster, "build_error")


class EvaluateEndToEndTests(unittest.TestCase):
    def test_evaluate_rejects_a_run_dir_inside_the_repository(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            scene = root / "out.amx"
            scene.write_text("#0s\nbox: Rect, at: (50, 50), size: (10, 10)\n", encoding="utf-8")
            fake_binary = root / "animatix"
            write_fake_animatix(fake_binary)
            with self.assertRaises(harness.HarnessError):
                harness.evaluate_task(
                    task_id="01_flow_2d",
                    model_id="model-a",
                    scene_path=scene,
                    out_path=root / "result.json",
                    animatix_binary=fake_binary,
                    run_dir=harness.DEFAULT_REPO_ROOT / "evidence",
                )

    def test_evaluate_invokes_deep_audit_and_render(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            scene = root / "out.amx"
            scene.write_text("#0s\nbox: Rect, at: (50, 50), size: (10, 10)\n", encoding="utf-8")
            fake_binary = root / "animatix"
            write_fake_animatix(fake_binary)
            spec = harness.task_spec_map()["01_flow_2d"]
            narrative_path = root / "narrative.json"
            narrative_path.write_text(
                json.dumps(all_narrative_checks(spec)), encoding="utf-8"
            )
            visual_path = root / "visual.json"
            visual_path.write_text(
                json.dumps({"status": "passed", "reviewer": "reviewer", "notes": "clear"}),
                encoding="utf-8",
            )
            result_path = root / "results" / "model-a" / "01_flow_2d.json"
            run_dir = root / "evidence" / "01_flow_2d"

            result = harness.evaluate_task(
                task_id="01_flow_2d",
                model_id="model-a",
                scene_path=scene,
                out_path=result_path,
                animatix_binary=fake_binary,
                run_dir=run_dir,
                narrative_path=narrative_path,
                visual_path=visual_path,
                rounds=2,
                tokens=1234,
            )

            self.assertTrue(result["firstPassUsable"])
            self.assertEqual(result["failure_cluster"], "none")
            self.assertEqual(result["gates"]["audit_deep_gate"], "passed")
            self.assertEqual(result["delivery"]["source"], "render")
            self.assertEqual(result["commands"]["audit"]["argv"][1:5], [
                "audit",
                str(scene),
                "--tier",
                "deep",
            ])
            self.assertIn("--brief", result["commands"]["audit"]["argv"])
            self.assertIn("--run-dir", result["commands"]["audit"]["argv"])
            self.assertEqual(result["commands"]["render"]["argv"][1], "render")
            self.assertIn("--time", result["commands"]["render"]["argv"])
            self.assertEqual(result["rounds"], 2)
            self.assertEqual(result["tokens"], 1234)
            self.assertTrue(result_path.is_file())

    def _write_trace(self, path: Path, records: list[dict]) -> None:
        path.write_text(
            "".join(json.dumps(record) + "\n" for record in records), encoding="utf-8"
        )

    def test_evaluate_marks_brief_only_trace_as_compliant(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            work = root / "work"
            work.mkdir()
            scene = work / "out.amx"
            scene.write_text("#0s\nbox: Rect, at: (50, 50), size: (10, 10)\n", encoding="utf-8")
            fake_binary = root / "animatix"
            write_fake_animatix(fake_binary)
            self._write_trace(
                work / "trace.jsonl",
                [
                    {
                        "is_audit": True,
                        "used_brief": True,
                        "used_json": True,
                        "stdout_bytes": 80,
                        "stderr_bytes": 8,
                        "estimated_stdout_tokens": 20,
                    },
                    {
                        "is_audit": False,
                        "used_brief": False,
                        "used_json": False,
                        "stdout_bytes": 12,
                        "stderr_bytes": 0,
                        "estimated_stdout_tokens": 3,
                    },
                ],
            )

            result = harness.evaluate_task(
                task_id="01_flow_2d",
                model_id="model-a",
                scene_path=scene,
                out_path=root / "result.json",
                animatix_binary=fake_binary,
                run_dir=root / "evidence",
            )

            summary = result["trace_summary"]
            self.assertIsNotNone(summary)
            self.assertEqual(summary["command_count"], 2)
            self.assertEqual(summary["audit_command_count"], 1)
            self.assertEqual(summary["brief_audit_count"], 1)
            self.assertEqual(summary["non_brief_audit_count"], 0)
            self.assertEqual(summary["traced_stdout_bytes"], 92)
            self.assertEqual(summary["traced_stderr_bytes"], 8)
            self.assertEqual(summary["traced_estimated_tokens"], 23)
            self.assertEqual(summary["receipt_reads_count"], 0)
            self.assertTrue(summary["brief_only_compliant"])
            self.assertEqual(summary["trace_path"], "trace.jsonl")

    def test_evaluate_marks_non_brief_audit_and_receipt_reads_non_compliant(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            work = root / "work"
            work.mkdir()
            scene = work / "out.amx"
            scene.write_text("#0s\nbox: Rect, at: (50, 50), size: (10, 10)\n", encoding="utf-8")
            fake_binary = root / "animatix"
            write_fake_animatix(fake_binary)
            trace_path = root / "selected-trace.jsonl"
            self._write_trace(
                trace_path,
                [
                    {"is_audit": True, "used_brief": True},
                    {"is_audit": True, "used_brief": False, "used_json": True},
                ],
            )
            harness.write_json(
                work / "meta.json",
                {
                    "file_reads": [
                        {
                            "path": ".animatix-runs/run/round-1/receipt.json",
                            "bytes": 120,
                        },
                        {"path": "round-2/receipt.json", "bytes": 30},
                        {"path": "out.amx", "bytes": 999},
                    ]
                },
            )

            result = harness.evaluate_task(
                task_id="01_flow_2d",
                model_id="model-a",
                scene_path=scene,
                out_path=root / "result.json",
                animatix_binary=fake_binary,
                run_dir=root / "evidence",
                trace_path=trace_path,
            )

            summary = result["trace_summary"]
            self.assertEqual(summary["command_count"], 2)
            self.assertEqual(summary["audit_command_count"], 2)
            self.assertEqual(summary["brief_audit_count"], 1)
            self.assertEqual(summary["non_brief_audit_count"], 1)
            self.assertEqual(summary["receipt_reads_count"], 2)
            self.assertEqual(summary["receipt_reads_bytes"], 150)
            self.assertFalse(summary["brief_only_compliant"])
            self.assertEqual(summary["trace_path"], str(trace_path))

    def test_evaluate_records_no_trace_summary_without_trace_data(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            scene = root / "out.amx"
            scene.write_text("#0s\nbox: Rect, at: (50, 50), size: (10, 10)\n", encoding="utf-8")
            fake_binary = root / "animatix"
            write_fake_animatix(fake_binary)

            result = harness.evaluate_task(
                task_id="01_flow_2d",
                model_id="model-a",
                scene_path=scene,
                out_path=root / "result.json",
                animatix_binary=fake_binary,
                run_dir=root / "evidence",
            )

            self.assertIsNone(result["trace_summary"])

    def test_evaluate_records_summary_from_file_reads_without_a_trace_log(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            scene = root / "out.amx"
            scene.write_text("#0s\nbox: Rect, at: (50, 50), size: (10, 10)\n", encoding="utf-8")
            harness.write_json(root / "meta.json", {"file_reads": [{"path": "out.amx", "bytes": 10}]})
            fake_binary = root / "animatix"
            write_fake_animatix(fake_binary)

            result = harness.evaluate_task(
                task_id="01_flow_2d",
                model_id="model-a",
                scene_path=scene,
                out_path=root / "result.json",
                animatix_binary=fake_binary,
                run_dir=root / "evidence",
            )

            summary = result["trace_summary"]
            self.assertIsNotNone(summary)
            self.assertEqual(summary["command_count"], 0)
            self.assertEqual(summary["receipt_reads_count"], 0)
            self.assertFalse(summary["brief_only_compliant"])
            self.assertIsNone(summary["trace_path"])

    def test_evaluate_does_not_pollute_the_author_trace(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            repo = root / "repo"
            skills = repo / ".agents" / "skills" / "animatix-scene"
            skills.mkdir(parents=True)
            (skills / "SKILL.md").write_text("# Scene skill\n", encoding="utf-8")
            real_binary = root / "animatix-real"
            write_fake_animatix(real_binary)
            package = root / "package"
            harness.package_skills(
                package,
                binary=real_binary,
                repo_root=repo,
                skills_source=repo / ".agents" / "skills",
                trace_bin=True,
            )
            workspace = root / "work"
            workspace.mkdir()
            scene = workspace / "out.amx"
            scene.write_text("#0s\nbox: Rect, at: (50, 50), size: (10, 10)\n", encoding="utf-8")
            (workspace / ".omf-trace").touch()
            trace_path = workspace / "trace.jsonl"
            self._write_trace(
                trace_path,
                [{"is_audit": True, "used_brief": True, "used_json": True}],
            )

            result = harness.evaluate_task(
                task_id="01_flow_2d",
                model_id="model-a",
                scene_path=scene,
                out_path=root / "result.json",
                animatix_binary=package / "bin" / "animatix",
                run_dir=root / "evidence",
            )

            self.assertEqual(len(trace_path.read_text(encoding="utf-8").splitlines()), 1)
            summary = result["trace_summary"]
            self.assertEqual(summary["command_count"], 1)
            self.assertEqual(summary["audit_command_count"], 1)
            self.assertTrue(summary["brief_only_compliant"])


class AggregateTests(unittest.TestCase):
    def write_result(
        self,
        path: Path,
        model: str,
        task: str,
        narrative: str,
        audit: str,
        visual: str,
        cluster: str,
        rounds: int,
        tokens: int,
        trace_summary: dict | None = None,
    ) -> None:
        gates = {
            "narrative_gate": narrative,
            "audit_deep_gate": audit,
            "visual_review_gate": visual,
        }
        result = {
            "schema_version": 1,
            "kind": "ordinary_model_floor.run",
            "model_id": model,
            "task_id": task,
            "gates": gates,
            "firstPassUsable": all(
                gates[key] == "passed"
                for key in ("narrative_gate", "audit_deep_gate", "visual_review_gate")
            ),
            "failure_cluster": cluster,
            "rounds": rounds,
            "tokens": tokens,
        }
        if trace_summary is not None:
            result["trace_summary"] = trace_summary
        harness.write_json(path, result)

    def test_aggregate_counts_skipped_separately_and_is_deterministic(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            results = root / "results"
            self.write_result(
                results / "a-01.json", "model-a", "01_flow_2d", "passed", "passed", "passed", "none", 1, 100
            )
            self.write_result(
                results / "a-02.json", "model-a", "02_math_derivation", "passed", "passed", "skipped", "visual_review_skipped", 2, 200
            )
            self.write_result(
                results / "b-01.json", "model-b", "01_flow_2d", "failed", "passed", "passed", "narrative_incomplete", 1, 300
            )

            baseline, _ = harness.aggregate_results(
                results, root / "one" / "baseline.json", root / "one" / "BASELINE.md"
            )
            harness.aggregate_results(
                results, root / "two" / "baseline.json", root / "two" / "BASELINE.md"
            )

            self.assertEqual(
                (root / "one" / "baseline.json").read_bytes(),
                (root / "two" / "baseline.json").read_bytes(),
            )
            self.assertEqual(
                (root / "one" / "BASELINE.md").read_bytes(),
                (root / "two" / "BASELINE.md").read_bytes(),
            )
            matrix = {row["model"]: row for row in baseline["matrix"]}
            self.assertEqual(matrix["model-a"]["tasks_total"], 2)
            self.assertEqual(matrix["model-a"]["first_pass_usable"], 1)
            self.assertEqual(matrix["model-a"]["audit_deep_passed"], 2)
            self.assertEqual(matrix["model-a"]["narrative_passed"], 2)
            self.assertEqual(matrix["model-a"]["visual_passed"], 1)
            self.assertEqual(matrix["model-a"]["visual_skipped"], 1)
            self.assertEqual(matrix["model-a"]["mean_rounds"], 1.5)
            self.assertEqual(matrix["model-a"]["total_tokens"], 300)
            self.assertEqual(matrix["model-b"]["first_pass_usable"], 0)
            clusters = {row["cluster"]: row["count"] for row in baseline["failure_clusters"]}
            self.assertEqual(clusters, {"narrative_incomplete": 1, "visual_review_skipped": 1})
            by_key = {(row["model"], row["task"]): row for row in baseline["per_task"]}
            self.assertEqual(by_key[("model-a", "02_math_derivation")]["gates"]["visual_review_gate"], "skipped")
            self.assertFalse(by_key[("model-a", "02_math_derivation")]["first_pass_usable"])
            markdown = (root / "one" / "BASELINE.md").read_text(encoding="utf-8")
            self.assertIn("`skipped`", markdown)
            self.assertIn("visual_review_skipped", markdown)

    def test_aggregate_rejects_a_declared_pass_with_failed_gate(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path = root / "bad.json"
            harness.write_json(
                path,
                {
                    "kind": "ordinary_model_floor.run",
                    "model_id": "model-a",
                    "task_id": "01_flow_2d",
                    "gates": {
                        "narrative_gate": "passed",
                        "audit_deep_gate": "failed",
                        "visual_review_gate": "passed",
                    },
                    "firstPassUsable": True,
                    "failure_cluster": "none",
                    "rounds": 1,
                    "tokens": 1,
                },
            )
            with self.assertRaises(harness.HarnessError):
                harness.aggregate_results(root, root / "out.json", root / "out.md")

    def test_aggregate_appends_trace_summary_and_keeps_untraced_runs_legacy(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            results = root / "results"
            compliant = {
                "command_count": 3,
                "audit_command_count": 1,
                "brief_audit_count": 1,
                "non_brief_audit_count": 0,
                "traced_stdout_bytes": 400,
                "traced_stderr_bytes": 10,
                "traced_estimated_tokens": 100,
                "receipt_reads_count": 0,
                "receipt_reads_bytes": 0,
                "brief_only_compliant": True,
                "trace_path": "trace.jsonl",
            }
            noncompliant = dict(compliant)
            noncompliant.update(
                {
                    "non_brief_audit_count": 1,
                    "receipt_reads_count": 2,
                    "receipt_reads_bytes": 300,
                    "brief_only_compliant": False,
                }
            )
            self.write_result(
                results / "a-01.json",
                "model-a",
                "01_flow_2d",
                "passed",
                "passed",
                "passed",
                "none",
                1,
                100,
                trace_summary=compliant,
            )
            self.write_result(
                results / "b-01.json",
                "model-b",
                "01_flow_2d",
                "passed",
                "passed",
                "passed",
                "none",
                1,
                100,
                trace_summary=noncompliant,
            )
            self.write_result(
                results / "a-02.json",
                "model-a",
                "02_math_derivation",
                "passed",
                "passed",
                "passed",
                "none",
                1,
                100,
            )

            baseline, markdown = harness.aggregate_results(
                results, root / "baseline.json", root / "BASELINE.md"
            )

            self.assertIn("## Trace Summary", markdown)
            self.assertIn("| model | task | commands | audit_calls | brief_calls |", markdown)
            self.assertIn("| model-a | 01_flow_2d | 3 | 1 | 1 | 0 | 100 | 0 | 0 | yes |", markdown)
            self.assertIn("| model-b | 01_flow_2d | 3 | 1 | 1 | 1 | 100 | 2 | 300 | no |", markdown)
            runs = {(row["model"], row["task"]): row for row in baseline["runs"]}
            self.assertEqual(set(runs), {("model-a", "01_flow_2d"), ("model-b", "01_flow_2d")})
            self.assertTrue(runs[("model-a", "01_flow_2d")]["brief_only_compliant"])
            self.assertFalse(runs[("model-b", "01_flow_2d")]["brief_only_compliant"])
            by_key = {(row["model"], row["task"]): row for row in baseline["per_task"]}
            self.assertNotIn("trace_summary", by_key[("model-a", "02_math_derivation")])

    def test_aggregate_without_trace_data_is_byte_identical_to_legacy_shape(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            results = root / "results"
            self.write_result(
                results / "a-01.json",
                "model-a",
                "01_flow_2d",
                "passed",
                "passed",
                "passed",
                "none",
                1,
                100,
            )

            baseline, markdown = harness.aggregate_results(
                results, root / "baseline.json", root / "BASELINE.md"
            )

            self.assertNotIn("runs", baseline)
            self.assertNotIn("trace_summary", baseline["per_task"][0])
            self.assertNotIn("## Trace Summary", markdown)


class TaskSpecTests(unittest.TestCase):
    def test_five_task_specs_have_required_contract(self) -> None:
        specs = harness.load_task_specs()
        self.assertEqual([spec["id"] for spec in specs], [
            "01_flow_2d",
            "02_math_derivation",
            "03_data_chart",
            "04_mechanism_3d",
            "05_multi_scene_transition",
        ])
        for spec in specs:
            self.assertEqual(spec["skill_entry"], "animatix-scene")
            self.assertIn("skills/animatix-scene/SKILL.md", spec["prompt"])
            self.assertNotIn("../../../", spec["prompt"])
            self.assertTrue(spec["required_elements"])
            self.assertTrue(spec["delivery_filename"].endswith(".png"))


if __name__ == "__main__":
    unittest.main()
