#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
bin="${ANIMATIX_BIN:-$root/target/debug/animatix}"
if [ ! -x "$bin" ]; then
    cargo build --quiet --bin animatix
fi

scenes=()
while IFS= read -r scene; do
    [ -n "$scene" ] && scenes+=("$scene")
done < <(python3 tools/quality/audit_corpus.py)

# Reference specimens and comparison examples outside the public scenes list.
for scene in examples/reference/*.amx examples/comparisons/manim/*/*.amx; do
    [ -e "$scene" ] || continue
    scenes+=("$scene")
done

# Check all Skill .amx templates and assets so skill examples stay valid in CI.
while IFS= read -r scene; do
    [ -n "$scene" ] && scenes+=("$scene")
done < <(find .agents/skills/animatix-scene/assets -name '*.amx' | sort)

if [ "${#scenes[@]}" -eq 0 ]; then
    echo "error: no scenes discovered for examples check" >&2
    exit 1
fi

printf 'Checking %d scene(s) in batch...\n' "${#scenes[@]}"
"$bin" check --format json "${scenes[@]}" | python3 -c '
import json
import sys

# Zero-hint ratchet: clean reference specimens must stay at 0 hints/info as well as 0 warnings/errors.
ZERO_HINT_SPECIMENS = {
    "examples/reference/cylinder-tip.amx",
    "examples/reference/ease-compare.amx",
    "examples/reference/give-it-a-beat.amx",
    "examples/reference/vector-field-particles.amx",
}

result = json.load(sys.stdin)
passed = bool(result.get("passed", False))
for diagnostic in result.get("errors", []):
    loc = diagnostic.get("file") or "<unknown>"
    norm_loc = loc.replace("\\", "/")
    is_zero_hint = any(
        norm_loc == item or norm_loc.endswith("/" + item)
        for item in ZERO_HINT_SPECIMENS
    )
    if diagnostic.get("severity") not in ("hint", "info") or is_zero_hint:
        print("{loc}: {severity} [{code}] {message}".format(loc=loc, **diagnostic), file=sys.stderr)
        passed = False
sys.exit(0 if passed else 1)
'
