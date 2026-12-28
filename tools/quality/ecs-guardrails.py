#!/usr/bin/env python3
"""Static ECS & SSOT anti-regression guardrails for the Animatix workspace.

Runs inside the `structure` gate (shell=none, Tier 1 preflight and CI Docs & Policy)
alongside `tools/quality/analyzer-guardrails.py`. Enforces five zero-exception invariants:
  1. Zero raw `EffectId::new("...")` string literals in production code outside
     `crates/animatix-core/src/builtins/effects/` (use typed effect ID helpers).
  2. Zero hardcoded actor-type string comparisons in production code outside
     `crates/animatix-core/src/{caps.rs, spatial.rs, property.rs, roles.rs, builtins/}`
     — covering `actor_type(...)` (with or without arguments), `ty`, `actor_ty`,
     `parent_type`, `type_name`, `info.ty`, `def.name`, `matches!(...)` (including
     `Some("...")`), and `match ...actor_type...` blocks against the canonical
     primitive names extracted live from `info_impl.rs`.
  3. Zero duplicate SSOT property-list constants (`COUPLED_TRANSFORM_PROPS`,
     `INSTANCE_FORWARDED_PROPS`, `CAMERA_TARGET_MEMBERS`,
     `CAMERA_ALWAYS_FORBIDDEN_MEMBERS`, `SPACE3D_VIEW_KWARGS`) outside
     `crates/animatix-core/src/property.rs`.
  4. Zero raw transition full-frame-blend string matching outside
     `crates/animatix-syntax/src/transition_registry.rs`.
  5. Zero duplicate container/text actor-type string arrays (`CONTAINER_TYPES`,
     `TEXT_TYPES`, `FLOW_LAYOUT_TYPES`) outside `crates/animatix-core/src/`.
"""

from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[2]
CRATES_DIR = ROOT / "crates"
INFO_IMPL_PATH = ROOT / "crates" / "animatix-core" / "src" / "builtins" / "catalog" / "info_impl.rs"

PRIMITIVE_NAME_RE = re.compile(
    r'pub static [A-Z0-9_]+:\s*PrimitiveInfo\s*=\s*PrimitiveInfo::[a-z_]+\(\s*\n?\s*"([A-Z][A-Za-z0-9]+)"'
)
CFG_TEST_MOD_RE = re.compile(r'\n#\[cfg\(test\)\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+')

EFFECT_ID_RE = re.compile(r'EffectId::new\(\s*"')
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
MATCH_ACTOR_TYPE_HEAD_RE = re.compile(r'\bmatch\b[^\n{]*\bactor_type\b')

ACTOR_TYPE_EXEMPT_PREFIXES = (
    "crates/animatix-core/src/caps.rs",
    "crates/animatix-core/src/spatial.rs",
    "crates/animatix-core/src/property.rs",
    "crates/animatix-core/src/roles.rs",
    "crates/animatix-core/src/builtins/",
)


def load_builtin_actor_types() -> list[str]:
    text = INFO_IMPL_PATH.read_text(encoding="utf-8")
    names = set(PRIMITIVE_NAME_RE.findall(text))
    # Include canonical surface aliases ("Circle", "Cone") so alias matches are also caught.
    names.update({"Circle", "Cone"})
    if not names:
        raise RuntimeError(f"Failed to extract primitive names from {INFO_IMPL_PATH}")
    return sorted(names)


def build_actor_type_regexes() -> tuple[re.Pattern[str], re.Pattern[str]]:
    type_alt = "|".join(re.escape(t) for t in load_builtin_actor_types())
    cmp_re = re.compile(
        rf'(?:'
        rf'(?:actor_type\([^)]*\)|actor_type(?:\(\))?(?:\.as_str\(\)|\.as_deref\(\))?'
        rf'|\b(?:ty|actor_ty|parent_type|type_name|actor|t)\b(?:\.as_str\(\)|\.as_deref\(\))?'
        rf'|info\.ty(?:\.as_str\(\)|\.as_deref\(\))?|def\.name(?:\.as_ref\(\))?|actor_types\.get\([^)]*\)(?:\.as_ref\(\))?)'
        rf'\s*(?:==|!=)\s*(?:Some\()?"(?:{type_alt})"'
        rf'|matches!\s*\([^;]*(?:actor_type|\bty\b|actor_ty|parent_type|type_name|info\.ty)[^;]*,\s*(?:Some\(\s*)?"(?:{type_alt})"'
        rf')'
    )
    match_arm_re = re.compile(rf'(?:^|\|)\s*"(?:{type_alt})"\s*(?:\||=>|if\b)')
    return cmp_re, match_arm_re


def strip_cfg_test(text: str) -> str:
    """Drop trailing `#[cfg(test)] mod ...` blocks without truncating top-level `#[cfg(test)] use`."""
    match = CFG_TEST_MOD_RE.search(text)
    return text if match is None else text[: match.start()]


def is_test_path(path: Path) -> bool:
    for part in path.parts:
        if part in {"tests", "retained_tests", "benches", "examples"} or part.endswith("_tests"):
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


def check_no_raw_effect_ids(files: list[tuple[str, str]], failures: list[str]) -> None:
    for rel, prod in files:
        if rel.startswith("crates/animatix-core/src/builtins/effects/"):
            continue
        for lineno, line in enumerate(prod.splitlines(), 1):
            if EFFECT_ID_RE.search(line):
                failures.append(
                    f"{rel}:{lineno}: raw `EffectId::new(\"...\")` literal outside animatix-core builtins/effects; use typed effect ID constants/helpers"
                )


def find_actor_type_matches(
    prod: str, cmp_re: re.Pattern[str], match_arm_re: re.Pattern[str]
) -> list[int]:
    lines_matched: list[int] = []
    in_actor_match = False
    brace_depth = 0

    for lineno, line in enumerate(prod.splitlines(), 1):
        stripped = line.strip()
        if stripped.startswith("//"):
            continue

        matched = bool(cmp_re.search(line))
        if in_actor_match:
            if not matched and match_arm_re.search(stripped):
                matched = True
            brace_depth += line.count("{") - line.count("}")
            if brace_depth <= 0:
                in_actor_match = False
                brace_depth = 0
        elif MATCH_ACTOR_TYPE_HEAD_RE.search(line):
            depth = line.count("{") - line.count("}")
            if depth > 0:
                in_actor_match = True
                brace_depth = depth

        if matched:
            lines_matched.append(lineno)

    return lines_matched


def check_no_hardcoded_actor_types(files: list[tuple[str, str]], failures: list[str]) -> None:
    cmp_re, match_arm_re = build_actor_type_regexes()
    for rel, prod in files:
        if rel.startswith(ACTOR_TYPE_EXEMPT_PREFIXES):
            continue
        for lineno in find_actor_type_matches(prod, cmp_re, match_arm_re):
            failures.append(
                f"{rel}:{lineno}: hardcoded actor-type string match; query `ActorCaps`, `ShapeKind`, `LayoutKind`, `TextKind`, `MediaKind`, `PlotKind`, or `SpatialRole` instead"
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
    check_no_hardcoded_actor_types(files, failures)
    check_no_duplicate_ssot_property_consts(files, failures)
    check_no_raw_transition_blend_matching(files, failures)
    check_no_duplicate_actor_type_arrays(files, failures)

    if failures:
        for item in failures:
            print(f"FAIL {item}", file=sys.stderr)
        return 1

    print("ecs-guardrails: ok (5 zero-exception invariants verified)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
