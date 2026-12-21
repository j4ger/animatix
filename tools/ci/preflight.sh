#!/usr/bin/env bash
# preflight.sh — fast (<5s), zero-Nix pre-commit / pre-push gate for Animatix.
#
# Runs every shell=none PR gate plus incremental rustfmt on changed Rust files
# and path-triggered reminders for generated docs (e.g. docs/properties.md).
# Works both inside and outside `nix develop`.
#
# Usage:
#   tools/ci/preflight.sh [--base <git-ref>] [--help]
#
# Enable automatically on every `git push`:
#   git config core.hooksPath .githooks
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

BASE_REF=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --base)
      [[ $# -ge 2 ]] || { echo "error: --base requires a git ref" >&2; exit 2; }
      BASE_REF="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "usage: tools/ci/preflight.sh [--base <git-ref>] [--help]" >&2
      exit 2
      ;;
  esac
done

# 1. All shell=none PR gates (structure, doc-links, ci-policy-tests, content-sync, workflows)
bash "$root/tools/ci/ci.sh" gate structure doc-links ci-policy-tests content-sync workflows

# Resolve comparison base for incremental checks.
if [[ -z "$BASE_REF" ]]; then
  if git rev-parse --verify --quiet origin/main >/dev/null 2>&1; then
    BASE_REF="origin/main"
  elif git rev-parse --verify --quiet HEAD~1 >/dev/null 2>&1; then
    BASE_REF="HEAD~1"
  fi
fi

changed_files() {
  {
    if [[ -n "$BASE_REF" ]]; then
      git diff --name-only --diff-filter=ACMRTUXB "$BASE_REF"...HEAD 2>/dev/null || true
    fi
    git diff --name-only --diff-filter=ACMRTUXB 2>/dev/null || true
    git diff --cached --name-only --diff-filter=ACMRTUXB 2>/dev/null || true
    git ls-files --others --exclude-standard 2>/dev/null || true
  } | sort -u
}

mapfile -t ALL_CHANGED < <(changed_files)

# 2. Incremental rustfmt --check on changed Rust files (skipping crates/vendor/**).
CHANGED_RS=()
for f in "${ALL_CHANGED[@]}"; do
  [[ "$f" == *.rs ]] || continue
  [[ "$f" == crates/vendor/* ]] && continue
  [[ -f "$f" ]] || continue
  CHANGED_RS+=("$f")
done

if (( ${#CHANGED_RS[@]} > 0 )); then
  if command -v rustfmt >/dev/null 2>&1; then
    echo "── preflight: rustfmt --config-path rustfmt.toml --edition 2024 --check (${#CHANGED_RS[@]} file(s))"
    rustfmt --config-path "$root/rustfmt.toml" --edition 2024 --check "${CHANGED_RS[@]}"
  else
    echo "WARN preflight: rustfmt not on PATH; skipping format check for ${#CHANGED_RS[@]} changed .rs file(s)" >&2
  fi
fi

# 3. Path-triggered reminders for generated docs and cross-crate checks.
TOUCHED_PROPS=0
for f in "${ALL_CHANGED[@]}"; do
  case "$f" in
    crates/animatix-core/src/property*|crates/animatix-core/src/builtins*|crates/animatix/src/timeline/property_registry*|crates/animatix/src/timeline/projection*|docs/properties.md|docs/primitives.md|web/app/src/generated/api-reference.json)
      TOUCHED_PROPS=1
      ;;
  esac
done

if (( TOUCHED_PROPS )); then
  echo "HINT preflight: property/projection files changed — verify generated tables before opening a PR:"
  echo "     cargo xtask sync-docs --check"
fi

echo "preflight: ok"
