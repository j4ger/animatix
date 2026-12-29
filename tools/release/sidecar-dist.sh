#!/usr/bin/env bash
# Pure-sidecar cross-platform distribution builder and nightly change detector.
# Invoked via `tools/ci/ci.sh gate <name>` so workflows and local release checks
# share a single source of truth.
set -euo pipefail

APPIMAGETOOL_VERSION="1.9.1"
APPIMAGETOOL_URL="https://github.com/AppImage/appimagetool/releases/download/${APPIMAGETOOL_VERSION}/appimagetool-x86_64.AppImage"
APPIMAGETOOL_SHA256="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"

workspace_version() {
  sed -nE '/^\[workspace\.package\]/,/^\[/s/^version = "([^"]+)".*/\1/p' Cargo.toml | head -1
}


mcp_smoke_check() {
  local bin="$1"
  python3 - "$bin" << 'PY'
import json, subprocess, sys

bin_path = sys.argv[1]

# 1. Verify --print-config JSON and TOML outputs
cfg_json = subprocess.check_output([bin_path, "mcp", "--print-config", "--format", "json"], text=True, encoding="utf-8")
parsed = json.loads(cfg_json)
assert "animatix" in parsed.get("mcpServers", {}), f"missing mcpServers.animatix: {parsed}"

cfg_toml = subprocess.check_output([bin_path, "mcp", "--print-config", "--headless", "--format", "toml"], text=True, encoding="utf-8")
assert "[mcp_servers.animatix]" in cfg_toml and "--headless" in cfg_toml, f"bad toml config: {cfg_toml}"

# 2. Verify live MCP stdio JSON-RPC handshake + tools/list + resources/list with clean fd-1
payload = "\n".join([
    json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}),
    json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    json.dumps({"jsonrpc": "2.0", "id": 3, "method": "resources/list"}),
]) + "\n"
proc = subprocess.run(
    [bin_path, "mcp", "--headless"],
    input=payload,
    text=True,
    encoding="utf-8",
    capture_output=True,
    timeout=30,
    check=True,
)
lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
assert len(lines) == 3, f"expected 3 JSON-RPC response lines, got {len(lines)}: {proc.stdout!r}"
resps = [json.loads(ln) for ln in lines]
assert resps[0]["result"]["protocolVersion"] == "2025-03-26"
tools = resps[1]["result"]["tools"]
resources = resps[2]["result"]["resources"]
assert len(tools) == 7, f"expected 7 MCP tools, got {len(tools)}"
assert len(resources) == 10, f"expected 10 MCP resources, got {len(resources)}"
print(f"MCP smoke OK ({bin_path}): {len(tools)} tools, {len(resources)} resources")
PY
}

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
    cargo build --locked --profile dist \
      -p animatix-cli --bin animatix \
      -p animatix-lsp --bin animatix-lsp \
      -p animatix-gui --bin animatix-gui

    target/dist/animatix --version
    mcp_smoke_check target/dist/animatix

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
    install -m 0644 crates/animatix-gui/assets/icon.png "$appdir/io.github.j4ger.animatix.png"
    install -m 0644 crates/animatix-gui/assets/icon.png \
      "$appdir/usr/share/icons/hicolor/256x256/apps/io.github.j4ger.animatix.png"
    ln -sf io.github.j4ger.animatix.png "$appdir/.DirIcon"

    cat > "$appdir/AppRun" << 'APPRUN'
#!/bin/sh
set -eu
HERE="$(dirname "$(readlink -f "$0")")"
export APPDIR="$HERE"
export APPIMAGE_ORIG_LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}"
exec "$HERE/usr/bin/animatix-gui" "$@"
APPRUN
    chmod 0755 "$appdir/AppRun"

    appimagetool_bin="$(mktemp /tmp/appimagetool.XXXXXX)"
    trap 'rm -f "$appimagetool_bin"' EXIT
    curl -fsSL -o "$appimagetool_bin" "$APPIMAGETOOL_URL"
    echo "${APPIMAGETOOL_SHA256}  ${appimagetool_bin}" | sha256sum -c -
    chmod +x "$appimagetool_bin"
    ARCH=x86_64 "$appimagetool_bin" --appimage-extract-and-run \
      "$appdir" "dist/Animatix-Studio-${label}-x86_64.AppImage"
    chmod 0755 "dist/Animatix-Studio-${label}-x86_64.AppImage"
    ;;

  linux-aarch64)
    label="${LABEL:?LABEL is required}"
    cargo build --locked --profile dist \
      -p animatix-cli --bin animatix \
      -p animatix-lsp --bin animatix-lsp

    target/dist/animatix --version
    mcp_smoke_check target/dist/animatix

    mkdir -p dist stage-cli
    cp target/dist/animatix target/dist/animatix-lsp stage-cli/
    tar -C stage-cli -czf "dist/animatix-${label}-aarch64-unknown-linux-gnu.tar.gz" animatix animatix-lsp
    ;;

  macos)
    label="${LABEL:?LABEL is required}"
    target="${TARGET:?TARGET is required}"
    version="$(workspace_version)"
    [ -n "$version" ] || { echo "error: could not read workspace version from Cargo.toml" >&2; exit 1; }

    cargo build --locked --profile dist --target "$target" \
      -p animatix-cli --bin animatix \
      -p animatix-lsp --bin animatix-lsp \
      -p animatix-gui --bin animatix-gui

    host_arch="$(uname -m)"
    if { [ "$host_arch" = arm64 ] && [ "$target" = aarch64-apple-darwin ]; } || \
       { [ "$host_arch" = x86_64 ] && [ "$target" = x86_64-apple-darwin ]; }; then
      "target/${target}/dist/animatix" --version
      mcp_smoke_check "target/${target}/dist/animatix"
    fi

    python3 tools/release/native-package-check.py macos "target/${target}/dist"

    rm -rf stage-cli "stage-dmg/Animatix Studio.app" "stage-dmg/Applications"
    mkdir -p dist stage-cli stage-dmg
    cp "target/${target}/dist/animatix" "target/${target}/dist/animatix-lsp" stage-cli/
    tar -C stage-cli -czf "dist/animatix-${label}-${target}.tar.gz" animatix animatix-lsp

    python3 crates/animatix-gui/tools/packaging/package-macos.py \
      "target/${target}/dist/animatix-gui" \
      "stage-dmg/Animatix Studio.app" \
      "$version"
    python3 crates/animatix-gui/tools/packaging/platform-icon-check.py macos "stage-dmg/Animatix Studio.app"
    ln -sf /Applications "stage-dmg/Applications"
    hdiutil create -volname "Animatix Studio" \
      -srcfolder stage-dmg \
      -ov -format UDZO \
      "dist/Animatix-Studio-${label}-${target}.dmg"
    ;;

  windows-x86_64)
    label="${LABEL:?LABEL is required}"
    export RUSTFLAGS="-C target-feature=+crt-static"
    cargo build --locked --profile dist \
      -p animatix-cli --bin animatix \
      -p animatix-lsp --bin animatix-lsp \
      -p animatix-gui --bin animatix-gui

    target/dist/animatix.exe --version
    mcp_smoke_check target/dist/animatix.exe
    python3 tools/release/native-package-check.py windows target/dist
    python3 crates/animatix-gui/tools/packaging/platform-icon-check.py windows target/dist/animatix-gui.exe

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
    ;;

  bundle-checksums)
    bundle_dir="${1:-bundle}"
    [ -d "$bundle_dir" ] || { echo "error: bundle directory not found: $bundle_dir" >&2; exit 2; }
    cp tools/release/install.sh tools/release/install.ps1 "$bundle_dir/"
    if [ -d ".agents/skills" ]; then
      skills_label="${LABEL:-$(workspace_version)}"
      tar -C .agents -czf "${bundle_dir}/animatix-skills-${skills_label}.tar.gz" skills
    fi
    (
      cd "$bundle_dir"
      rm -f SHA256SUMS.txt
      LC_ALL=C sha256sum * > SHA256SUMS.txt
      cat SHA256SUMS.txt
    )
    ;;

  *)
    echo "usage: sidecar-dist.sh <nightly-check-changes|linux-x86_64|linux-aarch64|macos|windows-x86_64|bundle-checksums>" >&2
    exit 2
    ;;
esac
