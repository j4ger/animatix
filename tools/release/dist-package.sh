#!/usr/bin/env bash
# Package web release artifacts (`site`, `web-sdk`, and `npm-sdk`).
# Native cross-platform binaries are packaged by `tools/release/sidecar-dist.sh`.
#
# Usage: tools/release/dist-package.sh <site|web-sdk|npm-sdk>
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

platform="${1:?usage: dist-package.sh <site|web-sdk|npm-sdk>}"

dist="$root/dist"
mkdir -p "$dist"

version() {
  sed -nE '/^\[workspace\.package\]/,/^\[/s/^version = "([^"]+)".*/\1/p' Cargo.toml | head -1
}

V="$(version)"
if [ -z "$V" ]; then
  echo "error: no [workspace.package] version in Cargo.toml" >&2
  exit 1
fi
if [ -n "${ANIMATIX_RELEASE_VERSION:-}" ]; then
  want="${ANIMATIX_RELEASE_VERSION#v}"
  if [ "$want" != "$V" ]; then
    echo "error: building for tag '$ANIMATIX_RELEASE_VERSION' but the manifests say $V." >&2
    echo "       Commit the explicit version update and finalized notes before tagging." >&2
    exit 1
  fi
fi

NAME_V="v${V}"
if [ -n "${ANIMATIX_RELEASE_LABEL:-}" ]; then
  NAME_V="$ANIMATIX_RELEASE_LABEL"
fi

case "$platform" in
  site)
    bash web/tools/site/site-artifact.sh _site --zip "dist/animatix-${NAME_V}-site.zip"
    ;;
  web-sdk)
    node web/tools/sdk.mjs verify web/runtime --release --current --commit "$(git rev-parse HEAD)" --version "$V"
    stage="target/web-sdk-package"
    rm -rf "$stage"
    mkdir -p "$stage"
    cp -RL web/runtime/. "$stage/"
    node web/tools/sdk.mjs verify "$stage" --release
    name="animatix-${NAME_V}-web-sdk.zip"
    rm -f "$dist/$name"
    (cd "$stage" && zip -qrX "$dist/$name" .)
    echo "wrote dist/$name"
    ;;
  npm-sdk)
    node web/tools/build/pack-npm.mjs \
      --runtime web/runtime \
      --stage target/npm-player-package \
      --out-dir "$dist" \
      --version "$V"
    ;;
  *)
    echo "error: unknown web artifact target: $platform (expected site|web-sdk|npm-sdk)" >&2
    exit 2
    ;;
esac

ls -la "$dist"
