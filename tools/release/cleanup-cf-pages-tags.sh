#!/usr/bin/env bash
# Clean up historical `cf-pages-*` prereleases and remote git tags left over
# from the legacy Git-branch Cloudflare Pages publishing pipeline.
#
# Dry-run by default: lists matching releases and tags without deleting.
# Pass `--apply` to delete them from GitHub and `origin`.
#
# Usage:
#   tools/release/cleanup-cf-pages-tags.sh [--keep N] [--apply]
set -euo pipefail

KEEP=0
APPLY=0
REPO="${ANIMATIX_GH_REPO:-j4ger/animatix}"

while [ $# -gt 0 ]; do
  case "$1" in
    --keep) KEEP="${2:?--keep requires a non-negative integer}"; shift 2 ;;
    --apply) APPLY=1; shift ;;
    -h|--help)
      sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *) echo "error: unknown argument: $1" >&2; exit 2 ;;
  esac
done

command -v gh >/dev/null 2>&1 || { echo "error: gh CLI is required" >&2; exit 1; }

echo "Scanning $REPO for cf-pages-* prereleases and tags (keep latest $KEEP, apply=$APPLY)..."

mapfile -t releases < <(
  gh api --paginate "repos/$REPO/releases?per_page=100" \
    --jq '.[] | select(.prerelease == true and (.tag_name | startswith("cf-pages-"))) | "\(.id)\t\(.tag_name)"'
)

mapfile -t tags < <(
  git ls-remote --tags origin 'refs/tags/cf-pages-*' | awk '{sub(/^refs\/tags\//, "", $2); print $2}' | sort -r
)

echo "Found ${#releases[@]} cf-pages-* prereleases and ${#tags[@]} remote cf-pages-* tags."

delete_releases=("${releases[@]:$KEEP}")
delete_tags=("${tags[@]:$KEEP}")

if [ "$APPLY" -ne 1 ]; then
  echo "Dry run — would delete ${#delete_releases[@]} prereleases and ${#delete_tags[@]} tags."
  if [ "${#delete_releases[@]}" -gt 0 ]; then
    printf '  sample prerelease: %s\n' "${delete_releases[@]:0:5}"
  fi
  if [ "${#delete_tags[@]}" -gt 0 ]; then
    printf '  sample tag: %s\n' "${delete_tags[@]:0:5}"
  fi
  echo "Re-run with --apply to execute."
  exit 0
fi

for row in "${delete_releases[@]}"; do
  rel_id="${row%%$'\t'*}"
  rel_tag="${row#*$'\t'}"
  echo "Deleting prerelease $rel_tag (id=$rel_id)..."
  gh api -X DELETE "repos/$REPO/releases/$rel_id"
done

for tag in "${delete_tags[@]}"; do
  echo "Deleting remote tag $tag..."
  gh api -X DELETE "repos/$REPO/git/refs/tags/$tag" || true
done

echo "Done: deleted ${#delete_releases[@]} prereleases and ${#delete_tags[@]} tags."
