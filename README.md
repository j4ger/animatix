<p align="center">
  <img src="logo.svg" width="76" height="76" alt="Animatix">
</p>
<h1 align="center">Animatix</h1>
<p align="center">
  A declarative animation engine and DSL (<code>.amx</code>) for technical videos and articles, written in Rust.<br>
  Author one plain-text scene; ship MP4 video, compact GIFs, or an interactive <code>&lt;amx-player&gt;</code> web embed.
</p>
<p align="center">
  <a href="https://amx.j4ger.dev/"><strong>Live Playground ↗</strong></a>
  &nbsp; · &nbsp;
  <a href="https://amx.j4ger.dev/showcase/">Showcase</a>
  &nbsp; · &nbsp;
  <a href="https://amx.j4ger.dev/learn/">Language Tour</a>
  &nbsp; · &nbsp;
  <a href="docs/README.md">Docs</a>
</p>

<p align="center">
  <a href="https://amx.j4ger.dev/showcase/camera-lens/">
    <img src="docs/assets/readme-hero-camera-lens.gif" width="760" alt="50mm f/1.4 camera lens optical ray-tracing and live bokeh simulation rendered by Animatix">
  </a>
  <br>
  <sub>50mm f/1.4 optical ray-tracing &amp; sensor bokeh — authored in <a href="web/content/scenes/camera-lens.amx"><code>camera-lens.amx</code></a> · <a href="https://amx.j4ger.dev/showcase/camera-lens/">Open live in browser →</a></sub>
</p>

<table>
  <tr>
    <td align="center" width="33%">
      <a href="web/content/scenes/sideways-circle.amx"><img src="web/content/posters/sideways-circle.webp" alt="3D Euler helix with live 2D waveform and harmonic spectrum"></a><br>
      <sub><strong>3D + 2D Hybrid</strong> · <code>Space3D</code> + plots</sub>
    </td>
    <td align="center" width="33%">
      <a href="web/content/scenes/move-the-basis.amx"><img src="web/content/posters/move-the-basis.png" alt="2D linear algebra shear transformation"></a><br>
      <sub><strong>2D Math &amp; Diagrams</strong> · dark studio</sub>
    </td>
    <td align="center" width="33%">
      <a href="web/content/scenes/move-the-basis.amx"><img src="docs/assets/readme-paper-theme.png" alt="Light-mode paper theme article figure"></a><br>
      <sub><strong>Article Companion</strong> · <code>--theme paper</code></sub>
    </td>
  </tr>
</table>

## Syntax in 20 seconds

Declare layout and styling once, then describe what changes at each timestamp (`#time`). Transitions interpolate automatically.

```animatix
config { theme: "studio", appearance: dark, canvas: (1280, 720) }

title: Text("ANIMATIX", font_size: 88, color: theme.color.ink, anchor: scene.center)
rule: Rect(size: (64, 3), color: theme.color.accent, anchor: scene.center, offset: (0, -72))

#0.5s
fade_in(target: title, duration: 900ms, ease: ease_out)
fade_in(target: rule, duration: 700ms)
rule.size = (560, 3) [700ms, ease: ease_out]
```

## Quick start

Try Animatix in the browser at [amx.j4ger.dev](https://amx.j4ger.dev/), download a build from [GitHub Releases](https://github.com/j4ger/animatix/releases), or build from source:

```sh
git clone https://github.com/j4ger/animatix.git
cd animatix
nix develop          # or use a standard Rust toolchain (see docs/contributing.md)
```

Common workflows (from a source build, run `cargo run --bin animatix -- ...` if `animatix` is not installed on `PATH`):

```sh
# 1. Open the native GPU workbench with live reload
cargo run --bin animatix-gui -- web/content/scenes/camera-lens.amx

# 2. Scaffold an article-companion scene (light paper theme + compact layout)
animatix init my-figure --template article

# 3. Export MP4 video, compact article GIF, or a three-state interactive web embed
animatix render scene.amx -o out.mp4
animatix render scene.amx --preset article-gif --theme paper -o out.gif
animatix render scene.amx --theme paper -o dist/embed.html

# 4. Query built-in DSL specs and run static & visual layout checks
animatix spec --list
animatix audit scene.amx --format brief
```

## What it does

- **2D and 3D in one file**: Combine vector shapes, typography, math formulas, plots, and `Space3D` solid geometry / curves / height fields with shared depth and styling.
- **One source, three outputs**: Export high-bitrate MP4 for video, delta-compressed GIFs + resting PNG posters for blogs, or `<amx-player>` bundles for interactive web articles.
- **Bipolar & custom themes**: Switch between built-in themes (`studio`, `paper`, `chalk`, `blueprint`) or define project/global custom themes in `animatix.toml` / `themes/*.toml`, and toggle `dark`/`light` polarity with `--theme` and `--appearance`.
- **Native GPU + WebAssembly**: The same Rust engine powers the desktop workbench, headless CLI renderer, and browser player.

## AI agent skills

This repository ships [`.agents/skills/`](.agents/skills/) following the open Agent Skills layout, so coding agents that support project skills (Claude Code, Codex, Cursor, Gemini CLI, etc.) can discover and load them automatically:

- **`animatix-explainer`** — Plan an illustrated technical article or pair animations with an existing post.
- **`animatix-scene`** — Author, revise, and visually audit a single `.amx` scene (`check` → `audit` → render).
- **`animatix-component`** — Build reusable, importable `.amx` components with public controls.

Pair them with the built-in MCP server (`animatix mcp --print-config`) for live compilation, visual inspection, and Studio sync—or use `animatix spec [topic] [--filter <q>]` directly from the CLI.

Example prompt in any compatible agent:

> "Use the `animatix-scene` skill to create a 6-second `paper`-theme animation explaining how a Bloom filter inserts and queries keys, audit it until clean, and export a compact `article-gif`."

## Repository layout

```text
crates/     Rust workspace crates (engine, renderer, syntax, text, CLI, native GUI, WebAssembly)
web/        Browser playground, showcase site, and <amx-player> SDK
docs/       Language reference, audit guide, narration workflow, and contributor docs
examples/   Runnable .amx examples and gallery scenes
tools/      CI gates, release scripts, quality checks, content sync, and Rust xtask utilities
```

See [docs/README.md](docs/README.md) for full documentation and [CONTRIBUTING.md](CONTRIBUTING.md) for development setup and CI gates.

Licensed under the [MIT License](LICENSE).
