# Animatix Roadmap

Canonical source of truth for **remaining** work. Completed, resolved, and
closed work lives in git history — do not re-add it here.

## Delivery Plan (Planned, Not Scheduled)

| Priority | Milestone | User outcome | Dependency |
|---|---|---|---|
| P0 | First-run project and video delivery | Install, create an independent project, preview, and export a narrated MP4 without Rust or a repository checkout | Cross-platform packaging/encoding acceptance |
| P0 | Reliable editing and language behavior | Format, edit in the GUI, and animate documented properties without unexplained source or visual changes | Runs alongside first-run work; blocks broad template rollout |
| P1 | Parameterized templates and batch production | Supply data once, preview variants, and render multiple versions of a multi-scene work | Reliable defaults, source round-trips, and export |
| P2 | Video footage in explanatory animations | Place a recording or clip alongside diagrams and export synchronized results | Stable media/export contract; preview/export parity |

### P0 — First-run delivery & editing reliability
- **Desktop acceptance:** Exercise release ZIPs on clean macOS and Windows machines (without developer SDKs) to install, create an external project, preview, and export a 30s narrated MP4 without Rust.
- **Selectable tracks:** Define delivery formats and player support for embedded subtitles and alternate audio tracks derived from scene/clip timing.
- **Narration/caption timing acceptance:** Validate one shared cue/time source for captions, scene holds, and recorded audio across holds, boundaries, and forward/reverse seeks on an actual output device.
- **Source formatting (`animatix fmt`):** Preserve author-selected multiline declarations and fix nested-block/`for`-in-container indentation (`format_core::format_inline_item`, reproduced by `web/content/scenes/ripple-and-cascade.amx`). Keep the workbench source-only; require comment-preserving diffs before any timeline write-back.
- **Property & behavior contracts:** Finish remaining effective defaults and measurement contracts (Graph-child 500×500 fallback, plot `resolution` sampling floors, authored full size vs internal half-extents). Verify actor-specific diagnostics for indexed arrays with mixed types.

### P1 — Parameterized templates, audit & scientific visuals
- **Work-level inputs:** Extend single-scene numeric `runtime_inputs` and `--set`/`data-vars`/`setVars()` to typed work-level inputs (defaults, bounds, enums, structured values) across multi-scene compositions with one validation contract across CLI, GUI, and web; add JSON/CSV ingestion and a local batch queue with per-item progress, cancellation, retry, and effective-parameter provenance.
- **Audit & semantic assertions (AMX-11):**
  - Exercise animated size/overlap around event boundaries and midpoints; distinguish layout siblings from intentional `Stack`/`Group` layering; report sampling caps/skipped rules; support optional instance-count and minimum-gap assertions.
  - Add machine-readable sampled text/numeric content and stable actor identity alongside geometry so data-story fixtures can verify label/value/width agreement across holds and transitions.
  - Add region-scoped baseline thresholds in `cargo xtask baseline`, scene-local beat resolution via `animatix audit --facts-only --format json` for multi-scene plates, and a `generated_by` marker on `ActorFact` so `Graph`-generated sub-actors do not trip `actor.opacity-never-positive`.
- **Scientific color scale:** Design explicit fixed/automatic domains, sequential/diverging palettes, out-of-range policy, shared/independent scales, and a matching colorbar.
- **Independent frame-sequence export:** Add an export entry point separate from regression baselines, with interval/endpoint, naming, overwrite, cancellation, and retry rules.
- **Portable authoring & motion corpus:** Build tested landscape/portrait/square templates with content budgets and a small motion-coverage corpus (data reduction, rank overtaking, kinetic text, explanatory diagram) recording native/composed/unsupported status per case.

### P2 — Video footage & workbench acceptance
- **Video acceptance:** Validate the [Video actor](video.md) in distributed desktop packages (real-time playback, audible seeking, decode/cache memory) and measure mobile/long-clip seek and transfer costs on web. Add media import and richer clip inspection in Studio.
- **Workbench acceptance:** Verify audible preview/seeking and narration sync on a real audio device; reproduce and pin relative-path media opens; run Windows/macOS acceptance and screen-reader verification; integrate audit/storyboard evidence and generated/component source provenance into Studio ([Workbench](gui-workbench.md)).
- **Higher-order `evolve` integrators (`rk4` / Velocity Verlet):** Add built-in Runge–Kutta 4 and Velocity Verlet integrators for [`evolve`](spec.md#stateful-simulation-evolve) blocks; requires designing declarative ODE / acceleration DSL syntax (beyond imperative single-step updates) before implementation.


## Known Engine Bugs & Design Gaps

| Area | Issue | Notes |
|---|---|---|
| Morphs | Re-declaration morphs sharing one keyframe stamp | Two re-declarations on one `#t` stamp render target geometry before the morph starts; pre-start evaluation must hold the previous declaration. |
| Components | Component actor declared between keyframes renders half-drawn | Needs a minimal repro outside legacy demos for sub-actors seeded during component expansion. |
| Imports (Web) | Relative `../` imports in browser embeds lose `Colorscheme` | `host::prepare` uses directory-less `ENTRY_PATH = "main.amx"`; normalize `..` or pass the scene's real path. |
| Plots | Graph tick labels collide at origin `(0, 0)` | Skip zero tick on one axis or offset the pair in the `Graph` tick-label pass. |
| Plots | `stroke_progress` overshoots by one tessellation segment | Trim to the requested fraction instead of the next vertex, or expose the trimmed endpoint. |
| Plots | Hosted `BarChart` & `graph.map()` visual alignment | Re-verify rendered bars and markers against painted ticks before removing authored workarounds. |
| Composition | Timed `play` contract | Edge builder ignores preceding `#t` stamps; define which placement forms schedule an edge and diagnose unsupported ones. |
| Actions | `fade_in` on stroke-only actor fights `always` writes to `stroke_progress` | Add a `reveals`-style entrance or `show` action that does not touch `stroke_progress`. |
| Actions / Easing | `pulse intensity` additive semantics & coupled ease sync | Consider a lint for `intensity > 1` or percentage semantics, a motion-vocabulary lint, and sync warnings for coupled ease pairs; `elastic` naming vs scalar progress semantics. |
| Effects | Backdrop & region mask limits | Backdrop reads live target (no content underneath frost); overlapping backdrop scopes are unmerged; non-rectangular scopes need real region masks beyond SDF rounded rects. |
| `Code` | Custom syntax highlighting themes | Arbitrary per-role palettes / `.tmTheme` deferred until a concrete content need. |
| Config | Parameterized logical canvas sizes | `canvas_size` currently accepts two positive integer literals; needs config expression evaluation. |
| Pixel A/B | Cross-process byte nondeterminism on text/glyph scenes | Suspect glyph rasterization/shaping order; engine A/B checks currently require same-binary and positive controls. |
| GUI tests | Headless panel-level screenshot regression | Extend `--demo-script` beyond play/pause/scrub to switch tabs and open dialogs. |

## Governance & Architecture Follow-Ups

### Structure gate (active)
Governed by [`ecs.md`](ecs.md#7-structure-gate): `tools/quality/structure.sh` fails on a production file >1500 lines (tests >2000), a production function >200 lines (tests >300), or a stale row in `tools/quality/function-size-allowlist.tsv`. A split deletes its row and never raises one.

### Extension follow-ups (primitive abstraction gaps)
Current dispatch paths and accepted boundaries live in [`architecture.md`](architecture.md). Only pursue these gaps when driven by a concrete extension, feature, or profile — not for purity:

| # | Gap | Current state | Ideal (if pursued) |
|---|---|---|---|
| G1 | Build side not unified | Built-in lowering lives in `BehaviorDef` family `build_extra` under `timeline/behavior/builtin/` and `timeline/build/actor/`; `Primitive::build` is the extension path. | Each primitive's `build()` owns its logic; shapes/containers route through the trait. |
| G2 | Property system is kind-centric | `Applicable::includes(&caps, ty)` and `allowed_property_indices` gate by kind; defaults live in `property_registry/` and `property_engine/`. | Applicability/defaults declared on the primitive; `kind` reduced to an internal cache key. |
| G3 | Overlapping taxonomies | `ShapeKind`, `ActorCategory`, `PrimitiveCategory`, `ChildProcessing`, `PrimitiveFamily` are mutually mapped and drift-pinned. | One capability description per primitive with derived views. |
| G4 | Shape semantics partly outside trait | `vector_shape_uses_custom_path` / `exposes_tip_size` live as `ShapeType` free functions in `timeline/shapes/defaults.rs`. | Shape behavior on the primitive (or `ShapeType` as a primitive view). |
| G5 | Fixed child strategy enum | `ChildProcessingKind::{Generic,Filter,Backdrop,Mask,Captions}` is a closed set. | Keep as-is pending a concrete extension need. |
| G6 | Fixed `RenderCommand` ABI | `#[non_exhaustive]` enum with manual `execute`/`local_bounds` dispatch (`primitives/mod.rs`). | Extensible draw primitives if extensions need custom commands. |

Recommended order if pursued: **G2 → G1 → G3/G4/G6** (opportunistic); keep **G5** as-is.

### Review workflow follow-ups
- Seed a good/bad benchmark for existing AMX-11 rules and reproducible human review notes tied to source, actor, time, and frame.
- External/on-device AI critic and review dataset export remain deferred until human review yields reusable evidence with stable source and frame identities.

## Browser & Web Playback Performance

Method and baselines live in [`performance_evaluation.md`](performance_evaluation.md). Pin `set_render_scale` and prefer `web/dev/perf-probe.html` for A/B comparisons.

| Item | Scope | Status |
|---|---|---|
| Hardware page & multi-player cadence | Re-run `web/tools/test/web-page-perf.mjs` and 1/3/6-player fixed-raster measurements on weaker hardware and after rendering changes; validate real-rAF cadence on real GPU hardware. | Needs weaker-hardware / post-change runs |
| Rich-content startup attribution | Profile preparation and font loading with paired startup/long-task measurements before changing concurrency. | Measurement first |
| Attribute GPU-side Web vs native gap | Narrowed away from fill rate, present blit, and pass count; sits inside Dawn's dispatch/barrier handling + per-frame upload (~0.22 ms/MB). Needs RenderDoc or Dawn trace capture. | Not started |
| `wasm-opt` speed pass | Release builds use `-Oz`; untested for speed impact. | Not started |
| Scale-animated `Filter` browser A/B | Re-run browser A/B for `FilterBackend::set_raster_scale` and `EffectParamUnit::Pixel`. | Needs browser A/B |
| `debug_readback` intermittent wasm trap | Flaky probe trap (`panic = "abort"`) kills the shared engine in `web/dev/multi-probe.html?readback=1`; shipped `render_frame` unaffected. | Not started |
| Hardware WebGPU backdrop & mixed-capability smoke | Measure backdrop filter timing ([smoke fixture](../web/dev/vello-gpu-backdrop.amx)) and mount mixed plain/`Text`/`Math`/`Code`/`Image`/`Svg`/raster players on one page under hardware WebGPU. | Open |
| Fixed per-embed frame cost & scope merging | P1 gate measured flat `gpu_ms` across 16–27× area; 13-scope `30_effects_catalog` floor is 63–71 ms on Intel UHD 770. | Not scheduled |
| `EffectsGpu` dynamic uniform offsets | Replace fixed-offset `queue.write_buffer` + `FrameCommands::effects()` submit splits with per-pass dynamic uniform offsets so multi-`Filter` frames batch into fewer `queue.submit()` calls. | Not started |
| `Backdrop` child-ROI scratch & `presented_scene` recycling | Restrict `PendingBackdrop` child scratch textures to child ROI bounds instead of full-destination targets (`frame_gpu.rs`), and double-buffer `AmxPlayer::presented_scene` via `Timeline::recycle_presentation_scene` to eliminate per-frame `Vec<Draw>` allocations. | Not started |

### GPU-less Dev-Container Performance Estimation (Evaluate in Container)
In dev containers without hardware GPUs, direct software-raster (`SwiftShader` / `Lavapipe`) `gpu_drain` timings distort fragment-heavy `Blur`/`Bloom` scenes by ~20–72× and invert real-GPU bottleneck ordering. Evaluate these four complementary estimation mechanisms inside the container:
1. **`wgpu::Backends::NOOP` full-host dry-run benchmark (`animatix-render`)**: Drive `FrameGpu::present_frame` on `wgpu` 30's driver-free `Backends::NOOP` to measure the full host pipeline (`Timeline::evaluate`, `Space3D` lowering/fallback, `vello_gpu` CPU Sparse Strips, `glifo` glyph cache, `EffectsGpu`/`SpatialGpu` packing, and `wgpu-core` command encoding) without shader-JIT distortion; pair with `wasmtime -C simd=y` strip-encode micro-runs for `wasm32` codegen A/Bs (`wasm-opt -Oz` vs `-O2/-O3`).
2. **Deterministic `FrameGpuCounters` ledger + calibrated hardware profile model**: Emit zero-allocation per-frame structural counters (`queue_submits`, `vello_passes` / `vello_mpx`, `effect_passes` / `effect_mpx`, `spatial_mpx` / `face_cache_misses` / `spatial_cpu_fallback_reason`, `upload_bytes`, `transient_gpu_objects`) and project estimated frame times onto regression-calibrated hardware profiles (`desktop-dgpu`, `laptop-igpu`, `mobile-webgl2`).
3. **Zero-noise structural invariant gates over full-duration public scenes**: Sample `web/content/scenes/*.amx` across uniform `[0, duration]` timestamps in CPU containers to assert zero unexpected `Space3D` CPU fallbacks (`spatial_render_path == "gpu"`), zero steady-state transient GPU allocations, static face-cache reuse, and bounded submit/upload budgets.
4. **Container browser SwiftShader discipline**: When running headless Chromium + SwiftShader in containers, evaluate only `cpu_submit_ms`, startup/build timings, `wasm_memory_bytes`, and `FrameDedup` hit rates — never use SwiftShader `gpu_drain` / `batch_ms` for GPU performance ranking.

## Release validation still requiring live evidence

The release process requires an explicitly chosen version and tag with finalized release notes at `docs/releases/<version>.md` (see [Prepare a versioned release](contributing.md#prepare-a-versioned-release)).

- Validate the next authorized versioned release end to end (tag identity, release notes, artifacts, publication) and verify downloaded native binaries on target platforms (including Linux portability outside Nix).
- Compare published site and SDK manifests with release source identity; verify Vello GPU packages and Web SDK on remaining target platforms while keeping previous immutable builds for rollback.
- Reconcile the direct Pages upload workflow with the journal-backed publisher so only the journal-backed workflow can write to the canonical project ([Pages deployment](cloudflare-pages.md#current-state)).

## Engine Performance Backlog

- **Callable/plan & analyzer small-input regressions:** Investigate remaining material regressions in `analyzer_update/small` and callable/plan module/component builds against pre-migration baselines; audit `read_property_value*` / `apply_property_to_field` against `Self::field_for_property`.
- **Text shaping & layout:** Measure cache misses, dynamic wrapping, grouped `Math` compilation, and precomputed line clips for stable kinetic text.
- **GPU procedural curves & chart strips:** Benchmark GPU curve evaluation vs CPU sampling (`crates/animatix/src/timeline/plot/` & `crates/animatix-render/src/instanced_line.rs`) on dense animated fixtures before integrating.
- **In-frame parallel root-subtree evaluation (trigger-gated):** Deferred until evaluate-only CPU cost approaches a few milliseconds (currently ~15 µs for 60-actor modifier scenes); requires `World: Sync` and per-thread scratch caches.
- **Timeline storage follow-ups (trigger-gated):** Only split `GeometryTracks`/`StyleTracks` into sparse components if they exceed 30% of live heap bytes in a real scene, or move `shape_memos` off `World` if profiling shows material per-entity overhead.
- **Slot-table frame environment for arbitrary `Value` reads:** Numeric/Vec2 hot paths already use dense `FastScalarExpr::Slot`; only lower arbitrary `Value` reads to `(EntityId, PropertyId)` slots if `stage/build_frame_env` dominates a real scene.
- **Editor completion latency:** Compare `analyzer_spatial_completion` with `analyzer_update` if completion feels slow on real documents.
- **Perspective near-plane frustum clipping in `SpatialGpu` (`w < NEAR_W`):** Move `SpatialGpu` quad/plane projection to 3D clip-space vertex transforms with hardware frustum clipping so camera-intersecting quads no longer fall back to the CPU reference rasterizer.
- **GPU `authored` painter-order mode:** Support `Space3D` `authored` ordering with GPU offscreen group isolation so authored-order scenes do not require the CPU rasterizer. (`SpatialDepthMode::Reference` golden pixel oracle, 1×1 `SpatialHitMode::Pixel` interactive picking, and non-finite `NaN`/`Inf` geometry guards remain CPU by design.)
