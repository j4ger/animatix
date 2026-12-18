#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
bin="${ANIMATIX_BIN:-$root/target/debug/animatix}"
if [ ! -x "$bin" ]; then
    cargo build --quiet --bin animatix
fi
scenes="$(python3 tools/quality/audit_corpus.py)"
check_scene() {
    printf 'Checking %s\n' "$1"
    "$bin" check --format json "$@" | python3 -c '
import json
import sys

result = json.load(sys.stdin)
for diagnostic in result.get("errors", []):
    if diagnostic["severity"] not in ("hint", "info"):
        print("{severity} [{code}] {message}".format(**diagnostic), file=sys.stderr)
        result["passed"] = False
sys.exit(not result["passed"])
'
}

while IFS= read -r scene; do
    check_scene "$scene"
done <<< "$scenes"

# Standalone native examples outside the website catalog.
for scene in examples/*.amx examples/expressions/*.amx examples/spatial/*.amx examples/manim/*/*.amx; do
    [ -e "$scene" ] || continue
    check_scene "$scene"
done

# Check all Skill .amx templates and assets so skill examples stay valid in CI.
while IFS= read -r scene; do
    check_scene "$scene"
done < <(find .agents/skills/animatix-scene/assets -name '*.amx' | sort)
