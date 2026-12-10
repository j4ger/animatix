#!/usr/bin/env bash
# Generate or check the ratchetable audit budget.
#
# The budget freezes the current per-file error/warning counts so legacy debt
# cannot grow: a new warning fails CI, and cleaning a scene lets the budget
# shrink. Only `--update` writes; `--check` is what CI runs.
#
# Usage:
#   tools/quality/audit-budget.sh --check      # fail if any count exceeds the budget
#   tools/quality/audit-budget.sh --update     # rewrite counts from the current corpus
set -euo pipefail

MODE="check"
case "${1:-}" in
  ""|--check) MODE="check" ;;
  --update) MODE="update" ;;
  --help|-h)
    echo "usage: $0 [--check|--update]"
    exit 0
    ;;
  *)
    echo "unknown argument: $1" >&2
    exit 2
    ;;
esac

BUDGET_FILE="${ANIMATIX_AUDIT_BUDGET:-tools/quality/audit-budget.json}"
BIN="${ANIMATIX_BIN:-target/debug/animatix}"
if [ ! -x "$BIN" ]; then
  echo "missing $BIN — build it first (cargo build --bin animatix)" >&2
  exit 2
fi
mkdir -p "$(dirname "$BUDGET_FILE")"

# Use the same public scene inventory as the scene-audit gate.
scenes() {
  python3 tools/quality/audit_corpus.py
}

if [ "$MODE" = "update" ]; then
  scene_list=$(scenes) || exit 2
  # Updating mutates a shared file, so this walk must remain serial.
  while IFS= read -r scene; do
    [ -z "$scene" ] && continue
    run_dir=$(mktemp -d)
    "$BIN" audit "$scene" --tier fast --policy default \
      --run-dir "$run_dir" --budget "$BUDGET_FILE" --update-budget --format json >/dev/null || {
      status=$?
      rm -rf -- "$run_dir"
      exit "$status"
    }
    rm -rf -- "$run_dir"
    printf 'OK budget-update: %s\n' "$scene"
  done <<< "$scene_list"
  echo "budget updated: $BUDGET_FILE"
  exit 0
fi

jobs="${ANIMATIX_SCENE_AUDIT_JOBS:-2}"
if ! [[ "$jobs" =~ ^[1-4]$ ]]; then
  echo "error: ANIMATIX_SCENE_AUDIT_JOBS must be between 1 and 4" >&2
  exit 2
fi
export BIN BUDGET_FILE

audit_one() {
  local scene="$1"
  local run_dir
  run_dir=$(mktemp -d)
  if ! "$BIN" audit "$scene" --tier fast --policy default \
    --run-dir "$run_dir" --budget "$BUDGET_FILE" --format json >/dev/null; then
    rm -rf -- "$run_dir"
    echo "FAIL budget-audit: $scene" >&2
    return 1
  fi
  rm -rf -- "$run_dir"
  printf 'OK budget-audit: %s\n' "$scene"
}
export -f audit_one

# GNU xargs preserves spaces in each newline-delimited pathname and aggregates
# worker failures into a nonzero status. Checks are read-only; updates above are
# intentionally serial because every audit writes the same budget file.
if ! scenes | xargs -d '\n' -r -n 1 -P "$jobs" bash -c 'audit_one "$1"' _; then
  echo "budget-audit: one or more scene audits failed" >&2
  exit 1
fi
