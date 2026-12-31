# Animatix Web

Static Astro site (`amx.j4ger.dev`, root `/` for English and `/zh/` for Simplified Chinese) and `<amx-player>` WebAssembly embed SDK. Routes: `/`, `/showcase/`, `/comparisons/`, `/learn/`, `/playground/`, `/journey/`, and `/docs/`.

All live previews and editors use `<amx-player>` (WebGPU first, WebGL2 fallback) with inline AMX editing, diagnostics, keyframe ticks, and `.amx` / project ZIP export. See [Examples](../examples/README.md).

## Source map

| Location | Purpose |
|---|---|
| `web/app/` | Astro pages, shared layout, TypeScript interactions, npm lock |
| `web/content/scenes/` | Public AMX entries, wheel modules, and Fluent catalogs |
| `web/content/catalog/` | Feature and syntax specimens for `/docs/catalog/` |
| `web/content/templates/` | Shared layout components and film illustrations |
| `web/content/journey/` | Opening poster for the scroll-driven carriage story |
| `web/content/posters/`, `preview-manifest.json` | Native-rendered poster stills and source/poster integrity records |
| `web/embed/src/` | `<amx-player>` web component source |
| `web/runtime/` | Generated SDK and manifest; copied unchanged into distributions |
| `web/dev/` | Developer probes, outside the showcase |

The SDK is loaded from its external module URL rather than bundled by Astro/Vite. Its manifest, unified Wasm bundle (`animatix_web_bg.<build_id>.wasm`), and external font URLs (`fonts/<face>.<sha>.gz`) stay relative to that SDK. Generated site links use `SITE_BASE` (`/` locally, `/animatix/` on project Pages).

See [scene contracts](content/scene-notes.md) for parameter and media evidence. The embed API is independent of the website; external hosts must publish their own scene imports.

### Live figure editors

Playground and inline editors use `<amx-player>` editing APIs:

| API / Event | Behavior |
|---|---|
| `applySource(text)` | Async rebuild (imports, assets, external fonts); preserves last good preview on error; populates `player.buildDiagnostics`. |
| `setVars(obj)` | Async 150 ms debounced build-time `let` overrides (`--set NAME=VALUE`); restores `player.vars` on failure. |
| `setInputs(obj)` / `clearInputs()` | Synchronous frame-time overrides for single-scene `config { runtime_inputs }`. Example: [give-it-a-beat](../examples/reference/give-it-a-beat.amx). |
| `amxerror` / `amxframediagnostics` | Bubbling error (`resource` / `capability` / `version` / `build`) and per-frame diagnostic events. |
| `player.sourceDependencies` / `destroy()` | Read-only `{ modules, assets }` for project ZIP export (max 256 files / 64 MiB); `destroy()` releases GPU resources explicitly. |

## Run it

For fast local preview from any checkout directory (without rebuilding the Wasm SDK):

```sh
nix run .#serve
# http://127.0.0.1:8124/
# Pass --dev for Astro HMR, --build to force rebuilding web/app/dist,
# --rebuild-sdk to refresh web/runtime first, or --site to serve _site/.
```

`nix run .#serve` binds `0.0.0.0:8124` by default (pass `--host 127.0.0.1` or `SERVE_HOST=127.0.0.1` for loopback-only), builds `web/app/dist` when missing or stale, and serves it through `web/tools/dev/serve-web.py` overlaid onto live `web/` assets (`/content/`, `/runtime/`, `/assets/`, `/logo.svg`) with `application/wasm`, precompressed `.br` negotiation, and `no-cache` headers so `.amx` edits appear on reload. Override bind/root/prefix with `SERVE_PORT`, `SERVE_HOST`, `SERVE_ROOT`, `SERVE_FALLBACK`, and `SERVE_BASE`.

To assemble and verify the full distribution artifact (`_site/`) from the repository root:

```sh
nix develop .#web-ci
web/tools/build/ensure-web-pkg.sh
bash web/tools/site/site-artifact.sh _site
python3 web/tools/dev/serve-web.py 8124 _site
```

`site-artifact.sh` builds Astro, validates the SDK manifest against current inputs, commit, and package version, and overlays the Astro output while excluding development sources. Use `SITE_BASE=/animatix/ bash web/tools/site/site-artifact.sh _site-pages` for a project-path build.

For Astro HMR directly via npm inside the Nix shell, run `npm --prefix web/app ci` once, then `npm --prefix web/app run dev`. Assembled-site QA (`site-check.py --assembled`) is still required for distribution.

The `site-build` gate runs locked `npm ci`, Astro type checks, source-preset contract tests, root/subpath static generation, and scene/link/media-integrity checks, recording hashes in `site-manifest.json`. Nix pins Node 24 via `flake.lock`; npm pins Astro via `web/app/package-lock.json`.

### Verification and inspection tools

Browser smoke checks have two targets (neither replaces native scene checks, SDK integrity, text/raster parity, or transaction tests):

| Gate | Target | Purpose |
|---|---|---|
| `web-smoke` | `web/dev/smoke/` with the just-built SDK | Capability fixtures: shapes, external text/fonts, SVG, shared runtime, nested module chain, cues. |
| `site-smoke` | Assembled `_site/` only | Astro navigation, previews, poster-to-player handoff, WebGL2 fallback, graphics-unavailable state, playback, and seek. |
| `web-site-smoke` | Assemble `_site/`, then run `site-smoke` | PR/main integration in the Web Build job, reusing its SDK. |

Run inside the pinned `web-ci` shell (do not set shell markers manually):

```sh
nix develop .#web-ci --command tools/ci/ci.sh gate web-build web-smoke web-site-smoke
# Test an already assembled _site/:
nix develop .#web-ci --command tools/ci/ci.sh gate site-smoke
```

- **Depth & subpath**: set `SMOKE_DEPTH=deep` for full demonstration coverage (PRs touching renderer/embed/shaders escalate automatically); keep `SITE_BASE` identical between assembly and smoke testing.
- **Diagnostics & preflight**: artifacts land in `target/web-smoke/<suite>/attempt-<n>/`; Linux smoke runs Chromium under `xvfb-run -a` with a WebGPU clear preflight check.
- **Toolchain & hardware gates**: `wasm-bindgen-cli` matches `crates/animatix-web/Cargo.toml` (`tools/ci/ci.sh setup wasm-bindgen` outside Nix); hardware-only gates (`text-visual-parity`, `web-performance`) require `WPR_GPU=1`. See [Performance evaluation](../docs/performance_evaluation.md) for the web performance policy.

### Hosting and publication

The public site ([amx.j4ger.dev](https://amx.j4ger.dev/)) deploys via Cloudflare Pages with a signed SDK artifact from main CI.

## Embedding scenes in any page (`<amx-player>`)

For copy-and-run examples covering basic embeds, `#cue:name` navigation (`amxcuechange`, `player.activeCue`), and `#step`/`#pause` presentation mode (`stepNext()`, `stepPrev()`), see the Web SDK guide at [`web/app/src/pages/docs/web-sdk.astro`](app/src/pages/docs/web-sdk.astro) (published in [English](https://amx.j4ger.dev/docs/web-sdk/) and [简体中文](https://amx.j4ger.dev/zh/docs/web-sdk/)).

### Attributes & runtime behavior

- **Core attributes**: `src` (required), `autoplay`, `loop`, `controls`, `hold` (default `0.7`), `title`, `aspect`, `quality` (`draft` / `preview` / `production`), `data-vars`, `data-fonts`, `data-fps` (12–60), `eager`, `no-veil`, `debug-frame`.
- **Playback & budgets**: embeds lazy-load near the viewport, share one SDK runtime / WebGPU device, pause offscreen, respect `prefers-reduced-motion` / `saveData`, and step down cadence (`60..20` fps) under sustained frame drops (`window.__amxPageRasterPixels`, `window.__amxMaxPlaying`).
- **Host-driven & debug**: `sealed` removes built-in gestures (`play()`/`pause()`/`seek()`); `fit="cover"` crops to fill; `amxready` signals metadata readiness; `?amxdebug` or `d` toggles the debug HUD (`Shift+←/→` frame step, `c` copy report); `configureRuntime({ manifestUrl })` sets a custom manifest before load.

### Scene authoring & hosting requirements

Review scenes visually with `animatix storyboard` and follow [the house style](DESIGN.md) and [language specification](../docs/spec.md):
- Actors declared before the first keyframe without explicit opacity start hidden; later declarations paint over earlier ones; open `Path` actors need `fill_opacity: 0.0`.
- Runtime fonts are explicit — check `missing-glyph` diagnostics rather than assuming system fonts.
- Serve JS as `text/javascript` and Wasm as `application/wasm`, keep raw and `.gz` manifest files together, and allow anonymous CORS (`Access-Control-Allow-Origin`) plus CSP `script-src` / Wasm compilation / `connect-src` for cross-origin hosts.

Rebuild the `<amx-player>` component after editing `web/embed/src/`:

```bash
cd web/tools && npm install && npm run build:embed
```

## Engine layering

- **Parse/typecheck/expand** — `animatix-syntax` in `SourcesOnly` mode (in-memory source map; hosts publish imported `.amx` modules relative to each source URL).
- **Build** — font-context-aware entry points build a `Timeline` or multi-scene `Composition`.
- **Render** — shared `FrameGpu` (Vello GPU + fragment effects) presents via WebGPU or WebGL2 without CPU readback on ordinary frames.

### Capabilities and limitations

- **Multi-scene transitions**: GPU `TransitionCompositor` blends `play` edges and interpolates `shared_id` FLIP overlays.
- **Dynamic fetching**: transitive `.amx` imports (`missing_imports` / `add_module`), literal `Image`/`Svg` URLs, `Code` `text_file`/`diff_file`, and `config { font_files }` / `data-fonts` TTF/OTF faces (WOFF2 unsupported; browser fonts are not scanned) are fetched and cached per page.
- **Video & audio**: `Video` actors use browser `<video>` decoding (same-origin or anonymous CORS; `await player.seek(seconds)` waits for the sampled frame; see [Video authoring guide](../docs/video.md)). Audio tracks and `Video` audio are muted.
- **Export**: video export is native-only (FFmpeg); the web SDK exposes `encode_rgba_png` for RGBA readbacks.

### Differences from the desktop renderer

| | Desktop (CLI / GUI) | Web SDK |
|---|---|---|
| `Text`, `Math` (AsciiMath), `Code` highlighting | ✓ | ✓ (unified Wasm; manifest fonts) |
| `Image` / `Svg` assets | ✓ | ✓ (unified Wasm) |
| Fonts | system scan + bundled fonts | manifest faces (`web/fonts`) + `data-fonts` / `font_files` |
| Audio | muxed at export | not played |
| Video actor | rsmpeg (`video` feature) | browser playback and scrubbing |
| Video export | FFmpeg (`video` feature) | not available |
| Raster export | PNG / WebP | PNG encoding API (`encode_rgba_png`) |
| Build quality | `Production` (export), `Draft` (GUI) | `quality`: `draft` (default), `preview`, `production` |
| Build-time vars | `--set NAME=VALUE` | `data-vars` / `setVars()` |

Note: `draft` samples plot curves with 4× tolerance (`quality="production"` matches desktop export); single-scene `persist` without a successor omits `PersistTargetNotCarried`; `perf-tracing` is compiled out on wasm.

## Single SDK and runtime manifest

The web distribution is one SDK package (`web/runtime/`), built with `web/tools/build/build-web.sh`. Its `runtime-manifest.json` records build identity, versioned entry module, unified Wasm bundle (`animatix_web_bg.<build_id>.wasm`), integrity metadata, and on-demand external font faces (`fonts/<face>.<sha>.gz` from `web/fonts`).

```js
import { configureRuntime } from "./runtime/amx-player.js";
configureRuntime({ manifestUrl: "https://cdn.example/animatix/runtime-manifest.json" });
```

`configureRuntime` is page-wide and must run before any player starts loading.

## Diagnostics & probes

- `web/dev/perf-probe.html` — frame-cost harness (`window.__perf`), see `docs/performance_evaluation.md`.
- `web/dev/multi-probe.html` & `web/dev/svg-probe/` — multi-embed and SVG/Image media probes (`window.__probe_state`).
- Low-level Wasm debug exports (`debug_readback`, `debug_gpu_drain`, `set_render_scale`, etc.) are defined in `crates/animatix-web/src/lib.rs`.

## Testing

- `cargo test -p animatix-web` tests the native parse/build host; `cargo test -p animatix-web --test site_scenes` verifies public entries, nested imports, and SVG assets through the SDK fetch protocol.
- `web/tools/site/site-check.py` rejects retired AMX and developer utilities in `_site/`.

### Graphics backends

```sh
nix develop .#web-build -c bash web/tools/build/build-web.sh --dev
python3 web/tools/dev/serve-web.py 8124
```

The player defaults to `auto` (WebGPU with WebGL2 fallback). Call `configureRuntime({ backend: 'webgpu' })` or `configureRuntime({ backend: 'webgl2' })` before the first player loads to force a backend.
