#!/usr/bin/env python3
"""Deterministic defect injection and rule-repair baseline for Animatix audits.

The benchmark owns six clean scenes, injects one defect class per case with
plain string transforms, then runs ``animatix audit --tier deep --brief`` in a
throw-away directory.  Repair rules consume only the brief (anchors, fix hints,
messages and the source snapshot) and never read the clean reference scene.
"""

from __future__ import annotations

import argparse
import json
import math
import re
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, Iterable


HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parents[1]
SCENES_DIR = HERE / "scenes"
BASELINE_JSON = HERE / "baseline.json"
BASELINE_MD = HERE / "BASELINE.md"
MAX_ROUNDS = 3
ANCHOR_LIMIT = 50

SCENE_FILES = (
    "01_flow_pipeline.amx",
    "02_metric_cards.amx",
    "03_math_steps.amx",
    "04_data_chart.amx",
    "05_callout_card.amx",
    "06_timeline_beats.amx",
)

# Codes that belong to the injected-defect contract.  Candidate-only codes
# such as overlap.undeclared are included because --candidates is requested.
EVALUATED_CODES = frozenset(
    {
        "build.error",
        "build.never-revealed",
        "actor.opacity-never-positive",
        "text.overflow",
        "actor.clipped",
        "text.occluded",
        "text.occluded-full",
        "overlap.undeclared",
        "frame.blank",
    }
)

SUPPORTED_FIX_KINDS = frozenset(
    {
        "add_reveal",
        "resize_or_wrap",
        "reposition",
        "reposition_or_zorder",
        "separate_or_waive",
        "check_visibility",
    }
)

RULE_PRIORITY = {
    "build.error": 0,
    "build.never-revealed": 1,
    "text.occluded": 2,
    "text.occluded-full": 2,
    "overlap.undeclared": 3,
    "actor.clipped": 4,
    "text.overflow": 5,
    "frame.blank": 6,
    "actor.opacity-never-positive": 7,
}


class BenchmarkError(RuntimeError):
    """A benchmark precondition or audit call failed."""


@dataclass(frozen=True)
class Case:
    case_id: str
    scene: str
    defect_type: str
    expected_codes: tuple[str, ...]
    inject: Callable[[str], str]
    candidates: bool = False


# ---------------------------------------------------------------------------
# Deterministic injection
# ---------------------------------------------------------------------------


def _replace_once(text: str, old: str, new: str, case_id: str) -> str:
    count = text.count(old)
    if count != 1:
        raise BenchmarkError(
            f"{case_id}: expected exactly one injection anchor {old!r}, found {count}"
        )
    return text.replace(old, new, 1)


def _append_once(text: str, old: str, suffix: str, case_id: str) -> str:
    return _replace_once(text, old, old + suffix, case_id)


def _inject_syntax_brace(source: str) -> str:
    return _replace_once(
        source,
        "config { canvas: (960, 540)",
        "config {{ canvas: (960, 540)",
        "syntax_error_01",
    )


def _inject_undefined_assignment(source: str) -> str:
    return _replace_once(
        source,
        "#>0.8s\n",
        "#>0.8s\n  source_box.bogus_prop = 3 [300ms]\n",
        "prop_undefined_01",
    )


def _inject_undefined_assignment_05(source: str) -> str:
    return _replace_once(
        source,
        "#>0.7s\n",
        "#>0.7s\n  footer.bogus_prop = 2 [200ms]\n",
        "prop_undefined_05",
    )


def _inject_never_revealed(source: str) -> str:
    return _replace_once(
        source,
        "#0s\n",
        "ghost: Rect((80, 80)), at: (450, 580), fill: #223344\n#0s\n",
        "never_revealed_03",
    )


def _inject_text_overflow_02(source: str) -> str:
    return _append_once(
        source,
        "font_size: 38,",
        " text_max_width: 120,",
        "text_overflow_02",
    )


def _inject_text_overflow_04(source: str) -> str:
    return _replace_once(
        source,
        "font_size: 36, font_weight: 700, color: #22313a",
        "font_size: 36, text_max_width: 120, font_weight: 700, color: #22313a",
        "text_overflow_04",
    )


def _inject_clipped_text_01(source: str) -> str:
    return _replace_once(
        source,
        "at: (480, 452)",
        "at: (480, 535)",
        "actor_clipped_01",
    )


def _inject_clipped_text_05(source: str) -> str:
    return _replace_once(
        source,
        "at: (480, 84)",
        "at: (480, 2)",
        "actor_clipped_05",
    )


def _inject_occluded_text_03(source: str) -> str:
    # A partial cover (about 63% of the caption glyphs) surfaces the
    # waivable ``text.occluded`` warning rather than the non-waivable
    # ``text.occluded-full`` finding.
    caption = (
        '  step_one_caption: Text("Start from the standard form."), '
        "at: (450, 252), font_size: 16, color: #7d8b99\n"
    )
    return _replace_once(
        source,
        caption,
        caption + "  veil: Rect((140, 30)), at: (410, 252), fill: #0d1117\n",
        "text_occluded_03",
    )


def _inject_undeclared_overlap(source: str) -> str:
    # Declared inside the final keyframe so both actors are visible, with the
    # label declared after the block so the pair is an overlap rather than an
    # occlusion.  Scene 03 has no pre-existing undeclared sibling overlap.
    addition = (
        "  diagram_block: Rect((80, 50)), at: (170, 560), fill: #c9d8dd\n"
        '  diagram_label: Text("SPARE BAY"), at: (120, 560), font_size: 18, color: #354951\n'
    )
    return _append_once(source, "conclusion.color = #a5f3b8 [700ms]\n", addition, "overlap_undeclared_03")


def _inject_blank_frame(source: str) -> str:
    source = _append_once(
        source,
        "font_size: 36, font_weight: 700, color: #22313a",
        ", opacity: 0",
        "frame_blank_04",
    )
    source = _append_once(
        source,
        "font_size: 17, color: #64737c",
        ", opacity: 0",
        "frame_blank_04",
    )
    source = _replace_once(
        source,
        "    color: #22313a\n",
        "    color: #22313a, opacity: 0\n",
        "frame_blank_04",
    )
    return _append_once(
        source,
        "font_size: 15, color: #7a878f",
        ", opacity: 0",
        "frame_blank_04",
    )


def _inject_opacity_zero(source: str) -> str:
    return _append_once(
        source,
        "finish_dot: Circle(14), at: (740, 300), color: #57d68d",
        ", opacity: 0",
        "opacity_never_positive_06",
    )


def build_cases() -> list[Case]:
    return [
        Case(
            "syntax_error_01",
            "01_flow_pipeline.amx",
            "syntax.error",
            ("build.error",),
            _inject_syntax_brace,
        ),
        Case(
            "prop_undefined_01",
            "01_flow_pipeline.amx",
            "prop.undefined",
            ("build.error",),
            _inject_undefined_assignment,
        ),
        Case(
            "prop_undefined_05",
            "05_callout_card.amx",
            "prop.undefined",
            ("build.error",),
            _inject_undefined_assignment_05,
        ),
        Case(
            "never_revealed_03",
            "03_math_steps.amx",
            "build.never-revealed",
            ("build.never-revealed",),
            _inject_never_revealed,
        ),
        Case(
            "text_overflow_02",
            "02_metric_cards.amx",
            "text.overflow",
            ("text.overflow",),
            _inject_text_overflow_02,
        ),
        Case(
            "text_overflow_04",
            "04_data_chart.amx",
            "text.overflow",
            ("text.overflow",),
            _inject_text_overflow_04,
        ),
        Case(
            "actor_clipped_01",
            "01_flow_pipeline.amx",
            "actor.clipped",
            ("actor.clipped",),
            _inject_clipped_text_01,
        ),
        Case(
            "actor_clipped_05",
            "05_callout_card.amx",
            "actor.clipped",
            ("actor.clipped",),
            _inject_clipped_text_05,
        ),
        Case(
            "text_occluded_03",
            "03_math_steps.amx",
            "text.occluded",
            ("text.occluded",),
            _inject_occluded_text_03,
        ),
        Case(
            "overlap_undeclared_03",
            "03_math_steps.amx",
            "overlap.undeclared",
            ("overlap.undeclared",),
            _inject_undeclared_overlap,
            candidates=True,
        ),
        Case(
            "frame_blank_04",
            "04_data_chart.amx",
            "frame.blank",
            ("frame.blank",),
            _inject_blank_frame,
        ),
        Case(
            "opacity_never_positive_06",
            "06_timeline_beats.amx",
            "actor.opacity-never-positive",
            ("actor.opacity-never-positive",),
            _inject_opacity_zero,
        ),
    ]


# ---------------------------------------------------------------------------
# Audit brief handling
# ---------------------------------------------------------------------------


@dataclass
class Brief:
    raw: dict
    brief_bytes: int
    stdout_bytes: int
    estimated_tokens: int
    stdout: str
    stderr: str
    returncode: int

    @property
    def failed_stage(self) -> str | None:
        return self.raw.get("failed_stage")

    @property
    def passed(self) -> bool:
        return bool(self.raw.get("passed"))

    @property
    def errors(self) -> int:
        return int(self.raw.get("summary", {}).get("errors", 0))

    @property
    def warnings(self) -> int:
        return int(self.raw.get("summary", {}).get("warnings", 0))

    @property
    def blocking(self) -> int:
        return self.errors + self.warnings

    @property
    def anchors(self) -> list[dict]:
        return list(self.raw.get("anchors", []))

    @property
    def codes(self) -> tuple[str, ...]:
        return tuple(sorted({a.get("code", "") for a in self.anchors if a.get("code")}))

    @property
    def relevant_anchors(self) -> list[dict]:
        return [a for a in self.anchors if a.get("code") in EVALUATED_CODES]

    def snapshot_source(self, scene_name: str) -> str | None:
        best = self.raw.get("best_round") or {}
        snapshot = best.get("source_snapshot")
        if not snapshot:
            return None
        path = Path(snapshot) / scene_name
        if path.is_file():
            return path.read_text()
        return None


def normalize_brief_text(raw: dict) -> str:
    """Serialize a brief with run-specific paths replaced by stable tokens."""
    clone = json.loads(json.dumps(raw))
    for key in ("run_dir", "receipt_path", "storyboard"):
        if key in clone:
            clone[key] = "<tmp>"
    best = clone.get("best_round")
    if isinstance(best, dict):
        best["source_snapshot"] = "<tmp>"
    return json.dumps(clone, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _normalized_stdout(stdout: str, normalize_root: Path | None) -> str:
    if normalize_root is None:
        return stdout
    return stdout.replace(str(normalize_root), "<tmp>")


def resolve_animatix(explicit: str | None) -> Path:
    if explicit:
        path = Path(explicit)
        if not path.is_absolute():
            path = (Path.cwd() / path).resolve()
        if not path.is_file():
            raise BenchmarkError(f"animatix binary not found: {path}")
        return path
    local = REPO_ROOT / "target" / "debug" / "animatix"
    if local.is_file():
        return local
    found = shutil.which("animatix")
    if found:
        return Path(found)
    raise BenchmarkError(
        "animatix binary not found; pass --animatix or build target/debug/animatix"
    )


def run_audit(
    binary: Path,
    scene_path: Path,
    run_dir: Path,
    *,
    candidates: bool = False,
    normalize_root: Path | None = None,
) -> Brief:
    command = [
        str(binary),
        "audit",
        str(scene_path),
        "--tier",
        "deep",
        "--brief",
        "--anchors",
        str(ANCHOR_LIMIT),
        "--run-dir",
        str(run_dir),
    ]
    if candidates:
        command.append("--candidates")
    try:
        completed = subprocess.run(
            command,
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
            timeout=600,
            check=False,
        )
    except subprocess.TimeoutExpired as error:
        raise BenchmarkError(f"audit timed out after 600s: {scene_path}") from error
    stdout = completed.stdout
    try:
        raw = json.loads(stdout)
    except json.JSONDecodeError as error:
        detail = (completed.stderr or stdout).strip().splitlines()[-8:]
        raise BenchmarkError(
            "audit did not emit a JSON brief for "
            f"{scene_path} (rc={completed.returncode}):\n" + "\n".join(detail)
        ) from error
    normalized = normalize_brief_text(raw)
    brief_bytes = len(normalized.encode("utf-8"))
    normalized_stdout = _normalized_stdout(stdout, normalize_root)
    stdout_bytes = len(normalized_stdout.encode("utf-8"))
    return Brief(
        raw=raw,
        brief_bytes=brief_bytes,
        stdout_bytes=stdout_bytes,
        estimated_tokens=int(math.ceil(stdout_bytes / 4)),
        stdout=stdout,
        stderr=completed.stderr,
        returncode=completed.returncode,
    )


# ---------------------------------------------------------------------------
# Mechanical rules
# ---------------------------------------------------------------------------


def _line_index(lines: list[str], label: str) -> int | None:
    pattern = re.compile(rf"^\s*{re.escape(label)}\s*:")
    for index, line in enumerate(lines):
        if pattern.match(line):
            return index
    return None


def _declaration_span(lines: list[str], label: str) -> tuple[int, int] | None:
    start = _line_index(lines, label)
    if start is None:
        return None
    indent = len(lines[start]) - len(lines[start].lstrip())
    end = start + 1
    while end < len(lines):
        line = lines[end]
        stripped = line.strip()
        if not stripped:
            end += 1
            continue
        next_indent = len(line) - len(line.lstrip())
        if next_indent <= indent and not stripped.startswith((")", "}", "]")):
            break
        end += 1
        if end - start > 18:
            break
    return start, end


def _edit_at(source: str, label: str, dx: float, dy: float) -> str | None:
    lines = source.splitlines(keepends=True)
    span = _declaration_span(lines, label)
    if span is None:
        return None
    start, end = span
    text = "".join(lines[start:end])
    match = re.search(r"at\s*:\s*\(\s*(-?\d+(?:\.\d+)?)\s*,\s*(-?\d+(?:\.\d+)?)\s*\)", text)
    if not match:
        return None
    x = float(match.group(1)) + dx
    y = float(match.group(2)) + dy
    replacement = f"at: ({_num(x)}, {_num(y)})"
    text = text[: match.start()] + replacement + text[match.end() :]
    return "".join(lines[:start]) + text + "".join(lines[end:])


def _num(value: float) -> str:
    return str(int(round(value)))


def _edit_text_width(source: str, label: str, minimum: int) -> str | None:
    lines = source.splitlines(keepends=True)
    span = _declaration_span(lines, label)
    if span is None:
        return None
    start, end = span
    text = "".join(lines[start:end])
    width = str(minimum + 2)
    pattern = re.compile(r"text_max_width\s*:\s*\d+(?:\.\d+)?")
    if pattern.search(text):
        text = pattern.sub(f"text_max_width: {width}", text, count=1)
    else:
        match = re.search(r"(at\s*:\s*\([^)]*\))", text)
        if not match:
            return None
        text = text[: match.start()] + f"text_max_width: {width}, " + text[match.start() :]
    return "".join(lines[:start]) + text + "".join(lines[end:])


def _insert_reveal(source: str, snippet: str) -> str | None:
    keyframe = re.search(r"(?m)^#\S*[^\n]*\n", source)
    if keyframe is None:
        return None
    insertion = f"  {snippet.strip()}\n"
    if insertion in source:
        return None
    position = keyframe.end()
    return source[:position] + insertion + source[position:]


def _insert_reveal_after_declaration(source: str, label: str, snippet: str) -> str | None:
    """Insert an entrance after the actor's declaration.

    A reveal inserted at the first keyframe is wrong when the actor is declared
    in a later keyframe. Keeping the call beside the declaration also preserves
    the keyframe that owns the actor (and any opacity seed it carries). When the
    label has no declaration spanning a keyframe (generated chart labels), there
    is no safe mechanical insertion point.
    """
    lines = source.splitlines(keepends=True)
    span = _declaration_span(lines, label)
    if span is None:
        return None
    start, end = span
    if not any(re.match(r"^#\S*[^\n]*$", line.rstrip("\n")) for line in lines[: start + 1]):
        return _insert_reveal(source, snippet)
    indent = lines[start][: len(lines[start]) - len(lines[start].lstrip())]
    insertion = f"{indent}{snippet.strip()}\n"
    if insertion in source:
        return None
    return "".join(lines[:end]) + insertion + "".join(lines[end:])


def _marker_comment(marker: str) -> str:
    text = marker.strip()
    if not text.startswith("//"):
        text = f"// {text}"
    return text.replace("<reason>", "declared layout").strip()


def _insert_marker(source: str, label: str, marker: str) -> str | None:
    lines = source.splitlines(keepends=True)
    start = _line_index(lines, label)
    if start is None:
        return None
    comment = _marker_comment(marker)
    for index in range(max(0, start - 5), start):
        if lines[index].strip() == comment:
            return None
    lines.insert(start, comment + "\n")
    return "".join(lines)


def _unhide_opacity(source: str) -> str | None:
    stripped = source.replace(", opacity: 0", "")
    stripped = re.sub(r"(?m)^(\s*)opacity\s*:\s*0(?:\.0)?\s*,?\s*\n", "", stripped)
    return stripped if stripped != source else None


def _drop_assignment(source: str, target: str, prop: str) -> str | None:
    needle = f"{target}.{prop}"
    lines = source.splitlines(keepends=True)
    kept = [line for line in lines if needle not in line]
    if len(kept) == len(lines):
        return None
    return "".join(kept)


def _fix_build_error(source: str, message: str) -> str | None:
    match = re.search(
        r"Assignment property '([^']+)' on '([^']+)' is not part", message
    )
    if match:
        prop, target = match.group(1), match.group(2)
        return _drop_assignment(source, target, prop)
    if "expected property, found '{'" in message:
        if "{{" not in source:
            return None
        return source.replace("{{", "{", 1)
    return None


def _fix_overflow(source: str, anchor: dict) -> str | None:
    target = anchor.get("target")
    snippet = (anchor.get("fix") or {}).get("snippet") or ""
    match = re.search(r"raise text_max_width to at least (\d+)", snippet)
    if not target or not match:
        return None
    return _edit_text_width(source, target, int(match.group(1)))


def _fix_clipped(source: str, anchor: dict) -> str | None:
    target = anchor.get("target")
    snippet = (anchor.get("fix") or {}).get("snippet") or ""
    if not target:
        return None
    match = re.search(r"clips ([^.]+)", snippet)
    if not match:
        return None
    dx = dy = 0.0
    margin = 8.0
    for direction, amount in re.findall(r"(left|right|top|bottom) \+(\d+)px", match.group(1)):
        value = float(amount) + margin
        if direction == "left":
            dx += value
        elif direction == "right":
            dx -= value
        elif direction == "top":
            dy += value
        else:
            dy -= value
    if dx == 0 and dy == 0:
        return None
    return _edit_at(source, target, dx, dy)


# The audit offset separates the reported pair but leaves a small residual
# overlap for tall shapes.  Amplifying it clears the pair in one round without
# reading any reference layout.
OVERLAP_CLEARANCE_SCALE = 2.0


def _fix_overlap(source: str, anchor: dict) -> str | None:
    snippet = (anchor.get("fix") or {}).get("snippet") or ""
    match = re.search(
        r"move `([^`]+)` by offset:\s*\(\s*(-?\d+(?:\.\d+)?)\s*,\s*(-?\d+(?:\.\d+)?)\s*\)",
        snippet,
    )
    if not match:
        return None
    dx = float(match.group(2)) * OVERLAP_CLEARANCE_SCALE
    dy = float(match.group(3)) * OVERLAP_CLEARANCE_SCALE
    return _edit_at(source, match.group(1), dx, dy)


def apply_rules(brief: Brief, source: str) -> tuple[str, list[dict], list[dict]]:
    """Apply deterministic brief-driven edits.

    Returns ``(source, consumed_structured_fixes, message_derived_fixes)``.
    Build errors expose no structured ``fix`` object; when their message is
    enough to identify the edit we record that separately rather than counting
    it as structured-fix actionability.
    """
    anchors = sorted(
        brief.anchors,
        key=lambda anchor: (
            RULE_PRIORITY.get(anchor.get("code", ""), 99),
            anchor.get("source_line") or 0,
        ),
    )
    current = source
    consumed: list[dict] = []
    message_derived: list[dict] = []
    for anchor in anchors:
        code = anchor.get("code", "")
        fix = anchor.get("fix") or {}
        kind = fix.get("kind")
        edited: str | None = None
        if code == "build.error":
            edited = _fix_build_error(current, anchor.get("message") or "")
        elif code == "build.never-revealed" and kind == "add_reveal":
            edited = _insert_reveal(current, fix.get("snippet") or "")
        elif code == "actor.opacity-never-positive" and kind == "add_reveal":
            target = anchor.get("target")
            snippet = fix.get("snippet") or ""
            edited = (
                _insert_reveal_after_declaration(current, target, snippet) if target else None
            )
        elif code == "text.overflow" and kind == "resize_or_wrap":
            edited = _fix_overflow(current, anchor)
        elif code == "actor.clipped" and kind == "reposition":
            edited = _fix_clipped(current, anchor)
        elif code in {"text.occluded", "text.occluded-full"} and kind == "reposition_or_zorder":
            marker = fix.get("marker")
            target = anchor.get("target")
            if marker and target:
                edited = _insert_marker(current, target, marker)
            elif target:
                edited = _edit_at(current, target, 0.0, 40.0)
        elif code == "overlap.undeclared" and kind == "separate_or_waive":
            edited = _fix_overlap(current, anchor)
        elif code == "frame.blank" and kind == "check_visibility":
            edited = _unhide_opacity(current)
        if edited is None or edited == current:
            continue
        current = edited
        if kind in SUPPORTED_FIX_KINDS:
            consumed.append(
                {
                    "code": code,
                    "target": anchor.get("target"),
                    "kind": kind,
                    "applicability": fix.get("applicability"),
                }
            )
        elif code == "build.error":
            message_derived.append(
                {
                    "code": code,
                    "target": anchor.get("target"),
                    "message": (anchor.get("message") or "").strip().splitlines()[0][:160],
                }
            )
    return current, consumed, message_derived


# ---------------------------------------------------------------------------
# Case measurement
# ---------------------------------------------------------------------------


def _round_record(round_no: int, brief: Brief) -> dict:
    return {
        "round": round_no,
        "passed": brief.passed,
        "failed_stage": brief.failed_stage,
        "errors": brief.errors,
        "warnings": brief.warnings,
        "blocking": brief.blocking,
        "tier": brief.raw.get("tier"),
        "gpu_unavailable": bool(brief.raw.get("gpu_unavailable")),
        "codes": list(brief.codes),
        "blocking_codes": _blocking_codes(brief),
        "anchors": len(brief.anchors),
        "next_action": brief.raw.get("next_action"),
        "brief_bytes": brief.brief_bytes,
        "estimated_tokens": brief.estimated_tokens,
    }


def _repair_relevant(brief: Brief, expected: Iterable[str]) -> bool:
    wanted = set(expected)
    return any(
        anchor.get("code") in wanted and not anchor.get("waived_by")
        for anchor in brief.anchors
    )


def _injected_codes_in(brief: Brief, expected: Iterable[str]) -> list[dict]:
    wanted = set(expected)
    return [a for a in brief.anchors if a.get("code") in wanted]


def _blocking_key(brief: Brief) -> tuple[int, int]:
    # Lower is better.  A build-stage failure wins ties against a parseable
    # scene with the same raw blocking count because it exposes less.
    return (brief.blocking, 0 if brief.failed_stage == "build" else 1)


def _blocking_codes(brief: Brief) -> list[str]:
    return sorted(
        {
            anchor.get("code")
            for anchor in brief.anchors
            if anchor.get("severity") in {"error", "warning"}
        }
        - {""}
    )


def measure_case(case: Case, binary: Path, root: Path) -> dict:
    clean = (SCENES_DIR / case.scene).read_text()
    injected = case.inject(clean)
    case_dir = root / case.case_id
    case_dir.mkdir(parents=True, exist_ok=True)

    source = injected
    rounds: list[dict] = []
    briefs: list[Brief] = []
    consumed_by_round: dict[int, list[dict]] = {}
    message_by_round: dict[int, list[dict]] = {}
    best_index: int | None = None
    best_brief: Brief | None = None
    rollback = False
    rollback_reason: str | None = None
    rollback_restored = False

    for round_no in range(1, MAX_ROUNDS + 1):
        round_dir = case_dir / f"round-{round_no}"
        source_dir = round_dir / "source"
        source_dir.mkdir(parents=True, exist_ok=True)
        scene_path = source_dir / case.scene
        scene_path.write_text(source)
        run_dir = round_dir / "runs"
        brief = run_audit(
            binary,
            scene_path,
            run_dir,
            candidates=case.candidates,
            normalize_root=root,
        )
        if brief.failed_stage != "build" and (
            brief.raw.get("tier") != "deep" or brief.raw.get("gpu_unavailable")
        ):
            raise BenchmarkError(
                "deep audit unavailable; run the benchmark inside `nix develop` "
                f"(tier={brief.raw.get('tier')!r}, gpu_unavailable={brief.raw.get('gpu_unavailable')!r})"
            )
        rounds.append(_round_record(round_no, brief))
        briefs.append(brief)
        if best_brief is None or _blocking_key(brief) < _blocking_key(best_brief):
            best_index = round_no - 1
            best_brief = brief

        if brief.passed and not _repair_relevant(brief, case.expected_codes):
            break
        if round_no == MAX_ROUNDS:
            break
        edited, consumed, message_derived = apply_rules(brief, source)
        consumed_by_round[round_no] = consumed
        message_by_round[round_no] = message_derived
        if edited == source:
            break
        source = edited

    final_brief = briefs[-1]
    evaluated_rounds = len(briefs)
    final_round = evaluated_rounds
    if best_brief is not None and _blocking_key(final_brief) > _blocking_key(best_brief):
        rollback = True
        rollback_reason = (
            f"round {evaluated_rounds} blocking={final_brief.blocking} exceeded "
            f"best round {best_index + 1} blocking={best_brief.blocking}"
        )
        final_brief = best_brief
        final_round = (best_index or 0) + 1
        snapshot = best_brief.snapshot_source(case.scene)
        if snapshot is not None:
            source = snapshot
            rollback_restored = True

    first_brief = briefs[0]
    first_blocking_round = next(
        (record["round"] for record in rounds if record["blocking"] > 0 or record["failed_stage"]),
        None,
    )
    first_round_exposed = bool(
        first_brief.failed_stage == "build"
        or first_brief.errors > 0
        or first_brief.warnings > 0
    )
    first_round_observed_codes = list(first_brief.codes)
    surfaced = len(_injected_codes_in(first_brief, case.expected_codes))
    expected_set = set(case.expected_codes)
    actionable_round1 = [
        fix for fix in consumed_by_round.get(1, []) if fix.get("code") in expected_set
    ]
    message_round1 = [
        fix for fix in message_by_round.get(1, []) if fix.get("code") in expected_set
    ]

    seen_blocking: set[str] = set()
    late_discovery = False
    for record in rounds:
        blocking_codes = set(record["blocking_codes"])
        if record["round"] >= 2 and blocking_codes - seen_blocking:
            late_discovery = True
        seen_blocking |= blocking_codes

    converged = final_brief.passed and not _repair_relevant(
        final_brief, case.expected_codes
    )

    if converged:
        final_status = "converged"
        failure_reason = None
    elif final_brief.failed_stage == "build":
        final_status = "failed"
        failure_reason = "build error remained after mechanical rules"
    elif final_brief.blocking > 0:
        final_status = "failed"
        failure_reason = "blocking findings remained after mechanical rules"
    else:
        final_status = "failed"
        failure_reason = "candidate finding remained without a blocking error"

    rounds_to_converge = None
    if converged:
        rounds_to_converge = next(
            (
                index + 1
                for index, brief in enumerate(briefs)
                if brief.passed
                and not _repair_relevant(brief, case.expected_codes)
            ),
            final_round,
        )

    total_bytes = sum(brief.brief_bytes for brief in briefs)
    total_tokens = sum(brief.estimated_tokens for brief in briefs)
    return {
        "case_id": case.case_id,
        "scene": f"scenes/{case.scene}",
        "defect_type": case.defect_type,
        "candidates": case.candidates,
        "expected_codes": list(case.expected_codes),
        "round_failed": first_blocking_round,
        "final_status": final_status,
        "evaluated_rounds": evaluated_rounds,
        "final_round": final_round,
        "converged": converged,
        "rounds_to_converge": rounds_to_converge,
        "first_round_exposed": first_round_exposed,
        "first_round_observed_codes": first_round_observed_codes,
        "late_discovery": late_discovery,
        "exposed_codes": list(
            sorted({code for brief in briefs for code in brief.codes if code in EVALUATED_CODES})
        ),
        "surface_repair_findings": surfaced,
        "actionable_fixes": actionable_round1,
        "actionable_fix_count": len(actionable_round1),
        "message_derived_fixes": message_round1,
        "message_derived_fix_count": len(message_round1),
        "rollback_triggered": rollback,
        "rollback_restored": rollback_restored,
        "rollback_reason": rollback_reason,
        "failure_reason": failure_reason,
        "brief_bytes": total_bytes,
        "estimated_tokens": total_tokens,
        "rounds": rounds,
    }

# ---------------------------------------------------------------------------
# Metrics and baseline documents
# ---------------------------------------------------------------------------


def _rate(numerator: int, denominator: int) -> float:
    if denominator == 0:
        return 0.0
    return round(numerator / denominator, 4)


def compute_metrics(cases: list[dict]) -> dict:
    total = len(cases)
    exposed = sum(1 for case in cases if case["first_round_exposed"])
    late_denominator = sum(1 for case in cases if case["round_failed"] is not None)
    late = sum(1 for case in cases if case["late_discovery"])
    converged = [case for case in cases if case["converged"]]
    surfaced = sum(case["surface_repair_findings"] for case in cases)
    actionable = sum(case["actionable_fix_count"] for case in cases)
    message_derived = sum(case["message_derived_fix_count"] for case in cases)
    total_bytes = sum(case["brief_bytes"] for case in cases)
    total_tokens = sum(case["estimated_tokens"] for case in cases)
    rounds = [case["rounds_to_converge"] for case in converged if case["rounds_to_converge"]]
    coverage: dict[str, int] = {}
    for case in cases:
        coverage[case["defect_type"]] = coverage.get(case["defect_type"], 0) + 1
    return {
        "total_cases": total,
        "first_round_exposure_rate": _rate(exposed, total),
        "late_discovery_rate": _rate(late, late_denominator),
        "late_discovery_cases": late,
        "late_discovery_denominator": late_denominator,
        "rule_actionability_rate": _rate(actionable, surfaced),
        "actionable_surfaced_findings": actionable,
        "surface_repair_findings": surfaced,
        "message_derived_fix_count": message_derived,
        "convergence_rate": _rate(len(converged), total),
        "converged_cases": len(converged),
        "mean_convergence_rounds": round(sum(rounds) / len(rounds), 4) if rounds else 0.0,
        "max_rounds": MAX_ROUNDS,
        "defect_coverage": dict(sorted(coverage.items())),
        "observable_token_cost": {
            "total_brief_bytes": total_bytes,
            "total_estimated_tokens": total_tokens,
            "mean_brief_bytes_per_case": round(total_bytes / total, 2) if total else 0.0,
            "mean_estimated_tokens_per_case": round(total_tokens / total, 2) if total else 0.0,
        },
    }


def build_baseline(cases: list[dict]) -> dict:
    ordered = sorted(cases, key=lambda case: case["case_id"])
    return {
        "schema_version": 1,
        "benchmark": "repair-rounds",
        "description": (
            "Deterministic defect injection and pure-rule repair baseline for "
            "animatix audit --tier deep --brief."
        ),
        "max_rounds": MAX_ROUNDS,
        "audit_args": [
            "audit",
            "<scene>",
            "--tier",
            "deep",
            "--brief",
            "--anchors",
            str(ANCHOR_LIMIT),
            "--run-dir",
            "<tmp>",
        ],
        "candidate_args": ["--candidates"],
        "candidate_note": (
            "Only the overlap.undeclared case requests Info-level candidates; "
            "other cases leave candidate noise out of the brief."
        ),
        "defect_classes": sorted({case["defect_type"] for case in ordered}),
        "metrics": compute_metrics(ordered),
        "cases": ordered,
    }


def render_baseline_markdown(baseline: dict) -> str:
    metrics = baseline["metrics"]
    token = metrics["observable_token_cost"]
    lines = [
        "# Repair-rounds baseline",
        "",
        "Generated by `benchmarks/repair-rounds/run.py`. The file contains no wall-clock",
        "timestamps and no temporary paths; two independent runs must produce identical",
        "metrics and case outcomes.",
        "",
        "## Reproduce",
        "",
        "```sh",
        "nix develop --command cargo build --bin animatix",
        "nix develop --command python3 benchmarks/repair-rounds/run.py \\",
        "  --animatix ./target/debug/animatix --write-baseline --verify-repeatability",
        "```",
        "",
        "## Metrics",
        "",
        "| Metric | Value |",
        "| --- | --- |",
        f"| total cases | {metrics['total_cases']} |",
        f"| first-round exposure rate | {metrics['first_round_exposure_rate']:.2%} |",
        f"| late discovery rate | {metrics['late_discovery_rate']:.2%} |",
        f"| rule actionability rate | {metrics['rule_actionability_rate']:.2%} |",
        f"| message-derived repairs | {metrics['message_derived_fix_count']} |",
        f"| convergence rate | {metrics['convergence_rate']:.2%} |",
        f"| mean convergence rounds | {metrics['mean_convergence_rounds']} |",
        f"| max rounds | {metrics['max_rounds']} |",
        f"| total brief bytes | {token['total_brief_bytes']} |",
        f"| total estimated tokens | {token['total_estimated_tokens']} |",
        f"| mean brief bytes / case | {token['mean_brief_bytes_per_case']} |",
        f"| mean estimated tokens / case | {token['mean_estimated_tokens_per_case']} |",
        "",
        "## Defect coverage",
        "",
        "| Defect class | Cases |",
        "| --- | --- |",
    ]
    for defect, count in metrics["defect_coverage"].items():
        lines.append(f"| `{defect}` | {count} |")
    lines += [
        "",
        "## Cases",
        "",
        "| Case | Scene | Defect | Rounds | Final | Rounds to converge | Rollback |",
        "| --- | --- | --- | --- | --- | --- | --- |",
    ]
    for case in baseline["cases"]:
        lines.append(
            "| `{case}` | `{scene}` | `{defect}` | {rounds} | {final} | {converge} | {rollback} |".format(
                case=case["case_id"],
                scene=case["scene"],
                defect=case["defect_type"],
                rounds=case["final_round"],
                final=case["final_status"],
                converge=case["rounds_to_converge"] if case["rounds_to_converge"] is not None else "-",
                rollback="yes" if case["rollback_triggered"] else "no",
            )
        )
    failures = [case for case in baseline["cases"] if case["final_status"] != "converged"]
    lines += ["", "## Known non-converged cases", ""]
    if failures:
        for case in failures:
            lines.append(
                f"- `{case['case_id']}`: {case['failure_reason']} "
                f"(first blocking round {case['round_failed']})."
            )
    else:
        lines.append("- None.")
    lines += [
        "",
        "Only the `overlap.undeclared` case requests candidate anchors (`--candidates`)",
        "so Info-level overlap findings are observable without adding unrelated candidate",
        "noise to every other case. Brief bytes are measured from the normalized brief",
        "JSON; estimated tokens use `ceil(normalized_stdout_bytes / 4)`. Run-directory,",
        "receipt, storyboard and source-snapshot paths are replaced by `<tmp>` before",
        "measuring, so repeated runs are byte-identical.",
        "",
    ]
    return "\n".join(lines)


def write_baseline(baseline: dict) -> None:
    BASELINE_JSON.write_text(json.dumps(baseline, indent=2, sort_keys=True) + "\n")
    BASELINE_MD.write_text(render_baseline_markdown(baseline))


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def measure_suite(binary: Path) -> dict:
    cases = build_cases()
    with tempfile.TemporaryDirectory(prefix="animatix-repair-rounds-") as temp:
        root = Path(temp)
        measured = [measure_case(case, binary, root) for case in cases]
    return build_baseline(measured)


def _summary_text(baseline: dict) -> str:
    metrics = baseline["metrics"]
    token = metrics["observable_token_cost"]
    return (
        f"cases={metrics['total_cases']} "
        f"exposure={metrics['first_round_exposure_rate']:.2%} "
        f"actionability={metrics['rule_actionability_rate']:.2%} "
        f"convergence={metrics['convergence_rate']:.2%} "
        f"mean_rounds={metrics['mean_convergence_rounds']} "
        f"brief_bytes={token['total_brief_bytes']} "
        f"estimated_tokens={token['total_estimated_tokens']}"
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--animatix", help="path to the animatix binary")
    parser.add_argument(
        "--write-baseline",
        action="store_true",
        help="write baseline.json and BASELINE.md",
    )
    parser.add_argument(
        "--verify-repeatability",
        action="store_true",
        help="run the full suite twice and require identical metrics and outcomes",
    )
    args = parser.parse_args(argv)

    try:
        binary = resolve_animatix(args.animatix)
        baseline = measure_suite(binary)
        if args.verify_repeatability:
            second = measure_suite(binary)
            if json.dumps(baseline, sort_keys=True) != json.dumps(second, sort_keys=True):
                print("repeatability: FAILED (metrics or outcomes differ)", file=sys.stderr)
                return 1
            print("repeatability: ok")
        if args.write_baseline:
            write_baseline(baseline)
            print(f"wrote {BASELINE_JSON.relative_to(REPO_ROOT)}")
            print(f"wrote {BASELINE_MD.relative_to(REPO_ROOT)}")
        print(_summary_text(baseline))
    except BenchmarkError as error:
        print(f"repair-rounds: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
