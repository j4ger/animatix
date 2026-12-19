#!/usr/bin/env python3
"""Sync `docs/*.md` into a GitHub Wiki checkout (Scheme A: docs/ as SSOT).

Usage:
    python3 tools/docs/sync-wiki.py --source-dir docs --output-dir /path/to/wiki
    python3 tools/docs/sync-wiki.py --source-dir docs --output-dir /tmp/wiki-preview --repo j4ger/animatix
"""

from __future__ import annotations

import argparse
import os
import posixpath
import re
import sys
from pathlib import Path

# Canonical mapping from docs/<filename> -> (Wiki page slug without .md, sidebar display label)
PAGE_MAP: dict[str, tuple[str, str]] = {
    "README.md": ("Home", "Home"),
    "content-catalog.md": ("Content-Catalog", "Content Catalog"),
    "gui-workbench.md": ("Desktop-Workbench", "Desktop Workbench"),
    "video.md": ("Video-Clips", "Video Clips"),
    "narration.md": ("Narration", "Narration"),
    "contributing.md": ("Build-and-Run", "Build and Run"),
    "spec.md": ("Language-Specification", "Language Specification"),
    "primitives.md": ("Primitives", "Primitives"),
    "properties.md": ("Property-Reference", "Property Reference"),
    "camera.md": ("Camera-Moves", "Camera Moves"),
    "effects.md": ("Effects", "Effects"),
    "audit.md": ("Visual-Review", "Visual Review"),
    "architecture.md": ("Architecture", "Architecture"),
    "ecs.md": ("Timeline-ECS", "Timeline ECS"),
    "performance_evaluation.md": ("Performance-Evaluation", "Performance Evaluation"),
    "gui_design_language.md": ("GUI-Design-Language", "GUI Design Language"),
    "branding.md": ("Application-Identity", "Application Identity"),
    "cloudflare-pages.md": ("Cloudflare-Pages-Deployment", "Cloudflare Pages Deployment"),
    "roadmap.md": ("Roadmap", "Roadmap"),
    "space3d-design.md": ("Orthographic-Model-Design", "Orthographic Model Design"),
}

SIDEBAR_GROUPS: list[tuple[str, list[str]]] = [
    (
        "Start Here",
        [
            "README.md",
            "content-catalog.md",
            "gui-workbench.md",
            "video.md",
            "narration.md",
            "contributing.md",
        ],
    ),
    (
        "Write Animations",
        [
            "spec.md",
            "primitives.md",
            "properties.md",
            "camera.md",
            "effects.md",
            "audit.md",
        ],
    ),
    (
        "Engine & Architecture",
        [
            "architecture.md",
            "ecs.md",
            "performance_evaluation.md",
            "gui_design_language.md",
            "branding.md",
            "cloudflare-pages.md",
        ],
    ),
    (
        "Plans & Design Notes",
        [
            "roadmap.md",
            "space3d-design.md",
        ],
    ),
]

LINK_RE = re.compile(r"(!?)\[([^\]]+)\]\(([^)]+)\)")
INLINE_CODE_RE = re.compile(r"(`+[^`]*`+)")
IMAGE_EXTS = {".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp"}


def fallback_page_info(filename: str) -> tuple[str, str]:
    stem = Path(filename).stem
    parts = [p for p in re.split(r"[-_]+", stem) if p]
    label = " ".join(p.upper() if p.lower() in {"ecs", "gui", "lsp", "api", "3d"} else p.capitalize() for p in parts)
    slug = "-".join(p.upper() if p.lower() in {"ecs", "gui", "lsp", "api", "3d"} else p.capitalize() for p in parts)
    return slug, label


def build_page_registry(source_dir: Path) -> dict[str, tuple[str, str]]:
    registry = dict(PAGE_MAP)
    for md_path in sorted(source_dir.glob("*.md")):
        if md_path.name not in registry:
            registry[md_path.name] = fallback_page_info(md_path.name)
    return registry


def rewrite_link_target(
    is_image: bool,
    raw_target: str,
    source_rel_dir: str,
    registry: dict[str, tuple[str, str]],
    repo: str,
    branch: str,
) -> str:
    target = raw_target.strip()
    if not target or target.startswith(("http://", "https://", "mailto:", "#")):
        return raw_target

    # Split optional angle brackets, query, and anchor
    clean = target[1:-1] if target.startswith("<") and target.endswith(">") else target
    anchor = ""
    if "#" in clean:
        clean, frag = clean.split("#", 1)
        anchor = f"#{frag}"

    resolved = posixpath.normpath(posixpath.join(source_rel_dir, clean))

    # Case 1: another top-level Markdown file inside docs/
    if resolved.startswith("docs/") and resolved.count("/") == 1 and resolved.endswith(".md"):
        doc_name = posixpath.basename(resolved)
        if doc_name in registry:
            wiki_slug = registry[doc_name][0]
            return f"{wiki_slug}{anchor}"

    # Case 2: repo file outside docs/ (or asset under docs/assets/...)
    ext = posixpath.splitext(resolved)[1].lower()
    if is_image or ext in IMAGE_EXTS:
        return f"https://raw.githubusercontent.com/{repo}/{branch}/{resolved}{anchor}"
    return f"https://github.com/{repo}/blob/{branch}/{resolved}{anchor}"


def rewrite_line(
    line: str,
    source_rel_dir: str,
    registry: dict[str, tuple[str, str]],
    repo: str,
    branch: str,
) -> str:
    # Preserve inline code spans untouched
    segments = INLINE_CODE_RE.split(line)
    for idx in range(0, len(segments), 2):
        def _repl(match: re.Match[str]) -> str:
            bang, label, target = match.group(1), match.group(2), match.group(3)
            new_target = rewrite_link_target(
                bool(bang), target, source_rel_dir, registry, repo, branch
            )
            return f"{bang}[{label}]({new_target})"

        segments[idx] = LINK_RE.sub(_repl, segments[idx])
    return "".join(segments)


def transform_markdown(
    content: str,
    source_rel_dir: str,
    registry: dict[str, tuple[str, str]],
    repo: str,
    branch: str,
) -> str:
    out_lines: list[str] = []
    in_fence = False
    for line in content.splitlines(keepends=True):
        if line.lstrip().startswith("```"):
            in_fence = not in_fence
            out_lines.append(line)
            continue
        if in_fence:
            out_lines.append(line)
        else:
            out_lines.append(rewrite_line(line, source_rel_dir, registry, repo, branch))
    return "".join(out_lines)


def build_home_page(
    readme_transformed: str,
    repo: str,
    branch: str,
) -> str:
    banner = (
        "> [!NOTE]\n"
        f"> This Wiki is automatically synced from [`docs/`](https://github.com/{repo}/tree/{branch}/docs) "
        f"in [`{repo}`](https://github.com/{repo}).\n"
        "> For interactive examples and the browser playground, visit **[amx.j4ger.dev](https://amx.j4ger.dev/)**.\n\n"
    )
    lines = readme_transformed.splitlines(keepends=True)
    if lines and lines[0].startswith("# "):
        return lines[0] + "\n" + banner + "".join(lines[1:]).lstrip("\n")
    return banner + readme_transformed


def build_sidebar(
    present_files: set[str],
    registry: dict[str, tuple[str, str]],
    repo: str,
) -> str:
    lines: list[str] = ["### Animatix Wiki", ""]
    placed: set[str] = set()

    for group_title, filenames in SIDEBAR_GROUPS:
        group_items = [fn for fn in filenames if fn in present_files]
        if not group_items:
            continue
        lines.append(f"**{group_title}**")
        for fn in group_items:
            slug, label = registry[fn]
            lines.append(f"- [{label}]({slug})")
            placed.add(fn)
        lines.append("")

    extras = sorted(present_files - placed)
    if extras:
        lines.append("**More**")
        for fn in extras:
            slug, label = registry[fn]
            lines.append(f"- [{label}]({slug})")
        lines.append("")

    lines.extend(
        [
            "**Links**",
            "- [Website & Playground](https://amx.j4ger.dev/)",
            f"- [Examples](https://github.com/{repo}/blob/main/examples/README.md)",
            f"- [Repository](https://github.com/{repo})",
            "",
        ]
    )
    return "\n".join(lines)


def build_footer(repo: str, branch: str) -> str:
    return (
        f"<sub>Automatically synced from [`docs/`](https://github.com/{repo}/tree/{branch}/docs) "
        f"in [{repo}](https://github.com/{repo}). To update documentation, please open a Pull Request.</sub>\n"
    )


def validate_output(output_dir: Path) -> list[str]:
    errors: list[str] = []
    for md_file in sorted(output_dir.glob("*.md")):
        in_fence = False
        for lineno, line in enumerate(md_file.read_text(encoding="utf-8").splitlines(), 1):
            if line.lstrip().startswith("```"):
                in_fence = not in_fence
                continue
            if in_fence:
                continue
            segments = INLINE_CODE_RE.split(line)
            for idx in range(0, len(segments), 2):
                for m in LINK_RE.finditer(segments[idx]):
                    target = m.group(3).strip()
                    if target.startswith(("http://", "https://", "mailto:", "#")):
                        continue
                    base = target.split("#", 1)[0]
                    if base.endswith(".md") or "/" in base or base.startswith(".."):
                        errors.append(f"{md_file.name}:{lineno}: unrewritten relative link -> {target}")
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description="Sync docs/*.md into GitHub Wiki pages.")
    parser.add_argument("--source-dir", default="docs", help="Source docs directory (default: docs)")
    parser.add_argument("--output-dir", required=True, help="Target Wiki checkout directory")
    parser.add_argument("--repo", default="j4ger/animatix", help="GitHub owner/repo")
    parser.add_argument("--branch", default="main", help="Default branch name for blob/raw links")
    args = parser.parse_args()

    source_dir = Path(args.source_dir).resolve()
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)

    registry = build_page_registry(source_dir)
    present_files = {p.name for p in source_dir.glob("*.md")}
    generated_files: set[str] = set()

    for md_path in sorted(source_dir.glob("*.md")):
        slug, _ = registry[md_path.name]
        raw = md_path.read_text(encoding="utf-8")
        transformed = transform_markdown(raw, "docs", registry, args.repo, args.branch)
        if md_path.name == "README.md":
            transformed = build_home_page(transformed, args.repo, args.branch)
        out_name = f"{slug}.md"
        (output_dir / out_name).write_text(transformed, encoding="utf-8")
        generated_files.add(out_name)

    (output_dir / "_Sidebar.md").write_text(
        build_sidebar(present_files, registry, args.repo), encoding="utf-8"
    )
    generated_files.add("_Sidebar.md")

    (output_dir / "_Footer.md").write_text(
        build_footer(args.repo, args.branch), encoding="utf-8"
    )
    generated_files.add("_Footer.md")

    # Remove stale top-level .md files no longer present in docs/
    for existing in output_dir.glob("*.md"):
        if existing.name not in generated_files:
            os.remove(existing)
            print(f"Removed stale wiki page: {existing.name}")

    errors = validate_output(output_dir)
    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1

    print(f"Synced {len(present_files)} doc(s) + _Sidebar.md + _Footer.md -> {output_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
