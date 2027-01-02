#!/usr/bin/env bash
# preflight.sh — zero-Nix local pre-push / pre-PR quality gate for Animatix.
#
# Runs every shell=none PR gate, incremental rustfmt on changed Rust files,
# fast Node unit/controller tests when web/ files changed, and path-triggered
# reminders for generated docs. Works both inside and outside `nix develop`.
#
# Usage:
#   tools/ci/preflight.sh [--base <git-ref>] [--help]
#
# Enable fast staged pre-commit + full pre-push hooks once per clone:
#   git config core.hooksPath tools/git-hooks
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

# Auto-migrate clones still pointing core.hooksPath at the retired .githooks root dir.
if [[ -d .git || -f .git ]]; then
  current_hooks="$(git config --local --get core.hooksPath 2>/dev/null || true)"
  if [[ "$current_hooks" == ".githooks" || "$current_hooks" == "./.githooks" ]]; then
    git config --local core.hooksPath tools/git-hooks
    echo "NOTE preflight: migrated git core.hooksPath (.githooks -> tools/git-hooks)" >&2
  fi
fi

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
TOUCHED_PROPS=0
TOUCHED_WEB_APP=0
TOUCHED_WEB_RUNTIME=0

for f in "${ALL_CHANGED[@]}"; do
  if [[ "$f" == *.rs && "$f" != crates/vendor/* && -f "$f" ]]; then
    CHANGED_RS+=("$f")
  fi
  case "$f" in
    crates/animatix-core/src/property*|crates/animatix-core/src/builtins*|crates/animatix/src/timeline/property_registry*|crates/animatix/src/timeline/projection*|docs/properties.md|docs/primitives.md|web/app/src/generated/api-reference.json)
      TOUCHED_PROPS=1
      ;;
  esac
  case "$f" in
    web/app/*)
      TOUCHED_WEB_APP=1
      ;;
    web/embed/*|web/tools/*)
      TOUCHED_WEB_RUNTIME=1
      ;;
  esac
done

resolve_rustfmt() {
  if command -v rustfmt >/dev/null 2>&1 && rustfmt --version >/dev/null 2>&1; then
    command -v rustfmt
    return 0
  fi
  if command -v rustup >/dev/null 2>&1 && rustup which --toolchain stable rustfmt >/dev/null 2>&1; then
    rustup which --toolchain stable rustfmt
    return 0
  fi
  return 1
}

if (( ${#CHANGED_RS[@]} > 0 )); then
  if RUSTFMT_BIN="$(resolve_rustfmt)"; then
    echo "── preflight: rustfmt --config-path rustfmt.toml --edition 2024 --check (${#CHANGED_RS[@]} file(s))"
    "$RUSTFMT_BIN" --config-path "$root/rustfmt.toml" --edition 2024 --check "${CHANGED_RS[@]}"
  else
    echo "WARN preflight: rustfmt not on PATH; skipping format check for ${#CHANGED_RS[@]} changed .rs file(s)" >&2
  fi
fi

# 3. Fast Node unit & UI controller checks when web/ files changed.
node_ge_22() {
  command -v node >/dev/null 2>&1 || return 1
  node -e 'const [maj,min]=process.versions.node.split(".").map(Number);process.exit(maj>22||(maj===22&&min>=23)?0:1)' >/dev/null 2>&1
}

if (( TOUCHED_WEB_RUNTIME )); then
  if node_ge_22; then
    echo "── preflight: web embed & runtime unit checks"
    node "$root/web/tools/check-embed-globals.mjs"
    node --test "$root/web/tools/runtime.test.mjs" "$root/web/tools/test/player-fit-and-layout.test.mjs"
  else
    echo "WARN preflight: Node >= 22.23 not on PATH; skipping web runtime unit checks" >&2
  fi
fi

if (( TOUCHED_WEB_APP )); then
  if node_ge_22 && [[ -d "$root/web/app/node_modules" ]]; then
    echo "── preflight: web/app unit & UI controller tests"
    npm --prefix "$root/web/app" test --silent
  else
    echo "WARN preflight: Node >= 22.23 or web/app/node_modules unavailable; skipping web/app unit checks" >&2
  fi
fi

if (( TOUCHED_PROPS )); then
  echo "HINT preflight: property/projection files changed — verify generated tables before opening a PR:"
  echo "     cargo xtask sync-docs --check"
fi

echo "preflight: ok"
