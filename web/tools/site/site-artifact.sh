#!/usr/bin/env bash
# Assemble the site and release site ZIP from the same verified SDK.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$root"
out="${1:?usage: site-artifact.sh OUT [--zip NAME.zip]}"
shift
zip_name=""
while [ $# -gt 0 ]; do
  case "$1" in
    --zip) zip_name="${2:?--zip needs a filename}"; shift 2 ;;
    *) echo "error: unknown argument: $1" >&2; exit 2 ;;
  esac
done
case "/$out/" in
  //|/./|/web/|/*/../*|/*/./*) echo "error: unsafe output directory '$out'" >&2; exit 2 ;;
esac
case "$out" in /*) echo 'error: output must be relative to the repository' >&2; exit 2 ;; esac
case "$out" in
  _site|_site-*|target/*) ;;
  *) echo 'error: output must be _site, _site-* or a directory under target/' >&2; exit 2 ;;
esac
version="$(sed -nE '/^\[workspace\.package\]/,/^\[/s/^version = "([^"]+)".*/\1/p' Cargo.toml | head -1)"
node web/tools/sdk.mjs verify web/runtime --release --current --commit "$(git rev-parse HEAD)" --version "$version"
bash web/tools/site/site-build.sh
stage="${out}.staging-$$"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage"
entries=(logo.svg assets content)
for entry in "${entries[@]}"; do
  [ -e "web/$entry" ] || { echo "error: missing runtime content web/$entry" >&2; exit 1; }
  cp -R "web/$entry" "$stage/$entry"
done
# Project public AMX sources, catalog specimens, and shared libs from examples/ into $stage/content/
# so published URLs (/content/scenes/*.amx, /content/catalog/*.amx, /content/lib/*.amx) stay stable.
python3 - "$stage/content" << 'PY'
import json, shutil, sys
from pathlib import Path
content_out = Path(sys.argv[1])
examples = Path("examples")
manifest = json.loads((examples / "manifest.json").read_text())
scenes_out = content_out / "scenes"
catalog_out = content_out / "catalog"
scenes_out.mkdir(parents=True, exist_ok=True)
catalog_out.mkdir(parents=True, exist_ok=True)
for item in manifest["entries"]:
    src = examples / item["entry"]
    if item.get("public_scene"):
        shutil.copy2(src, scenes_out / f"{item['id']}.amx")
    if item.get("catalog"):
        shutil.copy2(src, catalog_out / src.name)
if (examples / "showcase/wagon-wheel").is_dir():
    shutil.copytree(examples / "showcase/wagon-wheel", scenes_out / "wagon-wheel", dirs_exist_ok=True)
if (examples / "showcase/locales").is_dir():
    shutil.copytree(examples / "showcase/locales", scenes_out / "locales", dirs_exist_ok=True)
if (examples / "lib").is_dir():
    shutil.copytree(examples / "lib", content_out / "lib", dirs_exist_ok=True)
PY
# Astro supplies every public page.
cp -R web/app/dist/. "$stage/"
# The build's public runtime is a symlink into target/. Distributions contain
# real files; they must never retain a link to the builder's private directory.
cp -RL web/runtime "$stage/runtime"
node web/tools/sdk.mjs verify "$stage/runtime" --release
if find "$stage/runtime" -type l -print -quit | grep -q .; then
  echo 'error: SDK assembly retained a builder symlink' >&2; exit 1
fi
python3 web/tools/site/site-check.py "$stage" --assembled
touch "$stage/.nojekyll"
for forbidden in tools pkg pkg-slim pkg-assets fonts embed node_modules dev; do
  [ ! -e "$stage/$forbidden" ] || { echo "error: unexpected legacy/development path $forbidden" >&2; exit 1; }
done
node web/tools/test/web-size-report.mjs --site "$stage"
rm -rf "$out"
mv "$stage" "$out"
trap - EXIT
if [ -n "$zip_name" ]; then
  zip_path="$root/$zip_name"
  mkdir -p "$(dirname "$zip_path")"
  rm -f "$zip_path"
  (cd "$out" && zip -qrX "$zip_path" .)
fi
echo "site assembled at $out"
