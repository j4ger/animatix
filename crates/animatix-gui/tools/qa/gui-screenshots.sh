#!/usr/bin/env bash
# Generate headless theme-aware widget screenshots for visual review.
#
# Usage:
#   bash crates/animatix-gui/tools/qa/gui-screenshots.sh [output-dir]
#
# Outputs PNGs under target/gui-screenshots/. Runs directly on CPU without X11,
# Wayland, or xvfb-run.

set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
cd "$root"

OUT_DIR="${1:-target/gui-screenshots}"
FEATURES="dev-screenshots"
BIN="widget-screenshot"

mkdir -p "$OUT_DIR"

TIMEOUT_CMD=()
if command -v timeout >/dev/null 2>&1; then
  TIMEOUT_CMD=(timeout 45s)
fi

RUN_CMD=(cargo run --quiet -p animatix-gui --features "$FEATURES" --bin "$BIN" --)

widgets=(overview buttons rows card section-headers field empty-state palette)
themes=(dark light)

for theme in "${themes[@]}"; do
  for widget in "${widgets[@]}"; do
    output="$OUT_DIR/${theme}-${widget}.png"
    echo "Rendering $theme/$widget -> $output"
    "${TIMEOUT_CMD[@]}" "${RUN_CMD[@]}" \
      --widget "$widget" \
      --output "$output" \
      --width 520 \
      --height 320 \
      --theme "$theme"
  done
done

echo "Screenshots written to $OUT_DIR"
