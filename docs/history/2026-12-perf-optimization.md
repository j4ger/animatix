# Performance optimization wave: frame env, CoW `Scene`, cold-track boxing, and hardware GPU baseline — 2026-12

Summary of the end-to-end CPU, heap-allocation, ECS-storage, and real-hardware-GPU optimization and re-baselining pass over `9b65be31`.

## Changes landed (Waves 1–4)

1. **Frame env wildcard & injection separation (`animatix`)**:
   - Split build-time vs frame-time wildcard analysis (`frame_wildcard_actors`, `has_opaque_frame_calls`, `frame_env_inject_decision`), enforced the `frame_wildcard_actors ⊆ wildcard_actors` invariant by recording only top-level receiver roots in `collect_call_roots` (preventing dotted `slow.graph.map(...)` receivers from injecting `slow.graph.at` into `frame_env` twice), eliminated per-label `format!("{w}__")` heap allocations in wildcard prefix scanning, and switched `compute_env_injection_plan()` onto `frame_env_inject_decision`.
   - Classified the 13 `storage_*` benchmarks in `tools/quality/perf-policy.json` as `signal_only` (non-blocking size-regression sentinels, rather than auto-assigned `167 µs` frame budgets).
   - Removed the unused `STACK` thread-local and redundant `Instant::now()` in `crates/animatix/src/perf.rs`.
2. **CoW `Scene` and compact `Draw` enum (`animatix`, workspace `Draw` consumers)**:
   - Switched `Scene` command buffer storage to copy-on-write `Arc<Vec<Draw>>` (`Scene::with_commands`, `Scene::commands`), shared `Arc<BezPath>` inside `Draw` geometry, and boxed cold gradients/strokes/heavy variants (`DrawBrush`, `StrokeStyle`), keeping `size_of::<Draw>() <= 128`.
   - Updated `animatix-render`, `animatix-web`, `animatix-gui`, `paint_coverage`, and `projection::render` consumers.
3. **Environment cloning & text path sharing (`animatix`, `animatix-text`)**:
   - Cached logical pixel dimensions `(width, height)` on `CanvasBuiltinValues` so unchanged `set_canvas_defaults` calls reuse the existing `Arc`, added `Environment::clone_without_overrides()` (empty overrides and `let_scopes`), and fell back to `host_globals` in `get_excluding_canvas` / `get_ref_excluding_canvas`.
   - Expanded `build_declaration_eval_env` allowlist and `collect_direct_reads` (bare canvas/math scalar builtins, `scene.<anchor>`, 2-level nested fields `a.size.x`), lowered `build_eval_env_with_selection` initial capacity reserve (`referenced * 40` -> `referenced * 12`), skipped `inject_runtime_lookup_values` on empty selections, and fixed missing `key.clear()` before `"scene.background_color"`.
   - Avoided unnecessary `props.to_vec()` in `prepare_actor_build` via `Cow::Borrowed`, boxed `ActorPrep.eval_env` with `#[inline(never)]` outlines (`prepare_extract_actor_props`, `finish_sized_actor_decl`) to keep deep `Group` recursion stacks small, and changed `TextPath.path` to `Arc<BezPath>` with `Arc::clone(&compiled.paths)` reuse on unshifted static text declarations.
   - Searched the primary parsed `ttf_parser::Face` on stack before opening fallback faces in `find_uncovered`, and memoized `CachedText::missing_glyphs` lazily via `OnceLock<Arc<[char]>>` so build diagnostics never repeat coverage scans while zero-diagnostic compile paths (`code_compile`) pay zero scan cost.
4. **Cold-track boxing, closure capture pruning, and analyzer/legend cleanup (`animatix`, `animatix-analyzer`, `animatix-syntax`, `animatix-gui`)**:
   - Boxed cold `Option<PropertyTrack<T>>` fields (`Option<Box<PropertyTrack<T>>>` via `TrackAccessor` / `TrackSlotMut`), `mask_clip`, and `counter_data` across geometry, style, text, and shape track stores, pinning `GeometryTracks = 752 B`, `StyleTracks = 616 B`, and `TextTracks = 880 B` in `animation_track/tests.rs`.
   - Added free-variable capture pruning (`closure_capture.rs`) on `CompiledExpr::Closure` (`Plan`/opaque expressions fall back to full `CapturedEnv::snapshot`) with a shared `CapturedEnv::empty()` singleton and empty-capture fast skip in `ActorCaptureRebinder`.
   - Removed the `extension_manifest` clone in `Analyzer::update`, skipped empty-manifest callable diagnostics and empty `table.functions` traversals, cached `PRELUDE_CALLABLE_NAMES`, early-returned from `TypeEnv::register_function_signatures` when a module has no `Stmt::FnDecl`, and switched `legend.rs` deduplication to `O(E)` `HashSet` with `-0.0` normalization.

## Criterion `quick` baseline comparison (`9b65be31` -> post-Wave 4)

Measured with `tools/quality/perf-bench.sh compare quick` on an idle machine (`1-min load 1.92 / 24 CPUs`): **117/117 compared (100% coverage), 0 material regressions (`BLOCK`), 0 inconclusive policy rows, 0 policy/baseline failures (exit 0)**. Post-fix isolated re-checks after adding the 4-line top-root guard in `referenced_roots.rs` confirmed `full_pipeline/showcase_source_full_v2` at `4.1163 ms` (`-4.78%` vs `9b65be31` `4.3230 ms`) and `full_pipeline/components_source_full_v2` at `13.442 ms`.

Selected moves (medians):

| Benchmark | Baseline (`9b65be31`) | After | Change | Verdict |
|---|---:|---:|---:|---|
| `filtered_frame_env__60_fixed_reads` | 1,040,801.7 ns | 13,330.8 ns | -98.72% | OK |
| `evaluate_200_actors` | 21,460.3 ns | 1,223.2 ns | -94.30% | OK |
| `evaluate_100_actors` | 10,866.9 ns | 646.8 ns | -94.05% | OK |
| `evaluate_50_actors` | 5,254.8 ns | 354.0 ns | -93.26% | OK |
| `evaluate_10_actors` | 972.2 ns | 119.4 ns | -87.72% | OK |
| `reactive_cached_frame` | 399.6 ns | 95.9 ns | -75.99% | OK |
| `geometry_rect_count_v1__static_repeated_time__256` | 27,575.6 ns | 1,557.4 ns | -94.35% | OK |
| `layout_invalidation_v1__static__64` | 15,638.7 ns | 4,396.5 ns | -71.89% | OK |
| `modifier_evaluate_at_0s` | 317.6 ns | 91.2 ns | -71.29% | OK |
| `reactive_evaluate_100frames` | 3,787,347.2 ns | 1,171,591.2 ns | -69.07% | OK |
| `reactive_playback_100frames` | 3,826,324.5 ns | 1,184,565.8 ns | -69.04% | OK |
| `full_200` | 114,683.2 ns | 40,219.7 ns | -64.93% | OK |
| `equation_frame_100frames` | 2,282,821.7 ns | 809,946.2 ns | -64.52% | OK |
| `text_rebuild__mixed_48_warm` | 1,917,992.4 ns | 664,998.0 ns | -65.33% | OK |
| `scrub_many_actors_100frames` | 1,741,434.5 ns | 830,784.6 ns | -52.29% | OK |
| `scrub_layout_scene_100frames` | 175,272.2 ns | 101,896.0 ns | -41.86% | OK |
| `timeline_evaluate_2s` | 193.3 ns | 89.0 ns | -53.96% | OK |
| `full_pipeline__reactive_build_only_v2` | 364,532.8 ns | 273,275.2 ns | -25.03% | OK |
| `stage__rebuild` | 1,457,160.8 ns | 1,133,127.7 ns | -22.24% | OK |
| `stage__eval_total` | 34,709.8 ns | 27,922.9 ns | -19.55% | OK |
| `build_reactive_timeline` | 741,209.5 ns | 613,247.5 ns | -17.26% | OK |
| `stage__sample` | 26,055.1 ns | 22,949.1 ns | -11.92% | OK |
| `stage__build_frame_env` | 1,992.3 ns | 1,802.3 ns | -9.54% | OK |
| `full_pipeline__reactive_source_full_v2` | 1,522,766.4 ns | 1,416,903.5 ns | -6.95% | OK |
| `full_pipeline__modules_full` | 20,966,481.2 ns | 19,721,112.4 ns | -5.94% | OK |
| `full_pipeline__showcase_source_full_v2` | 4,322,973.8 ns | 4,356,163.4 ns | +0.77% | OK |
| `analyzer_update__small` | 700,289.1 ns | 675,892.8 ns | -3.48% | OK |
| `storage_evaluate__1000` | 65,051,598.4 ns | 8,389.0 ns | -99.99% | OK (`signal_only`) |
| `storage_build_only__1000` | 96,987,282.5 ns | 50,792,487.5 ns | -47.63% | OK (`signal_only`) |
| `storage_parse_and_build__1000` | 132,588,236.9 ns | 86,776,546.5 ns | -34.55% | OK (`signal_only`) |
| `storage_clone__1000` | 7,521,080.5 ns | 5,367,898.1 ns | -28.63% | OK (`signal_only`) |
| `storage_mutate__1000` | 3,466.8 ns | 3,678.8 ns | +6.11% | INFO (`signal_only`, inconclusive) |

## Heap & ECS allocation profiles (`dhat`)

### Steady-state frame evaluation (`alloc_driver`, 10,000 frames, 60-actor dynamic)

| Metric | Before (`9b65be31`) | After | Change |
|---|---:|---:|---:|
| Total bytes | 384,688,400 B (38,468.8 B/frame) | 44,208,400 B (4,420.8 B/frame) | -88.51% |
| Total blocks | 907,200 (90.7 blk/frame) | 187,200 (18.7 blk/frame) | -79.37% |
| End / live bytes (`t-end`) | 26,430 B (45 blk) | 2,630 B (9 blk) | -90.05% |

### ECS build & clone (`ecs_alloc_driver`, 200 actors)

| Window / Metric | Before (`9b65be31`) | After |
|---|---|---|
| Build live | 9.80 MB | 4,023,802 B (10,296 blk) |
| Build churn (total) | 81.22 MB | 34,769,922 B (125,638 blk; peak 4,999,294 B) |
| Clone live | 4.00 MB | 1,528,534 B (6,364 blk) |
| Run total | 85,219,525 B (149,759 blk) | 36,298,456 B (132,002 blk) |
| Peak / `t-end` (`ecs_alloc_driver`) | 13,802,402 B (16,725 blk) | 5,552,336 B (16,660 blk) |

Component track struct sizes after cold-track boxing (`animation_track/tests.rs`): `GeometryTracks = 752 B` (pin `<= 768`), `StyleTracks = 616 B` (pin `<= 640`), `TextTracks = 880 B` (pin `<= 900`).

## Hardware GPU and WebGPU measurements

### Native GPU (`cargo bench -p animatix --bench gpu`, RTX 4060 Vulkan, `ANIMATIX_REQUIRE_GPU=1`)

Measured after `animatix doctor --format json` confirmed Vulkan GPU initialization (`"id": "gpu", "ok": true`, 1280×720, `t=1.5s` via `OffscreenRenderer`):

| Demo workload | Median | 95% CI |
|---|---:|---:|
| `demo_frame/basics/01_shapes` | 2.3665 ms | [2.2959 ms, 2.4216 ms] |
| `demo_frame/data/23_plot_kinds` | 1.2543 ms | [1.1451 ms, 1.4098 ms] |
| `demo_frame/gallery/dashboard_story` | 1.4581 ms | [1.2483 ms, 1.7386 ms] |
| `demo_frame/gallery/sorting_theatre` | 1.2171 ms | [1.1246 ms, 1.3507 ms] |
| `demo_frame/generation/28_generation_reactive` | 1.2934 ms | [1.1612 ms, 1.4317 ms] |
| `demo_frame/projects/fft_explain` | 833.59 µs | [819.71 µs, 852.47 µs] |

### Browser hardware WebGPU (`web/tools/test/web-page-perf.mjs`, `/dev/multi-probe.html`)

- Final SDK build (`tools/ci/ci.sh gate web-build`): build ID `aa3fca4c95d46d008069eb34c78482dd1e7754d347b744064727d0af7f16b8e7`, primary Wasm `8,930,305 B` (gzip `3,437,116 B`), compressed font pack `2,740,964 B`, SDK `16,688,680 B`, site `36,813,773 B`. (The five 165 Hz cadence runs below were measured on `432ed9af138d8afe721be526976e9e02092908aa322e6df9ae5a581ee198f8aa`, immediately prior to the 4-line `referenced_roots.rs` top-root fix; `aa3fca4c` was then re-verified with a fresh RTX 4060 WebGPU run.)
- Browser harness: host Chromium `Chrome/158.0.0.0` (`/home/j4ger/.nix-profile/bin/chromium`) with `--use-vulkan=native --enable-features=Vulkan,WebGPUService --ignore-gpu-blocklist --ozone-platform=x11` (Wayland ozone is incompatible with Chromium Vulkan; NVIDIA prime offload used `VK_ICD_FILENAMES=/run/opengl-driver/share/vulkan/icd.d/nvidia_icd.json` + `__NV_PRIME_RENDER_OFFLOAD=1`). All runs confirmed WebGPU hardware adapters (`fallback: false`).

| Adapter | Viewport / Visible | Frames (5s) | FPS | p50 | p95 | p99 | Max | long > 33 ms | First draw completed range |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| AMD `rdna-3` (Radeon 890M), run 1 (`432ed9af`) | 1400×963 @1.5, 1 visible | 826 | 164.99 | 6.1 ms | 6.2 ms | 6.2 ms | 6.2 ms | 0 | 996.0–1363.2 ms |
| AMD `rdna-3` (Radeon 890M), run 2 (`432ed9af`) | 1050×963 @1.5, 1 visible | 826 | 164.99 | 6.1 ms | 6.1 ms | 6.2 ms | 6.2 ms | 0 | 799.3–969.9 ms |
| NVIDIA `lovelace` (RTX 4060), run 1 (`432ed9af`) | 1050×963 @1.5, 1 visible | 824 | 164.59 | 6.1 ms | 6.1 ms | 6.2 ms | 18.1 ms | 0 | 1596.9–1823.3 ms |
| NVIDIA `lovelace` (RTX 4060), run 2 (`432ed9af`) | 1050×963 @1.5, 1 visible | 826 | 164.99 | 6.1 ms | 6.1 ms | 6.2 ms | 6.2 ms | 0 | 830.6–1186.6 ms |
| NVIDIA `lovelace` (RTX 4060), all-visible (`432ed9af`) | 1440×5743 @1.5, 4 visible | 825 | 164.79 | 6.1 ms | 6.1 ms | 6.2 ms | 12.1 ms | 0 | 846.2–1023.8 ms |
| NVIDIA `lovelace` (RTX 4060), final SDK (`aa3fca4c`, 60 Hz display) | 1265×1336 @1.0, 1 visible | 301 | 59.96 | 16.7 ms | 16.8 ms | 16.8 ms | 16.8 ms | 0 | 918.9–1072.6 ms |

## Remaining directions

- Arbitrary dynamic `Value` slot-table frame environment (`roadmap.md` §4) when real scenes with heavy non-numeric `Value` reads cross the ~2 µs frame-env trigger (`stage__build_frame_env` is currently 1.80 µs, `filtered_frame_env__60_fixed_reads` 13.3 µs).
- Dawn GPU-side capture / RenderDoc attribution for the browser-vs-native WebGPU pass gap (`roadmap.md` Web table) and `wasm-opt` speed pass comparison.
- Separate `cargo bench -p animatix --features video` export measurements when running GPU/video benchmarks together.
