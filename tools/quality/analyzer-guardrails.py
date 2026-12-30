#!/usr/bin/env python3
"""Static architectural guardrails for animatix-analyzer and animatix-lsp.

Runs inside the `structure` gate (shell=none, Tier 1 preflight and CI Docs & Policy).
Enforces five invariants that keep the analyzer fast, single-source, and maintainable:
  1. `animatix-analyzer` must never depend on the `animatix` runtime crate.
  2. In `completer/`, only `context.rs`, `spatial.rs`, `api.rs`, and `mod.rs`
     (plus tests) may inspect `TokenKind`; candidate providers stay context-driven.
  3. Analyzer production code must emit diagnostic codes via `AnalyzerDiagnosticCode`
     (or `animatix_syntax` conversion), never raw `code: Some("...")` string literals.
  4. `workspace.rs` must never regress to raw line-based `strip_prefix("import")` scanning.
  5. `animatix-lsp` must never clone `Workspace` (`Workspace::clone` or `cached_workspace.clone()`) on the hot path.
"""

from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[2]
ANALYZER_SRC = ROOT / "crates" / "animatix-analyzer" / "src"
COMPLETER_DIR = ANALYZER_SRC / "completer"
LSP_SRC = ROOT / "crates" / "animatix-lsp" / "src"
DIAGNOSTIC_SCAN_DIRS = (
    ROOT / "crates" / "animatix-syntax" / "src",
    ANALYZER_SRC,
    LSP_SRC,
    ROOT / "crates" / "animatix-mcp" / "src",
)
I18N_EN_DIR = ROOT / "crates" / "animatix-i18n" / "locales" / "en"
I18N_ZH_DIR = ROOT / "crates" / "animatix-i18n" / "locales" / "zh-Hans"

TOKEN_ALLOWED_COMPLETER_FILES = {"context.rs", "spatial.rs", "api.rs", "mod.rs", "tests.rs"}
RAW_CODE_RE = re.compile(r'code:\s*Some\(\s*"[^"]+"')
CFG_TEST_ATTR_RE = re.compile(
    r"#\[cfg\((?:test\b|all\((?:[^()]|\([^()]*\))*\btest\b(?:[^()]|\([^()]*\))*\))\)\]"
)
WORKSPACE_CLONE_RE = re.compile(r"(?:Workspace::clone|\bcached_workspace\.clone\s*\()")
FTL_KEY_RE = re.compile(r"^([a-zA-Z0-9_-]+)\s*=")
FTL_PLACEHOLDER_RE = re.compile(r"\{\s*\$([a-zA-Z0-9_-]+)\s*\}")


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
        if part == "tests" or part.endswith("_tests"):
            return True
    return path.name == "tests.rs" or path.name.endswith("_tests.rs")


def check_no_runtime_dependency(failures: list[str]) -> None:
    cargo_toml = ROOT / "crates" / "animatix-analyzer" / "Cargo.toml"
    text = cargo_toml.read_text(encoding="utf-8")
    in_deps = False
    for lineno, line in enumerate(text.splitlines(), 1):
        stripped = line.strip()
        if stripped.startswith("["):
            in_deps = stripped in ("[dependencies]", "[dev-dependencies]", "[build-dependencies]")
            continue
        if in_deps and re.match(r"^animatix\s*=", stripped):
            failures.append(
                f"{cargo_toml.relative_to(ROOT)}:{lineno}: animatix-analyzer must not depend on runtime crate `animatix` (use ExtensionManifest instead)"
            )


def check_completer_token_containment(failures: list[str]) -> None:
    for path in sorted(COMPLETER_DIR.glob("*.rs")):
        if path.name in TOKEN_ALLOWED_COMPLETER_FILES or is_test_path(path):
            continue
        prod = strip_cfg_test(path.read_text(encoding="utf-8"))
        for lineno, line in enumerate(prod.splitlines(), 1):
            if "TokenKind" in line:
                failures.append(
                    f"{path.relative_to(ROOT)}:{lineno}: candidate provider must not inspect `TokenKind` directly (route syntax context through completer/context.rs)"
                )


def check_no_raw_diagnostic_codes(failures: list[str]) -> None:
    for scan_dir in DIAGNOSTIC_SCAN_DIRS:
        if not scan_dir.exists():
            continue
        for path in sorted(scan_dir.rglob("*.rs")):
            if is_test_path(path):
                continue
            prod = strip_cfg_test(path.read_text(encoding="utf-8"))
            for lineno, line in enumerate(prod.splitlines(), 1):
                if RAW_CODE_RE.search(line):
                    failures.append(
                        f'{path.relative_to(ROOT)}:{lineno}: use typed diagnostic code instead of raw `code: Some("...")` literal'
                    )


def check_no_raw_import_line_scan(failures: list[str]) -> None:
    workspace = ANALYZER_SRC / "workspace.rs"
    prod = strip_cfg_test(workspace.read_text(encoding="utf-8"))
    for lineno, line in enumerate(prod.splitlines(), 1):
        if 'strip_prefix("import")' in line:
            failures.append(
                f'{workspace.relative_to(ROOT)}:{lineno}: do not scan imports by raw line `strip_prefix("import")`; use ModuleGraph::file_imports or token fallback'
            )


def check_no_lsp_workspace_clone(failures: list[str]) -> None:
    for path in sorted(LSP_SRC.rglob("*.rs")):
        if is_test_path(path):
            continue
        prod = strip_cfg_test(path.read_text(encoding="utf-8"))
        for lineno, line in enumerate(prod.splitlines(), 1):
            if WORKSPACE_CLONE_RE.search(line):
                failures.append(
                    f"{path.relative_to(ROOT)}:{lineno}: do not clone `Workspace` in LSP hot path; mutate cached_workspace in place"
                )


def parse_ftl_messages(path: Path) -> dict[str, set[str]]:
    messages: dict[str, set[str]] = {}
    current_key: str | None = None
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("#") or not line.strip():
            continue
        match = FTL_KEY_RE.match(line)
        if match:
            current_key = match.group(1)
            messages[current_key] = set(FTL_PLACEHOLDER_RE.findall(line))
        elif current_key is not None and line[:1] in (" ", "\t"):
            messages[current_key].update(FTL_PLACEHOLDER_RE.findall(line))
    return messages


def check_i18n_ftl_parity(failures: list[str]) -> None:
    if not I18N_EN_DIR.exists() or not I18N_ZH_DIR.exists():
        return
    en_files = {p.relative_to(I18N_EN_DIR).as_posix(): p for p in sorted(I18N_EN_DIR.rglob("*.ftl"))}
    zh_files = {p.relative_to(I18N_ZH_DIR).as_posix(): p for p in sorted(I18N_ZH_DIR.rglob("*.ftl"))}
    for missing in sorted(set(en_files) - set(zh_files)):
        failures.append(f"crates/animatix-i18n/locales/zh-Hans/{missing}: missing translation file matching en/")
    for extra in sorted(set(zh_files) - set(en_files)):
        failures.append(f"crates/animatix-i18n/locales/zh-Hans/{extra}: extra translation file with no en/ counterpart")
    for rel in sorted(set(en_files) & set(zh_files)):
        en_msgs = parse_ftl_messages(en_files[rel])
        zh_msgs = parse_ftl_messages(zh_files[rel])
        for missing_key in sorted(set(en_msgs) - set(zh_msgs)):
            failures.append(f"crates/animatix-i18n/locales/zh-Hans/{rel}: missing message key `{missing_key}`")
        for extra_key in sorted(set(zh_msgs) - set(en_msgs)):
            failures.append(f"crates/animatix-i18n/locales/zh-Hans/{rel}: extra message key `{extra_key}`")
        for key in sorted(set(en_msgs) & set(zh_msgs)):
            if en_msgs[key] != zh_msgs[key]:
                failures.append(
                    f"crates/animatix-i18n/locales/zh-Hans/{rel}: placeholder mismatch for `{key}` (en={sorted(en_msgs[key])}, zh-Hans={sorted(zh_msgs[key])})"
                )


def main() -> int:
    failures: list[str] = []
    check_no_runtime_dependency(failures)
    check_completer_token_containment(failures)
    check_no_raw_diagnostic_codes(failures)
    check_no_raw_import_line_scan(failures)
    check_no_lsp_workspace_clone(failures)
    check_i18n_ftl_parity(failures)

    if failures:
        for item in failures:
            print(f"FAIL {item}", file=sys.stderr)
        return 1

    print("analyzer-guardrails: ok (6 invariants verified)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
