#!/usr/bin/env python3
"""Isolated task packaging, strict evaluation, and baseline aggregation.

This benchmark uses only the Python standard library. It deliberately refuses
to turn missing visual evidence into a pass: ``firstPassUsable`` is true only
when the narrative, deep audit, and independent visual-review gates all pass.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Iterable


BENCHMARK_ROOT = Path(__file__).resolve().parent
TASKS_DIR = BENCHMARK_ROOT / "tasks"
DEFAULT_REPO_ROOT = Path(__file__).resolve().parents[2]

RESULT_SCHEMA_VERSION = 1
BASELINE_SCHEMA_VERSION = 1
AUDIT_SCHEMA_VERSION = 5

PASSED = "passed"
FAILED = "failed"
SKIPPED = "skipped"
GATE_STATUSES = {PASSED, FAILED, SKIPPED}

TEXT_SUFFIXES = {
    ".amx",
    ".css",
    ".html",
    ".js",
    ".json",
    ".md",
    ".mjs",
    ".py",
    ".sh",
    ".toml",
    ".ts",
    ".txt",
    ".yaml",
    ".yml",
}

DEEP_CODES = {
    "actor.ink-missing",
    "rest.ink-floor",
    "text.occluded",
    "text.occluded-full",
}
VISUAL_CODES = {
    "frame.blank",
    "rest.cast-erased",
    "transition.endpoint",
}

PATH_TRAVERSAL_RE = re.compile(r"(?:\.\./){3,}|(?:\.\.\\){3,}")
ESCAPING_REFERENCE_RE = re.compile(
    r"(?:\.\./){3,}[^\s)\"'<>\[\]]*|(?:\.\.\\){3,}[^\s)\"'<>\[\]]*"
)
FILE_REFERENCE_RE = re.compile(
    r"(?P<dots>(?:\.\./){2,})"
    r"(?P<target>[A-Za-z0-9_.@%+~/\-]+\.[A-Za-z0-9]+(?:#[^)\s\"'<>]*)?)"
)
ABSOLUTE_WORKSPACE_RE = re.compile(
    r"(?:^|[\s\"'=:(\[])/(?:home|Users)/[^\s\"'<>)]+/(?:animatix|orca/workspaces/animatix)(?:/[\w.@%+-]+)*",
    re.IGNORECASE,
)
WINDOWS_WORKSPACE_RE = re.compile(
    r"[A-Za-z]:\\Users\\[^\s\"'<>]+\\animatix(?:\\[\w.@%+-]+)*",
    re.IGNORECASE,
)

TRACE_MARKER = ".omf-trace"
TRACE_FILENAME = "trace.jsonl"

# The wrapper is written verbatim into ``bin/animatix``. It must stay
# self-contained, stdlib-only, and free of development-checkout paths.
TRACE_WRAPPER = r'''#!/usr/bin/env python3
"""Trace-enabled launcher for the packaged Animatix binary (benchmark only)."""

import json
import os
import subprocess
import sys
from datetime import datetime, timezone


def _trace_disabled():
    value = os.environ.get("ANIMATIX_TRACE_DISABLE")
    if value is None:
        return False
    return value.strip().lower() not in {"", "0", "false", "no", "off"}


def _trace_destination(cwd):
    configured = os.environ.get("ANIMATIX_TRACE_LOG")
    if configured:
        return os.path.abspath(os.path.expanduser(configured))
    markers = (".omf-trace", ".omf-trace-enabled", ".animatix_omf_workspace", "trace.jsonl")
    if any(os.path.exists(os.path.join(cwd, marker)) for marker in markers):
        return os.path.join(cwd, "trace.jsonl")
    return None


def _sanitize(value, cwd):
    package_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    for root, label in ((package_root, "<package>"), (cwd, "<cwd>")):
        if not root:
            continue
        if value == root:
            return label
        prefix = root + os.sep
        if value.startswith(prefix):
            return label + value[len(root):]
    return value


def _parse_receipt(stdout):
    text = stdout.decode("utf-8", errors="replace").strip()
    if not text:
        return False
    candidates = [text]
    candidates.extend(text[index:] for index, character in enumerate(text) if character == "{")
    for candidate in candidates:
        try:
            value = json.loads(candidate)
        except ValueError:
            continue
        if isinstance(value, dict):
            receipt = value.get("receipt_path")
            if isinstance(receipt, str) and receipt:
                return receipt
            return False
    return False


def _append_trace(path, record):
    try:
        parent = os.path.dirname(path)
        if parent:
            os.makedirs(parent, exist_ok=True)
        with open(path, "a", encoding="utf-8") as handle:
            handle.write(json.dumps(record, sort_keys=True) + "\n")
    except OSError:
        pass


def main():
    args = sys.argv[1:]
    cwd = os.getcwd()
    real = os.path.join(os.path.dirname(os.path.abspath(__file__)), "animatix.real")
    log_path = None if _trace_disabled() else _trace_destination(cwd)
    try:
        completed = subprocess.run([real] + args, cwd=cwd, capture_output=True)
        stdout = completed.stdout
        stderr = completed.stderr
        returncode = completed.returncode
    except OSError as error:
        stdout = b""
        stderr = str(error).encode("utf-8", errors="replace")
        returncode = 127
    sys.stdout.buffer.write(stdout)
    sys.stdout.buffer.flush()
    sys.stderr.buffer.write(stderr)
    sys.stderr.buffer.flush()
    if log_path is not None:
        is_audit = bool(args) and args[0] == "audit"
        used_brief = "--brief" in args
        used_json = "--json" in args or any(
            arg == "--format=json"
            or (arg == "--format" and index + 1 < len(args) and args[index + 1] == "json")
            for index, arg in enumerate(args)
        )
        record = {
            "timestamp_utc": datetime.now(timezone.utc)
            .isoformat(timespec="seconds")
            .replace("+00:00", "Z"),
            "cwd": cwd,
            "argv": [_sanitize(arg, cwd) for arg in args],
            "returncode": returncode,
            "stdout_bytes": len(stdout),
            "stderr_bytes": len(stderr),
            "estimated_stdout_tokens": (len(stdout) + 3) // 4,
            "is_audit": is_audit,
            "used_brief": used_brief,
            "used_json": used_json,
            "receipt_path_emitted": _parse_receipt(stdout) if used_brief else False,
        }
        _append_trace(log_path, record)
    return returncode


if __name__ == "__main__":
    raise SystemExit(main())
'''


class HarnessError(RuntimeError):
    """A user-correctable harness failure."""


def utc_now() -> str:
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(value, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )


def read_json(path: Path) -> Any:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as error:
        raise HarnessError(f"JSON file does not exist: {path}") from error
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise HarnessError(f"cannot read JSON file {path}: {error}") from error


def load_task_specs(tasks_dir: Path = TASKS_DIR) -> list[dict[str, Any]]:
    specs: list[dict[str, Any]] = []
    for path in sorted(tasks_dir.glob("*.json")):
        spec = read_json(path)
        validate_task_spec(spec, path)
        specs.append(spec)
    if len(specs) != 5:
        raise HarnessError(f"expected 5 task specs in {tasks_dir}, found {len(specs)}")
    ids = [spec["id"] for spec in specs]
    if len(set(ids)) != len(ids):
        raise HarnessError("task spec ids must be unique")
    return specs


def task_spec_map(tasks_dir: Path = TASKS_DIR) -> dict[str, dict[str, Any]]:
    return {spec["id"]: spec for spec in load_task_specs(tasks_dir)}


def validate_task_spec(spec: Any, path: Path) -> None:
    if not isinstance(spec, dict):
        raise HarnessError(f"task spec {path} must be a JSON object")
    required = {
        "id",
        "title",
        "category",
        "skill_entry",
        "prompt",
        "canvas",
        "min_duration_s",
        "required_elements",
        "delivery_filename",
    }
    missing = sorted(required - set(spec))
    if missing:
        raise HarnessError(f"task spec {path} is missing: {', '.join(missing)}")
    if spec["id"] != path.stem:
        raise HarnessError(f"task id {spec['id']!r} must match filename {path.name!r}")
    if spec["skill_entry"] != "animatix-scene":
        raise HarnessError(f"task {spec['id']} must use skill_entry 'animatix-scene'")
    canvas = spec["canvas"]
    if (
        not isinstance(canvas, list)
        or len(canvas) != 2
        or not all(isinstance(value, int) and value > 0 for value in canvas)
    ):
        raise HarnessError(f"task {spec['id']} canvas must be [width, height] positive integers")
    if not isinstance(spec["min_duration_s"], (int, float)) or spec["min_duration_s"] <= 0:
        raise HarnessError(f"task {spec['id']} min_duration_s must be positive")
    elements = spec["required_elements"]
    if not isinstance(elements, list) or not elements:
        raise HarnessError(f"task {spec['id']} needs a non-empty required_elements list")
    seen = set()
    for element in elements:
        if (
            not isinstance(element, dict)
            or not isinstance(element.get("id"), str)
            or not element["id"]
            or not isinstance(element.get("requirement"), str)
            or not element["requirement"]
        ):
            raise HarnessError(
                f"task {spec['id']} required_elements entries need non-empty id and requirement"
            )
        if element["id"] in seen:
            raise HarnessError(f"task {spec['id']} has duplicate element id {element['id']!r}")
        seen.add(element["id"])
    prompt = spec["prompt"]
    if not isinstance(prompt, str) or not prompt.strip():
        raise HarnessError(f"task {spec['id']} prompt must be non-empty")
    if "skills/animatix-scene/SKILL.md" not in prompt:
        raise HarnessError(f"task {spec['id']} prompt must reference the packaged scene skill")
    if "../../../" in prompt or str(DEFAULT_REPO_ROOT) in prompt:
        raise HarnessError(f"task {spec['id']} prompt leaks a development path")


def _text_file(path: Path) -> bool:
    return path.suffix.lower() in TEXT_SUFFIXES


def _replace_absolute_roots(text: str, roots: Iterable[Path]) -> str:
    values: set[str] = set()
    for root in roots:
        values.add(str(root))
        values.add(root.as_posix())
    for value in sorted(values, key=len, reverse=True):
        if value:
            text = text.replace(value, "<package>")
    return text


def _copy_reference(
    resolved: Path,
    repo_root: Path,
    source_skills: Path,
    package_skills: Path,
) -> Path | None:
    if resolved.is_relative_to(source_skills):
        return None
    if not resolved.is_relative_to(repo_root) or not resolved.is_file():
        return None
    destination = package_skills / "_reference" / resolved.relative_to(repo_root)
    if not destination.exists():
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(resolved, destination)
    return destination


def sanitize_skill_text(
    text: str,
    source_path: Path,
    destination_path: Path,
    repo_root: Path,
    source_skills: Path,
    package_skills: Path,
) -> str:
    """Make a copied skill file self-contained and free of escaping paths."""

    text = _replace_absolute_roots(text, [repo_root, source_skills])

    def replace_reference(match: re.Match[str]) -> str:
        raw_target = match.group("target")
        path_part, separator, fragment = raw_target.partition("#")
        relative = f"{match.group('dots')}{path_part}"
        resolved = (source_path.parent / relative).resolve()
        if resolved.is_relative_to(source_skills) and resolved.exists():
            return match.group(0)
        copied = _copy_reference(resolved, repo_root, source_skills, package_skills)
        if copied is None:
            return "#packaged-reference-unavailable"
        relative = os.path.relpath(copied, start=destination_path.parent).replace(os.sep, "/")
        return f"{relative}{separator}{fragment}"

    text = FILE_REFERENCE_RE.sub(replace_reference, text)
    text = ESCAPING_REFERENCE_RE.sub("#packaged-reference-unavailable", text)
    return text


def _clean_residual_package_text(
    path: Path,
    repo_root: Path,
    source_skills: Path,
) -> None:
    if not _text_file(path):
        return
    try:
        text = path.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        return
    cleaned = _replace_absolute_roots(text, [repo_root, source_skills])
    cleaned = ESCAPING_REFERENCE_RE.sub("#packaged-reference-unavailable", cleaned)
    if cleaned != text:
        path.write_text(cleaned, encoding="utf-8")


def scan_isolated_tree(skills_root: Path, forbidden_roots: Iterable[Path]) -> dict[str, int]:
    """Fail if a copied skill can escape its package or leaks a workspace path."""

    violations: list[str] = []
    file_count = 0
    byte_count = 0
    roots = [Path(root).resolve() for root in forbidden_roots]
    for path in sorted(skills_root.rglob("*")):
        if not path.is_file():
            continue
        file_count += 1
        data = path.read_bytes()
        byte_count += len(data)
        text = data.decode("utf-8", errors="replace")
        if match := PATH_TRAVERSAL_RE.search(text):
            line = text.count("\n", 0, match.start()) + 1
            violations.append(f"{path}:{line}: escaping relative path {match.group(0)!r}")
        for root in roots:
            for root_text in {str(root), root.as_posix()}:
                if root_text and root_text in text:
                    line = text.count("\n", 0, text.index(root_text)) + 1
                    violations.append(f"{path}:{line}: leaked workspace path {root_text!r}")
        if match := ABSOLUTE_WORKSPACE_RE.search(text):
            line = text.count("\n", 0, match.start()) + 1
            violations.append(f"{path}:{line}: leaked absolute animatix path {match.group(0)!r}")
        if match := WINDOWS_WORKSPACE_RE.search(text):
            line = text.count("\n", 0, match.start()) + 1
            violations.append(f"{path}:{line}: leaked Windows animatix path {match.group(0)!r}")
    if violations:
        detail = "\n".join(violations[:40])
        raise HarnessError(f"skill package isolation check failed with {len(violations)} issue(s):\n{detail}")
    return {"file_count": file_count, "byte_count": byte_count}


def _package_files(package_root: Path) -> list[Path]:
    return sorted(
        path
        for path in package_root.rglob("*")
        if path.is_file() and path.name != "manifest.json"
    )


def package_skills(
    output_dir: Path,
    binary: Path | None = None,
    repo_root: Path = DEFAULT_REPO_ROOT,
    skills_source: Path | None = None,
    trace_bin: bool = False,
) -> dict[str, Any]:
    repo_root = Path(repo_root).resolve()
    source_skills = Path(skills_source).resolve() if skills_source else repo_root / ".agents" / "skills"
    if not source_skills.is_dir():
        raise HarnessError(f"skills source does not exist: {source_skills}")
    output_dir = Path(output_dir).resolve()
    if output_dir == repo_root or repo_root.is_relative_to(output_dir):
        raise HarnessError(f"refusing to replace {output_dir}; choose a package directory outside the repository")
    if output_dir.is_relative_to(repo_root):
        raise HarnessError(
            f"refusing to package inside the repository: {output_dir}; choose --out outside the checkout"
        )
    if output_dir == Path(output_dir.anchor):
        raise HarnessError("refusing to package into a filesystem root")
    if output_dir.exists():
        shutil.rmtree(output_dir)
    package_skills_dir = output_dir / "skills"
    package_skills_dir.mkdir(parents=True)

    source_files = sorted(path for path in source_skills.rglob("*") if path.is_file())
    if not source_files:
        raise HarnessError(f"skills source contains no files: {source_skills}")
    for source in source_files:
        relative = source.relative_to(source_skills)
        destination = package_skills_dir / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        if _text_file(source):
            try:
                text = source.read_text(encoding="utf-8")
            except UnicodeDecodeError as error:
                raise HarnessError(f"cannot read skill source as UTF-8: {source}: {error}") from error
            destination.write_text(
                sanitize_skill_text(
                    text,
                    source,
                    destination,
                    repo_root,
                    source_skills,
                    package_skills_dir,
                ),
                encoding="utf-8",
            )
        else:
            shutil.copy2(source, destination)

    if trace_bin and binary is None:
        raise HarnessError("trace packaging requires --bin <animatix>")
    if binary is not None:
        binary = Path(binary).resolve()
        if not binary.is_file():
            raise HarnessError(f"animatix binary does not exist: {binary}")
        bin_dir = output_dir / "bin"
        bin_dir.mkdir(parents=True, exist_ok=True)
        if trace_bin:
            real_destination = bin_dir / "animatix.real"
            shutil.copy2(binary, real_destination)
            real_destination.chmod(
                real_destination.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH
            )
            wrapper_destination = bin_dir / "animatix"
            wrapper_destination.write_text(TRACE_WRAPPER, encoding="utf-8")
            wrapper_destination.chmod(
                wrapper_destination.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH
            )
            for forbidden in (str(repo_root), str(source_skills)):
                if forbidden in TRACE_WRAPPER:
                    raise HarnessError("trace wrapper contains a development-checkout path")
        else:
            destination = bin_dir / "animatix"
            shutil.copy2(binary, destination)
            destination.chmod(
                destination.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH
            )

    for path in sorted(package_skills_dir.rglob("*")):
        if path.is_file():
            _clean_residual_package_text(path, repo_root, source_skills)

    isolation = scan_isolated_tree(package_skills_dir, [repo_root, source_skills])
    files = _package_files(output_dir)
    file_rows: list[dict[str, str]] = []
    aggregate = hashlib.sha256()
    for path in files:
        relative = path.relative_to(output_dir).as_posix()
        digest = sha256_file(path)
        file_rows.append({"path": relative, "sha256": digest})
        aggregate.update(relative.encode("utf-8"))
        aggregate.update(b"\0")
        aggregate.update(digest.encode("ascii"))
        aggregate.update(b"\n")
    manifest = {
        "schema_version": 1,
        "kind": "ordinary_model_floor.package",
        "file_count": len(file_rows),
        "skills_file_count": isolation["file_count"],
        "aggregate_sha256": aggregate.hexdigest(),
        "isolation": {
            "escaping_relative_paths": 0,
            "leaked_workspace_paths": 0,
        },
        "has_binary": (output_dir / "bin" / "animatix").is_file(),
        "trace_enabled": trace_bin,
        "files": file_rows,
    }
    write_json(output_dir / "manifest.json", manifest)
    return manifest


def _validate_path_segment(value: str, label: str) -> str:
    if not value or value in {".", ".."} or not re.fullmatch(r"[A-Za-z0-9_.-]+", value):
        raise HarnessError(f"{label} must contain only letters, digits, '.', '_' or '-': {value!r}")
    return value


def make_prompt_text(
    spec: dict[str, Any],
    package_dir: Path,
    workspace: Path,
    trace: bool = False,
) -> str:
    elements = "\n".join(
        f"- `{element['id']}`: {element['requirement']}"
        for element in spec["required_elements"]
    )
    scene_name = spec.get("scene_filename", "out.amx")
    delivery = spec["delivery_filename"]
    trace_section = ""
    if trace:
        trace_section = f"""## Command tracing

Every invocation of `{package_dir / 'bin' / 'animatix'}` appends a JSONL record to `{workspace / TRACE_FILENAME}`. Do not edit, truncate, or delete that file. If you run the binary from a different directory, set `ANIMATIX_TRACE_LOG={workspace / TRACE_FILENAME}` explicitly.

"""
    return f"""# {spec['title']}

## Isolated inputs

Package root: `{package_dir}`

Authoring skill: `{package_dir / 'skills' / 'animatix-scene' / 'SKILL.md'}`

Animatix binary: `{package_dir / 'bin' / 'animatix'}`

Working directory: `{workspace}`

These are the only guidance and executable inputs for this task. Do not read or use any path outside the task workspace and this package. Read the authoring skill before writing the scene.

## Brief

{spec['prompt']}

## Required narrative and visual elements

{elements}

{trace_section}## Delivery

- Write the scene to `{scene_name}` in the working directory.
- Canvas size: `{spec['canvas'][0]} x {spec['canvas'][1]}`.
- Minimum scene duration: `{spec['min_duration_s']}` seconds.
- Render the resting frame to `{delivery}` after all reveals settle.
- The final held composition must be non-blank and fully readable.
- Check the scene with the packaged binary before rendering. Use the packaged skill's verification workflow; a successful build alone is not visual evidence.

The independent visual-review verdict is supplied by the benchmark coordinator. Do not fabricate a visual-review result.
"""


def prepare_prompts(
    package_dir: Path,
    work_root: Path,
    model_id: str,
    trace: bool = False,
) -> list[Path]:
    package_dir = Path(package_dir).resolve()
    if not (package_dir / "skills" / "animatix-scene" / "SKILL.md").is_file():
        raise HarnessError(f"package has no packaged scene skill: {package_dir}")
    if not (package_dir / "bin" / "animatix").is_file():
        raise HarnessError(
            f"package has no bin/animatix; rerun package with --bin <animatix>: {package_dir}"
        )
    model_id = _validate_path_segment(model_id, "model id")
    work_root = Path(work_root).resolve()
    prompts: list[Path] = []
    for spec in load_task_specs():
        workspace = work_root / model_id / spec["id"]
        workspace.mkdir(parents=True, exist_ok=True)
        if trace:
            (workspace / TRACE_FILENAME).touch()
            (workspace / TRACE_MARKER).touch()
        prompt_path = workspace / "PROMPT.md"
        prompt_path.write_text(
            make_prompt_text(spec, package_dir, workspace, trace=trace), encoding="utf-8"
        )
        write_json(workspace / "task.json", spec)
        prompts.append(prompt_path)
    return prompts


def _run_command(argv: list[str], cwd: Path) -> dict[str, Any]:
    command = {
        "argv": argv,
        "cwd": str(cwd),
    }
    environment = os.environ.copy()
    # Evaluation commands are harness evidence, not author commands. Keep the
    # deep audit and resting render out of the author's trace log.
    environment["ANIMATIX_TRACE_DISABLE"] = "1"
    try:
        completed = subprocess.run(
            argv,
            cwd=str(cwd),
            check=False,
            capture_output=True,
            text=True,
            env=environment,
        )
    except OSError as error:
        command.update(
            {
                "exit_code": None,
                "error": str(error),
                "stdout": "",
                "stderr": "",
                "stdout_bytes": 0,
                "stderr_bytes": 0,
            }
        )
        return command
    command.update(
        {
            "exit_code": completed.returncode,
            "stdout": completed.stdout,
            "stderr": completed.stderr,
            "stdout_bytes": len(completed.stdout.encode("utf-8")),
            "stderr_bytes": len(completed.stderr.encode("utf-8")),
        }
    )
    return command


def _parse_json_stream(text: str) -> Any:
    stripped = text.lstrip()
    try:
        return json.loads(stripped)
    except json.JSONDecodeError:
        decoder = json.JSONDecoder()
        for index, character in enumerate(stripped):
            if character != "{":
                continue
            try:
                value, _ = decoder.raw_decode(stripped[index:])
            except json.JSONDecodeError:
                continue
            return value
    raise HarnessError("stdout did not contain a JSON object")


def _non_negative_zero(value: Any) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and value == 0


def evaluate_audit_deep(
    report: Any,
    storyboard_path: Path | None = None,
    base_dir: Path | None = None,
) -> dict[str, Any]:
    reasons: list[str] = []
    if not isinstance(report, dict):
        return {
            "status": FAILED,
            "reasons": ["audit JSON was unavailable"],
            "storyboard": None,
        }
    if report.get("schema_version") != AUDIT_SCHEMA_VERSION:
        reasons.append(
            f"schema_version must be {AUDIT_SCHEMA_VERSION}, got {report.get('schema_version')!r}"
        )
    if report.get("passed") is not True:
        reasons.append("audit passed is not true")
    if report.get("failed_stage") is not None:
        reasons.append(f"failed_stage is {report.get('failed_stage')!r}")
    summary = report.get("summary")
    if not isinstance(summary, dict):
        reasons.append("summary is missing")
    else:
        if not _non_negative_zero(summary.get("errors")):
            reasons.append(f"summary.errors is {summary.get('errors')!r}")
        if not _non_negative_zero(summary.get("warnings")):
            reasons.append(f"summary.warnings is {summary.get('warnings')!r}")
    if report.get("gpu_unavailable") is not False:
        reasons.append(f"gpu_unavailable is {report.get('gpu_unavailable')!r}")
    if report.get("tier") != "deep":
        reasons.append(f"tier is {report.get('tier')!r}")

    raw_storyboard = report.get("storyboard")
    resolved: Path | None = storyboard_path
    if resolved is None and isinstance(raw_storyboard, str) and raw_storyboard:
        resolved = Path(raw_storyboard)
        if not resolved.is_absolute():
            resolved = (base_dir or Path.cwd()) / resolved
    if resolved is None:
        reasons.append("storyboard path is missing")
    else:
        resolved = resolved.resolve()
        if not resolved.is_file() or resolved.stat().st_size == 0:
            reasons.append(f"storyboard does not exist or is empty: {resolved}")
        if resolved.name != "storyboard.png":
            reasons.append(f"storyboard must be named storyboard.png, got {resolved.name!r}")
    return {
        "status": FAILED if reasons else PASSED,
        "reasons": reasons,
        "storyboard": str(resolved) if resolved is not None else None,
    }


def _check_passed(value: Any) -> bool:
    if value is True:
        return True
    if isinstance(value, str):
        return value.strip().lower() in {"pass", "passed", "verified", "ok", "yes", "true"}
    return False


def _normalize_checks(checks: Any) -> list[dict[str, Any]]:
    if not isinstance(checks, list):
        return []
    normalized: list[dict[str, Any]] = []
    for index, check in enumerate(checks):
        if isinstance(check, str):
            normalized.append(
                {"id": check, "status": PASSED, "passed": True, "evidence": "", "index": index}
            )
            continue
        if not isinstance(check, dict):
            normalized.append(
                {"id": None, "status": FAILED, "passed": False, "evidence": "", "index": index}
            )
            continue
        identifier = check.get("id") or check.get("element") or check.get("name")
        status = check.get("status")
        passed = _check_passed(status)
        if status is None:
            passed = _check_passed(check.get("passed") or check.get("verified") or check.get("ok"))
        normalized.append(
            {
                "id": identifier,
                "status": PASSED if passed else (str(status) if status is not None else FAILED),
                "passed": passed,
                "evidence": check.get("evidence", ""),
                "index": index,
            }
        )
    return normalized


def evaluate_narrative(task_spec: dict[str, Any], document: Any) -> dict[str, Any]:
    if document is None:
        return {
            "status": SKIPPED,
            "reasons": ["narrative JSON was not provided"],
            "checks": [],
            "required_elements": [],
        }
    if not isinstance(document, dict):
        return {
            "status": FAILED,
            "reasons": ["narrative JSON must be an object"],
            "checks": [],
            "required_elements": [],
        }
    status = str(document.get("status", "")).lower()
    if status not in GATE_STATUSES:
        return {
            "status": FAILED,
            "reasons": [f"narrative status must be passed, failed, or skipped; got {document.get('status')!r}"],
            "checks": _normalize_checks(document.get("checks")),
            "required_elements": [],
        }
    checks = _normalize_checks(document.get("checks"))
    required_rows: list[dict[str, Any]] = []
    reasons: list[str] = []
    if status == PASSED:
        for required in task_spec["required_elements"]:
            matches = [
                check
                for check in checks
                if check.get("id") in {required["id"], required["requirement"]}
            ]
            passed = any(check.get("passed") for check in matches)
            required_rows.append(
                {
                    "id": required["id"],
                    "requirement": required["requirement"],
                    "status": PASSED if passed else FAILED,
                }
            )
            if not passed:
                reasons.append(f"required narrative element was not verified: {required['id']}")
        if reasons:
            status = FAILED
    return {
        "status": status,
        "reasons": reasons,
        "checks": checks,
        "required_elements": required_rows,
    }


def evaluate_visual(document: Any) -> dict[str, Any]:
    if document is None:
        return {
            "status": SKIPPED,
            "reasons": ["visual review JSON was not provided"],
            "reviewer": None,
            "notes": None,
            "image_sha256": None,
        }
    if not isinstance(document, dict):
        return {
            "status": FAILED,
            "reasons": ["visual review JSON must be an object"],
            "reviewer": None,
            "notes": None,
            "image_sha256": None,
        }
    status = str(document.get("status", "")).lower()
    reasons: list[str] = []
    if status not in GATE_STATUSES:
        reasons.append(
            f"visual review status must be passed, failed, or skipped; got {document.get('status')!r}"
        )
        status = FAILED
    return {
        "status": status,
        "reasons": reasons,
        "reviewer": document.get("reviewer"),
        "notes": document.get("notes"),
        "image_sha256": document.get("image_sha256"),
    }


def first_pass_usable(narrative_gate: str, audit_deep_gate: str, visual_review_gate: str) -> bool:
    return (
        narrative_gate == PASSED
        and audit_deep_gate == PASSED
        and visual_review_gate == PASSED
    )


def _anchor_codes(audit_report: Any) -> set[str]:
    if not isinstance(audit_report, dict):
        return set()
    codes: set[str] = set()
    for anchor in audit_report.get("anchors", []):
        if isinstance(anchor, dict) and isinstance(anchor.get("code"), str):
            codes.add(anchor["code"])
    for finding in audit_report.get("findings", []):
        if isinstance(finding, dict) and isinstance(finding.get("code"), str):
            codes.add(finding["code"])
    return codes


def classify_failure(
    narrative_gate: str,
    audit_deep_gate: str,
    visual_review_gate: str,
    audit_report: Any,
    audit_meta: dict[str, Any],
) -> str:
    if audit_deep_gate != PASSED:
        if audit_meta.get("command_error") or audit_meta.get("parse_error"):
            return "build_error"
        if isinstance(audit_report, dict):
            if audit_report.get("gpu_unavailable") is True:
                return "gpu_unavailable"
            if audit_report.get("failed_stage") is not None:
                return "build_error"
            codes = _anchor_codes(audit_report)
            if codes & DEEP_CODES:
                return "deep_occlusion_or_ink"
            if codes & VISUAL_CODES:
                return "visual_defect_audit"
        elif audit_meta.get("exit_code") not in (None, 0):
            return "build_error"
        if audit_meta.get("schema_version") != AUDIT_SCHEMA_VERSION:
            return "audit_unavailable"
        return "static_defect"
    if narrative_gate != PASSED:
        return "narrative_incomplete"
    if visual_review_gate == FAILED:
        return "visual_review_failed"
    if visual_review_gate == SKIPPED:
        return "visual_review_skipped"
    return "none"


def _load_optional_json(path: Path | None) -> tuple[Any, dict[str, Any]]:
    if path is None:
        return None, {"provided": False, "source": None, "sha256": None}
    path = Path(path).resolve()
    metadata = {
        "provided": True,
        "source": str(path),
        "sha256": sha256_file(path) if path.is_file() else None,
    }
    if not path.is_file():
        return {"__error__": f"file does not exist: {path}"}, metadata
    try:
        return json.loads(path.read_text(encoding="utf-8")), metadata
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        return {"__error__": str(error)}, metadata


def _document_or_error(value: Any) -> tuple[Any, str | None]:
    if isinstance(value, dict) and set(value) == {"__error__"}:
        return None, value["__error__"]
    return value, None


def _rest_time(spec: dict[str, Any], audit_report: Any) -> float:
    duration: float | None = None
    if isinstance(audit_report, dict):
        target = audit_report.get("target")
        if isinstance(target, dict) and isinstance(target.get("duration_s"), (int, float)):
            duration = float(target["duration_s"])
    requested = spec.get("rest_time_s")
    if not isinstance(requested, (int, float)):
        requested = float(spec["min_duration_s"]) - 0.1
    if duration is not None and duration > 0:
        requested = min(float(requested), max(0.0, duration - 0.1))
    return max(0.0, round(float(requested), 3))


def _load_file_reads(work_dir: Path) -> list[dict[str, Any]]:
    path = work_dir / "meta.json"
    if not path.is_file():
        return []
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise HarnessError(f"cannot read meta.json {path}: {error}") from error
    if not isinstance(value, dict):
        return []
    reads = value.get("file_reads")
    if not isinstance(reads, list):
        return []
    return [item for item in reads if isinstance(item, dict)]


def _read_trace_records(trace_path: Path) -> list[dict[str, Any]]:
    try:
        text = trace_path.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        raise HarnessError(f"cannot read trace log {trace_path}: {error}") from error
    records: list[dict[str, Any]] = []
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            value = json.loads(line)
        except json.JSONDecodeError:
            continue  # A partially written final line is not a command record.
        if isinstance(value, dict):
            records.append(value)
    return records


def _trace_int(record: dict[str, Any], key: str) -> int:
    value = record.get(key)
    if isinstance(value, int) and not isinstance(value, bool) and value >= 0:
        return value
    return 0


def _is_receipt_read(entry: dict[str, Any]) -> bool:
    raw = entry.get("path")
    if not isinstance(raw, str):
        return False
    normalized = raw.replace("\\", "/").rstrip("/")
    return normalized.endswith("receipt.json")


def _summarize_trace(
    trace_path: Path | None,
    work_dir: Path,
    file_reads: list[dict[str, Any]],
) -> dict[str, Any] | None:
    records = (
        _read_trace_records(trace_path)
        if trace_path is not None and Path(trace_path).is_file()
        else []
    )
    receipt_reads = [entry for entry in file_reads if _is_receipt_read(entry)]
    if not records and not file_reads:
        return None
    receipt_reads_bytes = 0
    for entry in receipt_reads:
        value = entry.get("bytes")
        if isinstance(value, int) and not isinstance(value, bool) and value >= 0:
            receipt_reads_bytes += value
    audit_records = [record for record in records if record.get("is_audit") is True]
    brief_audit_count = sum(1 for record in audit_records if record.get("used_brief") is True)
    non_brief_audit_count = sum(
        1 for record in audit_records if record.get("used_brief") is not True
    )
    trace_display: str | None = None
    if trace_path is not None:
        tracked = Path(trace_path)
        try:
            trace_display = tracked.resolve().relative_to(work_dir.resolve()).as_posix()
        except (OSError, ValueError):
            trace_display = str(tracked)
    return {
        "command_count": len(records),
        "audit_command_count": len(audit_records),
        "brief_audit_count": brief_audit_count,
        "non_brief_audit_count": non_brief_audit_count,
        "traced_stdout_bytes": sum(_trace_int(record, "stdout_bytes") for record in records),
        "traced_stderr_bytes": sum(_trace_int(record, "stderr_bytes") for record in records),
        "traced_estimated_tokens": sum(
            _trace_int(record, "estimated_stdout_tokens") for record in records
        ),
        "receipt_reads_count": len(receipt_reads),
        "receipt_reads_bytes": receipt_reads_bytes,
        "brief_only_compliant": (
            len(audit_records) > 0
            and non_brief_audit_count == 0
            and len(receipt_reads) == 0
        ),
        "trace_path": trace_display,
    }


def evaluate_task(
    task_id: str,
    model_id: str,
    scene_path: Path,
    out_path: Path,
    animatix_binary: Path | None = None,
    run_dir: Path | None = None,
    narrative_path: Path | None = None,
    visual_path: Path | None = None,
    rounds: int = 1,
    tokens: int = 0,
    trace_path: Path | None = None,
) -> dict[str, Any]:
    specs = task_spec_map()
    if task_id not in specs:
        raise HarnessError(f"unknown task id: {task_id}")
    if rounds < 0 or tokens < 0:
        raise HarnessError("rounds and tokens must be non-negative")
    task_spec = specs[task_id]
    scene_path = Path(scene_path).resolve()
    if not scene_path.is_file():
        raise HarnessError(f"scene does not exist: {scene_path}")
    work_dir = scene_path.parent
    if trace_path is None:
        candidate = work_dir / TRACE_FILENAME
        if candidate.is_file():
            trace_path = candidate
    else:
        trace_path = Path(trace_path).resolve()
    file_reads = _load_file_reads(work_dir)
    trace_summary = _summarize_trace(trace_path, work_dir, file_reads)
    out_path = Path(out_path).resolve()
    if run_dir is None:
        run_dir = Path(tempfile.mkdtemp(prefix=f"animatix-omf-{model_id}-{task_id}-"))
    else:
        run_dir = Path(run_dir).resolve()
        repo_root = DEFAULT_REPO_ROOT.resolve()
        if run_dir == repo_root or run_dir.is_relative_to(repo_root):
            raise HarnessError(
                f"--run-dir must be outside the repository so evidence cannot pollute the checkout: {run_dir}"
            )
        run_dir.mkdir(parents=True, exist_ok=True)

    binary = Path(animatix_binary).resolve() if animatix_binary is not None else None
    if binary is not None and not binary.is_file():
        raise HarnessError(f"animatix binary does not exist: {binary}")
    binary_text = str(binary) if binary is not None else (shutil.which("animatix") or "animatix")

    audit_argv = [
        binary_text,
        "audit",
        str(scene_path),
        "--tier",
        "deep",
        "--brief",
        "--run-dir",
        str(run_dir),
        "--format",
        "json",
        "--fail-on",
        "never",
    ]
    audit_process = _run_command(audit_argv, scene_path.parent)
    audit_report: Any = None
    audit_parse_error: str | None = None
    if not audit_process.get("error") and audit_process.get("stdout"):
        try:
            audit_report = _parse_json_stream(audit_process["stdout"])
        except HarnessError as error:
            audit_parse_error = str(error)

    storyboard_value = audit_report.get("storyboard") if isinstance(audit_report, dict) else None
    storyboard_path: Path | None = None
    if isinstance(storyboard_value, str) and storyboard_value:
        storyboard_path = Path(storyboard_value)
        if not storyboard_path.is_absolute():
            storyboard_path = scene_path.parent / storyboard_path
        storyboard_path = storyboard_path.resolve()

    audit_gate = evaluate_audit_deep(audit_report, storyboard_path=storyboard_path)
    audit_meta = {
        "command_error": audit_process.get("error"),
        "parse_error": audit_parse_error,
        "exit_code": audit_process.get("exit_code"),
        "schema_version": audit_report.get("schema_version") if isinstance(audit_report, dict) else None,
    }

    narrative_document, narrative_meta = _load_optional_json(narrative_path)
    narrative_document, narrative_error = _document_or_error(narrative_document)
    narrative = evaluate_narrative(task_spec, narrative_document)
    if narrative_error is not None:
        narrative = {
            "status": FAILED,
            "reasons": [f"cannot read narrative JSON: {narrative_error}"],
            "checks": [],
            "required_elements": [],
        }
    narrative.update(narrative_meta)

    visual_document, visual_meta = _load_optional_json(visual_path)
    visual_document, visual_error = _document_or_error(visual_document)
    visual = evaluate_visual(visual_document)
    if visual_error is not None:
        visual = {
            "status": FAILED,
            "reasons": [f"cannot read visual review JSON: {visual_error}"],
            "reviewer": None,
            "notes": None,
            "image_sha256": None,
        }
    visual.update(visual_meta)

    gates = {
        "narrative_gate": narrative["status"],
        "audit_deep_gate": audit_gate["status"],
        "visual_review_gate": visual["status"],
    }
    usable = first_pass_usable(
        gates["narrative_gate"], gates["audit_deep_gate"], gates["visual_review_gate"]
    )
    cluster = classify_failure(
        gates["narrative_gate"],
        gates["audit_deep_gate"],
        gates["visual_review_gate"],
        audit_report,
        audit_meta,
    )

    rest_time = _rest_time(task_spec, audit_report)
    delivered_png = run_dir / "delivery.png"
    # The consolidated CLI renders a still frame with `animatix render`.
    render_argv = [
        binary_text,
        "render",
        str(scene_path),
        "--time",
        f"{rest_time:.3f}",
        "-o",
        str(delivered_png),
    ]
    render_process = _run_command(render_argv, scene_path.parent)
    delivery_source = "render"
    delivery_path = delivered_png
    if not delivered_png.is_file() or delivered_png.stat().st_size == 0:
        if storyboard_path is not None and storyboard_path.is_file() and storyboard_path.stat().st_size:
            delivery_source = "audit_storyboard_fallback"
            delivery_path = storyboard_path
        else:
            delivery_source = "missing"
    delivery = {
        "rest_time_s": rest_time,
        "renderer": "render",
        "source": delivery_source,
        "path": str(delivery_path) if delivery_source != "missing" else None,
        "sha256": (
            sha256_file(delivery_path)
            if delivery_source != "missing" and delivery_path.is_file()
            else None
        ),
    }

    audit_summary = audit_report.get("summary") if isinstance(audit_report, dict) else None
    anchors = audit_report.get("anchors", []) if isinstance(audit_report, dict) else []
    audit = {
        "available": isinstance(audit_report, dict),
        "schema_version": audit_report.get("schema_version") if isinstance(audit_report, dict) else None,
        "passed": audit_report.get("passed") if isinstance(audit_report, dict) else None,
        "failed_stage": audit_report.get("failed_stage") if isinstance(audit_report, dict) else None,
        "tier": audit_report.get("tier") if isinstance(audit_report, dict) else None,
        "requested_tier": audit_report.get("requested_tier") if isinstance(audit_report, dict) else None,
        "gpu_unavailable": audit_report.get("gpu_unavailable") if isinstance(audit_report, dict) else None,
        "summary": audit_summary,
        "round": audit_report.get("round") if isinstance(audit_report, dict) else None,
        "storyboard": str(storyboard_path) if storyboard_path is not None else None,
        "storyboard_exists": bool(
            storyboard_path is not None and storyboard_path.is_file() and storyboard_path.stat().st_size
        ),
        "storyboard_sha256": (
            sha256_file(storyboard_path)
            if storyboard_path is not None and storyboard_path.is_file()
            else None
        ),
        "anchors": anchors if isinstance(anchors, list) else [],
        "omitted": audit_report.get("omitted") if isinstance(audit_report, dict) else None,
        "next_action": audit_report.get("next_action") if isinstance(audit_report, dict) else None,
        "brief_stdout_bytes": audit_process.get("stdout_bytes", 0),
        "parse_error": audit_parse_error,
        "command_error": audit_process.get("error"),
        "gate_reasons": audit_gate["reasons"],
    }

    task_spec_path = TASKS_DIR / f"{task_id}.json"
    result = {
        "schema_version": RESULT_SCHEMA_VERSION,
        "kind": "ordinary_model_floor.run",
        "created_at": utc_now(),
        "model_id": model_id,
        "task_id": task_id,
        "task": {
            "id": task_spec["id"],
            "title": task_spec["title"],
            "category": task_spec["category"],
            "skill_entry": task_spec["skill_entry"],
            "canvas": task_spec["canvas"],
            "min_duration_s": task_spec["min_duration_s"],
            "required_elements": task_spec["required_elements"],
            "delivery_filename": task_spec["delivery_filename"],
            "spec_path": str(task_spec_path),
            "spec_sha256": sha256_file(task_spec_path),
        },
        "inputs": {
            "scene": {"path": str(scene_path), "sha256": sha256_file(scene_path)},
            "narrative": narrative_meta,
            "visual_review": visual_meta,
            "run_dir": str(run_dir),
        },
        "commands": {
            "audit": audit_process,
            "render": render_process,
        },
        "audit": audit,
        "narrative": narrative,
        "visual_review": visual,
        "gates": gates,
        "firstPassUsable": usable,
        "failure_cluster": cluster,
        "delivery": delivery,
        "rounds": rounds,
        "tokens": tokens,
        "trace_summary": trace_summary,
    }
    write_json(out_path, result)
    return result


def _result_gate_statuses(result: dict[str, Any]) -> dict[str, str]:
    gates = result.get("gates")
    if not isinstance(gates, dict):
        raise HarnessError("result has no gates object")
    statuses = {
        "narrative_gate": gates.get("narrative_gate"),
        "audit_deep_gate": gates.get("audit_deep_gate"),
        "visual_review_gate": gates.get("visual_review_gate"),
    }
    for key, status in statuses.items():
        if status not in GATE_STATUSES:
            raise HarnessError(f"result gate {key} has invalid status {status!r}")
    return statuses


def _load_run_results(results_dir: Path) -> list[dict[str, Any]]:
    results: list[dict[str, Any]] = []
    seen: dict[tuple[str, str], Path] = {}
    for path in sorted(Path(results_dir).rglob("*.json")):
        try:
            value = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, UnicodeError, json.JSONDecodeError) as error:
            raise HarnessError(f"cannot read result JSON {path}: {error}") from error
        if not isinstance(value, dict) or value.get("kind") != "ordinary_model_floor.run":
            continue
        model_id = value.get("model_id") or value.get("model")
        task_id = value.get("task_id") or (value.get("task") or {}).get("id")
        if not isinstance(model_id, str) or not isinstance(task_id, str):
            raise HarnessError(f"result {path} is missing model_id or task_id")
        key = (model_id, task_id)
        if key in seen:
            raise HarnessError(
                f"duplicate result for model {model_id!r} task {task_id!r}: {seen[key]} and {path}"
            )
        seen[key] = path
        value["_result_path"] = str(path)
        results.append(value)
    if not results:
        raise HarnessError(f"no ordinary_model_floor.run JSON files found under {results_dir}")
    return results


def _mean(values: list[int]) -> float:
    return sum(values) / len(values) if values else 0.0


def _task_order(results: list[dict[str, Any]]) -> list[str]:
    known = [spec["id"] for spec in load_task_specs()]
    present = {result["task_id"] for result in results}
    return [task_id for task_id in known if task_id in present] + sorted(present - set(known))


TRACE_INT_FIELDS = (
    "command_count",
    "audit_command_count",
    "brief_audit_count",
    "non_brief_audit_count",
    "traced_stdout_bytes",
    "traced_stderr_bytes",
    "traced_estimated_tokens",
    "receipt_reads_count",
    "receipt_reads_bytes",
)


def _normalize_trace_summary(value: Any) -> dict[str, Any] | None:
    if value is None:
        return None
    if not isinstance(value, dict):
        raise HarnessError("result trace_summary must be an object or null")
    normalized: dict[str, Any] = {}
    for field in TRACE_INT_FIELDS:
        raw = value.get(field, 0)
        if not isinstance(raw, int) or isinstance(raw, bool) or raw < 0:
            raise HarnessError(f"result trace_summary.{field} must be a non-negative integer")
        normalized[field] = raw
    compliant = value.get("brief_only_compliant")
    if not isinstance(compliant, bool):
        raise HarnessError("result trace_summary.brief_only_compliant must be a boolean")
    normalized["brief_only_compliant"] = compliant
    trace_path = value.get("trace_path")
    if trace_path is not None and not isinstance(trace_path, str):
        raise HarnessError("result trace_summary.trace_path must be a string or null")
    normalized["trace_path"] = trace_path
    return normalized


def aggregate_results(results_dir: Path, out_json: Path, out_md: Path) -> tuple[dict[str, Any], str]:
    results = _load_run_results(Path(results_dir))
    rows: list[dict[str, Any]] = []
    for result in results:
        gates = _result_gate_statuses(result)
        computed = first_pass_usable(
            gates["narrative_gate"], gates["audit_deep_gate"], gates["visual_review_gate"]
        )
        declared = result.get("firstPassUsable")
        if declared is not None and declared is not computed:
            raise HarnessError(
                f"result for model {result.get('model_id')} task {result.get('task_id')} "
                f"declares firstPassUsable={declared!r}, but the gates evaluate to {computed}"
            )
        rounds = result.get("rounds", 0)
        tokens = result.get("tokens", 0)
        if not isinstance(rounds, int) or isinstance(rounds, bool) or rounds < 0:
            raise HarnessError(f"result has invalid rounds: {rounds!r}")
        if not isinstance(tokens, int) or isinstance(tokens, bool) or tokens < 0:
            raise HarnessError(f"result has invalid tokens: {tokens!r}")
        row = {
            "model": result.get("model_id") or result.get("model"),
            "task": result.get("task_id") or (result.get("task") or {}).get("id"),
            "gates": gates,
            "first_pass_usable": computed,
            "failure_cluster": result.get("failure_cluster", "none"),
            "rounds": rounds,
            "tokens": tokens,
            "result_path": result["_result_path"],
        }
        trace_summary = _normalize_trace_summary(result.get("trace_summary"))
        if trace_summary is not None:
            row["trace_summary"] = trace_summary
        rows.append(row)
    rows.sort(key=lambda row: (row["model"], row["task"]))
    models = sorted({row["model"] for row in rows})
    tasks = _task_order(results)
    matrix: list[dict[str, Any]] = []
    for model in models:
        model_rows = [row for row in rows if row["model"] == model]
        matrix.append(
            {
                "model": model,
                "tasks_total": len(model_rows),
                "first_pass_usable": sum(row["first_pass_usable"] for row in model_rows),
                "audit_deep_passed": sum(
                    row["gates"]["audit_deep_gate"] == PASSED for row in model_rows
                ),
                "narrative_passed": sum(
                    row["gates"]["narrative_gate"] == PASSED for row in model_rows
                ),
                "visual_passed": sum(
                    row["gates"]["visual_review_gate"] == PASSED for row in model_rows
                ),
                "visual_skipped": sum(
                    row["gates"]["visual_review_gate"] == SKIPPED for row in model_rows
                ),
                "mean_rounds": round(_mean([row["rounds"] for row in model_rows]), 3),
                "total_tokens": sum(row["tokens"] for row in model_rows),
            }
        )
    clusters: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        if row["failure_cluster"] != "none":
            clusters.setdefault(row["failure_cluster"], []).append(row)
    failure_clusters = [
        {
            "cluster": cluster,
            "count": len(cluster_rows),
            "models": sorted({row["model"] for row in cluster_rows}),
            "tasks": sorted({row["task"] for row in cluster_rows}),
        }
        for cluster, cluster_rows in sorted(clusters.items())
    ]
    baseline = {
        "schema_version": BASELINE_SCHEMA_VERSION,
        "kind": "ordinary_model_floor.baseline",
        "models": models,
        "tasks": tasks,
        "matrix": matrix,
        "failure_clusters": failure_clusters,
        "per_task": rows,
        "totals": {
            "models": len(models),
            "tasks_per_model": len(tasks),
            "runs": len(rows),
            "first_pass_usable": sum(row["first_pass_usable"] for row in rows),
            "rounds": sum(row["rounds"] for row in rows),
            "tokens": sum(row["tokens"] for row in rows),
        },
    }
    trace_rows = [
        {"model": row["model"], "task": row["task"], **row["trace_summary"]}
        for row in rows
        if row.get("trace_summary") is not None
    ]
    if trace_rows:
        baseline["runs"] = trace_rows
    markdown = render_baseline_markdown(baseline)
    write_json(Path(out_json), baseline)
    Path(out_md).parent.mkdir(parents=True, exist_ok=True)
    Path(out_md).write_text(markdown, encoding="utf-8")
    return baseline, markdown


def _md(value: Any) -> str:
    return str(value).replace("|", "\\|")


def render_baseline_markdown(baseline: dict[str, Any]) -> str:
    lines = [
        "# Ordinary Model Floor Baseline",
        "",
        "`firstPassUsable` requires the narrative gate, deep audit gate, and an independent visual-review verdict to all pass. A skipped visual review is not a pass.",
        "",
        "## Model Matrix",
        "",
        "| model | tasks_total | first_pass_usable | audit_deep_passed | narrative_passed | visual_passed | visual_skipped | mean_rounds | total_tokens |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for row in baseline["matrix"]:
        lines.append(
            f"| {_md(row['model'])} | {row['tasks_total']} | {row['first_pass_usable']} | "
            f"{row['audit_deep_passed']} | {row['narrative_passed']} | {row['visual_passed']} | "
            f"{row['visual_skipped']} | {row['mean_rounds']:.2f} | {row['total_tokens']} |"
        )
    lines.extend(["", "## Failure Clusters", ""])
    if baseline["failure_clusters"]:
        lines.extend(
            [
                "| cluster | count | models | tasks |",
                "|---|---:|---|---|",
            ]
        )
        for row in baseline["failure_clusters"]:
            lines.append(
                f"| {_md(row['cluster'])} | {row['count']} | {_md(', '.join(row['models']))} | "
                f"{_md(', '.join(row['tasks']))} |"
            )
    else:
        lines.append("No failures recorded.")
    lines.extend(
        [
            "",
            "## Per-Task Detail",
            "",
            "Gate cells use `passed`, `failed`, or `skipped` explicitly; `skipped` never contributes to `firstPassUsable`.",
            "",
            "| model | task | narrative | audit_deep | visual_review | first_pass_usable | failure_cluster | rounds | tokens |",
            "|---|---|---|---|---|---|---|---:|---:|",
        ]
    )
    for row in baseline["per_task"]:
        lines.append(
            f"| {_md(row['model'])} | {_md(row['task'])} | `{row['gates']['narrative_gate']}` | "
            f"`{row['gates']['audit_deep_gate']}` | `{row['gates']['visual_review_gate']}` | "
            f"{'yes' if row['first_pass_usable'] else 'no'} | {_md(row['failure_cluster'])} | "
            f"{row['rounds']} | {row['tokens']} |"
        )
    lines.extend(
        [
            "",
            "## Totals",
            "",
            f"- Models: {baseline['totals']['models']}",
            f"- Tasks per model: {baseline['totals']['tasks_per_model']}",
            f"- Runs: {baseline['totals']['runs']}",
            f"- First-pass usable: {baseline['totals']['first_pass_usable']}",
            f"- Rounds: {baseline['totals']['rounds']}",
            f"- Tokens: {baseline['totals']['tokens']}",
            "",
        ]
    )
    trace_rows = [
        row
        for row in baseline.get("per_task", [])
        if isinstance(row.get("trace_summary"), dict)
    ]
    if trace_rows:
        lines.extend(
            [
                "## Trace Summary",
                "",
                "| model | task | commands | audit_calls | brief_calls | non_brief_calls | traced_stdout_tokens | receipt_reads | receipt_read_bytes | brief_only_compliant |",
                "|---|---|---:|---:|---:|---:|---:|---:|---:|---|",
            ]
        )
        for row in trace_rows:
            trace = row["trace_summary"]
            lines.append(
                f"| {_md(row['model'])} | {_md(row['task'])} | {trace['command_count']} | "
                f"{trace['audit_command_count']} | {trace['brief_audit_count']} | "
                f"{trace['non_brief_audit_count']} | {trace['traced_estimated_tokens']} | "
                f"{trace['receipt_reads_count']} | {trace['receipt_reads_bytes']} | "
                f"{'yes' if trace['brief_only_compliant'] else 'no'} |"
            )
        lines.append("")
    return "\n".join(lines)


def _non_negative_int(value: str) -> int:
    parsed = int(value)
    if parsed < 0:
        raise argparse.ArgumentTypeError("value must be non-negative")
    return parsed


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Package Animatix skills, prepare isolated tasks, evaluate runs, and aggregate a baseline."
    )
    subparsers = parser.add_subparsers(dest="command", required=True)

    package = subparsers.add_parser("package", help="copy and isolate the authoring skills")
    package.add_argument("--out", required=True, type=Path, help="package output directory")
    package.add_argument("--bin", type=Path, help="optional animatix binary to copy into the package")
    package.add_argument(
        "--trace",
        action="store_true",
        help="install a stdlib-only bin/animatix wrapper that logs command usage",
    )

    prepare = subparsers.add_parser("prepare-prompts", help="create isolated task workspaces and prompts")
    prepare.add_argument("--package-dir", required=True, type=Path)
    prepare.add_argument("--work-root", required=True, type=Path)
    prepare.add_argument("--model", required=True, help="model/session id")
    prepare.add_argument(
        "--trace",
        action="store_true",
        help="enable per-workspace command tracing for the packaged binary",
    )

    evaluate = subparsers.add_parser("evaluate", help="evaluate one authored scene with all three gates")
    evaluate.add_argument("--task", required=True)
    evaluate.add_argument("--model", required=True)
    evaluate.add_argument("--scene", required=True, type=Path)
    evaluate.add_argument("--out", required=True, type=Path, help="per-run result JSON")
    evaluate.add_argument("--animatix", type=Path, help="animatix binary (default: PATH lookup)")
    evaluate.add_argument("--run-dir", type=Path, help="evidence directory outside the repository")
    evaluate.add_argument("--narrative-json", type=Path)
    evaluate.add_argument("--visual-json", type=Path)
    evaluate.add_argument("--rounds", type=_non_negative_int, default=1)
    evaluate.add_argument("--tokens", type=_non_negative_int, default=0)
    evaluate.add_argument(
        "--trace",
        type=Path,
        help="trace.jsonl path (default: <scene dir>/trace.jsonl when it exists)",
    )

    aggregate = subparsers.add_parser("aggregate", help="aggregate per-run JSON into a baseline")
    aggregate.add_argument("--results-dir", required=True, type=Path)
    aggregate.add_argument("--out-json", required=True, type=Path)
    aggregate.add_argument("--out-md", required=True, type=Path)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        if args.command == "package":
            manifest = package_skills(args.out, args.bin, trace_bin=args.trace)
            print(
                f"packaged {manifest['file_count']} files ({manifest['skills_file_count']} skill files) "
                f"aggregate_sha256={manifest['aggregate_sha256']}"
            )
            print(f"manifest: {Path(args.out).resolve() / 'manifest.json'}")
        elif args.command == "prepare-prompts":
            prompts = prepare_prompts(
                args.package_dir, args.work_root, args.model, trace=args.trace
            )
            print(f"prepared {len(prompts)} prompt(s) under {Path(args.work_root).resolve() / args.model}")
        elif args.command == "evaluate":
            result = evaluate_task(
                task_id=args.task,
                model_id=args.model,
                scene_path=args.scene,
                out_path=args.out,
                animatix_binary=args.animatix,
                run_dir=args.run_dir,
                narrative_path=args.narrative_json,
                visual_path=args.visual_json,
                rounds=args.rounds,
                tokens=args.tokens,
                trace_path=args.trace,
            )
            print(
                f"wrote {Path(args.out).resolve()} firstPassUsable={str(result['firstPassUsable']).lower()} "
                f"cluster={result['failure_cluster']}"
            )
            print(json.dumps(result["gates"], sort_keys=True))
        elif args.command == "aggregate":
            baseline, _ = aggregate_results(args.results_dir, args.out_json, args.out_md)
            print(
                f"aggregated {baseline['totals']['runs']} run(s) across "
                f"{baseline['totals']['models']} model(s)"
            )
            print(f"baseline: {Path(args.out_json).resolve()}")
            print(f"report: {Path(args.out_md).resolve()}")
        else:  # pragma: no cover - argparse enforces the command set
            parser.error(f"unknown command {args.command}")
    except HarnessError as error:
        print(f"error: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
