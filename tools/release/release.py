#!/usr/bin/env python3
"""Explicit release preparation and verified publication; never commit or tag."""
import argparse
import json
import os
from pathlib import Path, PurePosixPath
import posixpath
import re
import shutil
import subprocess
import tomllib

NUMBER = r"(?:0|[1-9][0-9]*)"
IDENT = r"(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
SEMVER = rf"{NUMBER}\.{NUMBER}\.{NUMBER}(?:-{IDENT}(?:\.{IDENT})*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
TAG_PATTERN = rf"^v{SEMVER}$"
PLACEHOLDER_RE = re.compile(
    r"(?im)^\s*(?:<!--\s*)?(?:[>#*+\-]\s*|\d+[.)]\s*|\[ ?\]\s*)*(?:TODO|TBD|PLACEHOLDER|DRAFT)\b"
)
FENCE_RE = re.compile(r"^ {0,3}(`{3,}|~{3,})")
INLINE_OR_LINK_RE = re.compile(
    r"(?P<code>`+[^`]*`+)"
    r"|(?P<bang>!?)\[(?P<label>(?:`+[^`]*`+|[^\[\]])+)\]\((?P<target>[^)]+)\)"
)
REPO_SLUG_RE = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")


def version(value):
    if not re.fullmatch(SEMVER, value, flags=re.ASCII):
        raise ValueError("expected strict MAJOR.MINOR.PATCH[-prerelease][+build], without v")
    return value


def tag_name(value):
    if not re.fullmatch(TAG_PATTERN, value, flags=re.ASCII):
        raise ValueError("expected an explicit vMAJOR.MINOR.PATCH[-prerelease][+build] tag")
    return value


def git(root, *args):
    return subprocess.check_output(["git", *args], cwd=root, stderr=subprocess.PIPE).decode().strip()


def committed(root, commit, path):
    relative = PurePosixPath(path)
    if relative.is_absolute() or ".." in relative.parts or not relative.parts:
        raise ValueError("notes path must be a repository-relative file")
    # Never read notes from the worktree: only the reviewed release commit.
    return subprocess.check_output(["git", "show", f"{commit}:{relative.as_posix()}"], cwd=root,
                                   stderr=subprocess.PIPE)


def validate_notes_text(text):
    substantive = [line for line in text.splitlines() if line.strip() and not line.lstrip().startswith("#")]
    if not substantive or PLACEHOLDER_RE.search(text):
        raise ValueError("committed release notes are empty or contain a placeholder")


def rewrite_release_notes_links(text, notes_path, tag, repo_slug, commit, root):
    if not REPO_SLUG_RE.fullmatch(repo_slug):
        raise ValueError(f"invalid GitHub repository slug: {repo_slug}")
    notes_dir = PurePosixPath(notes_path).parent.as_posix()
    if notes_dir == ".":
        notes_dir = ""

    def replace_match(match):
        if match.group("code") is not None:
            return match.group("code")
        bang = match.group("bang")
        label = match.group("label")
        raw_target = match.group("target").strip()
        target = raw_target[1:-1].strip() if (raw_target.startswith("<") and raw_target.endswith(">")) else raw_target
        if not target or target.startswith(("http://", "https://", "mailto:", "#")):
            return match.group(0)
        if target.startswith("/"):
            raise ValueError(f"release notes relative link must not start with '/': {raw_target}")
        path_part, sep, frag = target.partition("#")
        anchor = f"#{frag}" if sep else ""
        if not path_part:
            return match.group(0)
        joined = posixpath.join(notes_dir, path_part) if notes_dir else path_part
        resolved = posixpath.normpath(joined)
        if resolved == ".." or resolved.startswith("../"):
            raise ValueError(f"release notes relative link escapes repository root: {raw_target}")
        if resolved == ".":
            url = f"https://github.com/{repo_slug}/tree/{tag}{anchor}"
            return f"{bang}[{label}]({url})"
        try:
            obj_type = git(root, "cat-file", "-t", f"{commit}:{resolved}")
        except subprocess.CalledProcessError as err:
            raise ValueError(f"release notes relative link target not found at {commit}: {resolved}") from err
        if bang == "!" and obj_type == "blob":
            url = f"https://raw.githubusercontent.com/{repo_slug}/{tag}/{resolved}{anchor}"
        elif obj_type in ("blob", "tree"):
            url = f"https://github.com/{repo_slug}/{obj_type}/{tag}/{resolved}{anchor}"
        else:
            raise ValueError(f"unsupported git object type '{obj_type}' for link target: {resolved}")
        return f"{bang}[{label}]({url})"

    out_lines = []
    active_fence = None
    for line in text.splitlines(keepends=True):
        fence_match = FENCE_RE.match(line)
        if fence_match:
            marker = fence_match.group(1)
            if active_fence is None:
                active_fence = (marker[0], len(marker))
            elif marker[0] == active_fence[0] and len(marker) >= active_fence[1]:
                active_fence = None
            out_lines.append(line)
            continue
        if active_fence is not None:
            out_lines.append(line)
            continue
        out_lines.append(INLINE_OR_LINK_RE.sub(replace_match, line))
    return "".join(out_lines)


def resolve_base_tag(root, base_tag=None):
    candidates = [name for name in git(root, "tag", "--merged", "HEAD").splitlines()
                  if re.fullmatch(TAG_PATTERN, name, flags=re.ASCII)]
    if base_tag:
        tag_name(base_tag)
        if base_tag not in candidates:
            raise ValueError("base tag must be a reachable semantic-version release")
        return base_tag
    if candidates:
        # Nearest ancestor, independent of nightly/Cloudflare tag timestamps.
        return min(candidates, key=lambda name: (int(git(root, "rev-list", "--count", f"{name}..HEAD")), name))
    return None


def sanitize_commit_subject(subject):
    cleaned = re.sub(r"^(?:TODO|TBD|PLACEHOLDER|DRAFT)\b[:\s-]*", "", subject.strip(), flags=re.IGNORECASE)
    return cleaned or "commit"


def recent_commit_summary(root, base_tag=None, limit=30):
    rev_range = f"{base_tag}..HEAD" if base_tag else "HEAD"
    total = int(git(root, "rev-list", "--count", "--no-merges", rev_range) or "0")
    raw = git(root, "log", "--no-merges", f"-n{limit}", "--pretty=format:%h %s", rev_range)
    lines = []
    for row in raw.splitlines():
        row = row.strip()
        if not row:
            continue
        sha, _, subject = row.partition(" ")
        lines.append(f"  * {sha} {sanitize_commit_subject(subject)}")
    return total, lines


def resolve(root, tag, expected_commit=None, remote=None, notes_path=None, expected_tag_object=None):
    tag_name(tag)
    ref = f"refs/tags/{tag}"
    oid = git(root, "rev-parse", "--verify", ref)
    commit = git(root, "rev-parse", "--verify", ref + "^{commit}")
    if expected_commit is not None:
        if not re.fullmatch(r"[0-9a-f]{40}", expected_commit) or commit != expected_commit:
            raise ValueError("release tag no longer points to the expected immutable commit")
    if expected_tag_object is not None:
        if not re.fullmatch(r"[0-9a-f]{40}", expected_tag_object) or oid != expected_tag_object:
            raise ValueError("release tag object changed since resolution")
    if remote:
        if remote.startswith("-"):
            raise ValueError("invalid remote")
        rows = git(root, "ls-remote", remote, ref, ref + "^{}").splitlines()
        advertised = dict(row.split("\t", 1)[::-1] for row in rows)
        if advertised.get(ref) != oid or advertised.get(ref + "^{}", advertised.get(ref)) != commit:
            raise ValueError("remote release tag is missing or differs from the resolved local tag")
    manifest = tomllib.loads(committed(root, commit, "Cargo.toml").decode())
    if manifest["workspace"]["package"]["version"] != tag[1:]:
        raise ValueError("release tag does not match committed workspace version")
    path = notes_path or f"docs/releases/{tag}.md"
    notes = committed(root, commit, path)
    validate_notes_text(notes.decode("utf-8"))
    return {"tag": tag, "version": tag, "package_version": tag[1:], "commit": commit,
            "tag_object": oid, "notes_path": path}


def draft(root, new_version, output, base_tag=None):
    version(new_version)
    tag = "v" + new_version
    # Do not replace an already-finalized release's notes by generating a draft.
    if tag in git(root, "tag", "--list").splitlines():
        raise ValueError("this release tag already exists")
    resolved_base = resolve_base_tag(root, base_tag)
    destination = Path(output)
    if not destination.is_absolute():
        destination = Path(root) / destination
    if destination.exists():
        raise ValueError("draft output already exists; choose a new file or edit it manually")
    destination.parent.mkdir(parents=True, exist_ok=True)
    cliff = shutil.which("git-cliff")
    if cliff:
        command = [cliff, "--config", str(Path(root) / "tools/release/cliff.toml"),
                   "--tag-pattern", TAG_PATTERN, "--tag", tag, "--output", str(destination)]
        if resolved_base:
            command.append(f"{resolved_base}..HEAD")
        subprocess.run(command, cwd=root, check=True)
    else:
        limit = 80 if resolved_base else 30
        total, lines = recent_commit_summary(root, resolved_base, limit=limit)
        scope = f"since {resolved_base}" if resolved_base else "since initial commit"
        body = [
            f"# Animatix {tag}",
            "",
            f"Summary of user-facing changes {scope} ({total} non-merge commits):",
            "",
            *[line.strip().replace("* ", "- ", 1) for line in lines],
            "",
        ]
        destination.write_text("\n".join(body), encoding="utf-8")
    return {"tag": tag, "base_tag": resolved_base, "output": str(destination)}


def prepare(root, raw_version, output=None, base_tag=None, skip_bump=False):
    root_path = Path(root).resolve()
    clean_version = version(raw_version[1:] if raw_version.startswith("v") else raw_version)
    tag = f"v{clean_version}"
    if tag in git(root_path, "tag", "--list").splitlines():
        raise ValueError(f"release tag {tag} already exists")
    resolved_base = resolve_base_tag(root_path, base_tag)
    cargo_toml = root_path / "Cargo.toml"
    manifest = tomllib.loads(cargo_toml.read_text(encoding="utf-8"))
    current_version = manifest["workspace"]["package"]["version"]
    bumped = False
    if current_version != clean_version and not skip_bump:
        bump_script = root_path / "tools/release/bump-version.sh"
        subprocess.run(["bash", str(bump_script), clean_version], cwd=root_path, check=True)
        bumped = True

    rel_notes = output or f"docs/releases/{tag}.md"
    notes_file = Path(rel_notes) if Path(rel_notes).is_absolute() else (root_path / rel_notes)
    notes_created = False
    if notes_file.exists():
        validate_notes_text(notes_file.read_text(encoding="utf-8"))
    else:
        notes_file.parent.mkdir(parents=True, exist_ok=True)
        limit = 80 if resolved_base else 30
        total, lines = recent_commit_summary(root_path, resolved_base, limit=limit)
        scope = f"since {resolved_base}" if resolved_base else "since initial repository creation"
        commit_block = "\n".join(lines) if lines else "  * (no commits found)"
        scaffold = (
            f"# Animatix {tag}\n\n"
            f"Animatix `{tag}` delivers native cross-platform CLI/LSP tools, Animatix Studio desktop bundles, "
            f"AI Agent Skills & MCP workflows, and the browser WebAssembly runtime.\n\n"
            f"## Highlights\n\n"
            f"- Summarize the primary language, engine, Studio, Web SDK, and tooling improvements in `{tag}`.\n\n"
            f"## Installation & Quickstart\n\n"
            f"- **macOS / Linux CLI & LSP:** `curl -LsSf https://amx.j4ger.dev/install.sh | sh`\n"
            f"- **Windows PowerShell CLI & LSP:** `irm https://amx.j4ger.dev/install.ps1 | iex`\n"
            f"- **Animatix Studio (Desktop GUI):** Download `Animatix-Studio-{tag}-aarch64-apple-darwin.dmg`, "
            f"`Animatix-Studio-{tag}-x86_64-apple-darwin.dmg`, `Animatix-Studio-{tag}-x86_64.AppImage`, or "
            f"`Animatix-Studio-{tag}-x86_64.exe` from the release assets below.\n"
            f"- **AI Agent Skills & MCP:** Run `animatix skills install --global` and `animatix mcp --write`.\n\n"
            f"## Compatibility & Verification\n\n"
            f"- Verify downloaded archives against `SHA256SUMS.txt`.\n"
            f"- Run `animatix doctor --install` if you need a managed FFmpeg binary for MP4/WebM/MOV video export.\n\n"
            f"<!-- Reference commits {scope} (showing latest {len(lines)} of {total} non-merge commits;\n"
            f"     curate user-facing highlights above and remove this comment block before committing):\n"
            f"{commit_block}\n"
            f"-->\n"
        )
        validate_notes_text(scaffold)
        notes_file.write_text(scaffold, encoding="utf-8")
        notes_created = True

    shown_notes = str(notes_file.relative_to(root_path)) if notes_file.is_relative_to(root_path) else str(notes_file)
    return {
        "base_tag": resolved_base,
        "bumped": bumped,
        "notes_created": notes_created,
        "notes_path": shown_notes,
        "package_version": clean_version,
        "previous_version": current_version,
        "tag": tag,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path.cwd())
    sub = parser.add_subparsers(dest="command", required=True)
    validate = sub.add_parser("validate-version")
    validate.add_argument("version")
    drafting = sub.add_parser("draft")
    drafting.add_argument("version")
    drafting.add_argument("--output", required=True)
    drafting.add_argument("--base-tag")
    preparing = sub.add_parser("prepare")
    preparing.add_argument("version")
    preparing.add_argument("--output")
    preparing.add_argument("--base-tag")
    preparing.add_argument("--skip-bump", action="store_true")
    for name in ("resolve", "verify", "notes"):
        item = sub.add_parser(name)
        item.add_argument("tag")
        item.add_argument("--expected-commit", required=name != "resolve")
        item.add_argument("--remote")
        item.add_argument("--expected-tag-object")
        if name == "resolve":
            item.add_argument("--github-output", type=Path)
        item.add_argument("--notes-path")
        if name == "notes":
            item.add_argument("--output", type=Path, required=True)
            item.add_argument(
                "--repo-slug",
                default=os.environ.get("GITHUB_REPOSITORY") or "j4ger/animatix",
            )
    args = parser.parse_args()
    try:
        if args.command == "validate-version":
            print(version(args.version))
            return
        if args.command == "draft":
            result = draft(args.repo, args.version, args.output, args.base_tag)
        elif args.command == "prepare":
            result = prepare(args.repo, args.version, args.output, args.base_tag, args.skip_bump)
        else:
            result = resolve(args.repo, args.tag, args.expected_commit, args.remote, args.notes_path,
                             args.expected_tag_object)
            if args.command == "resolve" and args.github_output:
                with args.github_output.open("a") as stream:
                    for key in ("version", "commit", "tag_object"):
                        stream.write(f"{key}={result[key]}\n")
            if args.command == "notes":
                raw_notes = committed(args.repo, result["commit"], result["notes_path"]).decode("utf-8")
                rendered = rewrite_release_notes_links(
                    raw_notes,
                    result["notes_path"],
                    result["tag"],
                    args.repo_slug,
                    result["commit"],
                    args.repo,
                )
                args.output.parent.mkdir(parents=True, exist_ok=True)
                args.output.write_text(rendered, encoding="utf-8")
        print(json.dumps(result, sort_keys=True))
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"release: {error}\n")


if __name__ == "__main__":
    main()
