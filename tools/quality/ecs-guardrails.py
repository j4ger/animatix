#!/usr/bin/env python3
"""Static ECS & SSOT anti-regression guardrails for the Animatix workspace.

Runs inside the `structure` gate (shell=none, Tier 1 preflight and CI Docs & Policy)
alongside `tools/quality/analyzer-guardrails.py`. Enforces five zero-exception invariants:
  1. Zero raw `EffectId::new("...")` string literals in production code outside
     `crates/animatix-core/src/builtins/effects/` (use typed effect ID helpers).
  2. Zero hardcoded actor-type string comparisons in production code outside
     `crates/animatix-core/src/{caps.rs, spatial.rs, property.rs, roles.rs, builtins/}`
     — covering `actor_type(...)`, `ty`, `actor_ty`, `canonical`, `canonical_ty`,
     `parent_type`, `type_name`, `name`, `self.0`, `self.name`, `info.ty`, `def.name`,
     `.eq_ignore_ascii_case("...")`, `matches!(...)`, and `match` blocks (including
     tuple heads `match (ty, ...)` and reference heads `match *ty`) against canonical
     primitive names extracted live from `info_impl.rs`.
  3. Zero duplicate SSOT property-list constants (`COUPLED_TRANSFORM_PROPS`,
     `INSTANCE_FORWARDED_PROPS`, `CAMERA_TARGET_MEMBERS`,
     `CAMERA_ALWAYS_FORBIDDEN_MEMBERS`, `SPACE3D_VIEW_KWARGS`) outside
     `crates/animatix-core/src/property.rs`.
  4. Zero raw transition full-frame-blend string matching outside
     `crates/animatix-syntax/src/transition_registry.rs`.
  5. Zero duplicate actor-type string arrays outside `crates/animatix-core/src/`
     (both named constants and slice literals `&[...]` containing >= 3 canonical
     primitive names).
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
CFG_TEST_ATTR_RE = re.compile(
    r"#\[cfg\((?:test\b|all\((?:[^()]|\([^()]*\))*\btest\b(?:[^()]|\([^()]*\))*\))\)\]"
)
BARE_TEST_ATTR_RE = re.compile(r"^\s*#\[(?:[a-zA-Z0-9_]+::)?test\]")

EFFECT_ID_RE = re.compile(r'EffectId::new\(\s*"')
SSOT_PROP_CONST_RE = re.compile(
    r"\b(?:const|static)\s+(?:COUPLED_TRANSFORM_PROPS|INSTANCE_FORWARDED_PROPS"
    r"|CAMERA_TARGET_MEMBERS|CAMERA_ALWAYS_FORBIDDEN_MEMBERS|SPACE3D_VIEW_KWARGS)\b"
)
DUPLICATE_TYPE_ARRAY_RE = re.compile(
    r"\b(?:const|static)\s+(?:CONTAINER_TYPES|TEXT_TYPES|FLOW_LAYOUT_TYPES)\b"
)
SLICE_LITERAL_RE = re.compile(r"&\[([^\]]+)\]", re.S)
FULL_FRAME_BLEND_RE = re.compile(
    r'(?:"fade"\s*\|\s*"zoom_through"|"zoom_through"\s*\|\s*"fade")'
)
MATCH_ACTOR_TYPE_HEAD_RE = re.compile(
    r"\bmatch\s+(?:"
    r"\([^)\n{]*\b(?:actor_type|ty|actor_ty|canonical|canonical_ty|parent_type|type_name|owner)\b[^)\n{]*\)"
    r"|\*?(?:[A-Za-z_][A-Za-z0-9_]*\.)?\b(?:actor_type|ty|actor_ty|canonical|canonical_ty|parent_type|type_name|owner|s)\b[^\n{]*"
    r")"
)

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


def build_actor_type_regexes() -> tuple[re.Pattern[str], re.Pattern[str], re.Pattern[str]]:
    type_alt = "|".join(re.escape(t) for t in load_builtin_actor_types())
    cmp_re = re.compile(
        rf"(?:"
        rf"(?:actor_type\([^)]*\)|actor_type(?:\(\))?(?:\.as_str\(\)|\.as_deref\(\))?"
        rf"|\*?(?:[A-Za-z_][A-Za-z0-9_]*\.)?\b(?:ty|actor_ty|canonical|canonical_ty|parent_type|type_name|actor|t|name|owner)\b(?:\.as_str\(\)|\.as_deref\(\))?"
        rf"|self\.0|self\.name(?:\.as_ref\(\)|\.as_str\(\))?"
        rf"|info\.ty(?:\.as_str\(\)|\.as_deref\(\))?|def\.name(?:\.as_ref\(\))?|actor_types\.get\([^)]*\)(?:\.as_ref\(\))?)"
        rf'\s*(?:(?:==|!=)\s*(?:Some\()?"(?:{type_alt})"|\.eq_ignore_ascii_case\(\s*"(?:{type_alt})"\s*\))'
        rf'|role_for_type\(\s*"(?:{type_alt})"\s*\)'
        rf"|matches!\s*\([^;]*(?:actor_type|\b(?:ty|actor_ty|canonical|canonical_ty|parent_type|type_name|owner)\b|info\.ty|self\.0|self\.name)[^;]*,\s*(?:Some\(\s*|\(\s*(?:Some\(\s*)?)?\"(?:{type_alt})\""
        rf")"
    )
    match_arm_re = re.compile(rf'(?:^|\||\()\s*"(?:{type_alt})"\s*(?:\||,|\)|=>|if\b)')
    quoted_type_re = re.compile(rf'"({type_alt})"')
    return cmp_re, match_arm_re, quoted_type_re


CFG_TEST_SUBMOD_RE = re.compile(
    r"""#\[cfg\((?:test\b|all\([^)]*\btest\b[^)]*\))\)\]\s*"""
    r"""(?:#\[path\s*=\s*"([^"]+)"\]\s*)?"""
    r"""(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;"""
)


def _skip_rust_token(text: str, i: int, n: int) -> tuple[int, int]:
    """Advance past strings, raw strings, comments, char literals, or one char; return (next_i, brace_delta)."""
    ch = text[i]
    # Line comment
    if ch == "/" and i + 1 < n and text[i + 1] == "/":
        j = text.find("\n", i + 2)
        return (n if j == -1 else j + 1), 0
    # Block comment (nested in Rust)
    if ch == "/" and i + 1 < n and text[i + 1] == "*":
        depth = 1
        j = i + 2
        while j + 1 < n and depth > 0:
            if text[j] == "/" and text[j + 1] == "*":
                depth += 1
                j += 2
            elif text[j] == "*" and text[j + 1] == "/":
                depth -= 1
                j += 2
            else:
                j += 1
        return j, 0
    # Raw string r#"..."# or br#"..."#
    raw_start = None
    if ch == "r" and i + 1 < n and text[i + 1] in ('"', "#"):
        raw_start = i + 1
    elif ch == "b" and i + 2 < n and text[i + 1] == "r" and text[i + 2] in ('"', "#"):
        raw_start = i + 2
    if raw_start is not None:
        hashes = 0
        j = raw_start
        while j < n and text[j] == "#":
            hashes += 1
            j += 1
        if j < n and text[j] == '"':
            close = '"' + ("#" * hashes)
            end_idx = text.find(close, j + 1)
            return (n if end_idx == -1 else end_idx + len(close)), 0
    # Normal or byte string "..." / b"..."
    if ch == '"' or (ch == "b" and i + 1 < n and text[i + 1] == '"'):
        j = i + (2 if ch == "b" else 1)
        while j < n:
            if text[j] == "\\":
                j += 2
            elif text[j] == '"':
                return j + 1, 0
            else:
                j += 1
        return n, 0
    # Char literal 'x' / '\x' / b'x' (distinguished from lifetime 'a)
    if ch == "'" or (ch == "b" and i + 1 < n and text[i + 1] == "'"):
        q = i + (1 if ch == "b" else 0)
        if q + 2 < n and text[q + 1] == "\\":
            end_q = text.find("'", q + 3)
            if end_q != -1 and end_q - q <= 10:
                return end_q + 1, 0
        elif q + 2 < n and text[q + 2] == "'":
            return q + 3, 0
        return i + 1, 0
    if ch == "{":
        return i + 1, 1
    if ch == "}":
        return i + 1, -1
    return i + 1, 0


def strip_cfg_test(text: str) -> str:
    """Blank out `#[cfg(test)]` items (`mod tests;` or `{ ... }`) while preserving line numbers."""
    out = list(text)
    pos = 0
    n = len(text)
    while True:
        match = CFG_TEST_ATTR_RE.search(text, pos)
        if match is None:
            break
        start = match.start()
        i = match.end()
        while i < n and text[i] not in ";{":
            i, _ = _skip_rust_token(text, i, n)
        if i >= n:
            break
        if text[i] == ";":
            end = i + 1
        else:
            depth = 1
            i += 1
            while i < n and depth > 0:
                i, delta = _skip_rust_token(text, i, n)
                depth += delta
            end = i
        for k in range(start, end):
            if out[k] != "\n":
                out[k] = " "
        pos = end
    return "".join(out)

def is_test_path(path: Path) -> bool:
    for part in path.parts:
        if part in {"tests", "retained_tests", "benches", "examples"} or part.endswith("_tests"):
            return True
    return path.name == "tests.rs" or path.name.endswith("_tests.rs")


def collect_cfg_test_submodule_paths(all_rs: list[Path]) -> set[Path]:
    gated: set[Path] = set()
    for path in all_rs:
        text = path.read_text(encoding="utf-8")
        base_dir = path.parent if path.name in ("lib.rs", "main.rs", "mod.rs") else path.with_suffix("")
        for explicit_rel, mod_name in CFG_TEST_SUBMOD_RE.findall(text):
            if explicit_rel:
                gated.add((path.parent / explicit_rel).resolve())
                gated.add((base_dir / explicit_rel).resolve())
            else:
                for root_dir in (path.parent, base_dir):
                    gated.add((root_dir / f"{mod_name}.rs").resolve())
                    gated.add((root_dir / mod_name / "mod.rs").resolve())
    return gated


def iter_production_rs_files() -> list[tuple[str, str]]:
    all_rs = sorted(CRATES_DIR.rglob("*.rs"))
    cfg_test_submods = collect_cfg_test_submodule_paths(all_rs)
    files: list[tuple[str, str]] = []
    for path in all_rs:
        if is_test_path(path) or path.resolve() in cfg_test_submods:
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
                    f'{rel}:{lineno}: raw `EffectId::new("...")` literal outside animatix-core builtins/effects; use typed effect ID constants/helpers'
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


def check_no_hardcoded_actor_types(
    files: list[tuple[str, str]],
    cmp_re: re.Pattern[str],
    match_arm_re: re.Pattern[str],
    failures: list[str],
) -> None:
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
    files: list[tuple[str, str]],
    quoted_type_re: re.Pattern[str],
    failures: list[str],
) -> None:
    for rel, prod in files:
        if rel.startswith("crates/animatix-core/src/"):
            continue
        for lineno, line in enumerate(prod.splitlines(), 1):
            if DUPLICATE_TYPE_ARRAY_RE.search(line):
                failures.append(
                    f"{rel}:{lineno}: duplicate actor-type string array outside `animatix-core`; query `ActorCaps` / `LayoutKind` / `TextKind` instead"
                )
        for match in SLICE_LITERAL_RE.finditer(prod):
            distinct_types = set(quoted_type_re.findall(match.group(1)))
            if len(distinct_types) >= 3:
                lineno = prod[: match.start()].count("\n") + 1
                failures.append(
                    f"{rel}:{lineno}: slice literal with >= 3 built-in actor type names ({sorted(distinct_types)}) outside `animatix-core`; query `ActorCaps` instead"
                )


def check_web_keyword_highlighter_sync(failures: list[str]) -> None:
    rust_path = ROOT / "crates" / "animatix-syntax" / "src" / "builtins.rs"
    ts_path = ROOT / "web" / "app" / "src" / "lib" / "amx-static-highlight.ts"
    if not ts_path.exists():
        return
    rust_match = re.search(
        r"pub const KEYWORDS:\s*&\[&str\]\s*=\s*&\[(.*?)\];",
        rust_path.read_text(encoding="utf-8"),
        re.S,
    )
    ts_match = re.search(
        r"KEYWORDS\s*=\s*new Set\(\[(.*?)\]\);",
        ts_path.read_text(encoding="utf-8"),
        re.S,
    )
    if rust_match is None or ts_match is None:
        failures.append("web/app/src/lib/amx-static-highlight.ts: failed to parse KEYWORDS table")
        return
    rust_kws = set(re.findall(r'"([^"]+)"', rust_match.group(1)))
    ts_flat = set(re.findall(r"""['"]([^'"]+)['"]""", ts_match.group(1)))
    expected = rust_kws | {"true", "false", "null"}
    if ts_flat != expected:
        missing = sorted(expected - ts_flat)
        extra = sorted(ts_flat - expected)
        failures.append(
            f"web/app/src/lib/amx-static-highlight.ts: KEYWORDS drifted from animatix-syntax::builtins::KEYWORDS (missing={missing}, extra={extra})"
        )


def check_no_bare_test_attrs(files: list[tuple[str, str]], failures: list[str]) -> None:
    for rel, prod in files:
        for lineno, line in enumerate(prod.splitlines(), 1):
            if BARE_TEST_ATTR_RE.match(line):
                failures.append(
                    f"{rel}:{lineno}: bare `#[test]` attribute outside `#[cfg(test)]` / `#[cfg(all(test, ...))]` module"
                )


def check_web_enum_highlighter_sync(failures: list[str]) -> None:
    ts_path = ROOT / "web" / "app" / "src" / "lib" / "amx-static-highlight.ts"
    if not ts_path.exists():
        return
    text = ts_path.read_text(encoding="utf-8")
    kw_match = re.search(r"KEYWORDS\s*=\s*new Set\(\[(.*?)\]\);", text, re.S)
    enum_match = re.search(r"ENUM_LITERALS\s*=\s*new Set\(\[(.*?)\]\);", text, re.S)
    if kw_match is None or enum_match is None:
        failures.append(
            "web/app/src/lib/amx-static-highlight.ts: failed to parse KEYWORDS or ENUM_LITERALS table"
        )
        return
    kws = set(re.findall(r"""['"]([^'"]+)['"]""", kw_match.group(1)))
    enums = set(re.findall(r"""['"]([^'"]+)['"]""", enum_match.group(1)))
    if not enums:
        failures.append("web/app/src/lib/amx-static-highlight.ts: ENUM_LITERALS is empty")
        return
    invalid = sorted(e for e in enums if not re.match(r"^[a-z][a-z0-9_]*$", e))
    if invalid:
        failures.append(
            f"web/app/src/lib/amx-static-highlight.ts: ENUM_LITERALS contains invalid snake_case identifiers ({invalid})"
        )
    overlap = sorted(enums & kws)
    if overlap:
        failures.append(
            f"web/app/src/lib/amx-static-highlight.ts: ENUM_LITERALS overlaps KEYWORDS ({overlap})"
        )
    required = {
        "linear",
        "ease_in",
        "ease_out",
        "in_out",
        "spring",
        "normal",
        "multiply",
        "screen",
        "center",
        "left",
        "right",
        "top",
        "bottom",
    }
    missing = sorted(required - enums)
    if missing:
        failures.append(
            f"web/app/src/lib/amx-static-highlight.ts: ENUM_LITERALS missing core literals ({missing})"
        )


REVIEW_STRING_SNIFF_RE = re.compile(
    r'\.contains\(\s*"__"\s*\)|\.contains\(\s*" -> "\s*\)|\.split_once\(\s*" -> "\s*\)|\.split\(\s*", "\s*\)'
)


def check_no_review_string_sniffing(files: list[tuple[str, str]], failures: list[str]) -> None:
    for rel, prod in files:
        if not rel.startswith("crates/animatix-cli/src/review/"):
            continue
        for lineno, line in enumerate(prod.splitlines(), 1):
            if REVIEW_STRING_SNIFF_RE.search(line):
                failures.append(
                    f"{rel}:{lineno}: forbidden string-sniffing heuristic in review/; use ActorProvenance/is_internal_fragment(), FrameScope, or RuleIssue.actors"
                )


def main() -> int:
    failures: list[str] = []
    files = iter_production_rs_files()
    cmp_re, match_arm_re, quoted_type_re = build_actor_type_regexes()
    check_no_raw_effect_ids(files, failures)
    check_no_hardcoded_actor_types(files, cmp_re, match_arm_re, failures)
    check_no_duplicate_ssot_property_consts(files, failures)
    check_no_raw_transition_blend_matching(files, failures)
    check_no_duplicate_actor_type_arrays(files, quoted_type_re, failures)
    check_no_bare_test_attrs(files, failures)
    check_web_keyword_highlighter_sync(failures)
    check_web_enum_highlighter_sync(failures)
    check_no_review_string_sniffing(files, failures)

    if failures:
        for item in failures:
            print(f"FAIL {item}", file=sys.stderr)
        return 1

    print("ecs-guardrails: ok (9 zero-exception invariants verified)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
