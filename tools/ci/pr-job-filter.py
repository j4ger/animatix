#!/usr/bin/env python3
"""Path-aware PR matrix selector for Animatix CI.

Full matrix is always retained on:
  - non-PR events (`push`, `workflow_call`, `workflow_dispatch`)
  - `ANIMATIX_CI_FULL_MATRIX=1` / `true`
  - missing/empty git diff or unresolvable PR base commit
  - changes to foundational CI, Nix, or Cargo workspace files
  - any unrecognized repository path (fail-closed)
"""
from __future__ import annotations

from pathlib import PurePosixPath
import os
import subprocess
import sys

FULL_MATRIX_EXACT = {
    "Cargo.toml",
    "Cargo.lock",
    "flake.nix",
    "flake.lock",
    "rustfmt.toml",
}

FULL_MATRIX_PREFIXES = (
    ".cargo/",
    ".github/",
    "tools/ci/",
)

DOCS_ONLY_EXACT = {
    "AGENTS.md",
    "CLAUDE.md",
    "README.md",
    "LICENSE",
    "LICENSE-APACHE",
    "LICENSE-MIT",
    ".gitignore",
    ".gitattributes",
    ".editorconfig",
    "install.sh",
    "install.ps1",
}

DOCS_ONLY_PREFIXES = (
    "docs/",
    ".agents/",
    ".claude-plugin/",
    "tools/git-hooks/",
    "tools/docs/",
    "tools/content/",
    "tools/release/",
)

NATIVE_LEAF_PREFIXES = (
    "crates/animatix-cli/",
    "crates/animatix-gui/",
    "crates/animatix-lsp/",
    "crates/animatix-mcp/",
    "crates/animatix-narration/",
)

CORE_SHARED_PREFIXES = (
    "crates/animatix/",
    "crates/animatix-core/",
    "crates/animatix-syntax/",
    "crates/animatix-render/",
    "crates/animatix-text/",
    "crates/animatix-analyzer/",
    "crates/animatix-i18n/",
    "tools/quality/",
)

WEB_SITE_ONLY_EXACT = {
    "web/logo.svg",
    "web/README.md",
    "web/DESIGN.md",
}

WEB_SITE_ONLY_PREFIXES = (
    "web/app/",
    "web/content/",
    "web/assets/",
    "web/tools/site/",
    "web/tools/deploy/",
)

WEB_SDK_PREFIXES = (
    "crates/animatix-web/",
    "web/embed/",
    "web/fonts/",
    "web/dev/",
    "web/tools/",
)


def jobs_for_changed_paths(changed_paths: list[str], all_job_ids: set[str]) -> tuple[set[str], str]:
    """Return `(selected_job_ids, reason)` for a list of repo-relative changed paths."""
    if not changed_paths:
        return set(all_job_ids), "empty-diff-fallback"

    selected: set[str] = {"docs-policy"}

    for raw in changed_paths:
        path = raw.strip().removeprefix("./").lstrip("/")
        if not path:
            continue

        if path in FULL_MATRIX_EXACT or path.startswith(FULL_MATRIX_PREFIXES):
            return set(all_job_ids), f"full-matrix-trigger:{path}"

        posix = PurePosixPath(path)
        if posix.name == "Cargo.toml":
            selected.update({"fast-checks", "check-lint", "audits-features", "examples-eparts", "security-audit"})

        if (
            path in DOCS_ONLY_EXACT
            or path.startswith(DOCS_ONLY_PREFIXES)
            or (len(posix.parts) == 1 and path.endswith(".md"))
        ):
            if path.endswith(".amx"):
                selected.add("examples-eparts")
            if path.startswith(".agents/skills/"):
                selected.update({"fast-checks", "native-build-smoke", "workspace-tests"})
            if path.startswith("tools/release/"):
                selected.add("fast-checks")
            continue

        if path.startswith("examples/"):
            selected.update({"fast-checks", "audits-features", "examples-eparts", "web-build"})
            continue

        if path.startswith("crates/eparts/"):
            selected.update({
                "fast-checks",
                "check-lint",
                "workspace-tests",
                "native-build-smoke",
                "examples-eparts",
                "eparts-windows",
            })
            continue

        if path.startswith(NATIVE_LEAF_PREFIXES):
            selected.update({
                "fast-checks",
                "check-lint",
                "audits-features",
                "native-build-smoke",
                "workspace-tests",
                "examples-eparts",
            })
            continue

        if path in WEB_SITE_ONLY_EXACT or path.startswith(WEB_SITE_ONLY_PREFIXES):
            selected.update({"fast-checks", "web-build"})
            continue

        if path.startswith(WEB_SDK_PREFIXES):
            selected.update({
                "fast-checks",
                "check-lint",
                "audits-features",
                "native-build-smoke",
                "workspace-tests",
                "examples-eparts",
                "web-build",
            })
            continue

        if path.startswith("tools/xtask/") or path.startswith(CORE_SHARED_PREFIXES):
            selected.update({
                "fast-checks",
                "check-lint",
                "audits-features",
                "native-build-smoke",
                "workspace-tests",
                "examples-eparts",
                "web-build",
            })
            continue

        # Any unrecognized path fails closed to the full matrix.
        return set(all_job_ids), f"unclassified-path-fallback:{path}"

    return selected & all_job_ids, "path-filtered"


def git_changed_paths(repo_root: str, base_ref: str, head_ref: str) -> list[str] | None:
    """Compute changed paths between `base_ref...head_ref`, returning None on any git error."""
    if not base_ref:
        return None
    try:
        proc = subprocess.run(
            ["git", "diff", "--name-only", f"{base_ref}...{head_ref}"],
            cwd=repo_root,
            check=True,
            capture_output=True,
            text=True,
        )
    except (OSError, subprocess.CalledProcessError):
        return None
    return [line.strip() for line in proc.stdout.splitlines() if line.strip()]


def filter_matrix_jobs(
    jobs: list[dict],
    event: str,
    repo_root: str,
    base_ref: str = "",
    head_ref: str = "HEAD",
    changed_override: list[str] | None = None,
) -> tuple[list[dict], str]:
    """Filter `matrix['include']` rows while preserving their declaration order."""
    if event != "pull_request":
        return jobs, f"event={event}:full-matrix"
    if os.environ.get("ANIMATIX_CI_FULL_MATRIX", "").lower() in {"1", "true", "yes"}:
        return jobs, "env=ANIMATIX_CI_FULL_MATRIX:full-matrix"

    changed = changed_override if changed_override is not None else git_changed_paths(repo_root, base_ref, head_ref)
    if changed is None:
        return jobs, "git-diff-unavailable:full-matrix"

    all_ids = {job["id"] for job in jobs}
    selected_ids, reason = jobs_for_changed_paths(changed, all_ids)
    filtered = [job for job in jobs if job["id"] in selected_ids]
    if not filtered:
        return jobs, "empty-selection-guard:full-matrix"
    return filtered, f"{reason}({len(filtered)}/{len(jobs)} jobs; {len(changed)} files)"



def git_push_changed_paths(repo_root: str, before_ref: str, head_ref: str = "HEAD") -> list[str] | None:
    """Compute changed paths for a push event (`before..head`), falling back to `head~1..head`."""
    zero_sha = "0" * 40
    base = before_ref if before_ref and before_ref != zero_sha else f"{head_ref}~1"
    try:
        proc = subprocess.run(
            ["git", "diff", "--name-only", f"{base}..{head_ref}"],
            cwd=repo_root,
            check=True,
            capture_output=True,
            text=True,
        )
    except (OSError, subprocess.CalledProcessError):
        return None
    return [line.strip() for line in proc.stdout.splitlines() if line.strip()]


def should_publish_web(
    repo_root: str,
    before_ref: str,
    head_ref: str,
    all_job_ids: set[str],
    changed_override: list[str] | None = None,
) -> tuple[bool, str]:
    """Return whether a `main` push changed any web-affecting path (fail-closed to True)."""
    if os.environ.get("ANIMATIX_FORCE_PUBLISH_WEB", "").lower() in {"1", "true", "yes"}:
        return True, "env=ANIMATIX_FORCE_PUBLISH_WEB"
    changed = (
        changed_override
        if changed_override is not None
        else git_push_changed_paths(repo_root, before_ref, head_ref)
    )
    if changed is None:
        return True, "git-diff-unavailable:publish-fallback"
    selected_ids, reason = jobs_for_changed_paths(changed, all_job_ids)
    publish = "web-build" in selected_ids
    return publish, f"{reason}({len(changed)} files)"

if __name__ == "__main__":
    import json

    if len(sys.argv) < 3:
        sys.exit("usage: pr-job-filter.py <event> <matrix_json> [base_ref] [head_ref]")
    ev = sys.argv[1]
    matrix = json.loads(sys.argv[2])
    base = sys.argv[3] if len(sys.argv) > 3 else os.environ.get("ANIMATIX_PR_BASE_SHA", "")
    head = sys.argv[4] if len(sys.argv) > 4 else (os.environ.get("ANIMATIX_PR_HEAD_SHA") or "HEAD")
    repo = os.environ.get("ANIMATIX_REPO_ROOT") or os.getcwd()
    selected_jobs, summary = filter_matrix_jobs(matrix["include"], ev, repo, base, head)
    print(json.dumps({"include": selected_jobs, "reason": summary}, separators=(",", ":")))
