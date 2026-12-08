# Animatix Web

The Astro homepage pairs the live wagon-wheel scene with three featured demos:
rain and the umbrella, three shadows, and the quiet carriage. The docs link to
the full Example library. Short editing exercises remain in Playground.
[Examples and source files](../examples/README.md#home-films)

The header groups the navigation and the GitHub, language and theme controls
on the right. On narrow screens, the navigation sits below the wordmark and
the controls. Showcase pages link back to the homepage gallery from their
breadcrumbs.
English uses the existing URLs and Simplified Chinese lives under `/zh/`. The
home entry uses the browser's language preference until a visitor chooses
English or 简体中文 in the menu. That choice is remembered, and deep links use
the language in their URL. Switching languages keeps the
current AMX draft and playhead. The default color theme follows the operating
system, with light and dark overrides. Themes apply to the website and playback
controls. The scene source, artwork, and recordings use their authored text and
colors.

The homepage and film detail pages share the live AMX player and expandable
source editor. The hero autoplays unless the visitor prefers reduced motion;
detail pages start paused. A still covers loading and recordings are fetched
only on request if live playback fails. Featured demos each suggest one edit.
Project ZIPs in the inline editor include imports and assets.

Showcase, Learn, Playground and the noise-cancellation journey use the live
AMX player. It tries WebGPU first and falls back to WebGL2. Showcase works,
lessons and techniques start paused. After a live playback failure a Showcase
work offers **Play recording**, which fetches the video on demand.
Insertion sort is the downloadable example in Quickstart.

The timeline uses the full player width in narrow previews, above the other
controls. The ticks show
authored keyframes and move when a source edit successfully rebuilds the scene.
Tutorial and technique lists show the goal of each scene in the current language.
The homepage also lists the examples and links to GitHub Releases from the
Linux, macOS, and Windows tabs. Quickstart has separate GUI and CLI paths.
**View source** pauses the scene and opens its complete, editable AMX file beside
the preview. Definitions and keyframes are shown as cells in one text buffer.
In these inline previews, seeking on the timeline scrolls to the corresponding
timestamp cell. The editor rebuilds after a short pause in typing and keeps
the current playhead position.
Build errors leave the previous scene available. **Reset** restores the original
file. Showcase presets update the editable source, and **Download AMX** saves
the current draft. Playground starts with the source panel open and loads a
scene when it is selected. Switching scenes asks for confirmation when the draft has unsaved
edits. The editors wrap long lines visually and preserve the source text.
They highlight AMX keywords, literals, identifier roles and keyframes using
the SDK's tokenizer and parser, independently of live preview builds.

The noise cancellation example at `/journey/` presents a 16-second captioned explainer about
active noise cancellation on a train. One live AMX scene plots a low tone, the
headphones’ opposing wave, and their sum at the ear on the same pressure scale.
Scrolling forward or backward seeks through the film. Reduced-motion mode
selects a still for each passage. Visitors can play the film independently,
scrub its timeline, or edit `quiet-carriage.amx` in place. **Try half strength**
sets `speaker_level` to `0.5` in the same editor and replays the scene. A native opening
frame covers initial loading and the player offers a retry after an error.

## Source map

| Location | Purpose |
|---|---|
| `web/app/` | Astro pages, shared layout, small TypeScript interactions, npm lock |
| `web/content/scenes/` | Public AMX entries, wheel modules and Fluent catalogs |
| `web/content/templates/` | Shared layout components and film illustrations |
| `web/content/journey/` | Opening poster for the scroll-driven carriage story |
| `web/content/posters/`, `previews/`, `preview-manifest.json` | Native-rendered media and source/media integrity records |
| `web/embed/src/` | Existing `<amx-player>` web component |
| `web/runtime/` | Generated SDK and manifest; copied unchanged into distributions |
| `web/dev/` | Developer probes, outside the showcase |

The SDK is loaded from its external module URL, not bundled by Astro/Vite.
Its manifest, unified Wasm bundle (`animatix_web_bg.<build_id>.wasm`), and external font URLs (`fonts/<face>.<sha>.gz`) stay relative to that SDK.
Generated site links use `SITE_BASE` (`/` locally, `/animatix/` on project Pages).

See [the implementation record](../docs/web-reboot.md) for verification limits
and [scene contracts](content/scene-notes.md) for exact parameter and media evidence.
The embed API is independent of the website; examples must publish their own scene imports.

### Live figure editors


The current Astro Playground provides source editing. The former tour editor
has been retired. The shared element-level
`applySource(text)` is asynchronous: it prepares imports, assets, and required
external fonts, then replaces the document on success. It
resets the clock and landmarks, and returns the build diagnostics. After the
initial load or a successful edit, `player.buildDiagnostics` is a detached
copy of that document's diagnostics. A failed build rejects with
`.diagnostics` attached and retains the last successful preview.

Build diagnostics from a named scene include its `scene` name. When an actor
label moves to another parent, the primary range points to the new declaration
and `previous_declaration` locates the earlier one. Each range uses its own
one-based line and character column, an exclusive end, and a `file` path for
an imported module. An omitted path refers to the editable entry document.

The Playground and inline editors combine compiler diagnostics with the
same static analysis used by Studio. A malformed line can still yield
diagnostics farther down the draft. Static feedback does not decide whether
a successful build replaces the preview. Where a translation exists, compiler
diagnostics use Studio's Fluent catalog. Click an issue in the current file
to select its source location. Issues in imports or without
a location remain visible without jumping to an unrelated line. The list also
reports issues on the currently presented frame when the editor matches the
preview. Reset restores the original source; edits live only on the page.

`applySource(text)` and `setVars(obj)` return promises. `setInputs(obj)` and
`clearInputs()` are synchronous frame-time updates. `destroy()` explicitly
releases an element's player resources; removing or reparenting the element does
not destroy it.

Calls made during the 150 ms `setVars()` debounce share one rebuild result; each
returned promise settles with that batch. A failed or superseded source reload
rejects outstanding variable promises and restores `player.vars` to the last
committed values. Explicit destruction rejects pending work with
`error.kind === "cancel"`. A detached element can be reattached with its player
and document intact; after `destroy()`, create a new element to mount again.

Loading and attribute-driven rebuild failures emit a bubbling `amxerror` event
with `detail: { src, kind, message, error, diagnostics? }`. `kind` is one of
`resource` (source, import, font or media fetch), `capability` (graphics backend
or required runtime capability), `version` (manifest or runtime
identity mismatch), or `build` (source analysis or document build). `error` is
an `Error` carrying the same `kind`; `diagnostics` is present when the build
produced diagnostics. Superseded or destroyed operations reject with
`error.kind === "cancel"` and do not emit `amxerror`. Explicit `applySource()`
and `setVars()` failures reject their returned promises with the same
`kind`/`diagnostics` fields instead of emitting an event for the caller's
operation. Plain build error messages include the file and known coordinates
when the primary error is in an imported file. The structured diagnostic
keeps the message and location separate for editor display.

The Playground can still check a draft and package its source project when no
graphics backend starts. In that mode the source diagnostics describe parsing,
analysis, and import resolution, not validation of a rendered frame. The
preview continues to show the graphics error. ZIP packaging uses the same
relative paths and fetch and size checks as export from a live preview.

The read-only `player.sourceDependencies` snapshot lists `{ modules, assets }`
for the last successfully installed source, or is `null` before a document is
loaded. Module paths are relative to the entry source URL where applicable;
asset values are resolved fetch URLs. Both arrays are detached copies.
In the Playground, **Download source (.amx)** saves the current editor contents,
including drafts that do not build. **Download project (.zip)** packages a
successful build's source, transitive imports and referenced local assets in their
relative directories. Extract the archive together and use the entry path in
`animatix-project.json` to find the main AMX file. Links that cannot be moved with
the scene, such as absolute or query-bearing URLs, prevent project download;
the Playground shows the dependency and still offers the source-only download.
A project ZIP is limited to 256 files and 64 MiB of file data.

Runtime frame errors are separate from load and edit failures. Playback and
scrubbing continue with a small notice on the affected frame. The read-only
`player.frameDiagnostics` getter is `null` on a clean frame, otherwise it is a
snapshot `{ time, diagnostics }` of the last presented frame. `time` is the
player's global time in seconds. The snapshot reports up to eight errors per
evaluated scene; each entry is `{ scene, diagnostic }`, where `scene` names the originating composition scene
(or is null for a standalone scene) and `diagnostic` has the same shape as a
build diagnostic. Engine messages may also include scene-local time.

The bubbling `amxframediagnostics` event carries that same snapshot in
`event.detail` when the set of issues changes, and an empty `diagnostics` list
when the frame recovers. A persistent issue does not dispatch once per frame;
read the getter to inspect its latest timestamp. Debug GPU readback reports a
render error rather than returning fallback pixels for an invalid frame and
does not affect the visible frame's diagnostics.

The parameter-slider counterpart is `setVars(obj)`: build-time overrides —
the CLI's `--set NAME=VALUE` — merged into the scene's `let` defaults and
rebuilt asynchronously in place, debounced, with the playback position preserved. See
`data-vars` under "Embedding scenes in any page".

For a live frame-time signal, declare its numeric variable name in a single
scene's `config.runtime_inputs` and call `setInputs(obj)`:

```amx
config { runtime_inputs: {"phase", "gain"} }
let phase = 0
let gain = 1
```

```js
player.setInputs({ phase: 0.6, gain: 1.5 });
player.clearInputs(); // remove the complete live-input snapshot
```

`setInputs` replaces the full snapshot; each key must be listed in
`runtime_inputs`, and each value must be a finite JavaScript number. Runtime
inputs override the named value through the frame expression environment, so
plots, markers, readouts, and `always` expressions observe the same signal.
This is an overlay: `always` and timeline tracks keep running underneath it,
and `clearInputs()` reveals their value for the current frame. Calls require a
loaded single-scene document; multi-scene compositions report that runtime
inputs are unsupported. Updating inputs does not rebuild the document or reset
playback. A paused player redraws immediately at the same time, while a playing
player keeps its clock and continues with the new value. A rejected input call
throws synchronously and leaves the accepted snapshot and image intact. A
successful document install clears the snapshot; a failed rebuild leaves the
current document and its inputs in place. In the [rhythm study](content/scenes/give-it-a-beat.amx), the beat interval controls the tile delays and when the sentence appears.

## Run it

For fast local preview from any checkout directory (without rebuilding the Wasm SDK):

```sh
nix run .#serve
# http://127.0.0.1:8124/
# Pass --dev for Astro HMR, --build to force rebuilding web/app/dist,
# --rebuild-sdk to refresh web/runtime first, or --site to serve _site/.
```

`nix run .#serve` binds `0.0.0.0:8124` by default (ready for Tailscale/LAN; pass `--host 127.0.0.1` or `SERVE_HOST=127.0.0.1` for loopback-only), builds `web/app/dist` when missing or stale, and serves it through `serve-web.py` overlaid onto live `web/` assets (`/content/`, `/runtime/`, `/assets/`, `/logo.svg`), so edits to `.amx` scenes appear on reload. Override bind/root/prefix with `SERVE_PORT`, `SERVE_HOST`, `SERVE_ROOT`, `SERVE_FALLBACK`, and `SERVE_BASE`.

To assemble and verify the full distribution artifact (`_site/`) from a plain terminal at the repository root:

```sh
nix develop .#web-ci
web/tools/build/ensure-web-pkg.sh
bash web/tools/site/site-artifact.sh _site
python3 web/tools/dev/serve-web.py 8124 _site
# http://127.0.0.1:8124/
```

`site-artifact.sh` builds Astro and verifies the SDK against the current inputs,
commit and package version before assembly. Assembly copies the current Astro
pages, their content, and real SDK files. Use
`SITE_BASE=/animatix/ bash web/tools/site/site-artifact.sh _site-pages` for a project-path
build, served beneath `/animatix/` rather than the host root.

For Astro HMR iteration directly via npm, run `npm --prefix web/app ci` once, then
`npm --prefix web/app run dev` inside the Nix shell (Vite serves `/content/`, `/runtime/`,
`/assets/`, `/logo.svg`, `/dev/`, and `/embed/` from `web/` during dev). The final
assembled-site workflow above is still required for distribution QA (`site-check.py --assembled`).

The `site-build` gate runs locked `npm ci`, Astro type checks, source-preset
contract tests, root/subpath static generation and nonempty scene/link/media-integrity checks.
The generated `site-manifest.json` records the exact new page and bundle hashes;
assembly verifies that inventory independently of the source build directory.
`site-scenes` retains an explicit regression-source inventory and checks all
new canonical AMX sources; no test discovers product coverage from old HTML.
Nix pins Node24 via `flake.lock`; npm pins Astro and transitive dependencies via
`web/app/package-lock.json`. This is not an offline Nix npm dependency closure.

### Verification and inspection tools

```bash
# Exercise the live-playback entry, WebGL2 fallback and recording recovery:
tools/ci/ci.sh gate web-site-smoke

# Extract and render keyframes from an .amx scene and generate a contact sheet:
tools/quality/render-keyframes.sh web/content/scenes/insertion-sort.amx /tmp/insertion_sort_frames
tools/quality/contact-sheet.sh /tmp/insertion_sort_frames /tmp/insertion_sort_sheet.png
```

For a `can't find crate for 'std'` error, check that the active toolchain includes
the Wasm target:

```sh
ls "$(rustc --print sysroot)/lib/rustlib/"
```

`wasm-bindgen-cli` must match the pin in `crates/animatix-web/Cargo.toml`.
The web shell supplies the matching CLI on x86_64 Linux. On other platforms or
outside Nix, use `tools/ci/ci.sh setup wasm-bindgen`, which installs a verified
release in a user-writable directory. `web/tools/build/wasm-tools.sh` reads the pin; do
not duplicate its version in setup commands.

`tools/ci/ci.sh gate web-smoke` (in `nix develop .#web-ci`, after
`web-build`) exercises small SDK capability fixtures. `web-site-smoke` assembles
the real Astro distribution and follows its critical user journeys.
`site-smoke` tests an already assembled `_site/`. Set `SMOKE_DEPTH=deep` to
exercise all 15 current demonstration pages. See [browser smoke
contracts](../docs/web-smoke.md) for assertions, failure evidence and the
startup-retry policy.

The web build uses the pinned `zopfli` 1.0.3 tool only to create the unified
Wasm bundle's gzip representation (`animatix_web_bg.<build_id>.wasm.gz`). Brotli
and gzip font/script assets (`fonts/<face>.<sha>.gz`, JS modules) have their
own packaging paths; this pin does not imply that every package asset is
compressed with zopfli.

Two hardware checks are intentionally manual and are not PR matrix gates:
`tools/ci/ci.sh gate text-visual-parity` compares browser text rendering against
the native reference, and `tools/ci/ci.sh gate web-performance` measures browser
runtime performance. Both require `WPR_GPU=1` and reject software adapters;
the performance run also requires an idle host. Run them in `nix develop
.#web-ci` with the final SDK build available. Their results are evidence for
the tested machine and build, not cross-platform GPU coverage.

### Web performance policy

The Web performance harness keeps cold and warm paired samples, relative
new/old cost ratios, paired absolute cost deltas, and both 95% confidence
intervals in its JSON report. Its three primary user-impact metrics are cold
player-ready startup, warm player-ready startup, and queue-depth-one p95
completion latency. Warm startup creates a player in a reused context; it does
not measure `applySource()` cached-source rebuilding.

Frame-cost comparisons pin the engine raster to the requested scale and disable
the embed's adaptive quality controller in the benchmark page. The report
includes the startup raster before pinning and verifies the fixed scale and
raster dimensions before and after each measured phase. This isolates renderer
cost at equal resolution; it does not measure adaptive playback behavior. The
legacy frame hash is a measurement reference, not a visual golden. Review the
current renderer's captured frames for visual quality.

The 5% relative margin remains a signal. A primary metric blocks only when the
lower bound of both its relative-ratio interval and absolute-delta interval
exceeds the corresponding limits. A result is “no material regression” when
the upper bound of either interval stays within its limit. If uncertainty
crosses both limits, or required pairs are missing or invalid, the result stays
inconclusive and the gate exits with status 2. The absolute floors are
provisional engineering materiality limits, not validated product SLOs:
at least three valid pairs are required for each metric interval.

| Primary metric | Provisional absolute floor | Basis |
| --- | ---: | --- |
| Cold player-ready startup | 50 ms | About three 60 Hz frame intervals |
| Warm player-ready startup | 16.7 ms | About one 60 Hz frame interval |
| Queue-depth-one p95 completion | 0.167 ms | One percent of a 60 Hz frame interval |

The relative margin and three absolute floors can be overridden with
`WPR_RELATIVE_MARGIN`, `WPR_COLD_READY_FLOOR_MS`,
`WPR_WARM_READY_FLOOR_MS`, and `WPR_QUEUE_DEPTH_ONE_P95_FLOOR_MS`. The chosen
values and their provisional status are recorded in the report.

CPU frame timings, source/document phases, batch throughput, JavaScript heap,
browser-wide memory, and Wasm memory capacity are diagnostic-only; they do not
change the primary verdict. Unsupported optional measurements are reported as
unverified. `wasm_memory_capacity_bytes` is linear-memory buffer capacity, not
resident memory or process RSS. `heap_bytes` is a JavaScript heap sample after
the run, not peak memory. The browser-wide memory API may be unavailable because
the benchmark server does not establish cross-origin isolation.

Queue-depth-one latency includes `render_frame()` plus awaited
`debug_gpu_drain()`, including browser and Wasm promise overhead; it is a
pipeline-completion proxy, not pure GPU time or v-sync playback latency. The
paired Student-t intervals describe the six cold and three warm pairs from one
Chromium process. They do not cover between-process/day variance or correct for
multiple comparisons, so the report treats only the three designated primary
metrics as blockers. Integrity, matching quality/scale/raster dimensions,
actual draw counts, nonempty output, and proof that each engine-created device
uses NVIDIA remain hard checks.

Nix users can also preview via `nix run .#serve` (binds `0.0.0.0:8124` by default, pass `--host 127.0.0.1` / `SERVE_HOST=127.0.0.1` for loopback-only; supports `--dev` for Astro HMR, `--build`, `--rebuild-sdk`, `--site`, plus `SERVE_PORT`, `SERVE_HOST`, `SERVE_ROOT`, `SERVE_FALLBACK`, and `SERVE_BASE`): in default mode it serves `web/app/dist/` overlaid onto live `web/` runtime/content directories through `web/tools/dev/serve-web.py` with `application/wasm`, precompressed `.br` negotiation, and `no-cache` headers so scene edits show on reload without triggering an implicit Wasm build.

Release builds go through the `wasm-release` profile (root `Cargo.toml`: fat
LTO, one codegen unit, `panic = "abort"`) with `+simd128` enabled, kept separate
from the `release` profile so tuning it cannot move a native benchmark baseline.
The compiler profile's earlier A/B measurements are recorded in
`docs/performance_evaluation.md`; they do not substitute for measurements of
the current unified SDK.

The SDK package serves all scenes through one unified Wasm bundle
(`animatix_web_bg.<build_id>.wasm`); external font faces (`fonts/<face>.<sha>.gz`
from `web/fonts`) are fetched only when required.

Deploy the assembled `_site/`, not the repository's raw `web/` directory.
`web/tools/site/site-artifact.sh` validates the SDK manifest and overlays the Astro
output while excluding development sources. Release packaging uses the same
assembler. Browser playback uses WebGPU or WebGL2. Font faces are fetched from the SDK
manifest and gzip uses the native `DecompressionStream` API.

### Hosting and publication

The public site, [amx.j4ger.dev](https://amx.j4ger.dev/), uses Cloudflare Pages.
Main CI signs the original tested SDK artifact; the journal-backed publisher
selects that source revision, and Pages verifies the SDK and builds Astro.
See [Pages operations](../docs/cloudflare-pages.md) for branch ownership,
configuration, recovery and custom-domain responsibilities.

[The GitHub Pages workflow](../.github/workflows/pages.yml) is a manual fallback,
not an automatic main deployment. It requires
`ANIMATIX_GH_PAGES_FALLBACK=enabled` plus GitHub Pages configuration; the production
GitHub Pages host is disabled. Do not enable two publishers for the same domain.

Site links also support a configured subpath such as `/animatix/`. Keep the
assembly and test `SITE_BASE` values identical. See the hosting requirements below
for MIME types, compression and CORS.

## Embedding scenes in any page (`<amx-player>`)

For a copy-and-run introduction, see the Web SDK guide in
[English](https://amx.j4ger.dev/docs/web-sdk/) or
[简体中文](https://amx.j4ger.dev/zh/docs/web-sdk/). It covers a basic embed,
named cues, and presentation mode.

Replace the host and illustrative `figures/` paths below with your deployed SDK
entry and scene files.

```html
<script type="module" src="https://your-host/amx-player.js"></script>

<!-- All runtime capabilities (Text, Math, Code, Image, Svg, raster encoding) ship in one unified Wasm bundle. -->
<amx-player src="./figures/tokens.amx" autoplay loop controls
            title="From text to tokens" aspect="16:9" hold="1.5"></amx-player>

<!-- Math scenes load their fonts (such as Fira Math) from the font manifest -->
<amx-player src="./figures/equation.amx" quality="production"
            title="Attention as soft maximum"></amx-player>
```

Behavior:

- **Lazy** — nothing is fetched until the element nears the viewport
  (IntersectionObserver, 200px margin). The page shares one SDK runtime and,
  on WebGPU, one device across its embeds. WebGL2 uses one context per canvas.
- **No build-time poster** — the skeleton (aspect-ratio placeholder with a
  shimmer) is replaced by the scene's *finished* frame, not its first one.
  This provides a complete composition for readers who do not play the scene
  or prefer reduced motion. New showcase scenes should also have a composed
  opening frame, as described in [the house style](DESIGN.md).
- **Autoplay** — plays on visibility unless `prefers-reduced-motion` or
  `navigator.connection.saveData` says otherwise; offscreen instances pause
  automatically; without `autoplay` (or in those quiet modes) the embed stops
  on that finished frame with a play button.
- **Attributes**: `src` (required), `autoplay`, `loop`, `controls` (control
  bar below the picture — play/pause, landmark scrubber, time, speed),
  `hold` (seconds, default 0.7), `title` (a11y label, shown while loading),
  `aspect` (`16:9`/`4:3`/`1:1`/`9:16`, auto-detected from the scene
  afterwards), `quality` (below), `data-vars` (build-time
  overrides, below), `eager` (start loading when the element connects, even
  offscreen), `sealed` and `fit` (page-driven mode, below),
  `no-veil` (suppress the generic loading veil so a page can paint its own
  `.poster-plate` under the player; error veils still show),
  `debug-frame` (frame readout, below).
- **Controls UX** — the strip lives *below* the canvas, full-height and
  always visible: it never covers the picture, and it doubles as the
  timeline inspector. The engine reports the author's `#2s` keyframe
  declarations (and, in compositions, scene starts and transition windows);
  the strip draws them — ticks for keyframes, diamonds for scene starts,
  hatched spans for transitions — so the bar *is* the scene's structure.
  In narrow embeds, the timeline takes its own row above playback, time, and
  speed. A host with its own controls can read `player.timelineMarkers` for a
  snapshot of the current document's landmarks (`{ t, kind, dur }`, times in seconds).
  An AMX `#cue:name` appears as `{ t, kind: "cue", id: "name", dur: 0 }`.
  Compositions prefix the name with `Scene::` and report the time on the
  composition clock. These anchors are available to host scripts.

  **`debug-frame`** replaces the time chip with a readout for locating a broken
  frame: `f<frame> / <total>  <seconds>  @60fps  rs<render scale>`. The frame
  index is a label on a nominal 60 fps reporting grid (the player renders on
  rAF, so it is not a clock); the seconds are the reproducible value and go
  straight into `animatix image --time`. `rs` is the adaptive render scale the
  quality controller settled on, which distinguishes a raster-scale shimmer
  from a geometry defect. Turn it on per element with the attribute, for a
  whole page with `?amxdebug` on the URL (works on a deployed page without
  editing markup), or per focused strip with `d`. Then **Shift+←/→ step exactly
  one frame** (pausing first, so the rAF clock cannot move off it) and **`c`**
  copies the line to the clipboard and the console. Needs `controls` — the
  readout lives in the strip; `player.frame`, `player.totalFrames` and
  `player.debugReport()` work on any ready player regardless.

  **`?amxdebug`** also adds a page-level stats panel — the readout for "the page
  feels choppy", as opposed to "this frame looks wrong". Fixed
  top-right, pointer-transparent, 5 Hz, one `<pre>` rewritten in place, so it
  does not change what it measures. It reports the achieved page cadence
  (`fps / 60` grid) against how many embeds are visible, playing and drawing;
  the page's raster-pixel total against its budget; and one line per embed:
  state, `rs` (the scale the engine actually rasters at) against `disp` (the
  display match) with the two multipliers that took it (`×q` quality ladder,
  `×px` page pixel budget), `▼` when the raster is below the display match
  (upscaled blit) and `▲` when it supersamples, the raster size, target fps,
  measured render cost, missed-vsync pressure, the controller's current reason
  (`ok`, `budget:fps`, `budget:raster`, `budget:pixel`), and the share of ticks
  the frame dedup absorbed. Players read from the document rather than from the
  module's instance set, so a page that imports the bundle twice still reports
  every element.
  Mouse: hovering the strip freezes the clock and peeks the frame under the
  pointer (snapping to landmarks within 0.2 s); leaving resumes, unless a
  click latched the pause. Clicking the strip sets the position and toggles
  the latch; clicking the *canvas* pauses latched — resume only via a strip
  click (the inspection model the user asked for). Touch: tap toggles,
  drag scrubs. While pressed (or peeking) the clock is frozen — the
  inspected frame is what shows, and playback continues from there on
  release. Arrow keys step between landmarks, Home restarts, Space/K
  toggles. The speed chip cycles 1× → 1.5× → 2× → 0.5× (dt scaling keeps
  holds and dissolves proportional).
- **`quality`** — per element, `"draft"` (default) / `"preview"` /
  `"production"`: the build fidelity, i.e. what `BuildQuality` bakes into the
  document at build time. Draft matches the desktop GUI's editing preview;
  production matches what a desktop export renders — the visible difference is
  plot-family sampling (a draft build samples plot curves with 4× the
  tolerance). Changing the attribute rebuilds the scene. Not to be confused with
  *raster* scale, which the element also chooses for itself (below).
- **`data-vars` / `setVars(obj)`** — build-time variable overrides, the web form
  of the CLI's repeatable `--set NAME=VALUE`: each name shadows the scene's own
  `let NAME = …` default, so one template serves many values
  (`web/dev/var_probe.amx` is the probe scene a slider demo can drive). The
  attribute holds a JSON object of number/string/boolean values — write numbers
  as numbers, because a JSON string becomes a string *literal*; `setVars`
  *merges* into the set in effect (so a slider sends just its own name) and
  returns a promise for the debounced rebuild (~150 ms). Playback keeps its
  proportional position
  (the same normalized `t` on the new timeline) and a playing embed keeps
  playing. A set that does not build warns and keeps the previous document, so
  an out-of-range slider value never blanks the figure; a value the engine
  cannot hold (an object, `NaN`, a string with a newline or a backslash) is
  dropped with a console warning, and the wasm `set_vars` reports how many
  entries it accepted. `player.vars` reads the set back. Overrides reach a
  single-scene document only — a composition reports `vars-not-applied` as a
  warning diagnostic, because the browser installs no `tracing` subscriber to
  hear the engine's own note.
- **Raster scale** — internal, no attribute. The canvas backing store tracks the
  device pixels the element actually shows (`CSS px × devicePixelRatio`, read
  from `devicePixelContentBoxSize`), supersampling only up to a **1.5× / 2-megapixel**
  cap (a HiDPI pane asks for more device pixels than a 1280×720 scene has detail
  to give, so 2× bought nothing but quadrupled GPU work). Plain `devicePixelRatio`
  is still honoured up to that cap. Layout is unaffected — the timeline still
  evaluates against the scene's `SceneDimensions`.
- **Page raster budget** — the per-element cap above only bounds one figure. The
  player sums every *playing and visible* embed's display-matched raster and, when
  the total exceeds `MAX_PAGE_RASTER_PIXELS` (**4,000,000**), scales them all by
  `sqrt(budget / total)` (uniform, so the page stays visually consistent). Read
  `window.__amxPageRasterPixels` to override the budget for a page or a probe;
  `player.displayScale` / `player.pixelScale` / `player.rasterPixels` expose the
  split. The pressure ladder and the page budget are combined with **min**, never
  multiplied, so they cannot compound. When pressure does bind, large embeds skip
  extra raster rungs (≥1.5 MP: +2, ≥0.6 MP: +1).
- **Page concurrency cap** — `window.__amxMaxPlaying = N` (finite, ≥1; read at
  allocation time like the raster budget) keeps at most N embeds *live*: the
  scheduler plays the N nearest the viewport centre and **parks** the rest —
  the timeline stops and nothing is drawn, but no play affordance is shown and
  the scheduler owns resumption, so a scroll hands the slot to the next figure
  without a reload. `_parkedFromPage` marks a parked embed and the `?amxdebug`
  HUD prints its state as `park`. This is the lever for a page carrying several
  figures: a browser frame costs a fixed full-target pass per playing embed, and
  the raster budget cannot buy that back (an empty scene costs about what a full
  one does — `docs/performance_evaluation.md` §3.7). Unset means every visible
  embed plays, the historical behaviour.
- **`data-fps` / `fps`** — per-element cadence cap, clamped to 12–60, default 60.
  The page-wide pressure ladder can lower it further, never raise it.
- **Adaptive quality** — the compensation for a page that cannot hold the frame
  rate is a page-wide **cadence ladder** (`CADENCE_STEPS = 60,50,40,30,24,20`),
  applied **fps before raster**: lowering a frame's *rate* costs no sharpness,
  while lowering resolution blurs the figure. The feedback is a **gated
  missed-vsync ratio** measured from the rAF timestamp gaps on the committed 60 Hz
  steps — *not* each embed's own render time. `queue.submit` returns before the
  GPU draws, so render time cannot see GPU cost (a 3.5 ms GPU frame reports
  ~0.5 ms of CPU encode); a controller fed on it never adapts. A single
  exogenous >200 ms stall, a scroll, or a hidden tab is excluded, so those do not
  cost a quality notch. Only at the ladder floor (20 fps) with sustained pressure
  is a smaller raster tried, and a trial is judged by the pressure ratio, not by
  CPU encode time (which barely changes with resolution). Each embed is given a
  phase offset so N figures do not all render in one tick, and a hard per-tick
  cap derived from the ladder. The loop is capped to the 60 fps timeline grid
  (measured refresh, so 120/144 Hz renders 60), autoplay draws are skipped while
  scrolling, and an embed whose held frame has not changed is not re-rendered.
  `player.set_render_scale(s)` / `render_scale()` still work; `player.pressure`
  and `debugReport()` report the live signal. `web/dev/adaptive-probe.html` with
  `web/tools/test/adaptive-probe.mjs` measures the policy: `AP_MANUAL=0` is real rAF
  (needs a headed window), `AP_MANUAL=1` is the synthetic-tick mode used by CI
  (`AP_INJECT=<steps>` injects pressure deterministically). §3.7 of
  `docs/performance_evaluation.md` has the frame-cost numbers.
- **Custom SDK manifest** — import `configureRuntime` from the loader module
  and call `configureRuntime({ manifestUrl })` before any player starts loading.
  By default, the manifest is resolved beside the loader module.

### Looping

A scene's timeline ends at whichever comes first: its last keyframe, or a
duration declared with `config { duration: N }`. A declared duration *overrides*
the inferred length rather than extending it, so the scenes here declare one
(`duration: 6.0` and friends) to buy themselves a trailing rest — without it the
composition reaches full density on the final frame, and a naive wrap cuts
straight back to an empty stage. Measured on the pre-redesign demos, the wrap
dropped the frame from 89 to 13 distinct colours (positional: 159 to 1).

So a looping embed plays `duration + hold`: the finished frame rests at full
opacity for `hold` seconds, then dissolves out over the last ~0.28 s and the
build-up fades back in. Set `hold="0"` for an unadorned loop. `hold` is the
embed's own knob and applies to any scene, declared duration or not — useful for
third-party scenes that cannot be edited.

A `play()` issued from the poster/finished frame restarts at 0 rather than
continuing the rest — a loop kicked off by a card hover or a scroll gesture
always begins with the build-up, not the hold.

### When a scene arrives

A figure loads when it comes within 200 px of the viewport, and its arrival is a
burst of main-thread work: fetch the `.amx` (plus imports and assets), one or two
*synchronous* wasm builds (23–54 ms for a tour scene, measured), then the first
render. Starting that while the reader is still scrolling puts a long task inside
the frames they are using to move — which is what a "choppy" page is made of,
since a steady frame on real hardware is ~4 ms.

So arrivals go through one page-wide queue: nothing starts until the scroll has
settled for 140 ms, and only one figure builds at a time. A figure scrolled past
before its turn is dropped and re-queued if it comes back. Both rules are capped:
a queue head waits at most 900 ms even on a page that never stops scrolling, and a
`src` change re-enters the queue immediately. The visible cost is that a
scene you stop on appears ~150 ms later than it used to, covered by its skeleton;
the cost avoided was a 40–170 ms hitch in the middle of every scroll. A grid of
figures fills in one at a time rather than all at once — the same total work, but
never stacked into the same frames.

A figure that has stopped changing does not redraw either. A loop rests on its
finished frame for the whole `hold` window while the player keeps asking 60 times
a second, so the engine compares what a frame depends on (time, scene and raster
and surface size, document revision) against what is already on the canvas and
does nothing when they match — measured at 13% of ticks on this site's own tour.
See `docs/performance_evaluation.md`, "A frame already on the screen is not a
frame to draw".

### Page-driven playback (`sealed`, `fit`, `amxready`)

A host page can drive players from its own JS instead of handing them to the
reader. Two attributes and one event back that mode:

- **`sealed`** — page-driven mode: no center play affordance, no canvas
  gestures; playback belongs to the page (`play()` / `pause()` / `seek()`).
  With `autoplay` the scene also resumes by itself on re-entering the
  viewport, since a sealed embed has no visible control to resume it with.
  Hosts must wire their own controls or hover handlers; the retired site chrome
  is not shipped as part of the SDK.
- **`fit="cover"`** — the stage unlocks from its aspect-ratio box and the
  canvas crops to fill whatever box the page gives the element (default
  `contain` letterboxes the whole frame). Cover scenes need a safe center.
- **`amxready`** — a bubbling event fired once the scene has built; the
  element's `duration` (compiled timeline, excludes the loop rest) and
  `time` (current position, clamped to `duration`) getters read 0 until
  then, so page drivers wait for the event before computing scrub
  mappings.

### Bind page sections to named times

Write `#cue:speaker` beneath the chosen AMX time header and give the page
section the same name. This example shows a still when a section moves into
the reading area. The `/journey/` example interpolates between names as the
reader scrolls.

```html
<amx-player src="story.amx" sealed></amx-player>
<section data-amx-cue="speaker">How the speaker cancels noise</section>
<script type="module">
  const player = document.querySelector('amx-player');
  const section = document.querySelector('[data-amx-cue="speaker"]');
  player.addEventListener('amxready', () => {
    const observer = new IntersectionObserver(([entry]) => {
      if (entry.intersectionRatio < 0.5) return;
      const cue = player.timelineMarkers.find(marker =>
        marker.kind === 'cue' && marker.id === section.dataset.amxCue);
      if (!cue) return;
      player.pause();
      player.seek(cue.t);
    }, {threshold: 0.5});
    observer.observe(section);
  }, {once: true});
</script>
```

Use `amxcuechange` for the reverse link: highlight the current section as
the reader plays or scrubs. Its bubbling event has
`detail: { cue: { id, t } | null, time }`; all times are in seconds.
The active cue is the last compiled cue at or before the most recently
submitted frame, or `null` before the first cue. With cues at the same time,
the last cue in `timelineMarkers` wins. Read `player.activeCue` to initialize
a subscriber that attaches after the first frame. The event queues after the
render stack; only a change to the active cue's name or authored time notifies,
and changes within one turn may be combined. Failed or superseded renders do
not move the active cue. A submission is not a browser paint timestamp.

Recompute any cached cue map after a successful `applySource()` or `setVars()`.
A failed rebuild leaves the installed scene and its cue snapshot available.

### Scene authoring

Review scenes visually with `animatix storyboard`, including the first and resting
frames. Follow [the house style](DESIGN.md) and the
[language specification](../docs/spec.md) for visibility and timing semantics.
In particular:

- Actors declared before the first keyframe without explicit opacity start
  hidden. Reveal them before judging render or overlap probes.
- Later declarations paint over earlier ones. Include visible actors when testing
  paint order.
- A `Path` fills by default. For an open stroked path, set `stroke` and
  `fill_opacity: 0.0`.
- Runtime fonts are explicit. Check `missing-glyph` diagnostics instead of
  assuming a browser-installed font or an arbitrary Unicode character is available.
- Avoid overlapping entrance callables on a container and its children; inspect the
  resulting opacity rather than assuming independent fades.

Hosting requirements for the runtime host: serve JavaScript as
`text/javascript` and Wasm as `application/wasm`. Keep the manifest's raw and
`.gz` files together. The loader streams gzip Wasm and font files through
browser decompression, including on static hosts without compression
negotiation; it also recognizes responses already decoded by the host.
The engine entry bundles its JavaScript dependencies and is executed as a
module script with Subresource Integrity. A cross-origin SDK host must allow
anonymous CORS with `Access-Control-Allow-Origin`; the page's CSP must permit
that host in `script-src` and allow WebAssembly compilation. Sources and
assets must also satisfy the page's `connect-src` and their hosts' CORS rules.
The `.amx` files may live anywhere CORS permits. `serve-web.py` sends `no-cache` for pages,
stylesheets and `.amx` sources (so editing a scene and reloading actually shows
the edit) and a short `max-age` for the generated engine artifacts. Rebuild the
component after edits:

```bash
cd web/tools && npm install && npm run build:embed
```

## Engine layering

- **Parse/typecheck/expand** — `animatix-syntax`'s module system in
  `SourcesOnly` mode. The played document and explicitly supplied or fetched
  import modules live in the in-memory source map; no disk access or example
  library embedded in the engine exists. Hosts publish the modules that their
  scenes import and resolve them relative to each source URL.
- **Build** — the engine's font-context-aware entry points build a `Timeline`
  or multi-scene `Composition` exactly like the GUI does (`Draft` quality).
- **Render** — evaluation produces a renderer-neutral scene. The shared
  `FrameGpu` rasterizes it with Vello GPU and runs built-in effects through
  fragment pipelines. The browser presents the result to its canvas through
  WebGPU or WebGL2. Ordinary frames present without a CPU pixel readback.

### Capabilities and limitations

- **Multi-scene transitions blend** — the GPU compositor the desktop uses runs
  in the player, so `play` edges render their transition instead of cutting.
  Actors carrying the same `shared_id` in both scenes are suppressed from the
  two scene rasters and drawn once as an interpolated FLIP overlay, matching
  the desktop renderer's shared-element transition.
- **Imports fetch** — a scene may `import` `.amx` files beyond the bundled
  library. The build stops on an unsupplied import and reports the resolved
  path in `missing_imports`; the embed fetches it relative to the scene
  (transitive imports close over repeated rounds) and retries. Shells driving
  the player directly do the same with `add_module(path, text)`.
- **Assets fetch** — `Image`/`Svg` actors with a literal `url` resolve relative
  to the scene file at any nesting depth (scenes, components, keyframe and
  control-flow bodies, and container children), fetched alongside the scene
  (absolute URLs work too, including inside imported modules — their urls
  resolve against the module's own location, but the engine keys the cache by
  the literal url string, so asset names share one flat namespace across the
  scene and its imports). Dynamic
  `url = expr` assignments are not listed.
- **Runtime fonts** — the web engine no longer embeds font bytes. The player
  loads the face descriptors from `runtime-manifest.json` and fetches required
  font files alongside scene preparation, caches them per page, and registers
  them before compilation. Set `data-fonts` on the embed for additional
  TTF/OTF URLs; those are fetched in parallel and cached too, but are
  available alongside manifest-provided fonts. A failed custom font fetch
  rejects preparation as a resource error; a font that loads but cannot satisfy
  text compilation can fail the build. In either case the current document
  stays visible. WOFF2 is not decodable. Browser-installed fonts are not
  scanned; include a supported TTF/OTF face when the SDK faces do not cover the
  scene's text.
- **Project resources** — `Code` can use `text_file` and `diff_file`. The player
  fetches them before preparing fonts and building the scene.
  `config { font_files: {...} }` supplies project TTF/OTF fonts. With
  `font_files_only: true`, the project faces determine the font set and fallback
  order in every host.
- **Video actors** use the browser's `<video>` decoder for playback and
  scrubbing. A video URL must be same-origin or allow anonymous CORS. For
  paused playback, `await player.seek(seconds)` waits for the sampled picture.
  See the [Video authoring guide](../docs/video.md).
- **Audio tracks and the audio in Video actors are muted** (no Web Audio
  wiring yet).
- **Video export** is native-only and requires FFmpeg. The web SDK exposes
  PNG encoding through `encode_rgba_png` for RGBA readbacks; this is
  not a browser video-export workflow.
- Native plugins don't exist on this platform; `libloading`-based extensions
  are desktop-only.
- The Astro Playground edits, runs and downloads scene source through
  `applySource`. It is not the desktop workbench: no automatic project saving,
  native plugins or browser video-export workflow is provided.

### Differences from the desktop renderer

The browser and desktop share scene evaluation, `FrameGpu` and the
`TransitionCompositor`. Platform capabilities differ.

| | Desktop (CLI / GUI) | Web SDK |
|---|---|---|
| `Text`, `Math` (AsciiMath), `Code` highlighting | ✓ | ✓ (unified Wasm; manifest fonts) |
| `Image` assets | ✓ | ✓ (unified Wasm) |
| `Svg` actors | ✓ | ✓ (unified Wasm) |
| Fonts | system scan plus bundled fonts | manifest faces (`web/fonts`) plus optional `data-fonts` |
| Extensions (`plugin-loading`) | ✓ | ✗ |
| Audio | muxed at export | not played |
| Video actor | rsmpeg with the `video` feature | browser playback and scrubbing |
| Video export | FFmpeg with the `video` feature | not available |
| Raster export | PNG / WebP | PNG encoding API (`encode_rgba_png`) |
| Build quality | `Production` (export), `Draft` (GUI editing) | `quality` attribute: `draft` default, `preview`/`production` opt-in |
| Build-time vars | `--set NAME=VALUE` | `data-vars` attribute / `setVars()` |

The pixel-level consequence of build quality: plot-family actors (`Graph`,
`PlotCurve`, `VectorField`, …) sample with 4× the tolerance under the default
`draft`, so dense curves can be slightly coarser than a desktop export renders
them — `quality="production"` closes that gap at rebuild cost. The GUI preview
also uses `Draft`; choose matching quality when comparing render paths.
Two smaller gaps: a
single-scene document using `persist` with no successor scene skips the
`PersistTargetNotCarried` warning the desktop build emits (behaviour
degrades to state resetting between loops), and `perf-tracing` is compiled
out, so stage traces exist only on native. What the web side adds and the
desktop has no equivalent of: the shared per-page `EngineContext` (one
adapter/device/vello renderer for every embed), the offscreen-target + blit
presentation (the `STORAGE_BINDING` workaround), and the `debug_fill` /
`debug_readback(t)` / `debug_svg_stats(t_ms)` / `build_id()` diagnostic
surface.

## Single SDK and runtime manifest

The web distribution is one SDK package. Its `runtime-manifest.json` records
the build identity, the versioned entry module and unified Wasm bundle
(`animatix_web_bg.<build_id>.wasm`), build integrity metadata, and the external
font faces (`fonts/<face>.<sha>.gz` from `web/fonts`). The loader fetches and
compiles the shared unified Wasm runtime once — including text shaping,
pure-Rust OpenType `Math` layout, `Code` syntax highlighting, `Image` decoding,
`Svg` loading, and PNG raster encoding — and loads required external font
faces on demand. Text is always literal Unicode; formulas belong in `Math` and
highlighted source belongs in `Code`.

Build with `web/tools/build/build-web.sh`; the assembled package is `web/runtime/`.
Deploy that directory with the loader. The loader defaults to its sibling
manifest, or a page can choose a manifest explicitly:

```js
import { configureRuntime } from "./runtime/amx-player.js";
configureRuntime({ manifestUrl: "https://cdn.example/animatix/runtime-manifest.json" });
```

Configuration is page-wide and must be set before loading starts. Font faces
are described by the manifest and fetched on demand (`fonts/<face>.<sha>.gz`);
custom `data-fonts` remain available. Build size reports are generated by the
distribution scripts and are not asserted here as acceptance evidence.

## Diagnostics & probes

- `web/dev/perf-probe.html` — the frame-cost harness
  (`?scene=&players=&frames=&scales=&reps=&base=`): loads a scene, sweeps render
  scales, prints a table and publishes `window.__perf`. It defaults to the stable
  `web/tools/fixtures/web-runtime-perf/basic.amx` workload. For comparisons,
  use the same scene and settings on both revisions. It drives frames by hand
  and drains the GPU queue (`debug_gpu_drain`) rather than timing the page's rAF
  loop, because a backgrounded/headless tab delivers no rAF callbacks at all and
  `queue.submit` returns several milliseconds before the GPU has drawn anything.
  `reps` repeats each sample and keeps the fastest (a browser frame timed from a
  script is hostage to whatever else the machine is doing); `base` can point the page at an alternate SDK directory for an A/B comparison. The findings and the method are in
  `docs/performance_evaluation.md` §3.7.
- `web/dev/multi-probe.html` — four embeds on one page; publishes
  `{players, ready, playing, wasmFetches}` on `window.__probe_state` and, with
  `?readback=1`, a GPU-buffer readback (average color / distinct colors) of
  the first player — a compositor-independent pixel check.
- `web/dev/svg-probe/` — `Svg`/`Image` media probes: one page per scenario
  (`index.html` full scene, `variants.html` rect-vs-circle content bisection)
  with the same `__probe_state` readback hook.
- `debug_fill(r,g,b)` / `debug_readback(t, cb)` / `debug_svg_stats(t_ms)` on
  `AmxPlayer` — the wasm methods behind the hooks above.
- `debug_readback_rgba(t, cb)` on `AmxPlayer` — the same offscreen render as
  `debug_readback`, but `cb` receives `{ width, height, bytes }` (a `Uint8Array`
  of tight RGBA rows) instead of a statistics string. This reads the offscreen
  render independently of browser presentation. Headless screenshots can capture
  WebGPU with the supported compositor setup; the smoke runner verifies that
  path with a paint preflight. Use screenshots for presentation evidence and
  GPU readback for render diagnostics. In the browser:

  ```js
  const c = new OffscreenCanvas(v.width, v.height);
  c.getContext("2d").putImageData(new ImageData(new Uint8ClampedArray(v.bytes), v.width, v.height), 0, 0);
  const png = await (await c.convertToBlob({ type: "image/png" })).arrayBuffer();
  ```

  Each call renders a whole frame at scene resolution and waits on the browser
  to poll the map, so it takes seconds — it is a probe, not a preview path. `debug_svg_stats`
  reports the SVG pipeline stage by stage (asset-cache path counts, per-track
  static/evaluated path counts and opacity at `t_ms`, vello draw/path totals);
  sample at or after the actor's entrance, since a hidden-by-default actor
  reads as empty before its reveal.
- `m.build_id()` on the engine module — identifies the running wasm build.
- `debug_bench_frames(n, dt)` / `debug_bench_warmup(n)` on `AmxPlayer` and the
  free `debug_gpu_drain()` — the frame-cost API: n timed `render_frame` calls,
  then one GPU drain, then wall time ÷ n. `debug_gpu_drain` resolves through
  `Queue::on_submitted_work_done`, so it waits for submitted work without
  copying pixels the way `debug_readback` does. `set_render_scale(s)` /
  `render_scale()` / `raster_width()` / `raster_height()` are the raster scale
  the numbers are taken at. Use `debug_render_frame_uncached(t)` to force a
  single presentation at a chosen timestamp for GPU measurements. Normal
  `render_frame(t)` can reuse a visible frame across different timestamps.
  `debug_dedup_stats()` counts submissions and successful reuse separately.

`uses_spatial_raster()` reports whether the loaded document contains a
`Space3D`. `set_spatial_quality(q)` controls its sampling density as a
multiplier of the canvas raster scale, in the range 0.25–1 (default 1).
This leaves layout, canvas size and vector text resolution at their regular
scale. The embed adjusts the multiplier for slow spatial scenes before
reducing the target cadence below 30 fps. Pixel readback diagnostics use full
scene density for comparisons.

> Two probe traps have burned this pipeline before (see `docs/history/2026-09.md`,
> "The wasm-SVG item that never was"): a scene screenshot catches whatever
> loop moment is on screen, so pin frames with `debug_readback(t)`; and
> always compute a backdrop-only baseline before calling an average "empty".

## Testing

- `cargo test -p animatix-web` tests the native parse/build host. The `site_scenes` integration tests build the public entries and exercise nested imports and SVG assets through the SDK fetch protocol.
- Native tools resolve imports relative to the importing AMX file. The browser host fetches the corresponding module URLs. Editing a module does not require rebuilding Wasm.
- The assembled-site smoke tests cover actual Astro pages and their canonical
  sources. `web/tools/site/site-check.py` rejects retired AMX and developer utilities
  in the release artifact.

### Graphics backends

Build the standard dual-backend SDK in the web build shell.

```sh
nix develop .#web-build -c bash web/tools/build/build-web.sh --dev
python3 web/tools/dev/serve-web.py 8124
```

The runtime manifest lists the available graphics backends.
The player defaults to `auto`, trying WebGPU before falling back to WebGL2.
Call `configureRuntime({ backend: 'webgpu' })` or
`configureRuntime({ backend: 'webgl2' })` before the first player loads
to force a specific backend.
