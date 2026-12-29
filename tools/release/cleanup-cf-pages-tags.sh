#!/usr/bin/env bash
# Prune superseded `cf-pages-*` candidate prereleases and remote git tags while
# strictly preserving the active `deploy/pages` branch HEAD, any explicitly
# protected commit SHAs, and the latest `--keep N` candidates sorted by
# `(run_id, run_attempt)` descending.
#
# Dry-run by default: lists matching releases and tags without deleting.
# Pass `--apply` to delete superseded releases and tags from GitHub and `origin`.
#
# Usage:
#   tools/release/cleanup-cf-pages-tags.sh [--keep N] [--protect-sha SHA]... [--apply]
set -euo pipefail

KEEP=3
APPLY=0
REPO="${ANIMATIX_GH_REPO:-${GITHUB_REPOSITORY:-j4ger/animatix}}"
PROTECT_SHAS=()
if [ -n "${GITHUB_SHA:-}" ]; then
  PROTECT_SHAS+=("${GITHUB_SHA}")
fi

while [ $# -gt 0 ]; do
  case "$1" in
    --keep)
      KEEP="${2:?--keep requires a non-negative integer}"
      shift 2
      ;;
    --protect-sha)
      PROTECT_SHAS+=("${2:?--protect-sha requires a commit SHA}")
      shift 2
      ;;
    --protect-sha=*)
      PROTECT_SHAS+=("${1#*=}")
      shift
      ;;
    --apply)
      APPLY=1
      shift
      ;;
    -h|--help)
      sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

case "$KEEP" in
  ''|*[!0-9]*)
    echo "error: --keep must be a non-negative integer, got '$KEEP'" >&2
    exit 2
    ;;
esac

command -v gh >/dev/null 2>&1 || { echo "error: gh CLI is required" >&2; exit 1; }
command -v python3 >/dev/null 2>&1 || { echo "error: python3 is required" >&2; exit 1; }

python3 - "$REPO" "$KEEP" "$APPLY" "${PROTECT_SHAS[@]}" <<'PY'
import json
import re
import subprocess
import sys

repo = sys.argv[1]
keep = int(sys.argv[2])
apply_changes = sys.argv[3] == "1"
protect_shas = [s.strip().lower() for s in sys.argv[4:] if s.strip()]

TAG_RE = re.compile(r"^cf-pages-([0-9a-f]{7,64})-r([0-9]+)-a([0-9]+)$")


def tag_sort_key(tag: str) -> tuple[int, int, str]:
    m = TAG_RE.match(tag)
    if not m:
        return (-1, -1, tag)
    return (int(m.group(2)), int(m.group(3)), tag)


def tag_sha(tag: str) -> str:
    m = TAG_RE.match(tag)
    return m.group(1).lower() if m else ""


remote_url = f"https://github.com/{repo}.git"
deploy_out = subprocess.run(
    ["git", "ls-remote", "--heads", remote_url, "refs/heads/deploy/pages"],
    text=True,
    capture_output=True,
    check=False,
)
if deploy_out.returncode == 0:
    for line in deploy_out.stdout.splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[1] == "refs/heads/deploy/pages":
            if parts[0].lower() not in protect_shas:
                protect_shas.append(parts[0].lower())

print(
    f"Scanning {repo} for cf-pages-* prereleases and tags "
    f"(keep={keep}, apply={int(apply_changes)}, protected_shas={len(protect_shas)})..."
)
if protect_shas:
    print("Protected SHAs: " + ", ".join(s[:12] for s in protect_shas))

rel_proc = subprocess.run(
    ["gh", "api", "--paginate", f"repos/{repo}/releases?per_page=100"],
    text=True,
    capture_output=True,
    check=True,
)
# `gh api --paginate` concatenates JSON arrays across pages (`[...][...]`).
decoder = json.JSONDecoder()
raw = rel_proc.stdout
pos = 0
all_releases = []
while pos < len(raw):
    while pos < len(raw) and raw[pos].isspace():
        pos += 1
    if pos >= len(raw):
        break
    page, pos = decoder.raw_decode(raw, pos)
    if isinstance(page, list):
        all_releases.extend(page)

cf_releases = []
for rel in all_releases:
    tag = rel.get("tag_name") or ""
    if rel.get("prerelease") is True and tag.startswith("cf-pages-"):
        cf_releases.append((int(rel["id"]), tag))

cf_releases.sort(key=lambda item: tag_sort_key(item[1]), reverse=True)

tags_proc = subprocess.run(
    ["git", "ls-remote", "--refs", "--tags", remote_url, "refs/tags/cf-pages-*"],
    text=True,
    capture_output=True,
    check=True,
)
remote_tags = []
for line in tags_proc.stdout.splitlines():
    parts = line.split()
    if len(parts) == 2 and parts[1].startswith("refs/tags/"):
        remote_tags.append(parts[1].removeprefix("refs/tags/"))
remote_tags = sorted(set(remote_tags), key=tag_sort_key, reverse=True)

print(f"Found {len(cf_releases)} cf-pages-* prereleases and {len(remote_tags)} remote cf-pages-* tags.")


def matches_protected_sha(tag: str) -> bool:
    sha = tag_sha(tag)
    if not sha:
        return False
    return any(sha == p or sha.startswith(p) or p.startswith(sha) for p in protect_shas)


keep_tags: set[str] = set()
# 1. Keep the top `keep` candidate tags by `(run_id, attempt)` across releases + tags.
ordered_all_tags = sorted(
    set(remote_tags) | {t for _, t in cf_releases},
    key=tag_sort_key,
    reverse=True,
)
for tag in ordered_all_tags[:keep]:
    keep_tags.add(tag)

# 2. Always keep all tags matching any protected SHA (including `deploy/pages` HEAD and `GITHUB_SHA`).
for tag in ordered_all_tags:
    if matches_protected_sha(tag):
        keep_tags.add(tag)

delete_releases = [(rid, tag) for rid, tag in cf_releases if tag not in keep_tags]
delete_tags = [tag for tag in remote_tags if tag not in keep_tags]

if keep_tags:
    kept_sorted = sorted(keep_tags, key=tag_sort_key, reverse=True)
    print(f"Preserving {len(kept_sorted)} active/recent tag(s): " + ", ".join(kept_sorted[:8]))

if not apply_changes:
    print(f"Dry run — would delete {len(delete_releases)} prereleases and {len(delete_tags)} tags.")
    for rid, tag in delete_releases[:5]:
        print(f"  sample prerelease: {rid}\t{tag}")
    for tag in delete_tags[:5]:
        print(f"  sample tag: {tag}")
    print("Re-run with --apply to execute.")
    sys.exit(0)

deleted_rel = 0
for rid, tag in delete_releases:
    print(f"Deleting prerelease {tag} (id={rid})...")
    subprocess.run(
        ["gh", "api", "-X", "DELETE", f"repos/{repo}/releases/{rid}"],
        check=True,
    )
    deleted_rel += 1

deleted_tag = 0
for tag in delete_tags:
    print(f"Deleting remote tag {tag}...")
    res = subprocess.run(
        ["gh", "api", "-X", "DELETE", f"repos/{repo}/git/refs/tags/{tag}"],
        check=False,
    )
    if res.returncode == 0:
        deleted_tag += 1

print(f"Done: deleted {deleted_rel} prereleases and {deleted_tag} tags.")
PY
