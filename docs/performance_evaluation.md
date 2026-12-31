# Animatix Performance Evaluation Framework

Canonical reference for how Animatix measures, screens, and tracks performance
across CPU evaluation, native GPU/export, editor intelligence, and Web playback.

> **Current status:** CPU policy unit tests, CPU build/eval budgets
> (`tools/quality/cpu-budget.json` via `cargo xtask cpu-budget`), and the
> deterministic GPU budget gate (`tools/quality/gpu-budget.json` via
> `cargo xtask gpu-budget`) run in CI, while `property_plan_lookup_and_sample`
> is enforced as a `sentinel` rule in `tools/quality/perf-policy.json` during
> `perf-bench.sh` runs. `tools/quality/perf-bench.sh compare` requires an explicit
> saved baseline and remains **manual evidence, not a PR gate**. See §4.1 for the local
> workflow. Historical per-round optimization logs live in git history.

## 1. Surfaces

1. **Interactive authoring (GUI)** — rebuild latency (parse → typecheck → expand → `Timeline::build`) + frame evaluation + GPU render.
2. **Real-time preview / scrubbing** — per-frame CPU evaluation into `Scene`, then GPU rasterization.
3. **Export** — offline multi-frame throughput (PNG/WebP/video/GIF); dominated by GPU/FFmpeg.
4. **Web playback** — browser WebGPU/WebGL2 (`crates/animatix-web`, `<amx-player>`), measured via dedicated browser and V8 WASM harnesses (§3.5) because `perf-tracing` is compiled out of wasm.

## 2. Benchmark Suites

Criterion suites live under `crates/animatix/benches/` (6 merged targets (plus standalone `plot_visibility`) covering 26 suite modules) and `crates/animatix-analyzer/benches/` (separate crate due to one-way layering). `tools/quality/perf-bench.sh` covers both crates.

| Area | Target | Suite file(s) | What it measures |
|---|---|---|---|
| Build / compile | `build` | `build_time.rs`, `full_pipeline.rs`, `storage.rs` | `Timeline::build`, full parse→typecheck→expand→build, parse-only, build-only (`*_build_only_v2`), and ECS storage |
| Text & code compile | `text` | `text_rebuild.rs`, `code_highlight.rs` | 48-actor mixed `Text`/`Code`/`Math` warm vs cold rebuild; `Code` highlight compile |
| Frame evaluation | `frame` | `timeline_eval.rs`, `scaling.rs`, `scaling_breakdown.rs`, `scaling_no_cache.rs`, `visibility_culling.rs`, `static_scene.rs`, `static_scene_item_collection.rs`, `scrubbing.rs`, `geometry_count.rs`, `layout_invalidation.rs`, `spatial_native.rs` | Cache-hit eval, full re-eval, actor scaling (10→200), culling, static scenes, scrubbing, geometry count, layout invalidation, native spatial eval |
| Stage breakdown | `stage` | `cost_breakdown.rs`, `scene_costs.rs`, `stage_breakdown.rs`, `equation_frame.rs` | Shared stage timings (`build_frame_env`, `modifier_exec`, `sample`, `layout`, `rebuild`), `filtered_frame_env`, dynamic `Math` |
| VM / interpolation | `vm` | `compiler_vm.rs`, `property_interpolation.rs`, `modifier_eval.rs`, `vm_vs_ir.rs`, `vm_regression.rs`, `evolve_sim.rs` | Compiler/Dual-Rail VM, track sampling/easing lerp, modifier evaluation, stateful `evolve` simulation |
| GPU per-demo frame | `gpu` | `demos_frame_cost.rs` | Steady-state GPU frame (evaluate → Vello raster → effects → readback) for example scenes (`full` tier only) |
| Editor intelligence | `editor_intelligence` | `animatix-analyzer/benches/editor_intelligence.rs` | Source updates (`small`/`medium`/`large`), diagnostics, `analyzer_spatial_completion` |

Focused spatial/env commands:

```bash
cargo bench --locked -p animatix-analyzer --bench editor_intelligence -- analyzer_spatial_completion
cargo bench --locked -p animatix --bench stage -- filtered_frame_env
```

## 3. Evaluation Layers

```text
Layer 1  Criterion micro-suite (CPU, deterministic)             → tools/quality/perf-bench.sh, cargo xtask cpu-budget
Layer 2  Scenario workloads (crates/animatix/benches/fixtures/) → Criterion + drivers
Layer 3  GPU/export throughput, deterministic GPU budgets & HUD → cargo xtask gpu-budget, examples/*_driver.rs, --perf-log
Layer W  Browser playback & V8 WASM simd128 size/exec tooling   → web/tools/test/*, web/tools/bench-wasm-simd.sh, web/tools/bench-wasm-exec.mjs, web/dev/perf-probe.html
```

### 3.1 Layer 1 — Tiered Criterion harness & CPU budget gate
- **`cargo xtask cpu-budget` (`tools/quality/cpu-budget.json`):** Warms `FontContext::new()` once outside the scene loop (reporting `font_context_init_ms` separately) and checks deterministic entity/draw counts plus optional `--check-timing` wall-clock build and per-frame eval ceilings across representative scenes (`bar_chart_race`, `falloff_duplicator`, `space3d`, etc.).
- **`quick` (default, ~4–6 min warm):** `build`, `frame`, `stage`, `vm`, `text`, and `editor_intelligence` at `--warm-up-time 1 --measurement-time 2`.
- **`full`:** adds `gpu` (`demos_frame_cost`), which has ±10–20% readback variance and guards ms-level GPU pipeline health rather than sub-µs CPU deltas.
- Baselines are stored under `$PERF_BASELINE_DIR/<tier>/` (gitignored; never commit) with `<tier>/META.json` recording commit, dirty state, `rustc`, CPU count, timestamp, load, and pinning flags.

### 3.2 Layer 2 — Scenario workloads
Representative `.amx` fixtures under `crates/animatix/benches/fixtures/amx/`:
- `crates/animatix/benches/fixtures/amx/gallery/sorting_theatre.amx` — generated actors, many tracks, sequence/stagger actions
- `crates/animatix/benches/fixtures/amx/projects/fft_explain.amx` — feature density, mixed primitives (`analyzer_update/medium`)
- `crates/animatix/benches/fixtures/amx/data/23_plot_kinds.amx` — procedural plot path generation
- `crates/animatix/benches/fixtures/amx/generation/28_generation_reactive.amx` — reactive `always` blocks, frame env, modifier runtime

### 3.3 Layer 3 — Native GPU, deterministic GPU budget gate & allocation drivers
- **Deterministic GPU budget gate (`NoopHarness` + `FrameGpuCounters`):**
  - `tools/quality/gpu-budget.json` defines zero-noise upper bounds on per-frame `FrameGpuCounters` (`queue_submits`, `vello_passes`, `vello_mpx`, `effect_passes`, `effect_mpx`, `spatial_passes`, `spatial_mpx`, `face_cache_misses`, `upload_bytes`, `transient_gpu_objects`) across curated scenes covering geometric, text/math, backdrop/bloom effects, `Space3D`, `evolve` physics, transitions, and data/plot workloads.
  - Because `NoopHarness` (`crates/animatix-render/src/noop_bench.rs`) drives `OffscreenRenderer` (and `FrameGpu`) on `wgpu::Backends::NOOP` with no real GPU driver variance, counters are bit-identical across runs and machines.
  - Each scene warms up pipelines/caches at `warmup_times_s` and verifies the per-counter maximum across `measure_times_s`.
  - Verify via CLI or integration test, and refresh budgets only after intentional rendering changes:
    ```bash
    cargo xtask gpu-budget
    cargo test -p animatix-cli --test integration gpu_budget
    cargo xtask gpu-budget --update
    ```
- **GUI telemetry:** `animatix-gui --perf-log <path>.jsonl` (`crates/animatix-gui/src/app/perf_log.rs`) logs per-frame `ts, fps, rebuild_ms, render_ms, scene_size, actors` plus UI-thread `stages` drained from `animatix::perf::take_measurements()`.
- **Steady-state & export drivers:**
  - `crates/animatix/examples/perf_driver.rs` — steady-state CPU evaluation loop
  - `crates/animatix/examples/alloc_driver.rs` — steady-state allocation profiling (dhat)
  - `crates/animatix/examples/export_alloc_driver.rs` — export-path allocation profiling on real `.amx` scenes
  - `crates/animatix/examples/export_perf_driver.rs` — export throughput & stage breakdown
  - [Controlled offscreen blur area v1 driver](../crates/animatix-render/examples/offscreen_blur_area/README.md) — isolates evaluate/encode/submit, map/copy, and completed-frame wall times at queue depth 1 (rejects software adapters by default).

### 3.4 Shared stage tracing & instrumentation cost
`crates/animatix/src/perf.rs` (`ScopedStage`, default-on feature `perf-tracing`) uses a zero-allocation thread-local ring of `(name, Instant)`. Rules:
- Keep captures behind `#[inline]` push/pop; per-frame `tracing::debug!` is fine, per-actor events are not.
- Measured overhead: ~35 ns on `frame_env_only` (~240 → ~276 ns), invisible within noise on `full_evaluate`. Baselines are saved with `perf-tracing` enabled for like-for-like comparison.
- Profiling profiles in root `Cargo.toml`: `[profile.bench]` and `[profile.profiling]` enable `debug = true` with release optimization for `perf record` / flamegraphs (`cargo build --profile profiling`).

### 3.5 Layer W — Web playback (browser & V8 WASM host micro-bench)

#### Web probe & page cadence
- **`web/dev/perf-probe.html`:** Deterministic probe page using `AmxPlayer::debug_bench_frames`, `debug_bench_warmup`, `debug_gpu_drain()`, and pinned `set_render_scale` (do not use `debug_bench_frames` on adaptive demo pages for small A/Bs — adaptive scaling shifts raster scale between runs).
- **`web/tools/test/web-page-perf.mjs`:** Full page-level startup, preparation, first draw, and rAF cadence harness for hardware GPU runs.
- **Key architectural findings (pinned):**
  - Browser frame cost is dominated by full-target Vello GPU passes + Dawn dispatch/barrier overhead (fixed per-embed cost flat across 16–27× raster area in P1 hardware gate).
  - Unchanged frames reuse the last presented draw list (0 GPU draws on holds); filter chains scale with raster scale (`FilterBackend::set_raster_scale`, `EffectParamUnit::Pixel`).

#### WASM `simd128` / `-Oz` vs `-O2`/`-O3` size & V8 execution micro-benchmarks
- **`web/tools/bench-wasm-simd.sh` & `web/tools/bench-wasm-exec.mjs`:** Builds `animatix-web` (`wasm32-unknown-unknown`, `--profile wasm-release`) across `baseline-oz`, `simd128-oz` (`RUSTFLAGS="-C target-feature=+simd128"`), `simd128-o2`, and `simd128-o3` without modifying the default release profile in `Cargo.toml`.
- Passing `--exec` enables the opt-in `wasm-bench` feature (`crates/animatix-web/src/bench.rs`, zero overhead in production bundles) and runs deterministic pure-Rust `Timeline::build` + `Timeline::evaluate` workloads directly inside Node's V8 WebAssembly SIMD128 engine with no browser or WebGPU driver required:
  ```bash
  bash web/tools/bench-wasm-simd.sh --variants simd128-oz,simd128-o3 --exec
  node web/tools/bench-wasm-exec.mjs /path/to/animatix_web.wasm --label simd128-o3
  ```
- **Reference V8 `wasm32+simd128` A/B (`simd128-oz` vs `simd128-o3`, pre-`wasm-opt`):**

  | Workload | Entities | `simd128-oz` build p50 | `simd128-o3` build p50 | `simd128-oz` eval p50 | `simd128-o3` eval p50 | Eval speedup |
  |---|---:|---:|---:|---:|---:|---:|
  | `bar_chart_race` | 14 | 28.40 ms | 22.44 ms | 337.35 µs/f | 271.33 µs/f | 1.24× |
  | `falloff_duplicator` | 180 | 151.31 ms | 78.51 ms | 553.55 µs/f | 263.31 µs/f | 2.10× |
  | `plain_rects_1000` | 1000 | 18.90 ms | 7.88 ms | 71.13 µs/f | 28.43 µs/f | 2.50× |

  Pre-`wasm-opt` `.wasm.gz` increases by +13.2% (`5.06 MB` → `5.73 MB`); `build-web.sh` retains `-Oz` until post-`wasm-opt` primary gzip size is verified against the 3.5 MiB shipping budget (`web/tools/test/web-size-report.mjs`).

## 4. CPU Regression Screening Policy

`tools/quality/perf-bench.sh compare` screens paired Criterion `mean.confidence_interval` bounds (`[b_l, b_u]` vs `[c_l, c_u]`):
- Conservative ratio interval: `[c_l/b_u - 1, c_u/b_l - 1]`
- Conservative delta interval: `[c_l - b_u, c_u - b_l]`
- Missing, non-finite, zero, or unclassified rows fail closed; partial coverage cannot pass.
- Overlap across a decision boundary yields **`INCONCLUSIVE` (exit 2)**, never green.

A user-facing row blocks only when its **entire ratio interval** exceeds `--thresh 5` (default 5% signal boundary) **and** its conservative absolute delta clears its provisional impact budget in `tools/quality/perf-policy.json`:

| Workload role | Impact budget | Derivation |
| --- | ---: | --- |
| One frame | 167 µs | 1% of 16.7 ms frame target |
| One edit/build action | 100 µs | 1% of 10 ms small-scene rebuild target |
| 100-frame batch | 167 µs / frame | Divided by explicit frame count |
| Isolated leaf | informational | No guessed invocation multiplier; review an aggregate path |

`tools/quality/perf-bench.sh evaluate [quick|full]` re-applies policy to an existing `PERF_LOG_DIR` without re-measuring (`*.policy-report.txt`).

**Session-drift handling:** Sub-100 ns leaves and even 45–55 µs stages can drift 2–8% across sessions due to allocator/code-layout/CPU state (pinning via `taskset` and longer warm-ups do not eliminate this). For small optimizations or inconclusive rows:
1. Run an **adjacent A/B** (`git stash` → bench → `git stash pop` → bench) on an idle machine.
2. Normalize against an **untouched control stage** in the same process (e.g. `stage/build_frame_env` or `stage/rebuild`).

### 4.1 Manual baseline workflow (local; not a PR gate)

Changes to per-frame render, scene evaluation, or export loops attach `compare` evidence to the commit/PR.

1. **Idle preflight:** Close builds/tests/indexers and keep the CPU governor fixed. The script reads `/proc/loadavg` and exits **2** if 1-min load exceeds `PERF_MAX_LOAD_RATIO × CPUs` (default `0.5`). `PERF_ALLOW_LOAD=1` overrides (recorded in `META.json`); optional `PERF_TASKSET_CPUS=0-3` wraps `cargo bench` in `taskset`.
2. **Save, then compare** (same machine, same shell):

```bash
# Record baseline (~4-6 min warm) in a scratch directory (never commit):
PERF_BASELINE_DIR=/tmp/animatix-perf \
  nix develop --command bash tools/quality/perf-bench.sh save quick

# After your change, in an idle window:
PERF_BASELINE_DIR=/tmp/animatix-perf \
  nix develop --command bash tools/quality/perf-bench.sh compare quick
```

3. **Interpret exit codes:** `0` pass, `1` regression(s) flagged, `2` usage/preflight/inconclusive, `3` no baseline.
   - Check printed `META.json` first (commit, CPU count, load).
   - If untouched controls moved together, treat as session drift and run an adjacent single-bench A/B:
     ```bash
     nix develop --command cargo bench -p animatix --bench frame -- 'eval_total'
     ```
   - Never refresh a baseline just to turn a red or inconclusive run green.

## 5. Reference File Map & Workflow

| Component | Path |
|---|---|
| Bench harness & baseline compare | `tools/quality/perf-bench.sh`, `tools/quality/perf-policy.json` |
| CPU build/eval budget gate | `tools/quality/cpu-budget.json`, `tools/xtask/src/cpu_budget.rs` |
| Deterministic GPU budget gate | `tools/quality/gpu-budget.json`, `tools/xtask/src/gpu_budget.rs`, `crates/animatix-cli/tests/gpu_budget_gate.rs` |
| Shared stage tracer | `crates/animatix/src/perf.rs` |
| GUI JSONL perf sink | `crates/animatix-gui/src/app/perf_log.rs` (`--perf-log`) |
| Native steady-state / export drivers | `crates/animatix/examples/perf_driver.rs`, `alloc_driver.rs`, `export_alloc_driver.rs`, `export_perf_driver.rs` |
| Web playback & WASM simd128 harnesses | `web/dev/perf-probe.html`, `web/tools/test/web-page-perf.mjs`, `web/tools/bench-wasm-simd.sh`, `web/tools/bench-wasm-exec.mjs`, `crates/animatix-web/src/bench.rs` |
| Active optimization backlog | `docs/roadmap.md` |

**Standard perf-task loop:**
1. Read this doc and `docs/architecture.md` (§3 runtime, §6 rendering).
2. Save a clean baseline: `bash tools/quality/perf-bench.sh save quick`.
3. Implement the change and run `bash tools/quality/perf-bench.sh compare quick` (plus `cargo xtask cpu-budget`, `cargo xtask gpu-budget`, and adjacent single-bench A/B or Layer-3/Layer-W driver if GPU/export/web is touched).
4. Record measurements in the commit message / PR description and update `docs/roadmap.md` if backlog items close or triggers fire.

## 6. Web Runtime Performance Policy & Container Discipline

`web-runtime-perf.mjs` records paired cold/warm samples, relative ratios, absolute deltas, and 95% Student-t intervals in JSON, pinning engine raster scale and disabling adaptive quality to isolate renderer cost. A primary metric blocks only when the lower bound of both its relative (5% margin) and absolute intervals exceeds the limit; crossing both limits with uncertainty exits with status `2` (inconclusive). At least 3 valid pairs are required per metric.

| Primary metric | Provisional absolute floor | Basis |
| --- | ---: | --- |
| Cold player-ready startup | 50 ms | ~3 × 60 Hz frame intervals |
| Warm player-ready startup | 16.7 ms | ~1 × 60 Hz frame interval |
| Queue-depth-one p95 completion | 0.167 ms | 1% of a 60 Hz frame interval |

Override limits with `WPR_RELATIVE_MARGIN`, `WPR_COLD_READY_FLOOR_MS`, `WPR_WARM_READY_FLOOR_MS`, and `WPR_QUEUE_DEPTH_ONE_P95_FLOOR_MS`.

**GPU-less dev-container discipline:** Under software raster (`SwiftShader` / `Lavapipe`), `gpu_drain` timings distort fragment-heavy `Blur`/`Bloom` scenes by ~20–72× and invert real-GPU bottleneck ordering. Use `web/tools/bench-wasm-exec.mjs` (`bench-wasm-simd.sh --exec`) for host V8 `wasm32+simd128` CPU A/Bs, and in headless container Chromium evaluate only `cpu_submit_ms`, startup/build timings, `wasm_memory_bytes`, and `FrameDedup` hit rates—never use SwiftShader `gpu_drain` / `batch_ms` for GPU performance ranking.
