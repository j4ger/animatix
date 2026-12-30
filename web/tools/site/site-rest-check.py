#!/usr/bin/env python3
"""Check that every scene the site plays rests on a composition.

An `<amx-player autoplay loop>` cycle is `duration` + `hold`: the finished frame
sits on screen for `hold` seconds, then the embed dissolves it into the next
cycle. A closing beat that fades the cast out therefore erases the figure for
the whole rest of the loop — the reader is left holding an empty plate. The
embed's own dissolve already does what such a cascade was written to do.

This script renders the held frame and the fullest frame of every scene the
pages embed, and fails when the held frame drops far below the plateau:

    web/tools/site/site-rest-check.py            # every scene the site plays
    web/tools/site/site-rest-check.py web/content/scenes/first-move   # only paths under this prefix

`animatix audit --format facts` is the instrument, so the numbers are the
percentages of ink coverage per frame.

A scene may opt out with a marker in its own source, which the script prints
rather than skipping silently, so an exemption stays auditable:

    // rest-check: exempt - <why this one may rest on an empty plate>
    // layout: allow-rest - <why this one may rest on an empty plate>

That is for figures whose resting frame is *meant* to be the page behind them
(the home page's full-bleed hero), not for a bordered figure the reader is meant
to take something away from.

A multi-scene plate rests on its **last** scene, so that scene is the plateau:
comparing its closing title card with the walkthrough's densest act (a plot, the
hero figure) would fail every plate that ends on a deliberately sparser closing
figure, even though nothing was erased.

What this cannot see, on purpose: the measurement is whole-frame coverage, so it
catches a closing beat that erases *the cast* (the defect it was written for) and
is blind to one that erases a single actor sitting on busy pixels behind it — a
backdrop-filter card's own heading can vanish here and the frame keeps its ink, because
`measure`'s ink coverage measures the coverage of the actor's bounds, not
its own pixels. Isolating one actor needs a per-actor render, which the engine
does not offer. Figures where that matters are accepted by eye and recorded in
`docs/history.md`.
"""

from __future__ import annotations

import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[3] / "web"
BIN = pathlib.Path(__file__).resolve().parents[3] / "target" / "debug" / "animatix"

# The held frame must keep at least this much of the plateau's coverage.
REST_FLOOR = 0.35

# Scenes rewritten under web/DESIGN.md §1 carry `// house-style: <note>` and are
# held to a stricter contract: the held frame is the fullest composition, and
# the FIRST frame already carries ink (no fade-from-black openings). The marker
# makes the rollout staged — legacy plates keep the old floor until they are
# rewritten and opt in — and auditable, because the marker lives in the scene.
HOUSE_FLOOR = 0.80
# Absolute, not a ratio: the open rule forbids a BLACK first frame, and a dense
# diagram's plateau would make any honest titled stage fail a ratio test (a
# 44%-ink blueprint resting on a 7%-ink lit title stage is compliant, not a
# defect). 5% whole-frame ink is a lit room; a fade-from-black measures ~0.
FIRST_FLOOR = 5.0


def house_style(path: pathlib.Path) -> str | None:
    """The note of a scene rewritten under the house style, if it declares one."""
    m = re.search(r"(?m)^//\s*house-style:\s*(.+)$", path.read_text())
    return m.group(1).strip() if m else None


def players() -> list[pathlib.Path]:
    """Canonical authored scenes; Astro lazily creates players at runtime.

    Do not rediscover an obsolete site by scanning raw HTML. The source
    directory is also copied byte-for-byte and validated by site-check.
    """
    manifest_path = ROOT.parent / "examples/manifest.json"
    if manifest_path.is_file():
        manifest = json.loads(manifest_path.read_text())
        return sorted(ROOT.parent / "examples" / e["entry"] for e in manifest["entries"] if e.get("public_scene"))
    return sorted((ROOT / "content/scenes").glob("*.amx"))


def timeline_info(path: pathlib.Path) -> tuple[float, list[tuple[float, float, int]]]:
    """The cycle length and the scene table of a plate.

    A row carries `(start, duration, transition_ms_into_next)`. The transition
    into the *last* scene is on the previous row, so the final scene's own
    content starts after it — until then the outgoing scene is still on screen,
    and sampling the cross-fade would call the walkthrough's densest act the
    closing scene's plateau.
    """
    data = audit_facts(path, "fast", [0.0])
    target = (data or {}).get("target") or {}
    duration = target.get("duration_s")
    total = float(duration) if isinstance(duration, (int, float)) and duration > 0 else 0.0
    if total <= 0:
        m = re.search(r"\bduration:\s*([0-9.]+)\s*(ms|s)?\b", path.read_text())
        if m:
            val = float(m.group(1))
            total = val / 1000.0 if m.group(2) == "ms" else val
    scenes = []
    for scene in target.get("scenes") or []:
        start = scene.get("start_s")
        length = scene.get("duration_s")
        if not isinstance(start, (int, float)) or not isinstance(length, (int, float)):
            continue
        transition = scene.get("transition") or {}
        transition_ms = transition.get("duration_ms")
        scenes.append((float(start), float(length),
                       int(transition_ms) if isinstance(transition_ms, (int, float)) else 0))
    return total, scenes


def audit_facts(path: pathlib.Path, tier: str, times: list[float] | None = None) -> dict | None:
    """Measured facts from the unified `audit --format facts` surface."""
    if not BIN.is_file():
        return None
    args = [str(BIN), "audit", str(path), "--format", "facts"]
    if tier == "fast":
        args.append("--no-gpu")
    elif tier == "deep":
        args.append("--deep")
    if times:
        args += ["--at", ",".join(f"{t:.2f}" for t in times)]
    proc = subprocess.run(args, capture_output=True, text=True)
    if proc.returncode != 0 or not proc.stdout:
        return None
    try:
        return json.loads(proc.stdout)
    except ValueError:
        return None


_CUE_ABS_RE = re.compile(r"^\s*#((?:\d+(?:\.\d+)?|\.\d+)(ms|s))\b(?:\s*\[([^\]]*)\])?\s*(?://.*)?$")
_CUE_REL_PREV_RE = re.compile(r"^\s*#\+(\d+(?:\.\d+)?|\.\d+)(ms|s)\b(?:\s*\[([^\]]*)\])?\s*(?://.*)?$")
_CUE_REL_END_RE = re.compile(r"^\s*#>(?:(-)?((?:\d+(?:\.\d+)?|\.\d+)(ms|s)))?(?:\s*\[([^\]]*)\])?\s*(?://.*)?$")
_DUR_TOKEN_RE = re.compile(r"^((?:\d+(?:\.\d+)?|\.\d+))(ms|s)$")


def _to_ms(raw: str, unit: str) -> int:
    return round(float(raw) * (1 if unit == "ms" else 1000))


def _strip_comment(line: str) -> str:
    quote: str | None = None
    escaped = False
    for idx, ch in enumerate(line):
        if quote is not None:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == quote:
                quote = None
        elif ch in ('"', "'"):
            quote = ch
        elif ch == "/" and line[idx + 1 : idx + 2] == "/":
            return line[:idx]
    return line


def _parse_modifier_bracket(bracket: str) -> tuple[int | None, int]:
    dur_ms: int | None = None
    delay_ms = 0
    for part in bracket.split(","):
        item = part.strip()
        if not item:
            continue
        if ":" in item:
            key, val = (s.strip() for s in item.split(":", 1))
            if key == "duration" and (m := _DUR_TOKEN_RE.match(val)):
                dur_ms = _to_ms(m.group(1), m.group(2))
            elif key == "delay" and (m := _DUR_TOKEN_RE.match(val)):
                delay_ms = _to_ms(m.group(1), m.group(2))
        elif dur_ms is None and (m := _DUR_TOKEN_RE.match(item)):
            dur_ms = _to_ms(m.group(1), m.group(2))
    return dur_ms, delay_ms


def _extract_statement_timing(line: str, block_default_dur_ms: int | None) -> tuple[int, int] | None:
    code = _strip_comment(line).strip()
    if not code:
        return None
    if code.endswith("]"):
        depth = 0
        quote: str | None = None
        escaped = False
        open_idx = -1
        for idx, ch in enumerate(code):
            if quote is not None:
                if escaped:
                    escaped = False
                elif ch == "\\":
                    escaped = True
                elif ch == quote:
                    quote = None
            elif ch in ('"', "'"):
                quote = ch
            elif ch == "[":
                if depth == 0:
                    open_idx = idx
                depth += 1
            elif ch == "]":
                depth -= 1
        if depth == 0 and open_idx >= 0:
            before = code[:open_idx].rstrip()
            if "=" in before or before.endswith(")"):
                dur_ms, delay_ms = _parse_modifier_bracket(code[open_idx + 1 : -1])
                return (dur_ms if dur_ms is not None else (block_default_dur_ms or 0)), delay_ms
    dur_m = re.search(r"\bduration\s*:\s*((?:\d+(?:\.\d+)?|\.\d+))(ms|s)\b", code)
    delay_m = re.search(r"\bdelay\s*:\s*((?:\d+(?:\.\d+)?|\.\d+))(ms|s)\b", code)
    if dur_m or delay_m:
        dur_ms = _to_ms(dur_m.group(1), dur_m.group(2)) if dur_m else (block_default_dur_ms or 0)
        delay_ms = _to_ms(delay_m.group(1), delay_m.group(2)) if delay_m else 0
        return dur_ms, delay_ms
    if block_default_dur_ms is not None and ("=" in code or code.endswith(")")):
        return block_default_dur_ms, 0
    return None


def beats(path: pathlib.Path) -> list[float]:
    times: set[float] = set()
    prev_start_ms = 0
    prev_max_end_ms = 0
    active_start_ms: int | None = None
    active_max_end_ms = 0
    active_default_dur_ms: int | None = None
    in_multiline: str | None = None

    for line in path.read_text().splitlines():
        stripped = line.strip()
        if in_multiline is not None:
            if in_multiline in stripped:
                in_multiline = None
            continue
        if "$$" in stripped and stripped.count("$$") % 2 == 1:
            in_multiline = "$$"
        elif 'r#"' in stripped and '"#' not in stripped:
            in_multiline = '"#'

        start_ms: int | None = None
        bracket: str | None = None
        if m := _CUE_ABS_RE.match(line):
            raw = m.group(1)
            unit = m.group(2)
            start_ms = _to_ms(raw[: -len(unit)], unit)
            bracket = m.group(3)
        elif m := _CUE_REL_PREV_RE.match(line):
            start_ms = prev_start_ms + _to_ms(m.group(1), m.group(2))
            bracket = m.group(3)
        elif m := _CUE_REL_END_RE.match(line):
            prev_end = active_max_end_ms if active_start_ms is not None else prev_max_end_ms
            if m.group(2):
                raw = m.group(2)
                unit = m.group(3)
                offset_ms = _to_ms(raw[: -len(unit)], unit)
                start_ms = max(0, prev_end + (-offset_ms if m.group(1) == "-" else offset_ms))
            else:
                start_ms = max(0, prev_end)
            bracket = m.group(4)

        if start_ms is not None:
            if active_start_ms is not None:
                prev_start_ms = active_start_ms
                prev_max_end_ms = active_max_end_ms
            active_start_ms = start_ms
            active_max_end_ms = start_ms
            active_default_dur_ms = _parse_modifier_bracket(bracket)[0] if bracket else None
            times.add(round(start_ms / 1000.0, 4))
            continue

        if active_start_ms is not None:
            if timing := _extract_statement_timing(line, active_default_dur_ms):
                dur_ms, delay_ms = timing
                active_max_end_ms = max(active_max_end_ms, active_start_ms + delay_ms + dur_ms)

    return sorted(times)


def measure(path: pathlib.Path, times: list[float]) -> dict[float, float]:
    data = audit_facts(path, "visual", times)
    if data is None:
        return {}   # 与原实现一致：无测量结果会让 check() 报 "no measurements"
    return {
        round(float(f["time_s"]), 2): float(f["ink_fraction"]) * 100.0
        for f in data.get("frames", [])
        if f.get("ink_fraction") is not None
    }


def exemption(path: pathlib.Path) -> str | None:
    """The reason a scene is allowed to rest on an empty plate, if it declares one."""
    text = path.read_text()
    if m := re.search(r"(?m)^//\s*rest-check:\s*exempt\s+-\s+(.+)$", text):
        return m.group(1).strip()
    if m := re.search(r"(?m)^//\s*layout:\s*allow-rest\s+-\s+(.+)$", text):
        return m.group(1).strip()
    return None


def check(path: pathlib.Path) -> list[str]:
    rel = path.relative_to(ROOT.parent)
    duration, scenes = timeline_info(path)
    if duration <= 0:
        return [f"{rel}: no duration found"]
    held = round(duration - 0.05, 2)
    if len(scenes) > 1:
        # A plate holds on its *last* scene. Comparing that frame with the
        # densest moment of the whole walkthrough (the hero act, a plot) fails
        # every plate that ends on a deliberately sparser closing figure, even
        # though nothing was erased. The plateau is therefore the last scene's
        # own peak. Sample it directly: `#Ns` stamps are scene-local, so
        # shifting them into absolute time conflates the acts.
        start, length, _ = scenes[-1]
        # The transition into the last scene lives on the previous row; the
        # outgoing act owns that window, not the closing figure.
        content_start = start + scenes[-2][2] / 1000.0
        content_start = min(content_start, held)
        end = min(start + length, duration)
        samples = [
            round(content_start + i * 0.5, 2)
            for i in range(int((end - content_start) / 0.5) + 1)
        ]
        samples = sorted({*samples, round(content_start, 2), held, 0.0})
    else:
        stamp = [t for t in beats(path) if t <= duration + 0.01]
        # Sample the whole arc so the plateau is the real peak, not one beat's guess.
        samples = sorted({0.0, *stamp, round(duration / 2, 2), held})
    ink = measure(path, samples)
    if not ink:
        return [f"{rel}: verify produced no measurements"]

    peak = max(ink.values())
    problems: list[str] = []
    floor = HOUSE_FLOOR if house_style(path) else REST_FLOOR
    # A sparse closing title card is a composition too: with a 1% floor its
    # 0.7% text could be erased to 0 and still be skipped as "nearly blank".
    if peak > 0.1 and ink.get(held, 0.0) < floor * peak:
        problems.append(
            f"{rel}: the held frame is {ink[held]:.1f}% ink against a {peak:.1f}% "
            f"plateau — a closing beat erases the cast "
            f"(floor {floor:.2f}, dur={duration:.2f}s)"
        )
    # House-style §1: ink at t=0, measured absolutely (see FIRST_FLOOR). A
    # fade-from-black opening measures near zero here, which is exactly the
    # defect the rule exists to kill.
    if house_style(path) and ink.get(0.0, 0.0) < FIRST_FLOOR:
        problems.append(
            f"{rel}: the first frame is {ink.get(0.0, 0.0):.1f}% ink — below the "
            f"{FIRST_FLOOR:.1f}% lit-stage floor, so the scene opens on black "
            f"(house-style §1)"
        )
    return problems


def main() -> int:
    prefixes = sys.argv[1:]
    scenes = players()
    if prefixes:
        scenes = [s for s in scenes if any(p in str(s) for p in prefixes)]
    if not scenes:
        print("no scenes matched", file=sys.stderr)
        return 2
    failures: list[str] = []
    exempt: list[str] = []
    house: list[str] = []
    for scene in scenes:
        if why := exemption(scene):
            exempt.append(f"{scene.relative_to(ROOT.parent)}: {why}")
            continue
        if note := house_style(scene):
            house.append(f"{scene.relative_to(ROOT.parent)}: {note}")
        for problem in check(scene):
            print(problem)
            failures.append(problem)
    for note in exempt:
        print(f"exempt (declared by the scene): {note}")
    for note in house:
        print(f"house-style (rest floor {HOUSE_FLOOR:.2f} + first frame >= {FIRST_FLOOR:.1f}% ink): {note}")
    status = "FAIL" if failures else "ok"
    print(
        f"\n{status}: {len(scenes)} canonical scenes checked, "
        f"{len(failures)} resting-composition violation(s)"
    )
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
