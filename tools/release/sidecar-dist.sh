#!/usr/bin/env bash
# Pure-sidecar cross-platform distribution builder and nightly change detector.
# Invoked via `tools/ci/ci.sh gate <name>` so workflows and local release checks
# share a single source of truth.
set -euo pipefail

cmd="${1:-}"
shift || true

case "$cmd" in
  nightly-check-changes)
    platforms="${NIGHTLY_PLATFORMS:-all}"
    if [ -n "${GITHUB_OUTPUT:-}" ]; then
      echo "platforms=${platforms}" >> "$GITHUB_OUTPUT"
    fi

    if [ "${NIGHTLY_FORCE:-false}" = "true" ]; then
      echo "Build forced via workflow_dispatch."
      [ -n "${GITHUB_OUTPUT:-}" ] && echo "should_build=true" >> "$GITHUB_OUTPUT"
      exit 0
    fi

    repo="${GH_REPO:-j4ger/animatix}"
    head_sha="${GITHUB_SHA:-$(git rev-parse HEAD)}"
    last_sha=$(gh run list --repo "$repo" --workflow nightly.yml \
      --status success --branch main --limit 1 --json headSha --jq '.[0].headSha' 2>/dev/null || true)

    if [ -n "$last_sha" ] && [ "$head_sha" = "$last_sha" ]; then
      echo "No changes on main since last successful nightly ($last_sha)."
      [ -n "${GITHUB_OUTPUT:-}" ] && echo "should_build=false" >> "$GITHUB_OUTPUT"
      exit 0
    fi

    if [ -n "$last_sha" ] && git cat-file -e "${last_sha}^{commit}" 2>/dev/null; then
      relevant=$(git diff --name-only "$last_sha" "$head_sha" -- \
        'crates/' 'Cargo.toml' 'Cargo.lock' 'tools/release/' 'flake.nix' 'flake.lock' \
        '.github/workflows/reusable-dist.yml' '.github/workflows/nightly.yml')
      if [ -z "$relevant" ]; then
        echo "Commits since $last_sha only touched docs/web/non-native files; skipping nightly build."
        [ -n "${GITHUB_OUTPUT:-}" ] && echo "should_build=false" >> "$GITHUB_OUTPUT"
        exit 0
      fi
      echo "Relevant native changes detected:"
      echo "$relevant"
    fi

    [ -n "${GITHUB_OUTPUT:-}" ] && echo "should_build=true" >> "$GITHUB_OUTPUT"
    ;;

  linux-x86_64)
    label="${LABEL:?LABEL is required}"
    cargo build --profile dist \
      -p animatix-cli --bin animatix \
      -p animatix-lsp --bin animatix-lsp \
      -p animatix-gui --bin animatix-gui

    mkdir -p dist stage-cli
    cp target/dist/animatix target/dist/animatix-lsp stage-cli/
    tar -C stage-cli -czf "dist/animatix-${label}-x86_64-unknown-linux-gnu.tar.gz" animatix animatix-lsp

    appdir="$PWD/AnimatixStudio.AppDir"
    rm -rf "$appdir"
    mkdir -p "$appdir/usr/bin" \
      "$appdir/usr/share/applications" \
      "$appdir/usr/share/icons/hicolor/256x256/apps"

    install -m 0755 target/dist/animatix-gui "$appdir/usr/bin/animatix-gui"
    install -m 0644 crates/animatix-gui/tools/packaging/linux/io.github.j4ger.animatix.desktop \
      "$appdir/io.github.j4ger.animatix.desktop"
    install -m 0644 crates/animatix-gui/tools/packaging/linux/io.github.j4ger.animatix.desktop \
      "$appdir/usr/share/applications/io.github.j4ger.animatix.desktop"
    install -m 0644 crates/animatix-gui/assets/icon.png "$appdir/animatix.png"
    install -m 0644 crates/animatix-gui/assets/icon.png \
      "$appdir/usr/share/icons/hicolor/256x256/apps/animatix.png"
    ln -sf animatix.png "$appdir/.DirIcon"

    cat > "$appdir/AppRun" << 'APPRUN'
#!/bin/sh
set -eu
HERE="$(dirname "$(readlink -f "$0")")"
export APPDIR="$HERE"
export APPIMAGE_ORIG_LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}"
exec "$HERE/usr/bin/animatix-gui" "$@"
APPRUN
    chmod 0755 "$appdir/AppRun"

    curl -fsSL -o /tmp/appimagetool \
      "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
    chmod +x /tmp/appimagetool
    ARCH=x86_64 /tmp/appimagetool --appimage-extract-and-run \
      "$appdir" "dist/Animatix-Studio-${label}-x86_64.AppImage"
    chmod 0755 "dist/Animatix-Studio-${label}-x86_64.AppImage"
    ;;

  linux-aarch64)
    label="${LABEL:?LABEL is required}"
    cargo build --profile dist \
      -p animatix-cli --bin animatix \
      -p animatix-lsp --bin animatix-lsp

    mkdir -p dist stage-cli
    cp target/dist/animatix target/dist/animatix-lsp stage-cli/
    tar -C stage-cli -czf "dist/animatix-${label}-aarch64-unknown-linux-gnu.tar.gz" animatix animatix-lsp
    ;;

  macos)
    label="${LABEL:?LABEL is required}"
    target="${TARGET:?TARGET is required}"
    cargo build --profile dist --target "$target" \
      -p animatix-cli --bin animatix \
      -p animatix-lsp --bin animatix-lsp \
      -p animatix-gui --bin animatix-gui

    mkdir -p dist stage-cli stage-dmg
    cp "target/${target}/dist/animatix" "target/${target}/dist/animatix-lsp" stage-cli/
    tar -C stage-cli -czf "dist/animatix-${label}-${target}.tar.gz" animatix animatix-lsp

    python3 crates/animatix-gui/tools/packaging/package-macos.py \
      --binary "target/${target}/dist/animatix-gui" \
      --output "stage-dmg/Animatix Studio.app"
    ln -sf /Applications "stage-dmg/Applications"
    hdiutil create -volname "Animatix Studio" \
      -srcfolder stage-dmg \
      -ov -format UDZO \
      "dist/Animatix-Studio-${label}-${target}.dmg"
    ;;

  windows-x86_64)
    label="${LABEL:?LABEL is required}"
    export RUSTFLAGS="-C target-feature=+crt-static"
    cargo build --profile dist \
      -p animatix-cli --bin animatix \
      -p animatix-lsp --bin animatix-lsp \
      -p animatix-gui --bin animatix-gui

    mkdir -p dist stage-cli
    cp target/dist/animatix.exe target/dist/animatix-lsp.exe stage-cli/
    python3 -c '
import os, zipfile
label = os.environ["LABEL"]
out = f"dist/animatix-{label}-x86_64-pc-windows-msvc.zip"
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as zf:
    for name in ("animatix.exe", "animatix-lsp.exe"):
        zf.write(os.path.join("stage-cli", name), name)
'
    cp target/dist/animatix-gui.exe "dist/Animatix-Studio-${label}-x86_64.exe"
    python3 tools/release/native-package-check.py windows target/dist
    ;;

  *)
    echo "usage: sidecar-dist.sh <nightly-check-changes|linux-x86_64|linux-aarch64|macos|windows-x86_64>" >&2
    exit 2
    ;;
esac
