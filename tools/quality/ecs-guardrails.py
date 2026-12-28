#!/usr/bin/env python3
"""Static ECS & SSOT anti-regression guardrails for the Animatix workspace.

Runs inside the `structure` gate (shell=none, Tier 1 preflight and CI Docs & Policy)
alongside `tools/quality/analyzer-guardrails.py`. Enforces five invariants:
  1. No raw `EffectId::new("...")` string literals in production code outside
     `crates/animatix-core/src/builtins/effects/` (use typed effect ID helpers).
  2. No new hardcoded `actor_type` string comparisons in production code outside
     `crates/animatix-core/src/{caps.rs, spatial.rs, property.rs, builtins/}`,
     enforced via a strict ratchet in `tools/quality/ecs-hygiene-allowlist.tsv`
     (new sites and stale over-budget entries both fail).
  3. No duplicate SSOT property-list constants (`COUPLED_TRANSFORM_PROPS`,
     `INSTANCE_FORWARDED_PROPS`, `CAMERA_TARGET_MEMBERS`,
     `CAMERA_ALWAYS_FORBIDDEN_MEMBERS`, `SPACE3D_VIEW_KWARGS`) outside
     `crates/animatix-core/src/property.rs`.
  4. No raw transition full-frame-blend string matching outside
     `crates/animatix-syntax/src/transition_registry.rs`.
  5. No duplicate container/text actor-type string arrays (`CONTAINER_TYPES`,
     `TEXT_TYPES`, `FLOW_LAYOUT_TYPES`) outside `crates/animatix-core/src/`.
"""

from collections import Counter
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[2]
CRATES_DIR = ROOT / "crates"
ALLOWLIST_PATH = ROOT / "tools" / "quality" / "ecs-hygiene-allowlist.tsv"

EFFECT_ID_RE = re.compile(r'EffectId::new\(\s*"')
ACTOR_TYPE_STR_RE = re.compile(
    r'(?:actor_type(?:\(\))?\s*(?:==|!=)\s*"[A-Z]'
    r'|matches!\s*\([^;]*actor_type[^;]*,\s*"[A-Z]'
    r'|as_deref\(\)\s*==\s*Some\(\s*"[A-Z])'
)
SSOT_PROP_CONST_RE = re.compile(
    r'\b(?:const|static)\s+(?:COUPLED_TRANSFORM_PROPS|INSTANCE_FORWARDED_PROPS'
    r'|CAMERA_TARGET_MEMBERS|CAMERA_ALWAYS_FORBIDDEN_MEMBERS|SPACE3D_VIEW_KWARGS)\b'
)
DUPLICATE_TYPE_ARRAY_RE = re.compile(
    r'\b(?:const|static)\s+(?:CONTAINER_TYPES|TEXT_TYPES|FLOW_LAYOUT_TYPES)\b'
)
FULL_FRAME_BLEND_RE = re.compile(
    r'(?:"fade"\s*\|\s*"zoom_through"|"zoom_through"\s*\|\s*"fade")'
)

ACTOR_TYPE_EXEMPT_PREFIXES = (
    "crates/animatix-core/src/caps.rs",
    "crates/animatix-core/src/spatial.rs",
    "crates/animatix-core/src/property.rs",
    "crates/animatix-core/src/builtins/",
)


def strip_cfg_test(text: str) -> str:
    """Drop trailing `#[cfg(test)] mod tests` blocks from production checks."""
    marker = "\n#[cfg(test)]"
    idx = text.find(marker)
    return text if idx == -1 else text[:idx]


def is_test_path(path: Path) -> bool:
    parts = set(path.parts)
    if parts & {"tests", "retained_tests", "benches", "examples"}:
        return True
    return path.name == "tests.rs" or path.name.endswith("_tests.rs")


def iter_production_rs_files() -> list[tuple[str, str]]:
    files: list[tuple[str, str]] = []
    for path in sorted(CRATES_DIR.rglob("*.rs")):
        if is_test_path(path):
            continue
        rel = path.relative_to(ROOT).as_posix()
        prod = strip_cfg_test(path.read_text(encoding="utf-8"))
        files.append((rel, prod))
    return files


def load_allowlist() -> dict[str, int]:
    allowlist: dict[str, int] = {}
    if not ALLOWLIST_PATH.exists():
        return allowlist
    for lineno, raw in enumerate(ALLOWLIST_PATH.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) != 2 or not parts[1].isdigit():
            raise ValueError(
                f"{ALLOWLIST_PATH.relative_to(ROOT)}:{lineno}: expected '<path>\\t<count>'"
            )
        allowlist[parts[0]] = int(parts[1])
    return allowlist


def check_no_raw_effect_ids(files: list[tuple[str, str]], failures: list[str]) -> None:
    for rel, prod in files:
        if rel.startswith("crates/animatix-core/src/builtins/effects/"):
            continue
        for lineno, line in enumerate(prod.splitlines(), 1):
            if EFFECT_ID_RE.search(line):
                failures.append(
                    f"{rel}:{lineno}: raw `EffectId::new(\"...\")` literal outside animatix-core builtins/effects; use typed effect ID constants/helpers"
                )


def check_actor_type_ratchet(files: list[tuple[str, str]], failures: list[str]) -> None:
    allowlist = load_allowlist()
    counts: Counter[str] = Counter()
    locations: dict[str, list[int]] = {}

    for rel, prod in files:
        if rel.startswith(ACTOR_TYPE_EXEMPT_PREFIXES):
            continue
        for lineno, line in enumerate(prod.splitlines(), 1):
            if ACTOR_TYPE_STR_RE.search(line):
                counts[rel] += 1
                locations.setdefault(rel, []).append(lineno)

    for rel, count in sorted(counts.items()):
        allowed = allowlist.get(rel, 0)
        if count > allowed:
            lines_str = ", ".join(str(n) for n in locations[rel])
            failures.append(
                f"{rel} (lines {lines_str}): found {count} hardcoded `actor_type` string match(es) (budget: {allowed}); query `ActorCaps`, `ShapeKind`, `LayoutKind`, `TextKind`, or `SpatialRole` instead"
            )

    for rel, allowed in sorted(allowlist.items()):
        actual = counts.get(rel, 0)
        if actual < allowed:
            failures.append(
                f"{ALLOWLIST_PATH.relative_to(ROOT)}: stale allowlist entry for `{rel}` (budget {allowed}, actual {actual}); tighten or remove the entry"
            )


def check_no_duplicate_ssot_property_consts(
    files: list[tuple[str, str]], failures: list[str]
) -> None:
    for rel, prod in files:
        if rel == "crates/animatix-core/src/property.rs":
            continue
        for lineno, line in enumerate(prod.splitlines(), 1):
            if SSOT_PROP_CONST_RE.search(line):
                failures.append(
                    f"{rel}:{lineno}: duplicate SSOT property table outside `crates/animatix-core/src/property.rs`"
                )


def check_no_raw_transition_blend_matching(
    files: list[tuple[str, str]], failures: list[str]
) -> None:
    for rel, prod in files:
        if rel == "crates/animatix-syntax/src/transition_registry.rs":
            continue
        for lineno, line in enumerate(prod.splitlines(), 1):
            if FULL_FRAME_BLEND_RE.search(line):
                failures.append(
                    f"{rel}:{lineno}: hard-coded full-frame-blend transition match outside `transition_registry.rs`; call `transition_registry::is_full_frame_blend`"
                )


def check_no_duplicate_actor_type_arrays(
    files: list[tuple[str, str]], failures: list[str]
) -> None:
    for rel, prod in files:
        if rel.startswith("crates/animatix-core/src/"):
            continue
        for lineno, line in enumerate(prod.splitlines(), 1):
            if DUPLICATE_TYPE_ARRAY_RE.search(line):
                failures.append(
                    f"{rel}:{lineno}: duplicate actor-type string array outside `animatix-core`; query `ActorCaps` / `LayoutKind` / `TextKind` instead"
                )


def main() -> int:
    failures: list[str] = []
    files = iter_production_rs_files()
    check_no_raw_effect_ids(files, failures)
    check_actor_type_ratchet(files, failures)
    check_no_duplicate_ssot_property_consts(files, failures)
    check_no_raw_transition_blend_matching(files, failures)
    check_no_duplicate_actor_type_arrays(files, failures)

    if failures:
        for item in failures:
            print(f"FAIL {item}", file=sys.stderr)
        return 1

    print("ecs-guardrails: ok (5 invariants verified)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
