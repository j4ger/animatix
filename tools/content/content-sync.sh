#!/usr/bin/env bash
# Check the AMX import closure, font provenance, template SSOT, installer parity, and SDK integrity.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

FAILED=0
fail() { echo "FAIL: $*" >&2; FAILED=1; }
ok() { echo "ok: $*"; }

# Scene imports are real source dependencies, not an embedded engine catalog.
python3 tools/content/check-scene-imports.py || fail "scene import graph is incomplete"
python3 web/tools/site/test-site-source-contracts.py || fail "site source contract regression"

# ── 2. examples/ boundary & test-decoupling guardrails ───────────────────────
python3 tools/content/content-catalog.py --check >/dev/null || fail "examples/manifest.json or content catalog check failed"
python3 - << 'PY' || fail "crates/ unit test decoupling guardrail violated"
import re, subprocess, sys
from pathlib import Path

allowlist = {
    "crates/animatix-analyzer/tests/broken_corpus.rs",
    "crates/animatix-cli/tests/public_scenes_invariants.rs",
    "crates/animatix-syntax/tests/roundtrip_examples.rs",
    "crates/animatix-syntax/tests/formatter_preservation.rs",
}
files = subprocess.check_output(
    ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", "crates/*.rs", "crates/**/*.rs"],
).decode().split("\0")
pat = re.compile(r'"[^"]*(?:web/content/|(?<!animatix/)examples/(?:showcase|labs|learn|reference|comparisons|lib|assets|spatial|expressions|manim)/)[^"]*"')
bad = []
for rel in files:
    if not rel or rel in allowlist or "/examples/" in rel:
        continue
    p = Path(rel)
    if not p.is_file():
        continue
    for lineno, line in enumerate(p.read_text().splitlines(), 1):
        stripped = line.lstrip()
        if stripped.startswith("//"):
            continue
        if pat.search(line):
            bad.append(f"{rel}:{lineno}: {stripped}")
if bad:
    print("Non-allowlisted crates/ Rust files must not reference examples/ or web/content/:", file=sys.stderr)
    print("\n".join(bad), file=sys.stderr)
    sys.exit(1)
PY


# ── 3. one font hash table ────────────────────────────────────────────────────
FONTS_README=crates/animatix-text/assets/fonts/README.md
script_hashes=$(sed -nE 's/^\s*\["([^"]+)"\]="([0-9a-f]{64})".*/\1 \2/p' web/tools/build/refresh-fonts.sh | sort)
readme_hashes=$(sed -nE 's/^\s*\|\s*([A-Za-z0-9_.-]+\.ttf)\s*\|\s*`([0-9a-f]{64})`\s*\|.*/\1 \2/p' "$FONTS_README" | sort)
if [ -z "$script_hashes" ]; then
  fail "could not read the hash table out of web/tools/build/refresh-fonts.sh — the format changed, update this check"
elif [ -z "$readme_hashes" ]; then
  fail "could not read the hash table out of $FONTS_README — the format changed, update this check"
elif [ "$script_hashes" = "$readme_hashes" ]; then
  ok "font SHA-256 table agrees between refresh-fonts.sh and assets/fonts/README.md ($(printf '%s\n' "$script_hashes" | wc -l) faces)"
else
  fail "font SHA-256 tables disagree:"
  diff <(printf '%s\n' "$script_hashes") <(printf '%s\n' "$readme_hashes") | sed 's/^/       /' >&2 || true
fi

# ── 4. skill templates match delivery/ single source of truth ──────────────────
python3 - << 'PY' || fail "skill asset templates drifted from crates/animatix-render/src/delivery/"
import sys
from pathlib import Path

delivery = Path("crates/animatix-render/src/delivery")
skill_tpls = sorted(Path(".agents/skills/animatix-scene/assets/templates").glob("*.amx"))
if not skill_tpls:
    print("No .amx files found under .agents/skills/animatix-scene/assets/templates/", file=sys.stderr)
    sys.exit(1)

mismatches = []
for tpl in skill_tpls:
    src = delivery / tpl.name
    if not src.is_file():
        mismatches.append(f"{tpl}: missing canonical source {src}")
    elif tpl.read_bytes() != src.read_bytes():
        mismatches.append(f"{tpl}: differs from {src}")

if mismatches:
    print("Skill templates must match crates/animatix-render/src/delivery/ byte-for-byte:", file=sys.stderr)
    print("\n".join(mismatches), file=sys.stderr)
    sys.exit(1)
print(f"ok: {len(skill_tpls)} skill templates match crates/animatix-render/src/delivery/")
PY

# ── 5. installer scripts stay identical across release bundle and public site ──
for installer in install.sh install.ps1; do
  if cmp -s "tools/release/${installer}" "web/app/public/${installer}"; then
    ok "tools/release/${installer} matches web/app/public/${installer}"
  else
    fail "tools/release/${installer} drifted from web/app/public/${installer}"
    diff -u "tools/release/${installer}" "web/app/public/${installer}" | sed 's/^/       /' >&2 || true
  fi
done

# ── 6. SDK size is reported directly from its verified manifest ───────────────
if [ -f web/runtime/runtime-manifest.json ]; then
  node web/tools/sdk.mjs verify web/runtime --current >/dev/null || fail "web SDK is stale or invalid"
else
  echo "SKIP: SDK size report — build web/runtime with tools/ci/ci.sh gate web-build"
fi

if [ "$FAILED" -ne 0 ]; then
  echo "=== content-sync FAILED ===" >&2
  exit 1
fi
echo "=== content-sync passed ==="
