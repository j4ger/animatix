#!/usr/bin/env bash
# Static UI only: does not build or rewrite the independently verified SDK.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$root"
export ASTRO_TELEMETRY_DISABLED=1
node --input-type=module -e 'const [a,b,c]=process.versions.node.split(".").map(Number); if(a<22 || (a===22 && (b<23 || (b===23&&c<4)))) throw Error("site requires Node >=22.23.4; enter the pinned Nix shell")'

site_inputs_digest() {
  python3 - "$root" <<'PY'
import hashlib, sys
from pathlib import Path

root = Path(sys.argv[1])
h = hashlib.sha256()
targets = [
    root / "web/logo.svg",
    root / "examples/manifest.json",
    root / "web/app/package.json",
    root / "web/app/package-lock.json",
    root / "web/app/tsconfig.json",
    root / "web/app/astro.config.mjs",
    root / "web/app/astro.config.ts",
    root / "web/app/src",
    root / "web/app/public",
    root / "web/content",
    root / "web/runtime/runtime-manifest.json",
    root / "web/tools/site",
]
files = []
for t in targets:
    if t.is_file():
        files.append(t)
    elif t.is_dir():
        for p in sorted(t.rglob("*")):
            if p.is_file() and "__pycache__" not in p.parts:
                files.append(p)
for p in sorted(set(files)):
    rel = p.relative_to(root).as_posix()
    h.update(rel.encode("utf-8"))
    h.update(b"\0")
    h.update(p.read_bytes())
    h.update(b"\0")
print(h.hexdigest())
PY
}

stamp_file="web/app/dist/.animatix-site-build.sha256"
inputs_hash="$(site_inputs_digest)"
build_mode="full"
if [ "${ANIMATIX_SITE_BUILD_FAST:-0}" = "1" ]; then
  build_mode="fast"
fi
if [ "${ANIMATIX_REUSE_SITE_BUILD:-0}" = "1" ]   && [ -f "web/app/dist/site-manifest.json" ]   && [ -f "$stamp_file" ]; then
  cached_stamp="$(cat "$stamp_file")"
  if [ "$cached_stamp" = "full:$inputs_hash" ] || { [ "$build_mode" = "fast" ] && [ "$cached_stamp" = "fast:$inputs_hash" ]; }; then
    echo "site-build: reusing verified web/app/dist (mode=$build_mode, inputs digest unchanged)"
    python3 web/tools/site/site-check.py web/app/dist
    exit 0
  fi
fi

if [ "${ANIMATIX_SITE_BUILD_FAST:-0}" != "1" ]; then
  python3 web/tools/site/site-check-test.py
fi

app_lock_stamp="web/app/node_modules/.animatix-lock.sha256"
app_lock_hash="$(sha256sum web/app/package-lock.json | awk '{print $1}')"
if [ ! -d web/app/node_modules ] || [ ! -f "$app_lock_stamp" ] || [ "$(cat "$app_lock_stamp")" != "$app_lock_hash" ]; then
  npm --prefix web/app ci --no-audit --no-fund
  printf '%s\n' "$app_lock_hash" > "$app_lock_stamp"
fi

if [ "${ANIMATIX_SITE_BUILD_FAST:-0}" != "1" ]; then
  npm --prefix web/app run check
  npm --prefix web/app test
fi
npm --prefix web/app run build
python3 web/tools/site/site-check.py web/app/dist --write-manifest
printf '%s:%s\n' "$build_mode" "$inputs_hash" > "$stamp_file"

if [ "${ANIMATIX_SITE_BUILD_FAST:-0}" != "1" ]; then
  # Exercise project Pages paths in every site gate, without replacing the chosen
  # deployment output. This is static path validation, not a browser GPU test.
  # Astro moves prerender assets with rename(), so the scratch output must
  # share a filesystem with the checkout (Nix TMPDIR may be a different mount).
  mkdir -p target
  base_output="$(mktemp -d "$root/target/site-base.XXXXXX")"
  trap 'rm -rf "$base_output"' EXIT
  SITE_BASE=/animatix/ npm --prefix web/app run build -- --outDir "$base_output"
  SITE_BASE=/animatix/ python3 web/tools/site/site-check.py "$base_output"
fi
