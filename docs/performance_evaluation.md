# Animatix Performance Evaluation Framework & Plan

> Canonical design doc for how Animatix measures, tracks, and drives performance
> work. Read this before starting any performance optimization task: it defines
> *what* is measured, *how* it is measured reproducibly, *where* the results are
> stored, and *what* the first optimization targets should be.

> **Current status:** CPU policy unit tests and the fixed property-plan health
> sentinel run in CI. The comparative `tools/quality/perf-bench.sh compare` still
> requires an explicit saved baseline and remains **manual evidence, not a PR
> gate**; CI does not measure or compare the 72-row Criterion suite. The local
> workflow (idle-machine preflight, baseline metadata, reading a result) is §4.1.

## 1. Why this exists

Animatix has three latency- and throughput-sensitive surfaces:

1. **Interactive authoring (GUI)** — every source edit can trigger a
   full **rebuild** (parse → typecheck → expand → `Timeline::build`) plus one or
   more **frame evaluations** and a **GPU render**. The perceived "snappiness" of
   the IDE is dominated by these two costs.
2. **Real-time preview / scrubbing** — per-frame CPU evaluation into a
   `vello::Scene`, then rasterization. Must sustain interactive frame budgets.
3. **Export** — offline rendering of many frames (PNG/WebP/video/GIF). Here
   **throughput** (frames/sec) matters more than single-frame latency, and the
   GPU/FFmpeg path is the dominant cost.
4. **Web playback** — the WebGPU player in a browser (`crates/animatix-web`,
   the `<amx-player>` embed). Same engine, different platform: no `perf-tracing`
   (compiled out of the wasm build), no Criterion, no GUI HUD, and a GPU cost
   profile that turns out to have nothing to do with the CPU-side stages every
   other layer measures. See §3.7.

The goal of the framework is to make each of these **measurable, regression
guardable, and comparable** across commits, so optimization work can be justified
by evidence and not intuition.

---

## 2. Current state (review findings)

### 2.1 What is already measured

The project already ships a mature Criterion suite under `crates/animatix/benches/`
(six merged targets covering 21 suite files, all compile against the current API),
plus a second suite under `crates/animatix-analyzer/benches/` for editor
intelligence. The original per-suite files remain as modules of the merged
targets, so benchmark IDs and Criterion groups are unchanged:

| Area | Target | Suite file(s) | What it measures |
|---|---|---|---|
| Build/compile | `build` | `build_time.rs` | `Timeline::build` over synthetic workloads |
| Source-override / file rebuild | `build` | `full_pipeline.rs` | fresh graph → parse → module load → typecheck → expand → build; not the full GUI path |
| Parse-only / build-only | `build` | `full_pipeline.rs` | parse-only; `*_build_only_v2` builds a pre-parsed AST |
| Text-heavy rebuild | `text` | `text_rebuild.rs` | `Timeline::build` for a 48-actor mixed `Text`/`Code`/`Math` scene, warm (cache hits) vs cold (`clear_text_compile_cache` per iter) |
| Code highlight compile | `text` | `code_highlight.rs` | `compile_text_cached` for a `Code` body: plain fence vs highlighted spans vs highlighted with a colorscheme palette (cache cleared per iter — the GUI rebuild-per-keystroke cost) |
| Per-demo frame cost | `gpu` | `demos_frame_cost.rs` | one steady-state GPU frame per iteration for every example demo (evaluate → vello rasterize → effect chains → readback), loaded through the CLI's module path |
| Frame evaluation | `frame` | `timeline_eval.rs` | `Timeline::evaluate` at several times (cache hit) |
| Frame evaluation (no cache) | `frame` | `scaling_no_cache.rs` | full re-evaluation cost |
| Scene scaling | `frame` | `scaling.rs`, `scaling_breakdown.rs` | `evaluate` vs. actor count (10→200), with a full/env split at 50/100/200 |
| Visibility | `frame` | `visibility_culling.rs` | culling passes |
| Static scene | `frame` | `static_scene.rs`, `static_scene_item_collection.rs` | scene-only eval + item collection |
| Scrubbing | `frame` | `scrubbing.rs` | interactive scrub pattern (GUI-adjacent) |
| Cost breakdown | `stage` | `cost_breakdown.rs`, `scene_costs.rs` | property sampling and full re-evaluation under miss-frame debug options |
| Stage tracer | `stage` | `stage_breakdown.rs` | shared stage-tracer names (`build_frame_env`, `modifier_exec`, `sample`, `layout`, `rebuild`) over a dynamic scene |
| Math frames | `stage` | `equation_frame.rs` | per-frame dynamic `Math` recompilation with `@name{...}` terms and `always` overrides (dynamic scene, so the static-subtree cache does not apply) |
| Property interpolation | `vm` | `property_interpolation.rs` | track/existing keyframe sampling + easing lerp |
| Modifier runtime | `vm` | `modifier_runtime.rs`, `vm_vs_ir.rs`, `vm_regression.rs` | IR executor vs. VM, regression vs. reference |
| Editor intelligence | `editor_intelligence` | `animatix-analyzer/benches/editor_intelligence.rs` | Source updates, diagnostics and spatial member completion |
| Filtered frame environment | `stage` | `stage_breakdown.rs` | Frame-environment sampling with 60 fixed property reads on distinct frames |

The editor-intelligence suite lives in its own crate because the layering is
one-way: the engine does not depend on `animatix-analyzer`, so the engine's
benches cannot reach it. `tools/quality/perf-bench.sh` covers both crates.

### Spatial completion and fixed property reads

Use the two focused Criterion groups to measure editor queries and frame
sampling independently.

```bash
cargo bench --locked -p animatix-analyzer --bench editor_intelligence -- analyzer_spatial_completion
cargo bench --locked -p animatix --bench stage -- filtered_frame_env
```

`analyzer_spatial_completion` reuses a parsed document with 64 model groups
and measures requests at `g63.` and at the prefix `g63.ro` in a keyframe
assignment. It includes cursor-context discovery and construction of the
completion items. Use `analyzer_update` separately to measure reparsing and
symbol rebuilding across edits.

`filtered_frame_env/60_fixed_reads` warms the injection plan, evaluates
distinct frame times, and reports the elapsed `build_frame_env` stage. Each
of its 60 assignments reads one property on a different source actor. Use
`stage/eval_total` for the cost of the complete evaluation.

During the spatial-query refactor, a debug CLI workload with 60 fixed
`always` reads and eight structural samples used **4.71 s → 4.09 s** of
median process CPU time over four samples per build. That measurement included
CLI startup, compilation of the scene, and measurement output. The focused
Criterion group above measures frame-environment time in isolation. The
editor probe reduced the matching candidates for `g.ro` from 53 to 1.
Completion latency varied between runs.

### Offscreen dynamic PlotCurve workloads

Run `cargo bench --locked -p animatix --bench plot_visibility` for the four
`plot_visibility_64` rows. The focused target is independent of the quick
regression suite. Each iteration evaluates a new time in a 120-frame sequence
at 60 Hz. The graph contains 64 time-dependent sine curves.
A Cartesian and a parametric function produce the same geometry. Each runs
with the graph centered on a 960 × 540 viewport and with the graph translated
fully to its right. The measurement includes CPU frame evaluation and scene
encoding. Rasterization and readback run separately.

Two paired runs on an AMD EPYC 9V74 used optimized bench builds
(`CARGO_PROFILE_BENCH_DEBUG=0`), pinned to CPU 2 on a shared host. The two
binaries came from the same source snapshot with only the viewport rejection
enabled or disabled. Each case used one second of warm-up, three seconds of
measurement and 35 Criterion samples. Run two reversed the order of the
binaries. The table gives the range of the two point estimates in microseconds
per frame.

| Curve | Graph position | Rejection disabled | Rejection enabled |
|---|---|---:|---:|
| Cartesian | Visible | 394–418 | 400–417 |
| Cartesian | Offscreen | 410–412 | 8.4–8.9 |
| Parametric | Visible | 409–419 | 408–413 |
| Parametric | Offscreen | 392–394 | 397–401 |

Skipping these 64 offscreen Cartesian curves saved about 0.40 ms per frame.
The controls continued to sample their curves. The shared-host timings do
not establish a change in visible-curve or parametric performance.

A Cartesian sampler visits only its graph's x interval. For viewport-only
playback, the engine can skip sampling when both mapped interval endpoints
and the widest possible stroke join lie left or right of the canvas. The
test uses the sampler's axis map, the accumulated transform (including the
camera), and the current stroke width. It uses this shortcut only when local
y contributes zero to screen x. A curve can still exceed the host's height.
Rotations or shears that mix y into x, unrestricted output coordinates
(parametric or polar), and implicit curves retain normal evaluation.

Inspection, hit testing, and unbounded snapshot capture keep their geometry.
Scenes with geometry consumers such as callouts, effects, or projection also
keep evaluated paths and bounds.

### Full-pipeline measurement contract, revision 2

The historical `simple_build_only` and `reactive_build_only` included parsing
inside every timed iteration. Their replacements, `*_build_only_v2`, prepare
an AST once and time only `Timeline::build` (including result destruction).
Do **not** compare the old and new rows as an optimization result.

`simple_source_full_v2`, `reactive_source_full_v2`,
`showcase_source_full_v2`, and `components_source_full_v2` use an in-memory
entry override in a fresh module graph each iteration. They no longer write
and delete `_bench_temp.amx`. Imports may still read disk; this is neither a
pure CPU measurement nor a persistent/cached GUI session. The old `*_full`
rows included artificial entry writes/deletes and are not comparable.
`modules_full` retains its real-file boundary, reading the entry each iteration.
Parse-only row names and their parse boundaries are retained.

All three file workloads are mandatory, loaded before timing; a missing,
unreadable or blank input fails the run instead of silently removing a row:

- `crates/animatix/benches/fixtures/amx/projects/fft_explain.amx` (previous `gallery/` path was stale)
- `crates/animatix-syntax/tests/fixtures/amx/components/09_components.amx`
- [10_modules.amx](https://github.com/j4ger/animatix/blob/fb1aee420f42e86e08f95f3e8e223394d9955056/examples/components/10_modules.amx)

These are still repository examples, not frozen benchmark fixtures. A changed
source or imported resource invalidates workload comparability even when its
ID is unchanged. Baseline `META.json` records contract revision 2 and hashes of
the benchmark sources, example AMX corpus, tracked Cargo manifests/locks, Nix
locks/configuration and performance runner as provenance, not an automatic
comparability verdict or a complete dirty-tree reproduction recipe. Non-AMX
assets, fonts, dirty engine code and environment flags still require review. Use a **new baseline directory** for revision 2; keep
old measurements for historical interpretation. Existing missing-row checks
must remain strict rather than accepting an old baseline with renamed rows.
No timings or speedup claims accompany this contract correction.

### Frozen geometry-count workload v1

The `frame` target now adds six **signal-only** rows, leaving all older rows and
thresholds intact. See [`geometry-count-v1`](../crates/animatix/benches/fixtures/geometry-count-v1/README.md)
for the fixed inputs, timed boundary and required comparability checks. These
measure CPU scene evaluation, not GPU throughput or a demonstrated speedup.
The repeated-time and animated-varying-time modes must never be compared as
before/after versions of one workload.

### Native spatial CPU workload v1

`frame` originally added nine signal-only rows in
[`spatial-native`](../crates/animatix/benches/fixtures/spatial-native/README.md):
animated ordinary-2D and Space3D controls, full and partially revealed
parametric Tube paths, a Vec3 SurfacePlot, matched section-clipping off/on
cases, and matched hidden-stroke off/on occlusion cases. The section workload
uses `section_normal` + `section_offset` on a model Group with opaque solids;
the hidden-stroke workload puts a model Line behind an opaque Sphere. The
fixed 64-sample time sequence forces camera motion and keeps normal mesh/sample
caches active. `Timeline::evaluate_with_debug` measures CPU scene encoding and
projection; it does not include GPU raster/readback or isolate Tube mesh
construction. These rows have no new regression budget. Before a comparative
run, use binaries from the exact baseline and candidate revisions; the base
CLI predates the new Tube primitive and cannot render its fixtures.

The `497bf777` run used 10 Criterion samples per row, with 1s warmup and 1s
measurement windows, after compilation had completed and the host was idle.
Values below are mean estimates and their 95% confidence intervals. Fixture
sizes are fixed inputs, not inferred output mesh sizes. On/off timings are
workload-specific checks of these exact pairs; they do not generalize to all
scenes or establish a speedup.

| Criterion row | Fixture size | Mean CPU time (95% CI) |
| --- | --- | ---: |
| `ordinary_2d_control_32` | 32 Rects in one animated Group | 0.042 ms (0.037–0.049) |
| `space3d_solids_camera_orbit` | 3 solids: Box3D, Sphere, Cylinder | 2.371 ms (2.259–2.488) |
| `tube_parametric_uncut` | Helix, 32 initial parameter intervals, adaptive subdivision, 12 sweep sides | 11.202 ms (10.644–11.887) |
| `tube_parametric_reveal` | Same helix, `stroke_progress:0.55` | 6.332 ms (6.121–6.574) |
| `surfaceplot_torus_parametric_17` | 17×17 samples, 289 vertices, up to 512 triangles | 7.609 ms (7.440–7.798) |
| `section_off_solids_camera_orbit` | 2 solids: Sphere, Cylinder; section disabled | 3.902 ms (3.679–4.185) |
| `section_on_solids_camera_orbit` | Same 2 solids; section plane enabled | 3.471 ms (3.311–3.621) |
| `hidden_stroke_off_occluded_model_line` | 1 model Line behind 1 Sphere; hidden stroke disabled | 2.012 ms (1.926–2.154) |
| `hidden_stroke_on_occluded_model_line` | Same Line and Sphere; hidden stroke enabled | 1.940 ms (1.891–1.984) |

#### Supplementary native CLI CPU probe

A bounded 5-sample probe used the exact-head stripped debug-profile CLI and
the integrated debug-profile CLI, alternating order for the two compatible
controls. Each fresh process rendered one 480×270 frame at 5.25s through
SwiftShader. The table reports median child user+system CPU time and the full
sample range. Candidate-only rows have no old implementation to compare.
These figures include CLI startup, scene build, GPU setup/readback, and PNG
encoding; they are not CPU scene-evaluation timings. The run was serial, but
overlapped release-dependency compilation, so host contention and wide sample
ranges make it a smoke-level cost check only. No speedup or regression claim
is inferred from these samples.

| Fixture | Baseline `76ee92a3` median CPU (range) | Candidate median CPU (range) |
| --- | ---: | ---: |
| Animated ordinary 2D control | 1.863s (1.237–3.127) | 1.860s (1.241–1.932) |
| Orbiting Space3D solids control | 2.176s (1.284–2.991) | 2.115s (1.877–3.081) |
| Full parametric Tube | — | 1.761s (1.387–2.002) |
| Partially revealed Tube | — | 2.178s (1.290–2.277) |
| Parametric torus SurfacePlot | — | 1.725s (1.544–1.908) |
| Section clipping off / on | — | 1.823s (1.310–2.297) / 1.624s (1.404–1.959) |
| Hidden stroke off / on | — | 1.391s (1.258–1.763) / 2.161s (1.607–2.405) |

The reproducible CPU scene-evaluation command, from `nix develop`, is
`cargo bench --locked --offline -j2 -p animatix --bench frame -- spatial_native_cpu --sample-size 10 --measurement-time 1 --warm-up-time 1`.
The baseline binary and source were built from commit `76ee92a3`; the CLI probe
uses the stock image command and is only supplementary to Criterion.

#### Native depth layers and on-demand picking

Native export requests a WGPU depth layer by default. Set
`SpatialDepthMode::Reference` to select the CPU raster per call. Studio uses
the GPU path with projected outline bounds for playback and asks for exact
coverage during selection.

The optimized Criterion run used Rust 1.100.1 on a Xeon Platinum 8573C VM,
with 10 samples per row and 1s warmup and measurement windows. The rows use
the same 480×270 canvas and 64-time camera schedule. Timings cover CPU work
through frame encoding. An encoded GPU layer still needs device execution
and compositing.

| Criterion row | Timed work | Mean CPU time (95% CI) |
| --- | --- | ---: |
| `ordinary_2d_control_32` | Animate 32 Rects | 0.041 ms (0.039–0.043) |
| `tube_parametric_uncut` | Paint full Tube with the CPU raster | 10.047 ms (9.756–10.376) |
| `tube_gpu_encode` | Encode full Tube as a depth draw | 0.0085 ms (0.0083–0.0087) |
| `tube_section_keep_gpu_encode` | Same Tube with a section outside the mesh | 0.0083 ms (0.0082–0.0085) |
| `tube_animated_gpu_encode` | Grow the Tube from 5% to full length | 0.0139 ms (0.0124–0.0160) |
| `hidden_stroke_on_occluded_model_line` | Paint a Sphere and occluded Line with the CPU raster | 1.894 ms (1.829–1.956) |
| `hidden_stroke_gpu_hybrid` | Encode the depth layer and query along the hidden stroke | 0.0121 ms (0.0119–0.0122) |
| `tube_paint_and_pick` | Paint the Tube and collect exact coverage together | 11.820 ms (11.654–11.998) |
| `tube_point_pick` | Exact coverage at one logical pixel | 0.384 ms (0.377–0.392) |
| `tube_marquee_coverage` | Exact hit coverage across the canvas | 3.639 ms (3.539–3.746) |

The three picking rows were measured consecutively with other builds paused.
The combined row reproduces the work previously paid on every Studio preview
frame. The point and marquee rows run only when requested.
The growing Tube CPU row predates the sampled-endpoint fix. The H.264 run
below includes that fix and completes all its animation frames.

For native H.264 throughput, run the ignored, GPU-required measurement with
FFmpeg available in the native dev shell:

```sh
ANIMATIX_REQUIRE_GPU=1 cargo test --release --locked -p animatix-render \
  --features video --test offscreen_render spatial_video_throughput -- --ignored --nocapture
```

Each test case exports the first 96 frames at 24 fps, at 480×270 and 960×540,
with one render worker, libx264 `veryfast` and no audio. The test alternates
automatic depth and the CPU reference path across four trials. The result
includes renderer initialization, timeline evaluation, GPU execution,
readback and MP4 encoding.

The native release build used Rust 1.99.1 and FFmpeg 8 with SwiftShader Vulkan
on the same VM. Each row reports the median of four exports per path.

| Fixture | Output | CPU reference (fps) | Automatic depth (fps) | Ratio |
| --- | --- | ---: | ---: | ---: |
| Tube with fixed geometry | 480×270 | 50.0 | 79.6 | 1.59× |
| Tube with fixed geometry | 960×540 | 25.9 | 40.4 | 1.56× |
| Torus SurfacePlot | 480×270 | 59.7 | 83.8 | 1.40× |
| Torus SurfacePlot | 960×540 | 29.6 | 41.6 | 1.41× |
| Growing Tube | 480×270 | 88.1 | 76.8 | 0.87× |
| Growing Tube | 960×540 | 47.8 | 45.8 | 0.96× |

The growing clip covers the first half of the reveal. The CPU reference path
is faster for this clip on SwiftShader. When the reveal shares a resident GPU
mesh prefix, each reveal frame uploads at most 72 changing triangles.

### Frozen layout invalidation workload v1

The six `layout_invalidation_v1/{static,color,size}/{16,64}` rows compare separately
identified Row fixtures with identical 64-time schedules. They are signal-only
CPU scene-evaluation measurements, **not isolated layout durations or measured
cache-hit rates**. See the [frozen input and output contracts](../crates/animatix/benches/fixtures/layout-invalidation-v1/README.md).
Old rows, saved-baseline policy and CI performance limits are unchanged.

### Timeline storage, build and clone footprint

`crates/animatix/benches/storage.rs` is a module of the `build` target (no new
bench target). It measures one shared corpus-like mixed scene at 70, 200 and
1000 actors — ~51% shapes, 22% text, 10% container members, 5% plots, 12% rare
annotation/data actors — built by
`crates/animatix/examples/common/mixed_scene.rs`. A representative subset also
writes a second keyframe at `#2s`, so plan/tier keyframe writes are included.

- `storage/build_only/<n>` — parse hoisted; times `Timeline::build`.
- `storage/parse_and_build/<n>` — parse plus build from source.
- `storage/clone/<n>` — `Timeline::clone` footprint (the clone is dropped each
  iteration).
- `storage/evaluate/<n>` — one `evaluate(0.5, 1920×1080)`; regression guard.
- `storage/mutate/1000` — one `world_mut()` on the 1000-actor timeline, i.e. the
  frame-cache and shape-epoch invalidation path.

```bash
cargo bench --locked -p animatix --bench build -- storage/
```

`crates/animatix/examples/ecs_alloc_driver.rs` reports the allocation side of
the same fixture with dhat (build and clone windows in one run; default 200
actors, `ECS_ALLOC_ACTORS` overrides):

```bash
RUSTFLAGS="-C force-frame-pointers=yes" \
  cargo build --profile profiling --example ecs_alloc_driver -p animatix
target/profiling/examples/ecs_alloc_driver
```

Run the build inside `nix develop`; the driver prints live/total blocks and
bytes per window and writes `dhat-heap.json` for site-level ranking.

### 2.2 CPU guardrails today

`tools/quality/extension-bench.sh` runs the property-plan lookup and timeline evaluation
filters in quick mode. Its 10,000 ns limit applies only to
`property_plan_lookup_and_sample` as an emergency primitive health sentinel; it
does not define normal regression materiality. `tools/quality/perf-bench.sh compare`
compares all saved CPU rows; `evaluate` applies the same policy to existing
Criterion JSON without running or rewriting benchmarks.

### 2.3 Gaps identified

Despite the breadth above, several things are missing for a *trustworthy*
optimization loop:

1. **Baselines need intentional refresh and review.** CPU rows have saved
   comparison support, but baseline provenance and cross-machine drift still
   limit what one result can say about a particular change.
2. **No label grouping by UX surface.** Benches are organized by *implementation
   area*, not by *user-visible property* (rebuild latency, scrub frame latency,
   export throughput). It is hard to answer "is authoring faster?"
3. **GPU / render / export coverage is limited and manual.** The `gpu` Criterion
   target renders example demos through the offscreen renderer and readback, and
   `export_perf_driver.rs` measures real `.amx` export frames with stage data.
   The `gpu` target is in the opt-in `full` tier, not the default quick guard;
   transition and video/GIF throughput still lack a stable automated baseline.
4. **GUI rebuild latency & preview FPS lack a controlled benchmark suite.** The
   GUI has a live HUD and `--perf-log` JSONL sink for `PerformanceMetrics` and
   per-stage samples; these provide telemetry, not a repeatable benchmark with
   controlled input and regression verdicts.
5. **Memory profiling is partial.** The dhat allocation drivers cover steady
   state and real `.amx` export paths. Peak RSS and GPU texture memory are not
   captured, so those resource costs still need dedicated instrumentation.
6. **Stage tracing is available, but does not cover every layer.** The engine's
   `ScopedStage` tracer feeds benchmark drivers and the GUI perf log. GPU raster,
   readback, and encode boundaries are measured by export drivers rather than
   by the engine tracer; a unified measurement contract across those layers
   remains open.
7. **Narrow scenario corpus.** Most benches use small synthetic scenes; real
   insertion-sort and generated scenes are only lightly exercised
   (`full_pipeline` loads a handful of examples). Large / reactive / generated
   scenes — the worst case for the planner, modifier runtime, and layout — are
   underrepresented.
8. **Editor intelligence was unmeasured.** *(Closed 2026-09-23.)* The analyzer
   runs on the authoring latency path — the GUI re-checks the document on every
   text change (`Analyzer::update`) and every frame (`Analyzer::diagnostics`) —
   but no bench covered it, and the regression guard could not see it: every
   bench lived in `animatix`, which does not depend on `animatix-analyzer`.
   `crates/animatix-analyzer/benches/editor_intelligence.rs` now covers
   `update` / `diagnostics` / `diagnostics_with_config` over real files, and
   `tools/quality/perf-bench.sh` runs both crates.

---

## 3. Evaluation framework design

### 3.1 Core principle: three layers, one ledger

Layering gives fast, cheap signals at the bottom and slow, high-fidelity signals
at the top. Every layer writes into the **same result ledger** so a single
`tools/quality/perf-report.sh` can summarize everything.

```
Layer 1  Micro/Criterion benches (CPU, deterministic, CI-friendly)
Layer 2  Scenario suite (CPU+GPU, real .amx workloads, run on demand/GPU CI)
Layer 3  In-app GPU/export throughput + GUI HUD telemetry
         └── all feed → result ledger (JSON) → perf-report summary
```

### 3.2 Layer 1 — Criterion micro-suite (already exists, needs baselines)

Policy changes over the current state:

- **Every bench declares a name-spaced group** prefixed by the UX surface so
  reports read as *user-visible* costs:
  - `rebuild.*` (parse/typecheck/expand/build, per scene size)
  - `frame.*` (evaluate happy path + `frame.no_cache`)
  - `scrub.*` (consecutive distinct-time evaluates, GUI scrubbing)
  - `interp.*` (sampling/lerp leaf costs)
  - `modifier.*` (IR executor, fn calls)
- **Baselines are saved to `criterion/<branch>/*.json`** (gitignored) via
  Criterion's `--save-baseline` / `--load-baseline` pairing. A dedicated
  `perf-bench.sh` runs the suite, compares to the last saved baseline, and
  exits non-zero on any bench that regressed beyond a threshold.
  Since 2026-10-26 the harness is tiered: `quick` (the default — the `build`,
  `frame`, `stage`, `vm`, and `text` targets plus the analyzer suite at
  `--warm-up-time 1 --measurement-time 2`, ~4-6 min warm) is the per-change
  regression guard; `full` adds the GPU `gpu` target (`demos_frame_cost`) for
  release-scale A/B.
  Baselines live under `$PERF_BASELINE_DIR/<tier>/`. Each `save` also writes
  `<tier>/META.json` with the commit, tree state, `rustc`, CPU count, timestamp,
  preflight load and taskset/allow-load settings; `compare` prints it for
  context but never uses it in the verdict. The GPU demo suite has
  ±10-20% run-to-run variance (readback-bound) — it guards ms-level GPU
  pipeline health, not sub-µs CPU deltas, which is why it is not in the
  default guard.

The editor-intelligence middle workload is now `medium`
(`crates/animatix/benches/fixtures/amx/projects/fft_explain.amx`). Its input differs from the retired
`analyzer_update/dogfood` workload; establish fresh baselines rather than
comparing their timings. Historical measurements below keep their original IDs.

### 3.3 Layer 2 — Scenario suite (new)

A fixed set of `.amx` workloads under `crates/animatix/benches/fixtures/amx/`,
parameterized to stress expensive paths:

| Scenario | Stresses |
|---|---|
| `crates/animatix/benches/fixtures/amx/gallery/sorting_theatre.amx` | generated actors, many tracks, sequence/stagger actions |
| `crates/animatix/benches/fixtures/amx/projects/fft_explain.amx` | feature density, mixed primitives |
| `crates/animatix/benches/fixtures/amx/data/23_plot_kinds.amx` | plot path generation (vector paths) |
| `crates/animatix/benches/fixtures/amx/generation/28_generation_reactive.amx` | reactive `always` blocks → frame env + modifier runtime |
| a synthetic `N`-actor generated scene (scaling sweep) | planner, layout, scene flatten |

Each scenario reports **rebuild time**, **first-frame eval**, **steady-state eval
(cache hit)**, and — when a GPU is available — **raster time** and **export
throughput**. Scenarios live under `crates/animatix/benches/` as Criterion benches
reusing `common.rs`, so they get baselines for free.

### 3.4 Layer 3 — GPU & in-app telemetry (new, where a GPU is available)

- A **non-CI** binary/feature (e.g. `animatix-cli perf` or a dedicated bench run
  inside `nix develop`) that:
  - renders representative scenes through `OffscreenRenderer` and reports real
    raster ms / FPS;
  - encodes a short clip through the video pipeline and reports throughput
    (frames/s) and encode wall time;
  - reports peak RSS and (where exposed) GPU texture memory — this is the home
    for the currently-unused `PerformanceMetrics::set_gpu_memory`.
- **GUI HUD telemetry export**: add a `--perf-log <path>.jsonl` flag to the GUI
  that, during a normal interactive session, appends one JSON line per frame
  (`ts, fps, rebuild_ms, render_ms, scene_size, actors`) so real-authoring data
  can be collected without a synthetic driver. `PerformanceMetrics` already has
  the fields; this only adds a sink.

  > **Status (PF-9, 2026-08-31): implemented** as
  > `crates/animatix-gui/src/app/perf_log.rs` (`PerfLogSink`). Each line also
  > carries a `stages` map drained from the shared stage tracer
  > (`animatix::perf::take_measurements()`), so collected data uses the exact
  > stage names the bench suite gates on. Threading note: stage durations are
  > UI-thread only (the `rebuild` stage runs on the worker thread and is
  > covered by the top-level `rebuild_ms` field instead). The sink disables
  > itself with a single warning after the first I/O error.

### 3.5 Shared stage tracing (recommended, cross-cutting)

Introduce a lightweight, always-on (in debug/bench) instrumentation layer so the
bench suite and the GUI HUD measure the *same* stages rather than re-deriving
timings:

```rust
// crates/animatix/src/perf.rs (new)
pub struct StageTimers;                      // thread-local, cheap
pub struct ScopedStage<'a>(&'a str, Instant);
impl ScopedStage<'_> {
    pub fn new(name: &str) -> Self;          // pushes name + start
}
impl Drop for ScopedStage<'_> { /* records to thread-local ring */ }

pub fn take_measurements() -> Vec<(String, Duration)>;  // drained by callers
```

Stages to cover (reuse the exact same names in benches and HUD):
`rebuild`, `build_frame_env`, `sample`, `layout`, `modifier_exec`, `encode_scene`,
`rasterize`, `export`. Gating: enabled by a compile-time default-on flag so the
production hot path pays only a thread-local push/pop unless compiled out (see
`7. Cost of instrumentation`).

> **Status (PF-8, 2026-08-31): implemented** as
> `crates/animatix/src/perf.rs` behind the default-on `perf-tracing` feature.
> Instrumented seams today: `rebuild` (`Timeline::build_impl`),
> `build_frame_env`, `modifier_exec`, `sample` (the root-node evaluation loop —
> scene encoding is interleaved, so `encode_scene` is not yet split out),
> `layout` (taffy linear layout), and `rasterize`
> (`Renderer::render_vello_scene_with_background`). `encode_scene` and `export`
> seams remain reserved until PF-7 splits them. Bench/GUI consumers drain via
> `perf::take_measurements()` per frame/iteration.

> **Bench consumer (2026-08-31):** `crates/animatix/benches/stage_breakdown.rs`
> gates the shared stage names: for a generated 60-actor dynamic scene
> (modifiers + container) it reports the per-frame miss cost of
> `build_frame_env`, `modifier_exec`, and `sample`, plus `rebuild`, and the
> wall-time miss total via `iter_custom`. Measured split (60 actors,
> 1080p, every frame a cache miss): `sample` ≈ 47 µs (~88% of the 53 µs miss
> budget), `build_frame_env` ≈ 7.4 µs, `modifier_exec` ≈ 1.2 µs — so per-node
> evaluation + scene encoding (`sample`) is the dominant PF-4 remaining cost.
> `layout` fires only on the first frame for this scene (static layout is
> cached), so it is skipped by the multi-frame warmup guard. 2026-09-03 note:
> a per-node `encode_scene` `ScopedStage` was **tried and rejected** — it adds
> ~2 µs to every `evaluate`-based bench and violates the §7 "a per-actor
> tracing event is not acceptable" rule, so the `encode_scene` seam stays
> reserved for a collect-then-encode split (PF-7). `stage/sample` also drifts
> ±12% run-to-run on this fixture (31 µs → 35 µs on unchanged code), so
> treat its `change:` line as noise, not a gate.
>
> **Attribution caveat (2026-09-03):** the `layout` skip means the
> dynamic-layout *hit* path (`compute_animated_layout`: admission lookup +
> key build + positions clone per container per frame) is invisible to every
> stage name — probes put it at ~14.6 µs/frame, ~40% of `sample`, and the
> "property sampling ≈14 µs" figure above was actually dominated by it. After
> the allocation-free layout cache (PF-4, 2026-09-03) `stage/sample` measured
> 34.7 → 26.2 µs (−24%, reproduced 3×, `build_frame_env` control flat). When a
> stage bench reports an unexplained residue, probe the paths OUTSIDE the
> instrumented stage names before trusting a sub-stage attribution.
>
> **Steady-state profiling driver (2026-09-03):** Criterion profiles proved
> unreliable for hot-path attribution twice — one-time setup (fontdb scans,
> roxmltree/chumsky parse) and suite neighbours contaminate the capture, and
> per-node probe push/pops (~55–90 ns each) swamp sub-5 µs stages.
> `crates/animatix/examples/perf_driver.rs` runs the stage_breakdown scenario
> in a tight loop with a settle phase:
> `perf record -e cycles:u -c 50001 -- taskset -c 0 target/release/examples/perf_driver`
> yields a clean function-level ranking (604k samples). With the layout cache
> fixed (PF-4), the closed attribution for the evaluate loop is: string-keyed
> map machinery ≈30%, allocator ≈18%, scene_eval inlined bodies ≈13%,
> `resolve_property` 3.6% (→2.0% after the pre-resolved transform reads),
> property-track sampling ≈6%, layout 2.6%, `evaluate_vector_paths` 1.4%
> (→ early-out), vello encode ≈2.8%. After round 3 (pre-resolved
> `size`/`transform` reads + pooled `precise_bounds_cache` label keys),
> `resolve_property` no longer appears in the profile at all and
> `stage/sample` sits at 22.2 µs (cumulative 34.7 → 22.2 = −36% over three
> rounds).

> **Steady-state allocation driver (2026-09-04, PF-6):**
> `crates/animatix/examples/alloc_driver.rs` runs the same scenario under the
> dhat allocator and installs the profiler *after* the settle phase, so
> `dhat-heap.json` ranks exactly the steady-state `evaluate` loop by bytes /
> allocation count. Build with `RUSTFLAGS="-C force-frame-pointers=yes"`
> (frame pointers keep the backtraces resolvable in a release build) and
> `--profile profiling`. Allocation counts are deterministic — unlike the
> ±5–12% timing drift documented in §4 — so this is the preferred ranking
> metric for allocation-class work; timing A/Bs remain the regression gate.
>
> First capture (60-actor dynamic scenario, 10k frames): **600 allocations
> and ≈500 KB churn per frame, live set ≈ 0** (pure churn), peak 443 KB.
> Ranked by first animatix frame in the backtrace:
>
> 1. **`build_frame_env_internal` overrides `reserve` — one ≈430 KB table
>    allocation per frame (86% of churn bytes).** The estimate sized from
>    `self.env.len()`, but `Environment::with_base` shares the base layer and
>    `inject_runtime_lookup_values` only injects referenced-roots-filtered
>    tracks: the map held 131 entries while being reserved for ~2600.
>    **Fixed (2026-09-04):** the estimate now sizes from the injected-actor
>    count × 120 (measured inserts per Rect track = 117; the ×35 constant
>    previously assumed per actor was itself too small — under-reserving
>    triggered SipHash rehashes that cost +60% on `stage/build_frame_env`,
>    which is why the multiplier must err generous). Two implementation
>    lessons landed with it: (a) a first version added a *second*
>    `has_procedural_plots()` call — an O(tracks) scan — and that alone
>    regressed the `env_50`/`env_200` micro-benches +13/+25%; computing
>    `has_runtime_injection` once and reusing it in the fast-path condition
>    restored them (env_50 −8.0% vs baseline). (b) Result: churn
>    500 → 96.6 KB/frame (−81%), peak 443 → 39.8 KB (−91%), allocation count
>    flat at 600; `stage/build_frame_env` unchanged (6.13 → 6.22 µs vs an
>    untouched-code baseline, within drift), `stage/eval_total` −2.5% on the
>    miss-frame spot check, and the full 64-bench gate passed with **0
>    regressions** — the time gain itself stays *not* gateable (kept per the
>    "strictly removes work" precedent, §4).
> 2. **`KurboShape::to_path` → `BezPath::from_iter`** — ~70 blocks,
>    23.5 KB/frame: every shape actor re-converts its geometry to a bezpath
>    every frame even when size is frame-constant (candidate: share/cache the
>    path and let the transform vary).
> 3. **`Environment::set` `String` keys + `format!`-built env keys** —
>    ~208 `to_string` blocks/frame across property injection, env-key
>    helpers, and `apply_override_incremental` (candidate: pooled/reused
>    keys, or pooling the whole frame env per §5 P1).
> 4. **`morph::evaluate_paths_with_options` via `evaluate_vector_paths`** —
>    ~61 blocks, 4.9 KB/frame cloning the path `Vec` per actor per frame even
>    when the track is at a constant value (candidate: `Arc<[VelloPath]>`
>    sharing when no morph/keyframes).
> 5. **Dynamic-layout residues** — `compute_animated_layout` Box/Table
>    allocations ~60 blocks + ~10 KB/frame despite the allocation-free hit
>    path (probe the key-build and `compute_layout_for_time` internals).
> 6. **`precise_bounds_cache` clone** — one ≈3.7 KB table clone/frame at
>    `scene_eval/` `evaluate_program_inner` (candidate: `Arc`-share like
>    the layout positions).

> **Round 2 (2026-09-04, later the same day): items 4/5 fixed + a real leak
> found.** (The per-track `vector_paths_epoch` named in this historical round is
> now the World-level `World::shape_epoch`; the measurements are unchanged.)
> (a) **Vector-path Arc memo**: `evaluate_vector_paths` returns
> `Arc<Vec<VelloPath>>` and memoizes the time-independent region (no
> keyframes, or past the last keyframe where the evaluator returns the frozen
> `last_value`) per track, guarded by a `vector_paths_epoch` bumped by
> `invalidate_frame_cache` — the funnel every mutation goes through. Build
> callers use the unmemoized `evaluate_vector_paths_value`. (b) **Shared
> empty `Arc<LayoutPositions>`** replaces the per-node `Arc::new(empty map)`
> in `compute_animated_layout`'s missing-metadata early return and the
> `actor_world_affine` reset sites. Combined: 600 → **420 blocks** and
> 96.6 → **71.0 KB** per frame (cumulative −86% bytes vs the pre-PF-6
> 500 KB); `stage/sample` 22.2 → **20.34 µs (−8.3%)** and `eval_total`
> −5.6% — a real time win this round, because the 60 per-frame deep clones
> were CPU work, not just allocator churn.
>
> **The leak (found by the same instrument, pre-existing):** running the
> `scene_costs` benches ballooned to ~21 GB RSS with dhat showing **15M live
> blocks at exit — 50 per frame, one per actor — all retained inside
> `restore_frame_cache`'s `bounds_key_pool` extend**. Root cause: every cache
> hit drains the bounds map into the pool and re-extends, but a pure
> cache-hit workload never *pops*, so the pool grew by one key per node per
> hit forever (introduced with the pool itself, `01cb616c`, 2026-09-03).
> Fix: `EvalCaches::recycle_bounds_keys` caps the pool at 512 keys. Same
> workload after the fix: `curr_bytes` flat at 0.12 MB, RSS flat at ~15 MB,
> bench-binary peak 22.8 GB → **60 MB**. Corollaries recorded here because
> they revise earlier entries: (1) the "22 GB" observed during suites was
> **the leak, not rustc's debuginfo linker spike** (that spike exists but is
> transient and smaller); (2) the §4 note that `many_actors_evaluate` /
> `many_actors_cache_hit` "contradict each other run-to-run (±9–17%)" was
> almost certainly **leak-driven memory pressure**, not bench instability —
> after the fix those benches measured 1.39/1.40 µs with
> `timeline_evaluate_1s/2s` collapsing −43% (176.5 → 100.0 ns) in the full
> gate. Treat those two as reliable again; re-baseline them.
>
> `crates/animatix/examples/leak_probe.rs` is the diagnostic template for "leak vs
> fragmentation": sample `dhat::HeapStats` (`curr_bytes` = live set) and
> process RSS over a fixed-time evaluate loop — live growing with total is a
> leak, total growing with live flat is churn/fragmentation.

> **Round 5 (2026-09-04): `precise_bounds` Arc sharing — measured and
> rejected.** The Round-4 list's last cheap candidate: handing the frame-end
> bounds table to the `SceneProgram`/`FrameCacheEntry` as an `Arc` snapshot
> (frame-start reclaim via `try_unwrap`, hit-path pointer swap, pool-fed key
> rebuild). Allocation verdict as predicted: 18.2 → 14.6 KB/frame churn
> (the 60-key table clone vanished). **Time verdict: a net loss** —
> adjacent A/B on the un-committed change measured `full_200` 16.4 →
> 17.0 µs (+3.3%) and `offscreen_100_actors` +8.2%; per-node
> `Arc::make_mut` atomic refcount traffic and the reclaim pass cost more
> than the allocator saved, even though every "removed work" argument held.
> Reverted; the round adds the item to the §5 do-not-re-attempt list
> alongside the `PrimitiveRegistry::find` index and the viewport-check
> resampling: **bounds-table sharing needs a design that avoids per-node
> Arc indirection in the render path** (e.g. batching bounds into a flat
> `Vec` keyed by a dense per-frame slot id instead of string-keyed maps)
> — do not re-attempt the string-keyed `Arc` variant without new evidence.
> Session note for harness users: this is the third flag-then-isolate
> save this session (two of them flagged build-path benches that failed
> isolation; this one flagged evaluate-path benches that reproduced).

> **Round 6 (2026-09-05): dense slot-id bounds table — the Round-5
> prescription, implemented.** The string-keyed `precise_bounds_cache`
> (plus the `bounds_key_pool` that existed only to feed its keys) is gone.
> Each `AnimationTrack` carries a `Cell<u32>` slot stamped by a lazily
> rebuilt sorted-label registry (`invalidate_frame_cache` clears it; the
> established single-funnel invariant covers every track mutation, and
> `EvalCaches` resets to `Default` on `Clone`, forcing a re-stamp). The
> per-frame table is `BoundsTable { slots: Vec<Option<Rect>>, written:
> Vec<u32> }`: the per-node write is a `Vec` store (no hashing, no key
> write), the frame-start clear touches only written slots, and the
> frame-cache entry stashes flat `(slot, rect)` pairs — the scene-only
> restore is a plain copy with zero per-key allocation. The observable
> (`collect_items`) path builds `SceneProgram.precise_bounds` (the public
> label-keyed map) from the table in one pass and leaves the entry pairs
> empty; its rare hits re-derive slots by binary search — **do not stash
> pairs there too**: the first cut built both representations per
> observable miss and measured +24% on `static_50_actors_with_items`
> (adjacent A/B); the single-representation split is +12–15%, accepted
> below. Two latent issues fixed along the way: the static-subtree bounds
> snapshot used a count-based `skip` over *unordered* HashMap iteration
> (the `written` offset replaces it with exact per-subtree slots), and
> `pairs_from` needs an explicit `with_capacity` — the filter-map collect
> otherwise churns ~5 KB/frame in doubling growth. Measured (adjacent A/B,
> same session/machine): **alloc_driver 204.2 → 168.2 blocks (−17.6%),
> 18,233 → 15,832 B/frame (−13.2%)**; **perf_driver 474k → 498k frames/12s
> (+5.1%, reproduced 3×)**; full-gate wins `timeline_evaluate_0s/1s/2s`
> −53/−50/−51%, `scrub_layout_scene_100frames` −47%, `static_*_actors`
> −9…−13%, `sample` −22.5%. All 7 gate flags dispositioned by isolation:
> 5 failed to reproduce (`rebuild`/`simple_full`/`reactive_build_only`/
> `simple_build_only`/`property_track_evaluate` — build-path or sub-ns
> benches, §4 contamination again; adjacent A/Bs flat or change-faster);
> `sample_all_tracks` +4.3% isolated (below the 5% gate — the track struct
> grew one `Cell<u32>`; 13 ns absolute); `static_50_actors_with_items`
> +12–15% isolated — **accepted**: the tooling-only path now re-derives the
> public label map through the slot table (one SipHash per label per
> observable miss) instead of memcpy-cloning the previous frame's map;
> GUI/export/CLI never request items, and the same fixture's scene-only
> twin (`static_50_actors`) improved −12.9%. A zero-hash design was
> explored and rejected: a persistent map + slot-order vec breaks after
> `retain` removes entries (bucket order diverges from the order vec).
> Cumulative vs pre-PF-6: **−72% blocks, −96.8% bytes** per frame.

> **Round 7 (2026-09-05): one shared key buffer across the frame-env
> injection — the top allocation-lens residue.** The dhat stacks attributed
> the remaining evaluate-path `String` churn to `format!`-built env keys:
> `set_lookup_vec2/color` sub-keys (`.x`/`.y`/`.r`…), the overrides loop,
> the radius-derivation block, `inject_property_into_env`'s per-track
> `String::with_capacity`, and `apply_override_incremental`'s
> `property()` + owned-key clones. The whole injection chain now threads
> ONE `String` buffer (`env_keys::property_into` keeps the key-shape
> single-source convention; `inject_*` take `key: &mut String`;
> `apply_override_incremental` uses a `thread_local` buffer — no reentrancy,
> `env.set` cannot call back). On the pooled env every write goes through
> `set`'s get_mut-first path, so the steady-state frame performs **zero key
> allocations**; fresh builds pay `to_string` inside `set` on cold misses
> only. Measured (adjacent A/B): **alloc_driver 168.2 → 100.2 blocks
> (−40%), 15,832 → 14,580 B/frame (−8%)**; perf_driver 498k → 520k
> frames/12s (**+4.4%**, 3× reproduced). Gate: 5 flags, all dispositioned —
> `offscreen_100_actors` +24.6% and `simple_parse_only` +5.0% measured
> change-faster-or-flat in adjacent A/Bs (culling-early-return path barely
> touches injection; the parser is untouched), `property_track_evaluate`
> +139% is the sub-ns bench flipping direction run-to-run (it measured
> *faster* in the round-6 isolation), `sample_all_tracks` +17.9% gate /
> +4.3% isolated (the documented per-track `Cell`, below gate),
> `static_50_actors_with_items` +12.2% = the accepted round-6 tooling-path
> cost. Cumulative vs pre-PF-6: **−83% blocks, −97.1% bytes** per frame.

> **Round 8 (2026-09-05): per-track shape-command memo (take/recycle).**
> The dhat stacks after Round 7 ranked `evaluate_shape_render` /
> `RectPrimitive::render` first: every shape actor paid two heap
> allocations per frame (the `vec![RenderCommand::Paths]` wrapper plus its
> inner `Vec<VelloPath>`) even when nothing changed. The primitive
> `evaluate()` signature returns an owned `Vec` (extension ABI — not
> changeable), so instead of pooling, the result is **memoized on the
> track** keyed by `(vector_paths_epoch, style, state)` with an owned-Vec
> borrow protocol: a hit takes the cached `Vec` out (allocation-free), the
> frame consumer encodes it, clones it only when `SceneItem` collection is
> requested, and hands it back via `recycle_shape_commands`; a miss builds
> fresh and stashes one clone (only into an empty slot, so dynamic actors
> keep today's behavior). Correctness rests on a pure-function audit: all
> six shape primitives' `render()` is a function of `(style, state)` alone
> — anchor refs and `always` overrides are resolved into the state by the
> `evaluate()` wrappers first (2026-09-05; `PartialEq` on the state enums
> pins that contract for future variants). The memo is NOT consulted by the
> frame cache or static-subtree cache (those replay encodings without
> re-running `evaluate()`), and `vector_paths_epoch` gives every track
> mutation a single invalidation funnel. Measured (adjacent A/B):
> **alloc_driver 100.2 → 32.2 blocks (−68%), 14,580 → 9,948 B/frame
> (−32%)**; perf_driver 520.9k → 525.0k frames/12s (+0.8%); 739 lib tests
> pass. Two implementation lessons: (1) the first cut held the memo inline
> on `AnimationTrack` and regressed `env_200` +4% (adjacent A/B, twice) —
> the struct is big enough that cache pressure on track iteration showed
> up in a bench that never renders shapes; `Box`-ing the memo fixed it
> (`env_200` 765–766 ns vs baseline 767–777 ns, `env_100` flat-to-faster).
> (2) On a stale epoch the key (style/state) must be dropped together with
> the payload, or a recycle of a post-bump build could later match a
> pre-bump key. Gate: 4 flags, all failed adjacent A/B isolation
> (`offscreen_100_actors` measured change-*faster*, 6.70 vs 6.84 µs;
> `simple_build_only`/`sample_all_tracks` flat — the Box fix also收回 the
> round-6 `sample_all_tracks` +4.3%), plus the sub-ns
> `property_track_evaluate` direction-flip. Cumulative vs pre-PF-6:
> **−94.6% blocks, −98.0% bytes** (600 blocks / 500 KB → 32.2 / 9.9 KB
> per frame).

> **Round 9 (2026-09-05): export-path profiled for the first time — the
> readback buffer was 93% of its churn.** New instrument:
> `crates/animatix/examples/export_alloc_driver.rs` drives the *whole*
> export frame pipeline (module load → build → evaluate → vello encode →
> wgpu render → CPU readback) on a real `.amx` project through
> `OffscreenRenderer` — the same code path `animatix render image`/video export
> run — with the dhat profiler installed after a settle phase. First
> capture (`crates/animatix/benches/fixtures/amx/gallery/dashboard_story.amx`, 1280×720, 90 frames):
> **1192.8 blocks / 3.97 MB per frame**, peak live 5.9 MB. Site ranking:
> 93% of bytes was `readback_output`'s `vec![0; w*h*4]` — one 3.7 MB
> allocation per frame for the CPU readback. Fix: `RenderedFrame.rgba` is
> now `Arc<Vec<u8>>`, the renderer parks the previous frame's buffer and
> reuses it when the consumer has dropped its reference (count-1 check →
> clear/resize in place); a consumer still holding a frame forces a fresh
> allocation — reuse is never correctness-load-bearing. Consumers adapted:
> video's `fill_rgba_frame` borrows (`&frame.rgba` — the zero-alloc steady
> state), image/gif take owned pixels (`to_vec()` — one copy, same as
> before). Content correctness pinned by two backend regression tests
> (`readback_reuse_is_pixel_identical_to_fresh_renderer` — frame 2 must be
> byte-identical AND share the parked buffer;
> `held_frame_forces_fresh_allocation_not_shared_mutation`). Measured:
> **3.97 MB → 282 KB/frame (−93%), peak 5.9 → 2.3 MB (−61%)**; blocks flat
> (wgpu internals dominate the count). Second scenario
> (`fft_explain.amx`, text-heavy): 533 KB/frame remains — next-ranked
> churn is the text path (`compile_text_fast`, `TextPath` clones,
> `interpolate_text_paths`) and wgpu-internal bookkeeping, both candidates
> for a follow-up round.



> **Round 3 (2026-09-04, same day): the frame env is pooled — the §5 P1
> "allocation-free hot path" candidate.** The override-layer key set is
> identical frame-to-frame (labels × registry properties are build-time
> fixed), so `evaluate_program_inner` hands the finished environment back to
> a one-slot `Timeline::env_pool` and `build_frame_env_internal` takes it
> back for the next frame. Two supporting changes: `Environment::set` now
> overwrites in place via `get_mut`-first (a pooled env's keys already
> exist — no key copy at all; `set_owned` moves caller-built keys), and
> `reset_for_reuse` re-stamps the memoization identity and clears plot
> bindings on take. Invariants: (1) `invalidate_frame_cache` drops the pool
> — every mutation funnels there, so fresh-build semantics return whenever
> the injection key set may change; (2) the only cross-frame key-set
> variance is a variable track evaluating to `None` before its first
> keyframe, handled by removing the stale key on the pooled path; (3) only
> the scene-eval path pools (the public `build_frame_env` hands ownership to
> callers the pool cannot see; the plot path's `local_env` clones are
> unaffected). Measured: 403.8 → **271.8 blocks**, 70.8 → **41.8 KB** per
> frame, peak 39.8 → **10.7 KB** (−73%); cumulative vs pre-PF-6:
> **−55% blocks, −92% bytes**. Time follows: `stage/build_frame_env`
> 6.15 → **5.23 µs (−15%)**, `stage/sample` 19.6 µs, and the full gate's
> `evaluate_25/50_actors` **−94/−92%**, `evaluate_100_actors` −61%,
> `reactive_playback_100frames` −52%, `mixed_scene_evaluate` −50%.
> Three benches flagged (`reactive_parse_only` +93%, `reactive_build_only`
> +84%, `rebuild` +11.5%) — all three **failed to reproduce in isolation**
> (68.7 µs / 265.0 µs / 2.007 ms vs baselines 68.2 / 261.5 / 2003.8), the
> §4 process-state contamination again; none of these stages is touched by
> pooling. The flag-then-isolate protocol from §4 is what kept this round
> honest.

> **Round 4 (2026-09-04, same day): shared shape bezpaths + a render-path
> memo.** `VelloPath.path` is now `Arc<BezPath>` (morph/path-list clones
> become refcount bumps; `Arc::make_mut` preserves the two in-place affine
> edit sites), and the shape→path conversion is memoized per track:
> `AnimationTrack::shape_path_memoized(&KurboShape)` keys on the sampled
> shape (self-validating — geometry change misses and rebuilds; the default
> tolerance is fixed), with the memo living on `ShapeTracks` and reached
> through a new `RenderCtx.track` field. rect/ellipse/line/polygon use it;
> the build-time helper (`build_vector_shape_vello_path`) uses a
> thread-local scratch track — a throwaway `AnimationTrack::new` per call
> showed up in the gate as a rebuild regression. Measured: 271.8 →
> **204.2 blocks**, 41.8 → **18.2 KB** per frame (cumulative vs pre-PF-6:
> **−66% blocks, −96% bytes**); `stage/sample` 19.6 → **18.0 µs**.
> Gate flags `rebuild`/`modules_full`/`components_full` (all build-path)
> failed to reproduce in isolation — adjacent A/B with/without the change
> measured 4.98 vs 4.98 ms on `modules_full`. Round-trip note: an unforced
> `git checkout HEAD -- src` between the flag and the re-measure discarded
> the first copy of this change; it was replayed from the recorded edits
> and verified against the pre-loss alloc numbers (204.2 blocks) before
> committing. A second full-suite run flagged five more build-path benches
> (`rebuild` +12%, `simple_build_only` +7.7%, `modules_full` +6.9%,
> `frame_env_only` +6.1%, `components_full` +5.8%); isolation results:
> `rebuild` 2.026 ms (+1.1%), `frame_env_only` 299.9 ns (**bit-identical**),
> `modules_full`/`components_full` matching the adjacent A/B (session
> drift) — only `simple_build_only` +2.8% may be a real per-declaration
> memo/RefCell overhead on the declaration path, accepted against the
> evaluate-path wins and far below any keystroke-latency concern. Note:
> `Environment::set`'s get_mut-first ordering double-hashes keys on a
> *fresh* environment (pool-cold paths) — measured invisible at this
> scale; revisit only if a build-path regression reproduces.

> **Steady-state profiling driver (2026-09-03):** Criterion profiles proved
> unreliable for hot-path attribution twice — one-time setup (fontdb scans,
> roxmltree/chumsky parse) and suite neighbours contaminate the capture, and
> per-node probe push/pops (~55–90 ns each) swamp sub-5 µs stages.
> `crates/animatix/examples/perf_driver.rs` runs the stage_breakdown scenario
> in a tight loop with a settle phase:
> `perf record -e cycles:u -c 50001 -- taskset -c 0 target/release/examples/perf_driver`
> yields a clean function-level ranking (604k samples). With the layout cache
> fixed (PF-4), the closed attribution for the evaluate loop is: string-keyed
> map machinery ≈30%, allocator ≈18%, scene_eval inlined bodies ≈13%,
> `resolve_property` 3.6% (→2.0% after the pre-resolved transform reads),
> property-track sampling ≈6%, layout 2.6%, `evaluate_vector_paths` 1.4%
> (→ early-out), vello encode ≈2.8%. After round 3 (pre-resolved
> `size`/`transform` reads + pooled `precise_bounds_cache` label keys),
> `resolve_property` no longer appears in the profile at all and
> `stage/sample` sits at 22.2 µs (cumulative 34.7 → 22.2 = −36% over three
> rounds).

### 3.6 Result ledger & reporting

Criterion already writes `target/criterion/*/estimates.json`. `perf-report.sh`
merges those with Layer-3 GPU/export numbers into a single
`target/perf/latest.json` and prints a human table:

```
surface       bench                         mean        vs baseline
rebuild       sorting-visualizer_full       1.42 ms     +3.2%  (ok)
frame         mixed_scene_evaluate          0.93 ms     -1.4%  (ok)
scrub         scrub_10_actors_500ms         2.1 ms      +12%   ⚠ REGRESSION
export        showcase_1080p_fps            412 fps     (gpu, latest only)
```

---

## 3.7 Layer W — Web playback (the browser)

### WebGL2 spatial playback baseline

Run the following from the repository root with Node 22+ and Chromium.
Each package directory contains a wasm-bindgen web build named `amx.js` and
`amx_bg.wasm`. Build both revisions with the same profile and feature flags.
Supply one directory to record a baseline or two for a paired comparison.

```sh
node web/tools/test/spatial-perf.mjs "$BASE_PACKAGE" "$CANDIDATE_PACKAGE" > spatial-perf.json
```

The runner starts a loopback server and a fresh browser profile, loads the
bundled Open Sans face and uses each scene’s native canvas size at full quality. A pair runs in baseline, candidate, candidate, baseline order.
The workloads cover advancing holds in 2D and 3D, a lamp orbit and reverse seeks,
a lamp with an internal line, a rising helix, a saddle mesh and a moving 2D
foreground. Each phase measures 36 playback ticks after a six-frame warm-up.
The report counts submitted and reused frames separately.
The report keeps the Wasm SHA-256, browser, backend, adapter, raw samples,
P50/P95, the fraction of callback intervals above 1000/30 ms, and image hashes
for forward and reverse evaluation. Browser timestamp rounding affects intervals
close to that cutoff.

Submission measures the synchronous player call. Callback intervals include
browser scheduling. The separate completion phase reads one canvas pixel
after each new submission and includes synchronization and readback latency.
A fully reused hold has no GPU completion samples. Compare
like metrics on the same adapter. SwiftShader is the default for automated
reproduction. `SPATIAL_HARDWARE=1` uses Chromium's default adapter selection;
check the reported renderer when collecting hardware results. This manual
benchmark has no machine-independent timing threshold.


*(added 2026-09-30)*

**Historical snapshot (2026-11-15, `ed3764e4`):** see
[Web performance baseline](history/2026-11-15-web-performance-baseline.md) for the
release SDK's startup, fixed-raster frame completion, payload and multi-player
measurements, prioritized optimization experiments, and remaining page-cadence
verification gap. This is not a baseline for current main; older GPU/page
numbers below retain their original scope.

The layers above all measure native code. Browser playback is its own surface
with its own failure mode — the one users actually report as "the playback is
choppy" — and none of the existing layers can see it: `perf-tracing` is compiled
out of the wasm build, `cargo bench` cannot load a browser, and the GUI's HUD
does not exist there.

### What a browser frame costs

A browser frame is **a full-target vello pass, not the scene's content**. On an
Intel Gen-12LP iGPU (1280×720):

| scene | per frame |
|---|---|
| empty (`config { canvas_size: (1280, 720) }` and nothing else) | 3.71 ms |
| two rects | 4.11 ms |
| `attention.amx` (a transformer demo scene) | 3.59 ms |
| `debug_fill` — raw surface clear + present, no vello, no blit | 0.07 ms |

An empty scene costs what a full one does, so nothing about authoring practice,
actor count, or effect chains moves this number. Sweeping the raster target
gives the law directly:

| raster target | pixels | per frame |
|---|---|---|
| 1280×720 | 921.6k | 3.50 ms |
| 1088×612 | 666k | 2.95 ms |
| 922×518 | 477k | 2.40 ms |
| 768×432 | 332k | 1.78 ms |
| 640×360 | 230k | 1.56 ms |

`t ≈ 0.9 ms + 2.8 ns/pixel`. The 0.9 ms floor is the blit + present at *canvas*
resolution — it does not shrink with the raster — and the per-pixel term is
vello's fill rate. The CPU side (evaluate + scene encode + submit + blit encode)
is 0.3–0.8 ms at every scale and is not the bottleneck.

The page-level consequence: the demo gallery and the transformer article each
carry **six** `<amx-player>` embeds, and every visible one rendered a full
1280×720 frame per rAF tick with no coordination, at the scene's declared
resolution regardless of how large the figure actually displays (990×557 CSS px
on the gallery). Measured on that page: **21.7 ms per tick for six embeds ≈ a
46 fps ceiling** before the browser does anything else. That is the choppiness.

### Why the harness drives frames itself

Two things make the obvious measurements lie, and both were hit before the
numbers above were trusted:

1. **`requestAnimationFrame` may not exist at all.** A backgrounded or headless
   tab delivers *zero* rAF callbacks — a 5-second rAF sampler recorded 0 frames
   in the environment this was measured in. Anything built on rAF cadence
   silently measures nothing.
2. **`queue.submit` returns before the GPU draws.** Timing `render_frame` alone
   reports **0.49 ms** for a frame whose GPU work is 3.5 ms, because it measures
   encoding only. An early "a single embed runs at 222 fps" reading was exactly
   this artifact.

So the web harness drives frames explicitly and synchronises explicitly — the
same shape as the native `perf_driver` / `export_perf_driver` drivers: N timed
`render_frame` calls, then one `debug_gpu_drain()` (wgpu's
`Queue::on_submitted_work_done`, which copies no pixels, unlike `debug_readback`),
and the wall time divided by N. `per_frame_ms − cpu_ms` is the GPU's share.

### The harness

| Piece | Where |
|---|---|
| Frame driver + CPU timer | `AmxPlayer::debug_bench_frames` / `debug_bench_warmup` |
| GPU sync point | `debug_gpu_drain()` (free wasm export) |
| Raster scale knob | `AmxPlayer::set_render_scale` / `render_scale` |
| Scenario page | `web/dev/perf-probe.html` (`?scene=&players=&frames=&scales=`) |

The probe page is self-driving: it loads the scene, sweeps render scales, prints
a table, and publishes the same object on `window.__perf` for a browser driver
or a human. Two properties are deliberate and should survive edits:

- **Frames are driven by hand**, never by the page's rAF loop (reason 1 above).
- **Failures are readable.** It wraps `console.error` and `window.onerror`
  *before any module runs* and publishes `window.__perf_error`, because a wasm
  panic otherwise reaches only the devtools console, which `playwright.evaluate`
  cannot read. That capture is what located the first harness bug — see the traps
  below.

### Harness traps (paid for once, recorded so they are not re-learned)

- **`std::time::Instant` traps on wasm32-unknown-unknown** ("time not implemented
  on this platform"). Every wasm-side timer must read `performance.now()` through
  `web-sys`.
- **IntersectionObserver is not delivered in every automated environment.** It is
  the embed's lazy-load trigger, so a probe that waits for it sees embeds stuck in
  `idle`; drive the documented load entry point directly instead.
- **`debug_readback` is a correctness probe, not a timing sync.** It costs ~10 ms
  at 1280×720 for the texture copy + buffer map, which is the same order as the
  frame being measured.
- **Scene URLs resolve against the page**, so a probe under `web/dev/` needs a
  path relative to itself. A mismatched path produces a 404 reported as
  "scene failed to load" (the probe prints the resolved URL for this reason).

### Result: display-matched raster + page-wide adaptation

Two changes, both in the web player and its embed:

1. **Display-matched raster** — `set_render_scale` sizes the offscreen target to
   `displayed CSS px × devicePixelRatio`, capped at the scene's own resolution.
   Vello renders 1:1 (`RenderParams` carries no transform in the pinned
   revision), so the scaled path re-encodes the evaluated scene through
   `Scene::append(.., Affine::scale(s))`. Layout is untouched: the timeline is
   still evaluated against the scene's own `SceneDimensions`, because those
   dimensions feed `resolve_bound_position`. The canvas blit already scaled the
   offscreen up, so nothing downstream changed.
2. **Page-wide adaptation** — the shared rAF loop watches its own tick interval:
   five consecutive ticks over 24 ms (a missed vsync at 60 Hz) step every playing
   embed down one quality notch; forty-five comfortable ticks step it back up. A
   single 100–250 ms tick jumps one notch, and a tick over 250 ms jumps two, so a
   software WebGPU adapter reaches the 0.25 floor in a few frames instead of
   spending its first seconds at 1 fps. The loop also caps itself to the 60 fps
   scene grid (a 120/144 Hz display no longer renders two frames per authored
   frame) and defers autoplay draws while the page is scrolling; `seek`-driven
   scrub figures defer their draw to the scroll settle for the same reason.

Measured, six embeds of `attention.amx` on one page:

| scale | raster | ms / tick | per embed | headroom |
|---|---|---|---|---|
| 1.0 (before) | 1280×720 | 21.66 | 3.61 | 46 fps ceiling |
| 0.85 | 1088×612 | 18.21 | 3.03 | |
| 0.72 | 922×518 | 14.01 | 2.33 | |
| 0.6 | 768×432 | 10.88 | 1.81 | |
| 0.5 | 640×360 | **9.39** | 1.56 | 106 fps |

On the gallery page every embed now resolves to scale 0.773 (990/1280) with no
visible difference at the size these figures are read at, and the adaptive loop
only goes below that if the machine cannot hold the frame.

### Is the web player at parity with native?

*(2026-09-30, same machine, same scene, same GPU — Intel Gen-12LP. Native is
Vulkan through wgpu, the browser is WebGPU; both run the same vello shaders,
since native wgpu also generates SPIR-V with naga. Native arm verified to be the
real iGPU, not lavapipe: forcing `VK_ICD_FILENAMES` to `lvp` changes the result
(185 fps / 5.4 ms per frame) while the default matches the forced `intel` ICD to
within 0.5%.)*

| `attention.amx` @1280×720 | native (`export_perf_driver`) | web (`perf-probe`) |
|---|---|---|
| per frame | **1.63 ms** | **2.7–4.1 ms** |
| CPU — evaluate + encode + submit | 0.47 ms | 0.2–0.8 ms |
| GPU + presentation | 1.13 ms, **incl. a 3.7 MB CPU readback** | the remainder, **no readback** |

Native's 1.63 ms is stable across runs (1.620 / 1.628 / 1.628) because that
driver pipelines them (submit N+1, then wait on N). The web number swings ~30%
between sessions here, so only a paired measurement resolves anything.

Two explanations were **ruled out by measurement** rather than assumed:

- **Not the wasm CPU path.** An alternating A/B — three page loads per arm, each
  reporting the fastest of five repetitions — of the previous build against one
  with fat LTO, a single codegen unit, `panic = "abort"` and `+simd128` measured
  **2.67–2.86 ms vs 2.68–2.74 ms: indistinguishable.** A first, single-shot pass
  had suggested −20%; it was session noise. The profile is kept for what it does
  move — the module is 11% smaller raw and 4.8% smaller brotli, which is *load*
  time, not frame time.
- **Not the canvas blit.** Measured inside one run by shrinking only the blit
  target while the offscreen stays at scene resolution: a 1280×720 canvas costs
  0.43 ms/frame more than a 320×180 one. So matching the canvas backing store to
  the displayed size is worth ~0.14 ms when the element displays smaller than the
  scene — and nothing when `CSS px × dpr` already exceeds the scene resolution,
  because a HiDPI pane asks for more device pixels than a 1280×720 scene has
  detail to give.

What remains is GPU-side. The first foreground-window run (2026-09-30, focused
window, `devicePixelRatio` 1, one player, canvas backing = displayed
1052×592) settled the question the backgrounded numbers could not:

| raster | per frame |
|---|---|
| 1052×592 (display size — the shipping configuration) | **3.42 ms** |
| 1088×612 | 3.55 ms |
| 922×518 | 3.33 ms |
| 768×432 | 3.20 ms |
| 640×360 | 1.60 ms |

So the gap is **real, not background-tab throttling**: native renders *more*
pixels (1280×720) in 1.63 ms than the web does at display size in 3.42 ms. Per
raster pixel that is roughly 3–5× (the range reflects how much of each total is
CPU/present overhead, which the web side cannot measure — see below), and
matching native's *frame* cost takes rasterizing at about half the display size.
One embed at its displayed size still has ~4.9× headroom on a 60 Hz budget, so
the shipped configuration is comfortable; the gap is fidelity headroom, not a
smoothness problem.

Two measurement notes from that run, both now handled:

- **`performance.now()` is quantized in that page.** The per-tick `jitter` and
  `cpu_ms` fields read as 0/0.1/1 ms — `p50` of *zero* for a frame that costs
  3.4 ms — so any single-frame CPU figure from this harness is unreliable. The
  whole-loop `page_ms` (wall time for 60 frames ÷ 60) spans 200 ms and is the
  number to trust; the earlier "web CPU is 0.2–0.8 ms" claims should be read as
  "CPU is small", nothing more precise.
- **The embed re-asserts its render scale asynchronously.** Its ResizeObserver
  fires after the canvas backing changes and re-applies the display-matched
  scale, which overrode the probe's explicit `set_render_scale(1.0)` — the first
  row of that sweep reported scale 1.0 while rasterizing at 0.82. Correct embed
  behaviour, wrong harness: the sweep now disconnects the observer and cancels
  the re-apply timer for its duration and hands ownership back afterwards.

> **Environment note (superseded as a caveat, kept as a limitation).** The
> numbers before the foreground run came from a tab that is never composited
> (`visibilityState` `visible`, `hasFocus()` false, zero rAF callbacks in 1.2 s).
> That makes *frame cadence* unmeasurable there and is why the harness drives
> frames by hand — but it did not inflate the throughput numbers: the focused
> run landed inside the same range.

### Where the gap is not

A WebGPU microbenchmark driven from JS (2026-09-30, same machine) measures what
the browser's GPU path charges for the operations a frame contains, independent
of vello — at 1052×592:

| operation | per pass |
|---|---|
| render pass, `loadOp: "clear"`, no draws | 0.014 ms |
| fullscreen triangle, constant colour | 0.058 ms |
| fullscreen draw sampling a texture (what the present blit is) | 0.003 ms |
| `queue.writeBuffer` of 256 KB | 0.057 ms |

A vello frame at that size costs 3.42 ms, so the gap is none of the things those
numbers could explain: not fill rate or memory bandwidth (a full-target colour
write is 1.7% of the frame), not the present blit (0.003 ms), not background
throttling (confirmed in a focused window). The pinned vello records its stages
inside **two** compute passes — `wgpu_engine.rs` contains exactly two
`begin_compute_pass` calls and dispatches the stage list inside them — so a
many-passes × per-pass-overhead story does not survive either. What is left is
the execution of those passes in the browser: Dawn's dispatch/barrier handling,
and the per-frame encoding upload, which alone is bounded at ~0.22 ms per MB.

One microbenchmark in that series is **not** evidence, and is recorded so it is
not re-run as if it were: a chained storage-texture compute pass reported the
same ~2 µs for a full-target `textureStore` as for a one-thread dispatch, which
is physically impossible (2.5 MB of writes cannot take 2 µs). It measured CPU
submission cost, not GPU execution — `onSubmittedWorkDone` resolved as fast as
the CPU could submit. JS-side compute timing is unusable until anchored to an
operation of known cost; the render-pass numbers above are bandwidth-plausible
and are the ones to trust.

The next step therefore needs tooling rather than code: a GPU capture of the
browser (RenderDoc against a `--no-sandbox` Chromium, or Dawn tracing through
`--enable-dawn-features`) to see what those two passes cost and where it goes.

### Still open (web)

- **Canvas backing store** — now sized to `display px × dpr` (capped at the
  scene's resolution) by the embed, which makes the final blit 1:1 and worth
  ~0.14 ms where it applies. The remainder of the measured 0.43 ms canvas-side
  cost stays.
- **Rendering vello straight into the canvas surface** would delete the offscreen
  target and the whole blit pass. The repo's assumption has been that browser
  canvas contexts do not expose `STORAGE_BINDING`, but Chromium **accepts**
  `RENDER_ATTACHMENT | STORAGE_BINDING` in `GPUCanvasContext.configure` (probed
  2026-09-30; `getPreferredCanvasFormat()` is `rgba8unorm` there). Unverified on
  Firefox/Safari, and a swapchain whose format is `Bgra8Unorm` may not be a legal
  vello target at all — this needs a capability probe plus a fallback path, and
  multi-browser testing, before it is worth the ~0.2 ms.
- **No rAF-cadence sampling in automation.** The adaptation logic is only
  exercised by hand in a foreground tab. The automated harness measures
  throughput (ms per tick), not smoothness.
- **`wasm-opt -Oz` still targets size** over speed. Untested as an A/B; the
  build-profile A/B above says the whole CPU slice is worth ~0.2 ms, so this is
  unlikely to be the gap.
- ~~The frame cache never hits on the web path~~ — **no longer true.**
  `restore_frame_cache` gates on `backend_can_run`, which asks whether the scene
  has effect scopes at all rather than whether a backend was handed in
  (`scene_eval/`), so an unfiltered browser scene caches like the desktop one.
- ~~Filter scopes do not scale~~ — **fixed.** See
  [The filter chain follows the raster](#the-filter-chain-follows-the-raster).

### The filter chain follows the raster

`GpuFilterBackend` used to allocate and dispatch at scene resolution whatever the
caller ended up rasterizing, so the page's adaptive quality step bought nothing on
exactly the figures that are expensive: a `Filter` scope with Blur/Bloom/Grade/
Vignette. Measured with a controlled pair — `web/_perf_ab/chain_on.amx` and `web/_perf_ab/chain_off.amx`,
identical art and timing, the only difference being whether the scope carries the
chain — on a software raster, so the ratios are the finding:

| raster | chain off | chain on | the chain alone |
|---|---|---|---|
| 1280x720 | 114.4 ms | 169.3 ms | 54.9 ms |
| 768x432 | 54.5 ms | 117.9 ms | 63.4 ms |
| 448x252 | 30.5 ms | 97.2 ms | 66.7 ms |

The unfiltered scene follows the raster; the chain's share did not shrink at all.

The fix is a `FilterBackend::set_raster_scale(scale)` seam that the web player
sets from the raster it actually got (`raster_dims`, so the integer extent and the
chain cannot disagree by a rounding step). A backend that ignores it is unchanged,
which is why the GUI and export paths still pass `1.0` implicitly. Inside the
backend the dispatch extent, the encode of the scope's sub-scene and the harvest
origins all take the factor, and `PendingComposite::texel_scale` carries it to the
drain so a composite is not shrunk a second time.

A radius is a distance in scene pixels, so shrinking the raster without shrinking
it doubles the blur. That is declared, not assumed: `EffectParamUnit::Pixel` on the
parameter spec, six of the catalog's parameters marked, and
`pixel_unit_parameters_are_exactly_the_known_six` pinning the set while
`normalized_lookalikes_are_not_marked_as_pixels` refuses `Vignette.radius` and
`LensDistortion.amount` — fractions of the frame that only look like distances.
The renderer scales whatever is marked, generically off the spec, so a new pixel
parameter needs `.pixel()` and nothing else.

Fidelity is asserted, not hoped for:
`a_reduced_raster_keeps_the_blur_the_same_size_in_scene_pixels` measures the width
of a blurred edge's alpha ramp in scene pixels at `1.0` and at `0.5` and requires
them to agree within 3 px, and then renders the naive variant (reduced texture,
scene-pixel radius) to prove the test can tell them apart.

**What the CPU guard says about it.** The change is GPU-side plus one
`set_raster_scale` call in the wasm frame path, so the Layer-1 guard only has to
prove it did not *cost* anything. Comparing the criterion estimates taken just
before the engine edit against the same suite after it: 51 `demo_frame` benches,
median **−2.8%** (faster). The new code is `scale_pixel_params`, called once per
effect dispatch inside the GPU backend, and one enum field on `EffectParamSpec`;
neither is reachable from a Layer-1 bench, because none of them constructs a
backend.

The full `compare` run reports four rows over the 5% floor against the 2026-10-02
baseline: `analyzer_diagnostics_configured__small`, `evaluate_10_actors`,
`full_pipeline__reactive_full`, `property_plan_lookup_and_sample`. They are not
this change's, for a checkable reason — the bench files defining them reference no
`FilterBackend`, `RendererCore` or `animatix_render` at all (grepped, not
inferred), and the canary's measured loop is `PropertyPlan::get` plus
`PropertyTrack::sample`, from which neither the scale call nor the new field is
reachable. What did move them is drift accumulated over the 145 commits since that
baseline; I did not bisect it, and the point is that a stale baseline is not
evidence about the last change. Refresh it with `perf-bench.sh save` before using
`compare` as a per-commit verdict. The absolute guardrail is unaffected: CI asks
`--max-plan-ns 10000` and the leaf measures 9.9 ns.

### A frame already on the screen is not a frame to draw

The engine has deduplicated frames for a while, at the wrong level.
`EvalCaches::frame_cache` returns a previously encoded `vello::Scene` for a
repeated `(time_ms, dimensions, …)`, and that is worth roughly nothing: the
benches put `sample` at ~47 µs and `build_frame_env` at ~7.4 µs against a
3.4–4.1 ms web raster. The scene build is the 1%; the raster is the 99%, and it
is the part that repeats.

How much it repeats is measurable from the shell without any engine change —
wrap `_renderScene` and compare the time it passes against the time of the
previous call. On the tour, over 944 rendered ticks, **119 (13%) asked for a
moment that had just been drawn**. That is the loop's `hold` window: a cycle is
`duration + hold`, the embed keeps asking 60 times a second, and for the whole
rest the frame is finished. For a filtered figure at the bottom quality step
(~49 ms a frame) it is about two seconds of GPU work per seven-second loop,
producing pixels the canvas already has.

So: `animatix::timeline::frame_signature`. `FrameSignature` names every input a
presented frame's pixels are a function of, and `FrameDedup` remembers the last
one that reached the screen. A tick whose signature matches does not acquire a
swapchain image, does not encode, does not blit, and does not present.

The claim "same signature, same pixels" is the whole risk, so its two supports
are structural rather than hopeful:

- **`Timeline::content_epoch`**, bumped inside `invalidate_frame_cache` — the
  function whose own doc comment says every public mutable accessor funnels
  through it. Any in-place edit therefore changes the key.
- **A driver-side document generation**, because the epoch counts a document's
  edits, not its identity: a freshly built timeline starts at 0 exactly as its
  predecessor did, and the editor path rebuilds at the same playhead time. The
  web player bumps it on every build and calls `invalidate` wherever content can
  disappear without any input changing — a surface reconfigure, a `debug_fill`.

One hazard surfaced while wiring it, and it was already in the code: the canvas
path called `present()` even when the render had failed, presenting a swapchain
image it never drew into. Alone that is a transient glitch; with the dedup it
would be permanent — the failed tick records nothing, so every identical tick
after it is skipped and the canvas never gets another present. Presenting is now
inside the success branch, which is the invariant the dedup depends on.

Two drivers deliberately do **not** use it:

- **The GUI preview has no repeated frames to skip.** `preview_dirty` is set by
  playback and edit handlers, not by every repaint, and a playing clock always
  moves the quantised time. Wiring it there would be dead code by the repo's own
  rule, so the type stays in the engine and the GUI keeps its dirty discipline.
- **Export cannot skip the work, only move it.** The encoder needs a frame per
  output frame, so a skipped raster would have to feed the *previous* buffer
  instead — and `render_frames_streaming` already look-aheads across threads
  with per-chunk targets, where "same as the previous frame" is not a
  thread-local question. The look-ahead half of this idea is therefore already
  built, in the one place it pays.

`perf-bench.sh compare` is the CPU-side check that none of this costs anything,
and `web/dev/perf-probe.html` now measures the skip directly: it renders one
frame 30 times in a row (`rest_ms`) against its normal per-frame cost
(`page_ms`), so a silently broken dedup shows up as those two numbers converging.

**What the browser showed.** On the software raster (composition is the site's
own; absolute ms are inflated): a filtered figure at scale 1 measured
`page_ms` 314.56 against `rest_ms` **0.37**, and the player's own counter read
19 of 20 repeated ticks deduped — the first draws, the rest do not. The
correctness half matters more than the speed half, because the failure mode of a
dedup is a frozen or blank stage:

- A frame drawn at `t=2.0` and then asked for again produces a **byte-identical**
  canvas capture, and a capture at another time differs — so the skip preserved
  the image rather than clearing it.
- Rebuilding the document (`applySource`) and seeking to the *same* time draws
  rather than deduping, which is the document-generation field earning its keep.
- The held frame is real content, not an empty stage: the readback summary at
  `t=4.0` reports 65 distinct colours over 14 400 samples.

One trap worth recording: none of that could be proven with `--screenshot`. The
headless capture does not include WebGPU canvas contents (already noted in
`roadmap.md`), so two screenshots of different scene times differed only in the
DOM scrubber readout — which reads as a pass and proves nothing. `toDataURL()` on
the live canvas does capture it, and that is what the identity check above uses.

**What the CPU guard says about the dedup.** It should cost nothing on these
benches, because none of them reaches the present path — and measuring that is
worth doing anyway, since the change adds a field to `EvalCaches`, which every
`Timeline` embeds. Run against a snapshot taken from the same tree minutes
before the change: 128 benches, one row over the floor (`evaluate_25_actors`
+29.8%), and that row did not reproduce — 208.5 ns re-run in isolation against a
214.4 ns baseline, i.e. within noise on the correct side. Its neighbours moved in
both directions in the same run (`evaluate_50_actors` −11%, `sample_all_tracks`
−13.5%, the same bench's own `_no_cache` twin −3%), which is what a long suite
running under system load looks like. The lesson is the one the gate exists for:
a single flagged row is a hypothesis, not a finding, and re-running the bench
costs two minutes.

### The adaptive controller's signal (2026-11-04/05)

A regression landed the day the per-embed budget controller was introduced: its
feedback was the *synchronous CPU time of `render_frame()`* — the exact quantity
§"Why the harness drives frames itself" above shows is blind to GPU work
(0.49 ms for a 3.5 ms frame). With `cost ≈ 0.5 ms` the controller computed
`target = 60 fps`, `floorTooSlow = false` on **every** machine, so it never
lowered cadence or raster. Baseline captured on six software-WebGPU embeds with
real rAF: `avgTargetFps 60`, achieved `pageFps ≈ 1.0`, `avgScale` unchanged —
"the page is unusable" while the harness reported green, because synthetic
manual ticks can never expose GPU saturation.

The fix replaces the signal with a **gated missed-vsync ratio** measured from the
rAF timestamp gaps on the committed 60 Hz steps (wall-clock window, so a
catastrophically slow machine that delivers ~1 rAF/s still fills the window), and
drives a page-wide **cadence ladder** `[60,50,40,30,24,20]` — fps before raster.
`_costMs` is demoted to a relative weight; raster is reduced only at the ladder
floor, and a scale trial is judged by the pressure ratio (CPU encode time is
resolution-insensitive, so the old check always declared trials ineffective and
then locked raster reduction out for good).

Deterministic evidence (headless software WebGPU, `web/tools/test/adaptive-probe.mjs`,
4 embeds, `AP_MANUAL=1` with `AP_INJECT=60 AP_INJECT_GAP=40`, i.e. 60 synthetic
~40 ms steps — above the 23.3 ms missed-vsync threshold, below the 200 ms
long-gap reset):

| run | avgTargetFps | avgScale | `longTaskDelta` | `scrollDelta` |
|---|---|---|---|---|
| no injection (control) | 60 | 0.25 | 0 | 0 |
| + injected pressure | **30** (`min 30`) | 0.25 (raster untouched) | 0 | 0 |

So pressure lowers cadence and not resolution, and an exogenous 300 ms stall + a
scroll still produce no notch (`adaptation-probe`'s existing assertions hold).
**Real-rAF fps on real hardware is still unmeasured in this environment** — a
headless tab delivers no rAF callbacks and this display delivers no compositor
frames — so the throughput acceptance (§"Still open (web)": rAF-cadence sampling
in automation) remains a task for the owner's machine. The probe now supports
both modes deliberately: `AP_MANUAL=0` real rAF (headed only), `AP_MANUAL=1` the
deterministic synthetic path used by CI.

### Page raster budget (2026-11-05)

The per-element display cap (1.5× / 2 MP) only bounds one figure. A page with
seven 1080p embeds still asks for their sum. `web/embed/src/player/core.js` now
enforces a page-wide budget over the **playing and visible** set:

```
totalDesired = Σ sceneW·sceneH·displayScale²
pagePixelScale = totalDesired > 4,000,000 × 1.05
               ? max(0.25, sqrt(4,000,000 / totalDesired))
               : 1
effectiveScale = min(pressureScale, pagePixelScale)
```

The override is `window.__amxPageRasterPixels` (read at allocation time).
`_effectiveScale()` is a `min`, not a product: the pressure ladder and the area
budget must not compound. When pressure does bind, the ladder strides extra
rungs for large embeds (≥1.5 MP: +2, ≥0.6 MP: +1) so a 2 MP figure does not burn
a whole 500 ms window on a 0.85 step.

Measured on the transformer page with all seven 1109×624 CSS figures visible at
DPR 1.5 (`web/tools/test/web-page-perf.mjs`, real RTX 4060, headed Vulkan): the
display-matched raster would be 7 × 1.56 MP = 10.9 MP; the page budget set every
`render_scale` to 0.7874 (7 × 571,428 = **4.00 MP**). Frame pacing at a 165 Hz
display: p50 6.1 ms, p95 12.2 ms, max 18.2 ms, zero frames >33 ms; fps 131.5
(above the 60 fps animation target — rAF is refresh-bound, not a GPU-cost
number). The tour page's 11 visible figures total 3.97 MP and stay at their
display-matched 0.626 scale, confirming the budget does not touch a page that
already fits.

Deterministic probe coverage: `web/tools/test/adaptive-probe.mjs` takes
`AP_PAGE_PIXELS`; at 640×360 / six players the 1 MP budget yields
`avgScale 0.425`, `pageRasterPixels 1.0 MP`; at 700×394 a 1.5 MP budget yields
`avgScale 0.521`, `pageRasterPixels 1.5 MP`; a 50 k budget correctly fails at
the 0.25 engine floor (`86,400 > 55,000`, exit 1).

`web/tools/test/web-page-perf.mjs` measures headed real-GPU page pacing
(`WPP_PAGE`, `WPP_SECONDS`, `WPP_ALL_VISIBLE`, `WPP_SOFTWARE`). Build the SDK
with `web/tools/build/ensure-web-pkg.sh` first. The report verifies the current
SDK manifest and records its build ID, the adapters that created devices, the
per-player startup milestones and raster state, and the page's rAF interval
distribution in `target/perf/web-baseline.json` and `target/perf/pages/`.
Startup timestamps are relative to navigation and distinguish load admission,
document preparation, first draw submission, and completion of the submitted
GPU work. The completion timestamp measures queue completion. All-visible
mode fits the viewport after layout and verifies the visible player count. Use
`web/dev/perf-probe.html` to measure frame cost. `WPP_SOFTWARE=1` is suitable for
checking the harness on hosts without a hardware GPU.

### GPU frame cost is fixed per embed, not area-bound (P1 gate, 2026-11-05)

`web/dev/perf-probe.html` (`debug_bench_frames` + one `debug_gpu_drain`) on a
real RTX 4060 / headed Chromium Vulkan measured `gpu_ms = per_embed_ms − cpu_ms`
across a 16–27× raster-area range:

| scene | raster range | fixed `a` | area `b` | R² | max/min `gpu_ms` |
|---|---|---:|---:|---:|---:|
| attention (1 player) | 57.6 k – 1.56 MP | 0.75 ms | 0.018 ms/MP | 0.32 | 1.06 |
| plain-fill `scene_rect` (1 player) | 14.4 k – 389 k px | 1.34 ms | 0.23 ms/MP | 0.11 | 1.06 |

The largest-vs-smallest raster changes `gpu_ms` by less than 0.1 ms; the fitted
fixed term accounts for essentially all of it (performance.now is quantized at
0.1 ms). **Dirty-rect/static-layer caching is therefore ruled out**: shrinking
the raster cannot recover a per-frame/per-dispatch/Dawn-side cost. The remaining
lever is reducing the number of per-embed frames/submissions/presents (cadence,
shared device/queue across embeds), not pixel area. The page pixel budget still
matters for memory, bandwidth and weak GPUs, but on a fast GPU it will not move
frame time. Raw samples and fits: `target/perf/gpu-scaling.json`.

---

## 4. How CPU regressions are screened

`tools/quality/perf-bench.sh compare` first screens each paired Criterion estimate
using the `mean.confidence_interval` bounds already recorded in both JSON files.
For baseline interval `[bₗ,bᵤ]` and current interval `[cₗ,cᵤ]`, it reports the
conservative ratio interval `[cₗ/bᵤ − 1, cᵤ/bₗ − 1]` and delta interval
`[cₗ − bᵤ, cᵤ − bₗ]`. This is an interval screen from two within-run Criterion
estimates, **not a global confidence interval**: it does not model process-to-
process or session-level variation. Overlap at a decision boundary is
`INCONCLUSIVE` (exit 2), never a green result. Missing, non-finite, zero, or
malformed estimates fail closed. Raw Criterion JSON and the saved baseline are
left untouched.

The default `--thresh 5` is a **relative signal boundary**, not a pass/fail
materiality threshold. A directly user-facing row blocks only when its entire
ratio interval is above that boundary **and** its conservative absolute delta
clears the row's provisional impact budget. A row is non-material when its
ratio upper bound is at or below the signal boundary, or its maximum plausible
impact is below the budget; if neither conclusion is supported, it is
inconclusive. Isolated leaves without a documented invocation scale report
statistical changes as informational and cannot block on their own. A new or
unclassified row fails rather than disappearing from coverage, and every saved
baseline ID must have a current result. Partial coverage cannot pass.

The explicit policy in `tools/quality/perf-policy.json` uses these provisional
budgets:

| Workload role | Impact budget | Derivation |
| --- | ---: | --- |
| One frame | 167 µs | 1% of the existing 16.7 ms frame target |
| One edit/build action | 100 µs | 1% of the existing 10 ms small-scene rebuild target |
| 100-frame batch | 167 µs per frame | Named 100-frame fixture divided by its explicit frame count |
| Isolated leaf | informational | No guessed invocation multiplier; review an aggregate path instead |

These are engineering budget shares, not perceptual facts or new elapsed-time
SLOs for every fixture. They are intentionally configurable in the JSON policy
and should be recalibrated when end-to-end measurements provide better evidence.
The separately named `property_plan_lookup_and_sample` 10 µs check remains an
emergency health sentinel only; it does not turn ordinary leaf drift into a
blocking regression.

`tools/quality/perf-bench.sh evaluate [quick|full]` applies the policy to an existing
`PERF_LOG_DIR` without measuring or changing its raw estimates. It writes a
separate `*.policy-report.txt`. `tools/quality/test-perf-policy.py` covers the
deterministic classifier boundaries. Exact row-set matching and the load
preflight remain independent integrity checks; the former 90% coverage option
is retired. The `demo_frame__*` Criterion rows in the opt-in
`full` tier use the per-frame impact role; other GPU/export results remain in
their separate result ledger.

### Why interval and impact both matter

A relative-only rule can elevate tiny but user-invisible changes; an absolute-
only rule can ignore a clear slowdown in an important path. The combined policy
requires both evidence that the regression exceeds the configured relative
signal boundary and an absolute cost large enough to matter at the workload
boundary. It never infers repeated call counts from a benchmark name. For
example, a 57 ns change to one analyzer diagnostics query remains visible as an
informational micro signal; only a measured user-action or aggregate path can
establish whether repeated work makes it consequential.

Criterion's per-run intervals also cannot establish that two sessions share the
same process-level state. If they overlap the decision boundary, the result
stays inconclusive and should be repeated in a clean window or compared with an
adjacent A/B control. Do not refresh the baseline merely to turn an inconclusive
or failing comparison green.

**Known limitation (observed 2026-08-31):** sub-100ns leaf benches
(`timeline_evaluate_*`) can drift **+5–8% between benchmark sessions** on the
same machine while staying internally consistent within a session (all three
`timeline_evaluate_*` moved from ~90.5 ns to ~97 ns together — CPU frequency /
code-layout shift, not a code change). This is historical evidence for making
isolated leaf rows informational under the current policy. For a user-facing
path that is inconclusive, repeat an adjacent A/B with an untouched control;
do not interpret a fresh isolated leaf run against a different-session baseline
as proof.

**Superseded tiny-leaf rule (2026-09-14):** the old `PERF_TINY_NS` exception
used an absolute 1 ns delta for sub-10 ns baselines. The workload policy above
replaces that special case: isolated leaves are informational unless an
explicit emergency sentinel applies. This avoids treating a large percentage
on a tiny primitive as user impact without inventing how often it runs.

**Known limitation (observed 2026-09-01):** that drift is not confined to
sub-100ns leaves — on 45–55 µs benches a whole session can shift **2–3.5%**,
the same order as a worthwhile optimization. Two techniques made A/Bs
trustworthy. (1) Run the comparison **adjacently** (`git stash` → bench →
`git stash pop` → bench) instead of against a baseline saved earlier in the day.
(2) Include an **untouched stage in the same process** as a control and
normalize against it: `stage/build_frame_env` and `stage/rebuild` are ideal
because no frame-evaluation candidate touches them, so their delta *is* the
session drift. Applying both, per-node allocation cleanups in `sample` measured
−1.2% (i.e. noise) even though they strictly remove work — they were kept, but
not claimed as a win. Separately, `many_actors_evaluate` and
`many_actors_cache_hit` (both `scene_costs.rs`) exercise what should be
identical frame-cache-hit work, yet moved ±9–17% in *opposite* directions
across identical A/Bs; do not read a regression off either one in isolation
until PF-3/PF-6 makes the harness robust.
>
> **Update (2026-09-04, resolved):** the contradiction was
> **leak-driven memory pressure**, not bench instability — see the Round-2
> note in §3.5. `restore_frame_cache`'s unbounded `bounds_key_pool` grew on
> every cache hit, and the swap thrash it caused explains the ±9–17%
> inversions. With the pool capped, the pair measured 1.39/1.40 µs on
> back-to-back runs and `timeline_evaluate_1s/2s` collapsed −43% in the full
> gate. Read those benches normally again; re-baseline before gate use.

**Known limitation (observed 2026-09-03, `stage_breakdown`):** the drift is
**process-state / order-dependent**, and two common mitigations were tested and
rejected: (a) CPU pinning via `taskset -c 0` did **not** change the mean (pinned
spread was actually worse than unpinned); (b) raising Criterion's
`--warm-up-time` to 8 s did **not** close the gap (full-suite `stage/sample`
stayed ~35 µs vs the ~30.4 µs filtered value at any warm-up). The same code
measures differently because of allocator/code-layout/CPU state left behind by
the *preceding* benches running in the same process — `eval_total` runs ~24 s of
sustained `evaluate` before `stage/sample`. Within-run variance is genuinely tiny
(`stage/sample` std ≈ 0.7%), so more samples / longer measurement does not help.
The only reliable handling remains the **control-normalization** and
**adjacent-A/B** techniques above (measure an untouched control like
`build_frame_env` in the same run and diff it away), plus re-saving the baseline
after each verified optimization. Do not attempt to "fix" this with pinning,
longer warm-ups, or an auto-re-run-in-isolation gate recheck: the last is biased
because an isolated re-run is compared against a full-suite baseline and will
dismiss genuine regressions.

### 4.1 Manual baseline workflow (local; not a PR gate)

`tools/quality/perf-bench.sh compare` is **manual evidence**, not a required check. It
is absent from `tools/ci/ci.sh`'s gate table, PR CI does not run it, and a red
`compare` does not block a merge — adding it as a gate is deliberately deferred
(roadmap PF-2) because the false-positive rate on a loaded host is an environment
problem, not a threshold problem. The rule in `AGENTS.md` is narrower: a change
to the per-frame render, scene-evaluation, or export loop attaches the compare
log to its commit message; everything else does not need one. A load-driven
failure is therefore a statement about the machine, not about the change.

**Prepare the machine.** A baseline is only comparable on the same machine, in
the same power state, at comparable load:

- Wait for an idle window: no `cargo build`/`test`, no parallel agent benches, no
  editor indexing. Before every suite the script reads `/proc/loadavg` and exits
  **2** when the 1-minute load exceeds `PERF_MAX_LOAD_RATIO` × CPUs (default
  `0.5`). `PERF_ALLOW_LOAD=1` measures anyway after printing the observed load;
  the override is recorded in the baseline metadata. Do not raise
  `PERF_MAX_LOAD_RATIO` to make a red run pass.
- Keep the CPU governor fixed for both runs (`cpupower frequency-set -g
  performance` where available, or the desktop's performance mode). A governor
  change between `save` and `compare` reads as a large regression or win.
- Optionally pin the benchmark to a fixed CPU set with
  `PERF_TASKSET_CPUS=0-3`; the script wraps `cargo bench` in `taskset -c`. This
  is a per-machine setting, not a hard-coded default. Pinning can isolate a busy
  host but does not make it quiet: §4's 2026-09-03 note measured *worse* spread
  when pinned, so treat it as one more control, not a fix.

**Save, then compare (same shell, same machine).**

```bash
# Record this machine's known-good baseline (one per tier; ~4-6 min warm).
PERF_BASELINE_DIR=/path/to/animatix-perf \
  nix develop --command bash tools/quality/perf-bench.sh save quick

# Later, after the change, in an idle window:
PERF_BASELINE_DIR=/path/to/animatix-perf \
  nix develop --command bash tools/quality/perf-bench.sh compare quick
```

`quick` is the default; `full` adds the GPU demo target for release-scale
checks. Baselines belong in `target/` (the default) or a scratch directory such
as `/tmp/animatix-perf` — never in git; do not commit a `target/` or `/tmp`
baseline.

Each `save` writes `<tier>/META.json` with the git commit, whether the tree was
dirty, `rustc --version`, CPU count, timestamp, the 1-minute load observed at
start, and the `PERF_TASKSET_CPUS`/`PERF_ALLOW_LOAD` settings. `compare` prints
that block before measuring so a stale or differently-configured baseline is
visible, but the verdict uses only the `estimates.json` pairs; metadata is
context and can never make a run pass or fail.

**Reading the result.** Exit codes: `0` pass, `1` regression(s) flagged, `2`
usage/preflight/environment, `3` no baseline. A `2` is never a regression: fix
the environment and rerun. For a `1`:

- Check the printed metadata first. A baseline from another commit, CPU count,
  governor or pin is not evidence about this change; re-save before reading it.
  A dirty-tree baseline is usable but should be labelled as such in the log.
- If everything moved together — including untouched controls such as
  `stage/build_frame_env` — the session drifted; apply the control-normalization
  or adjacent-A/B protocol from §4 (2026-09-01 and 2026-09-03 notes).
- A suite-wide `compare` is a screen, not a verdict. If it flags more benches
  than the change can plausibly touch (a loaded host can flag a large fraction
  of the quick tier with no code change), do **not** re-save until it looks
  green. Record the failure count and the environment in the PR/commit
  evidence, then A/B the single bench the change touches:

  ```bash
  # same command before and after (git stash between), on an idle machine
  nix develop --command cargo bench -p animatix --bench frame -- 'eval_total'
  ```

  The adjacent single-bench A/B is the actionable evidence; the suite-wide
  verdict is only a screen for finding candidates.

**Measured check (2026-10-29, 24 CPUs, load 1.65 at save / 1.84 at compare).**
A `save quick` → `compare quick` pair on this machine put **0 of 72** benches
over the harness bound: max absolute drift **+8.73%**
(`full_pipeline/components_full`, whose combined-noise limit was 65%; the other
build-path bench, `full_pipeline/modules_full`, was +8.62% against a 71% limit),
max negative −7.20% (`sample_all_tracks`). Criterion's own change test still
labelled 12 benches "regressed" (nine under +6%, plus `components_full`,
`modules_full` and `env_50` at +8.6–8.7%) — the combined-σ rule is what turns
those p-values into a usable verdict. One run is not proof of stability: keep
the preflight, and if a future suite-wide run flags more than a handful, treat
it as the environment signal above rather than re-saving until it looks green.

### Compiler/IR optimization pass (2026-11-01)

The modifier/expression "compiler" is a typed tree IR, not a bytecode or native
code generator; the wins below come from removing interpreter overhead and
duplicated work rather than instruction scheduling.

Implemented in this pass:

- `compile_expr` now caches compiled trees per `(expr_hash, AST pointer)` and
  hashes operators structurally (no `format!("{:?}")` allocation); the cache
  key covers `Construct` fields and `Match` patterns, closing a latent
  collision bug.
- The IR VM consumes operands instead of cloning them; call arguments and
  `MakeVec` use stack-backed `SmallVec`/fixed arrays, and `LetChain` scopes are
  inline small vectors.
- An IR optimizer folds constants, eliminates dead `Select`/`If` branches,
  propagates let-bound constants and prunes dead bindings. Compound `match`
  scrutinees are bound once (CSE) instead of cloned per arm.
- Numeric and `Vec2` `always`/`drive` assignments compile to a typed fast
  modifier program evaluated through `FastScalarExpr` slot arrays, with a
  generic fallback for non-numeric slots.
- Plot fast expressions are cached per immutable body, invariant slots are
  folded once per frame, and `a * b + c` becomes `MulAdd`; implicit fields,
  vector fields and heatmaps use unboxed scalar evaluators instead of cloning
  the environment per grid point.

Measured with `tools/quality/perf-bench.sh compare quick --thresh 5` against the
`ab3a526e` baseline (72/72 benches, 0 real regressions; medians):

| Bench | Before | After | Change |
|---|---:|---:|---:|
| `reactive_playback_100frames` | 675.8 µs | 584.2 µs | −13.55% |
| `stage/modifier_exec` | 740.7 ns | 386.7 ns | −47.79% |
| `full_200` | 12.36 µs | 11.37 µs | −7.98% |
| `build_reactive_timeline` | 221.2 µs | 210.7 µs | −4.72% |
| `stage/eval_total` | 14.24 µs | 13.32 µs | −6.45% |
| `timeline_evaluate_1s` | 116.7 ns | 94.5 ns | −18.99% |
| `static_evaluate_100frames` | 54.83 µs | 50.84 µs | −7.27% |

The general frame environment remains a name-keyed `HashMap`; the slot-table
idea is implemented for the hot numeric/plot paths (`FastScalarExpr::Slot` and
`FastModifierProgram`) and remains future work only for arbitrary dynamic
`Value` lookups (see `docs/roadmap.md` §4).

Flat bytecode/register IR is deliberately **not** implemented now. Its trigger
was a remaining modifier-dispatch cost; after this pass `stage/modifier_exec`
is ~0.39 µs per frame (down 47.8%) and the numeric assignments that dominate
expression-heavy scenes already run through fixed `FastScalarExpr` slot
programs. A flat IR would add a second instruction representation and runtime
without a measured bottleneck to remove. Revisit if a real scene shows
`stage/modifier_exec` above 2 µs again after the general slot-table work.

**2026-12 optimization waves (`9b65be31` -> `6bd74e35` -> `c83a844c`)**: see
[the 2026-12 performance optimization note](history/2026-12-perf-optimization.md)
for both Wave 1–4 (`9b65be31` -> `6bd74e35`) and the second Phase A–D / Wave 1–3
pass (`6bd74e35` -> `c83a844c`: retained GPU prefix guard, layered static
`BuiltinSymbols` & lazy `ModuleGraph` symbols, comment/whitespace `Analyzer::update`
fast path, ECS stop-bleed & pooled `FrameCacheEntry` bounds, `FrameOverrides` /
sparse `EnvInjectionPlan`, geometry/paint split with direct `FillRect`/`StrokeRect`
& static run coalescing, and compact `PropertyTrack`/`ShapeTracks`/`Timeline`
storage). Latest verification at `c83a844c` (`117/117` `compare quick` PASS vs
`6bd74e35`): `evaluate_200_actors_no_cache` `39.61 -> 3.29 µs` (`−91.7%`),
`static_200_actors` `32.07 -> 6.07 µs` (`−81.1%`), `reactive_playback_100frames`
`1.14 ms -> 710.2 µs` (`−37.9%`), `stage/build_frame_env` `1,844.8 -> 938.9 ns`
(`−49.1%`), `storage/build_only/1000` `50.85 -> 25.29 ms` (`−50.3%`),
`storage/clone/1000` `5.78 -> 2.00 ms` (`−65.3%`), `alloc_driver` steady-state
cached cycle `4,420.8 -> 0.0 B/frame`, `ecs_alloc_driver` `4.02 -> 2.49 MB` build
live (`1.53 -> 0.57 MB` clone live), plus RTX 4060 `--bench gpu`
`736.7 µs – 2.65 ms` and locked `59.96 fps` (60 Hz display) Chromium WebGPU on
`nvidia/lovelace` (1 and 4 visible players). A third wave (`c83a844c -> 27d521fd`)
further slimmed `animatix_web_bg` from `8,986,631 B` to `8,146,405 B` (`853.6 KB`
raw headroom / `293.3 KB` gzip headroom, all CI gates green), optimized syntax/build
`modules_full` pipelines, and enabled depth-balanced blended `RetainedPrefix`
caching; merged idle-host Criterion/GPU re-baselining at `27d521fd` was deferred
due to concurrent host background load.

---

## 5. Optimization plan (first targets, evidence-backed)

Ordered by expected authoring-impact ÷ effort. Each item lists the **metric**
it moves and the **gate** that protects it.

### P1 — Frame-evaluation hot path (biggest authoring win)
- **Target:** `frame.*`, `scrub.*` — get steady-state eval well under the 16.7 ms
  frame budget at 1080p for typical scenes; get first-frame eval (no-cache) into
  single-digit ms.
- **Suspects:** per-frame `Vec`/`SceneItem` clones, allocation churn in the
  scene-encode path (currently interleaved with sampling in
  `Timeline::evaluate_node`), layout re-computation, and
  `property_plan_lookup_and_sample`. (2026-08-31 refresh: the earlier suspect
  "cache-hit restore clones the whole `SceneProgram`" is resolved — PF-4 made
  `restore_frame_cache` return a thin program that deep-copies only the scene;
  remaining cost there is the no-cache miss path, ~33 µs.) Use the
  `perf-tracing` stages (`crate::perf::stage`) plus `perf record` on a
  `[profile.bench]` (debug symbols) build to rank these with evidence.
- **Gate:** `frame.*`, `scrub.*` baselines in CI.

### P2 — Rebuild latency (keystroke-to-preview)
- **Target:** `rebuild.*`, `full_pipeline.*` — target sub-10 ms for small scenes,
  bounded for large/generated scenes.
- **Done so far:** process-wide font DB sharing (PF-5, commit `5b12b015`);
  process-wide memoization of `Text`/`Code`/`Math` compilation keyed on all inputs
  (font-environment epoch guards staleness); O(1) environment-stamp key for the
  build-time expression cache; and referenced-root filtering of build-env
  injection (`build::referenced_roots` pre-scans the expanded AST, injecting
  only actor labels that appear in expressions — over-injection safe,
  under-injection fails loudly). Cumulative `text_rebuild/mixed_48_warm`:
  49.6 ms → 0.41 ms; `components_full` −58%; lib test suite 58 s → 9 s.
- **Remaining suspects:** `expand_components` recursion on generated scenes;
  per-rebuild glyph `Vec` clones for text actors (store `Arc<[TextPath]>` in
  tracks); cold-build text/Math compilation cost (measured at the time against
  the now-retired Typst path).
- **Gate:** already partially gated; extend the `extension-bench.sh` pattern to
  the whole `rebuild.*` group.

### P3 — Allocation / memory profile
- **Target:** peak RSS + allocation count on P1/P2 scenarios; find per-frame
  `Vec` clones (cache-hit restore, `SceneItem` collection, hit regions).
- **Approach:** add `perf` memory capture, profile with DHAT/tracy on the
  scenario suite, eliminate steady-state allocation in the hot path.
- **Status (2026-09-04, five rounds done; 2026-09-05 round 6):**
  `alloc_driver` + dhat capture
  is the memory instrument (see the driver note in §3.5). Ledger: round 1
  frame-env reserve (−81% churn bytes) + the unbounded `bounds_key_pool`
  leak fix (21 GB → 60 MB on `scene_costs`); round 2 vector-path Arc memo +
  shared empty layout maps; round 3 pooled frame env; round 4 shared shape
  bezpaths — cumulative **−66% blocks / −96% bytes**, `stage/sample`
  −48% (34.7 → 18.0 µs). Round 5 (`precise_bounds` Arc sharing) was
  measured and REVERTED — see the §3.5 Round-5 note; allocation savings do
  not pay for per-node Arc indirection in the render path. Round 6
  (2026-09-05) implemented Round 5's prescribed slot-id design: the string
  map and the key pool are gone entirely (`BoundsTable` + `Cell<u32>`
  slots, flat pair stash/restore) — **204.2 → 168.2 blocks (−17.6%),
  18,233 → 15,832 B/frame (−13.2%), perf_driver +5.1%**. Round 7 (same
  day) removed the top allocation residue: one shared key buffer across
  the frame-env injection chain — **168.2 → 100.2 blocks (−40%),
  15,832 → 14,580 B/frame, perf_driver +4.4%**. Round 8 (same day)
  memoized shape commands per track with a take/recycle protocol —
  **100.2 → 32.2 blocks (−68%), 14,580 → 9,948 B/frame**; cumulative vs
  pre-PF-6 **−94.6% blocks / −98.0% bytes**. Round 9 (same day) profiled
  the export path for the first time (`export_alloc_driver`, real `.amx`
  projects) and recycled the CPU readback buffer — **3.97 MB → 282 KB per
  frame, peak 5.9 → 2.3 MB** on `dashboard_story`. Round 10 (same day)
  took the export lens to the text-heavy scene the round-9 ranking
  pointed at — and found the churn was NOT text: `fft_explain`'s 533 KB
 /frame was the plot-closure evaluation chain (`Value::clone` 223
  blocks — `merge_missing_into` deep-cloned a captured FFT sample array
  via `env.get` just to test presence, per sample point; sampler caches
  growing un-resized). Fixes: the presence test borrows (`get_ref`);
  `Value::List` is `Arc<[Value]>` so every list clone in the
  inject/eval/remove cycle is a refcount bump (same pattern as the
  `VelloPath.path` memo); sampler caches pre-sized (256). Measured:
  **fft_explain 533.6 → 425.0 KB/frame (−20%), blocks 2059 → 1502
  (−27%)**; `dashboard_story` flat (no lists). Cost: build benches carry
  a small real overhead from the extra `Arc` allocation per list
  construction — `simple_build_only` +2.8…3% isolated (adjacent A/B,
  3× reproduced), accepted per the round-4 precedent (build is
  keystroke-latency, ~230 µs against a 16.7 ms budget); the heavier
  build benches drifted +5…8% in gates both before and after the
  change. Residual export-path ranking: wgpu-internal bookkeeping
  (176 KB/frame, not ours) and text recompiles for genuinely animated
  content.
- **Gate:** `frame.*` (allocation count is a strong proxy for eval time).

### P4 — GPU / export throughput
- **Target:** raster ms and video/GIF encode FPS on showcase scenes.
- **Approach:** Layer-3 `perf` binary inside `nix develop`; sanity-check the
  renderer paths (`OffscreenRenderer`, `fullscreen_blit`, filter backend)
  surfaced during export; revisit `PerformanceMetrics::set_gpu_memory`.
- **Status (2026-09-05, baseline landed):** `export_perf_driver.rs` is the
  Layer-3 binary — real `.amx` through `OffscreenRenderer`, PF-8 stage
  tracer drained per frame, frame wall-time percentiles + stage means.
  Baseline at 1280×720 (numbers swing ±40% run-to-run on this machine —
  software rasterizer + CPU frequency states; read trends, not absolutes):
  `dashboard_story` 234–413 fps, `motion_poster` ~295 fps, `fft_explain`
  ~143 fps. Split: the **readback wait is the largest single component
  (~2–3.8 ms/frame, 50–60%)** — `readback_output` blocks on
  `device.poll(Wait)` for the whole queued GPU work; `rasterize` (vello
  submit) 0.26–1.4 ms; `sample` 0.3 ms (dashboard) to 2.8 ms (fft_explain,
  plot closures). The evaluate-lens rounds (PF-6 6–10) already shrank the
  CPU side; the next PF-7 lever is **readback pipelining** — submit frame
  N+1 before polling frame N (index-scoped `device.poll` + two parked
  buffers) so CPU and GPU overlap — worth it for ≥1080p exports and large
  scenes; at 720p/30 fps the current 5–6× headroom is sufficient.
- **Gate:** GPU CI runner (future) or on-demand `perf-report` only.

### P5 — Editor intelligence (analyzer)

- **Target:** `analyzer_update.*` and `analyzer_diagnostics.*`. Both sit on the
  authoring latency path: the GUI re-runs `Analyzer::update` on every text
  change and `Analyzer::diagnostics` every frame.
- **Baseline (2026-09-23, this machine, real files):** `update` 123 µs (449 B
  `00_hello`) / 1.07 ms (`taylor-sin/entry.amx`) / 1.59 ms (`dashboard_story`,
  253 lines); `diagnostics` 12 µs / 789 µs / 321 µs. Stage split of a
  `dashboard_story` update: **parse 803 µs (50%)**, semantic diagnostics
  296 µs, symbol table 104 µs, tokenize 59 µs, typecheck 11 µs.
- **Landed (commit `09cdd1dd`):**
  1. **Memoized `diagnostics`/`diagnostics_with_config`.** Every input is fixed
     once `update()` returns, so the result is cached by lint-config
     fingerprint and invalidated in `rebuild_symbols` (the single choke point
     all five state-changing entry points route through). Measured by the
     guard: **−99.7% to −100%** (321 µs → 928 ns large, 789 µs → 24 ns
     dogfood). This is the per-frame path, so the win is per-frame.
  2. **One lexer pass per parse.** `parse_impl` already tokenized the source and
     threw the tokens away; the analyzer then tokenized again. New
     `parse_source_complete` hands the token stream back, so the analyzer reuses
     it. **−2.7% to −5.1%** on `update` (tokenize was only 4% of the stage
     split, but this removes the duplicate work outright).
- **Remaining suspects:** parse is now the clear majority of structural
  edits in `update`. Cutting it further means **incremental parsing**
  (re-parse only the changed region) — a structural change to the chumsky
  grammar's entry points, not a local optimization. Comment/whitespace-only
  edits (outside `///` narration and `// lint-disable` directives) now skip
  re-parsing and `rebuild_symbols` in `Analyzer::update` (`e7506039`); note
  that `editor_intelligence.rs`'s `edited()` helper appends a trailing comment,
  so full structural edit timings are measured by `full_pipeline/*` instead.
- **Gate:** covered by `tools/quality/perf-bench.sh` (both crates) once a baseline is
  saved.

---

## 6. Deliverables / file map

| Item | Location | Status |
|---|---|---|
| This design doc | `docs/performance_evaluation.md` | **added** |
| Bench harness + baseline/regression script | `tools/quality/perf-bench.sh` | **added** |
| CI perf-report job (runs suite, uploads Criterion report + baseline artifacts) | `.github/workflows/ci.yml` | **paused** — CI integration deliberately deferred; prove the harness in local optimization rounds first, then re-enable (PF-2) |
| Result merge/report | `tools/quality/perf-report.sh` | **added (PF-3 foundation)**; emits `target/perf/latest.json` |
| Persistent cross-run baselines + hard relative gate | `PERF_BASELINE_DIR` + `perf-bench compare` | **added (PF-3 foundation)**; CI artifact upload/download remains PF-2 |
| Shared stage tracing | `crates/animatix/src/perf.rs` + `ScopedStage` | **added** (PF-8, 2026-08-31; `perf-tracing` default-on feature) |
| Scenario suite benches | `crates/animatix/benches/` | **partial** — Criterion suites and the opt-in GPU demo target exist; a separate frozen multi-scenario suite is not complete |
| Steady-state time driver | `crates/animatix/examples/perf_driver.rs` | **added** (2026-09-03; §3.5 note) |
| Steady-state allocation driver (dhat) | `crates/animatix/examples/alloc_driver.rs` + `crates/animatix/examples/common/scenario_60actors.rs` | **added** (PF-6, 2026-09-04; §3.5 note) |
| Export-path allocation driver (dhat, real `.amx`) | `crates/animatix/examples/export_alloc_driver.rs` | **added** (PF-6 round 9, 2026-09-05; §3.5 note) |
| Export-path throughput driver (PF-7, stage breakdown) | `crates/animatix/examples/export_perf_driver.rs` | **added** (PF-7 baseline, 2026-09-05; §5 P4) |
| GPU/export + memory capture | `animatix-cli perf` (or bench under `nix develop`) | **partial** — export throughput/allocation drivers exist; CLI perf command and GPU memory capture remain open (PF-7) |
| GUI JSONL perf sink | `animatix-gui` `--perf-log` | **added** (PF-9, 2026-08-31; `crates/animatix-gui/src/app/perf_log.rs`) |
| Web frame driver + CPU timer | `AmxPlayer::debug_bench_frames` / `debug_bench_warmup` | **added** (Layer W, 2026-09-30) |
| Web GPU sync point | `debug_gpu_drain()` | **added** (Layer W, 2026-09-30) |
| Web raster-scale knob | `AmxPlayer::set_render_scale` / `render_scale` | **added** (Layer W, 2026-09-30) |
| Web scenario/probe page | `web/dev/perf-probe.html` | **added** (Layer W, 2026-09-30) |
| Roadmap backlog | `docs/roadmap.md` | **added** (PF-1…PF-9; web items under "Web playback") |

---

## 7. Cost of instrumentation (must-read before adding tracing)

The always-on stage tracer in `3.5` should be measurement-only and cheap, but do
not let it perturb the very numbers it reports:

- Use a **thread-local ring** of `(name, Instant)`; no allocation in the hot
  `Drop` path (reuse a fixed-size buffer) unless drained.
- Keep `Duration` captures behind `#[inline]` push/pop; a `tracing::debug!` per
  frame is acceptable, a per-actor `tracing::event` is not.
- Make it **compile-time switchable** (a `perf-tracing` default-on feature) so a
  non-optimized instrumentation build can be excluded from optimized benches if
  it ever shows up in the numbers. Benchmark the benchmarks: compare
  `evaluate` with and without the tracer on one scene in `cost_breakdown` before
  trusting timings.
- **Profiling profiles (added 2026-08-31):** the workspace root `Cargo.toml`
  now sets `[profile.bench] debug = true` (so `perf record`/flamegraph resolve
  frames on bench binaries without changing optimization) and defines
  `[profile.profiling]` (inherits `release`, `debug = true`) for profiling the
  GUI/CLI via `cargo build --profile profiling`.
- **Measured tracer cost (2026-08-31, `cost_breakdown`):** the enabled tracer
  adds ~35 ns absolute on `frame_env_only` (~240 → ~276 ns, the finest seam)
  and is invisible within noise on `full_evaluate` (~940–1000 ns). Per frame
  this is one push/pop per stage — negligible against the 16.7 ms budget.
  Baselines are saved with the tracer on, so gate comparisons remain
  like-for-like.

---

## 8. Workflow for a performance task

1. Read this doc and `docs/architecture.md` (§3 runtime, §renderer).
2. Ensure a baseline exists: `bash tools/quality/perf-bench.sh save`.
3. Make the change. Re-run `bash tools/quality/perf-bench.sh compare` — it fails on
   regressions and prints the delta table.
4. If GPU/export affected, run the Layer-3 perf binary in `nix develop`.
5. Update `docs/roadmap.md`; stage the intended changes and use `git commit`.
   A message such as `perf(renderer): reduce frame allocations` is recommended,
   not required. Record measurements rather than relying on a commit prefix.

### Controlled offscreen blur area

The manual [offscreen blur area v1 driver](../crates/animatix-render/examples/offscreen_blur_area/README.md)
separates host evaluate/encode/submit, completion/map/CPU-copy and completed-frame
wall times at queue depth one. It records actual adapter identity, rejects software
adapters by default, checks output correctness and has no CI performance threshold.
