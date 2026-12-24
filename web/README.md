# Animatix Web

The Astro site pairs a live 4-preset hero stage (opening on `camera-lens`, switching across `double-pendulum`, `three-shadows`, and `wagon-wheel`) with the interactive Code Lab (4 micro-scenes), the 5 selected scenes spread (`EditorialSpreads.astro`), Showcase, Learn, Playground, and the scroll-driven `/journey/` noise-cancellation explainer. English uses the root URLs and Simplified Chinese lives under `/zh/`; color theme follows the OS with light/dark overrides. See [Examples and source files](../examples/README.md#home-films).

All live embeds—including homepage previews, Showcase hover previews, detail pages, lessons, and techniques—use `<amx-player>`, trying WebGPU first and falling back to WebGL2. Detail pages start paused behind a still poster until ready. **View source** opens an inline AMX editor with syntax highlighting (using the SDK's tokenizer/parser), keyframe timeline ticks, live debounced rebuilds, and **Reset** / **Download AMX** / project ZIP export.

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

The Astro Playground and inline editors use the `<amx-player>` editing and parameter APIs:

- **`applySource(text)`** — async; prepares imports, assets, and required external fonts, replaces the document on success, resets the clock/landmarks, and returns build diagnostics. `player.buildDiagnostics` returns a detached copy of the current document's diagnostics. Failed builds reject with `.diagnostics` attached and retain the last working preview.
- **Diagnostics & static analysis** — Playground and inline editors combine compiler diagnostics (using Studio's Fluent catalog where translated) with static analysis. Each range uses 1-based line/column with an exclusive end and optional `file` (for imports) and `scene` (for compositions). When an actor label moves parents, `previous_declaration` locates the earlier one. Playground can still check drafts and export ZIPs when no graphics backend starts.
- **`setVars(obj)`** — async, 150 ms debounced build-time variable overrides (web equivalent of `--set NAME=VALUE`); merges into `player.vars`, preserves normalized playback position, and rejects with restored `player.vars` on failure. Calls during a debounce window share one rebuild promise. Applies to both single-scene documents and multi-scene compositions (each scene receives an isolated environment seeded from the shared prelude and overrides).
- **`setInputs(obj)` / `clearInputs()`** — synchronous frame-time overrides for numeric variables declared in `config { runtime_inputs: {"phase", "gain"} }` without rebuilding the document or resetting playback. Replaces the full snapshot; invalid keys or non-finite values throw synchronously without mutating state. Single-scene documents only. Example: [give-it-a-beat](../examples/reference/give-it-a-beat.amx).
- **`destroy()`** — explicitly releases player resources and rejects pending work with `error.kind === "cancel"`. Detaching or reparenting an element preserves its player; after `destroy()`, create a new element.
- **Errors (`amxerror`)** — load and attribute-driven failures emit a bubbling `amxerror` event with `detail: { src, kind, message, error, diagnostics? }` where `kind` is `resource`, `capability`, `version`, or `build`. Superseded or destroyed operations reject with `error.kind === "cancel"` without emitting `amxerror`. Explicit `applySource()` / `setVars()` failures reject their returned promises directly.
- **Frame diagnostics (`player.frameDiagnostics`, `amxframediagnostics`)** — `null` on a clean frame, otherwise `{ time, diagnostics }` (up to 8 entries per scene, `{ scene, diagnostic }`). The bubbling `amxframediagnostics` event fires when the issue set changes (and with an empty list on recovery).
- **Project export (`player.sourceDependencies`)** — read-only `{ modules, assets }` snapshot for the installed document. Playground's **Download project (.zip)** packages the source, transitive imports, and local assets with `animatix-project.json` (limit: 256 files, 64 MiB; non-relocatable URLs fall back to source-only download).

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

- **Depth & subpath**: set `SMOKE_DEPTH=deep` to cover all 15 demonstration pages (5 Showcase works, 6 lessons, 4 techniques) alongside navigation, preset, fallback, and editor recovery journeys. PRs touching the renderer, graphics bridge, embed player, SDK packaging, shaders, or fixtures escalate to `deep` automatically; maintainers can also trigger the manual **Web Regression** workflow. Set `SITE_BASE` (e.g. `/animatix/`) to match assembly when testing subpath builds.
- **Failure evidence & retries**: `target/web-smoke/<suite>/attempt-<n>/` retains logs, timing, and screenshots on both success and failure. Only exit status **75** (recognized browser startup adapter unavailability during preflight, before any journey) gets one clean restart; JS, resource, shader, paint, and post-navigation timeout errors fail immediately.
- **Linux compositor preflight**: `web-smoke`, `site-smoke`, and `web-transactions` launch Chromium under an isolated `xvfb-run -a` display (ANGLE/SwiftShader + Vulkan/SwiftShader) and verify a 64×64 cyan WebGPU clear via CDP compositor screenshot (`preflight.png`) before importing the SDK. Blank preflight pixels fail as an environment error without relaxing scene assertions.
- **Toolchain troubleshooting**: for `can't find crate for 'std'`, verify `ls "$(rustc --print sysroot)/lib/rustlib/"` includes `wasm32-unknown-unknown`. `wasm-bindgen-cli` must match the pin in `crates/animatix-web/Cargo.toml`; outside Nix, run `tools/ci/ci.sh setup wasm-bindgen` (`web/tools/build/wasm-tools.sh` reads the pin).
- **Wasm compression**: release builds use the `wasm-release` profile (fat LTO, 1 codegen unit, `panic = "abort"`, `+simd128`) and pinned `zopfli` 1.0.3 for `animatix_web_bg.<build_id>.wasm.gz` (fonts and JS use their own packaging paths).
- **Manual hardware gates** (outside PR matrix, require `WPR_GPU=1` and reject software adapters): `tools/ci/ci.sh gate text-visual-parity` and `tools/ci/ci.sh gate web-performance` (requires an idle host).

### Web performance policy

`web-runtime-perf.mjs` records paired cold/warm samples, relative ratios, absolute deltas, and 95% Student-t intervals in JSON, pinning engine raster scale and disabling adaptive quality to isolate renderer cost. A primary metric blocks only when the lower bound of both its relative (5% margin) and absolute intervals exceeds the limit; crossing both limits with uncertainty exits with status `2` (inconclusive). At least 3 valid pairs are required per metric.

| Primary metric | Provisional absolute floor | Basis |
| --- | ---: | --- |
| Cold player-ready startup | 50 ms | ~3 × 60 Hz frame intervals |
| Warm player-ready startup | 16.7 ms | ~1 × 60 Hz frame interval |
| Queue-depth-one p95 completion | 0.167 ms | 1% of a 60 Hz frame interval |

Override limits with `WPR_RELATIVE_MARGIN`, `WPR_COLD_READY_FLOOR_MS`, `WPR_WARM_READY_FLOOR_MS`, and `WPR_QUEUE_DEPTH_ONE_P95_FLOOR_MS`. CPU timings, batch throughput, JS heap, browser memory, and `wasm_memory_capacity_bytes` are diagnostic-only; integrity, raster dimensions, draw counts, nonempty output, and NVIDIA device verification remain hard checks.

### Hosting and publication

The public site ([amx.j4ger.dev](https://amx.j4ger.dev/)) deploys via Cloudflare Pages using the journal-backed publisher (GitHub Pages is disabled with no fallback workflow). Main CI signs the tested SDK artifact, and Pages verifies it before building Astro. See [Pages operations](../docs/cloudflare-pages.md) for branch ownership, configuration, and recovery. Keep `SITE_BASE` identical between assembly and smoke testing for subpath deployments.

## Embedding scenes in any page (`<amx-player>`)

For copy-and-run examples covering basic embeds, `#cue:name` navigation (`amxcuechange`, `player.activeCue`), and `#step`/`#pause` presentation mode (`stepNext()`, `stepPrev()`), see the Web SDK guide at [`web/app/src/pages/docs/web-sdk.astro`](app/src/pages/docs/web-sdk.astro) (published in [English](https://amx.j4ger.dev/docs/web-sdk/) and [简体中文](https://amx.j4ger.dev/zh/docs/web-sdk/)).

### Attributes & runtime behavior

- **Loading & playback**: embeds lazy-load within 200 px of the viewport via a single page-wide arrival queue (140 ms scroll settle, 900 ms cap) and share one SDK runtime / WebGPU device (WebGL2 uses one context per canvas). Without `autoplay` (or under `prefers-reduced-motion` / `saveData`), the player shows the scene's finished frame with a play button; offscreen instances pause automatically. Looping plays `duration + hold` (default `hold="0.7"`, dissolve wrap over ~0.28 s; `hold="0"` disables rest). Frame deduplication skips redraws when time, size, and revision are unchanged.
- **Core attributes**: `src` (required), `autoplay`, `loop`, `controls` (below-canvas play/pause, keyframe/cue landmark scrubber, time, speed 1×/1.5×/2×/0.5×), `hold`, `title`, `aspect` (`16:9`/`4:3`/`1:1`/`9:16`), `quality` (`"draft"` default / `"preview"` / `"production"` — controls build-time curve sampling fidelity), `data-vars` (JSON object of build-time `let` overrides), `data-fonts` (extra TTF/OTF URLs), `data-fps` (per-element cadence cap, 12–60), `eager`, `no-veil`, `debug-frame`.
- **Page-driven mode**: `sealed` removes built-in play/canvas gestures for host-driven `play()` / `pause()` / `seek()`; `fit="cover"` crops to fill the element box (default `contain`); wait for bubbling `amxready` before reading `duration`, `time`, or `timelineMarkers`.
- **Adaptive quality & page budgets**: per-element raster tracks device pixels up to 1.5× / 2 MP; page-wide raster caps playing embeds at `MAX_PAGE_RASTER_PIXELS` (4,000,000, overridable via `window.__amxPageRasterPixels`); `window.__amxMaxPlaying = N` parks excess embeds nearest-first. Sustained missed-vsync pressure steps down a page-wide cadence ladder (`60, 50, 40, 30, 24, 20` fps) before lowering raster scale.
- **Debug HUD**: enable `debug-frame` per element, `d` on a focused control strip, or `?amxdebug` on the URL for frame/render-scale readouts (`Shift+←/→` steps one frame, `c` copies) and a 5 Hz page-level stats overlay (`player.frame`, `player.totalFrames`, `player.pressure`, `player.debugReport()`).
- **Custom manifest**: call `configureRuntime({ manifestUrl })` before any player loads (defaults to sibling `runtime-manifest.json`).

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

- `web/dev/perf-probe.html` — frame-cost harness (`?scene=&players=&frames=&scales=&reps=&base=`), defaults to `web/tools/fixtures/web-runtime-perf/basic.amx`, publishes `window.__perf`, drains GPU via `debug_gpu_drain`. See `docs/performance_evaluation.md` §3.5.
- `web/dev/multi-probe.html` — four embeds publishing `window.__probe_state` (`?readback=1` for GPU-buffer readback).
- `web/dev/svg-probe/` — `Svg`/`Image` media probes (`index.html`, `variants.html`) with `__probe_state` readback.
- **Wasm debug API**: `m.build_id()`, `debug_fill(r, g, b)`, `debug_readback(t, cb)`, `debug_readback_rgba(t, cb)`, `debug_svg_stats(t_ms)`, `debug_bench_frames(n, dt)`, `debug_bench_warmup(n)`, `debug_gpu_drain()`, `debug_render_frame_uncached(t)`, `debug_dedup_stats()`, `set_render_scale(s)` / `render_scale()` / `raster_width()` / `raster_height()`, `uses_spatial_raster()`, `set_spatial_quality(q)` (0.25–1.0).

> Pin frames with `debug_readback(t)` rather than looping screenshots, and always compute a backdrop-only baseline before calling an average "empty".

## Testing

- `cargo test -p animatix-web` tests the native parse/build host; `cargo test -p animatix-web --test site_scenes` verifies public entries, nested imports, and SVG assets through the SDK fetch protocol.
- `web/tools/site/site-check.py` rejects retired AMX and developer utilities in `_site/`.

### Graphics backends

```sh
nix develop .#web-build -c bash web/tools/build/build-web.sh --dev
python3 web/tools/dev/serve-web.py 8124
```

The player defaults to `auto` (WebGPU with WebGL2 fallback). Call `configureRuntime({ backend: 'webgpu' })` or `configureRuntime({ backend: 'webgl2' })` before the first player loads to force a backend.
