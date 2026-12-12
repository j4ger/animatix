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

## Second optimization wave: Phases A–D / Waves 1–3 (`6bd74e35` -> `c83a844c`)

Follow-up optimization campaign targeting the remaining bottlenecks exposed in the post-Wave-4 review: retained GPU prefix invalidation, `animatix-syntax`/`ModuleGraph`/`Analyzer` O(N²) passes, build-time & dynamic layout cloning, ECS storage/bounds churn, frame-level string-map `Environment` overrides, direct primitive draw paths, and bloated `PropertyTrack`/component struct layouts. Includes upstream `57897f3c` (`feat(spatial)`) merged cleanly via `681581c5` (with follow-ups `63e35b67`, `2ed82094`, `99ba098a`, and `c83a844c`).

### Changes landed across Waves 1–3

1. **Wave 1 — GPU render, syntax/analyzer, build/eval/layout, and ECS stop-bleed**:
   - **GPU render (`6d876c35`)**: Guarded retained prefix reuse on scene/dimension changes, reused `vello::Scene` buffers across frames, and tightened draw encoding.
   - **Syntax, `ModuleGraph`, and analyzer (`e7506039`)**: Layered static `LazyLock BuiltinSymbols` under `SymbolTable` overlays (~2,500+ fewer `String`/`Type` clones per build/keystroke), deferred `ParsedModule::symbols` off `ModuleGraph::load_file`, switched typecheck `TypeEnv` loops to scoped push/pop without O(N²) clones, cached resolved imports and `Arc` component maps across `ModuleGraph`/`LoadedProgram`, disabled occurrence recording outside LSP/analyzer queries, reused `line_starts`, derived `LintConfig` from tokens, and added a comment/whitespace-only fast path in `Analyzer::update`.
   - **Layout caching, declaration env, lookup keys, and expr fast paths (`ae685cc8`)**: Reduced layout invalidation and declaration-env cloning, tightened lookup key formatting, and expanded expression fast paths.
   - **ECS stop-bleed (`cc9d68fd`)**: Made `ShapeCommandMemoSlot` lazy without double command clones, collapsed `PendingShapeBounds` to a single slot, indexed `PreciseBoundsCache` directly by `EntityId` (removing `bounds_slots`/`BoundsRegistry`), reset caches/pools manually in `Timeline::clone()`, made blend/camera flags O(1)-reset, tracked roots and parent walks in O(1), made `ComponentStore::sparse` lazy, boxed `DynTrack::Generic`, fixed `static_paths`/`text_paths` seeding and `t == 0` memo hits, and pooled `FrameCacheEntry`'s bounds buffer.
2. **Wave 2 — Typed frame overrides and direct scene/shape encoding**:
   - **Typed frame overrides & sparse `EnvInjectionPlan` (`b580baef`, `8866e93a`)**: Added flat `FrameOverrides` (`FrameOverridesRef` / `NodeOverrides` / `hot_property_ids`) plus straight-line `PreparedModifiers` compilation and sparse `EnvInjectionPlan::active` end-to-end wiring, replacing dense per-frame `HashMap<String, Value>` reads/writes on numeric/vec/color hot paths.
   - **Scene encoding, geometry/paint split, and static run coalescing (`eeef08a2`)**: Decoupled `is_transform_static` via `World::has_transform_keyframes`, split shape geometry from paint with direct `Scene` `Rect`/`RoundedRect`/`Ellipse` fast paths and gated `text_compiler` borrowing, added inline `Draw::FillRect` + boxed `Draw::StrokeRect` (`size_of::<Draw>() <= 128`), maintained O(1) `SceneFlags`, and coalesced contiguous static root runs (including background `FillRect`) into `EvalCaches::static_run_cache`.
3. **Wave 3 — Compact ECS tracks & clone state (`093d6ca7`, `99ba098a`, `2ed82094`, `c83a844c`)**:
   - Removed `Keyframes::Two` and `PropertyTrack::last_evaluated`, boxed eight cold `ShapeTracks` lanes, routed `legend` through sparse `PropertyPlan` storage (deleting `world/tagged.rs`), converted `World::meta` to a required 16-byte `RequiredStore`, short-circuited `World::caps`, shared immutable `Cow<'static, str>` actor types and `Arc<str>` labels in `EntityStore`, shared immutable build analysis on `Timeline::clone()` and cleared lowered `always` statements post-build.
   - Registered missing upstream `look_at`/`clip_viewport` properties in `docs/property-reference-groups.json` (`2ed82094`, fixing `gate doc`) and adapted `animatix-web/src/web/debug.rs` to `&str` labels (`c83a844c`, fixing `gate wasm-check`).

### Four-point Criterion `quick` median evolution (`Nov16 -> 9b65be31 -> 6bd74e35 -> c83a844c`)

Sources: `Nov16` = `target/perf/gpu-round4-after` (pre-syntax-redesign / pre-ECS refactor), `9b65be31` = Wave 1–4 table above, `6bd74e35` = saved `quick` baseline (`2026-12-11T14:28:00Z`), `c83a844c` = latest `perf-bench.sh compare quick` on an idle host (`1-min load 1.26 / 24 CPUs`). All values below are **Criterion medians**. (`full_pipeline__components_full` in Nov16 used the retired v1 file-write harness and `analyzer_update__dogfood` used a different file; both are omitted as non-comparable.)

| Benchmark | `Nov16` (gpu-r4) | `9b65be31` | `6bd74e35` (saved) | `c83a844c` (HEAD) | vs `6bd74e35` | vs `Nov16` |
|---|---:|---:|---:|---:|---:|---:|
| `filtered_frame_env__60_fixed_reads` | — | 1,040,801.7 ns | 13,405.2 ns | 10,924.1 ns | -18.51% | — |
| `evaluate_10_actors` | 305.2 ns | 972.2 ns | 115.8 ns | 133.7 ns | +15.46% | -56.19% |
| `evaluate_50_actors` | 721.3 ns | 5,254.8 ns | 365.8 ns | 371.8 ns | +1.64% | -48.45% |
| `evaluate_100_actors` | 1,092.6 ns | 10,866.9 ns | 645.5 ns | 655.1 ns | +1.49% | -40.04% |
| `evaluate_200_actors` (cached) | 2,244.0 ns | 21,460.3 ns | 1,241.5 ns | 1,246.2 ns | +0.38% | -44.47% |
| `evaluate_200_actors_no_cache` | 25,206.8 ns | — | 39,614.6 ns | 3,285.2 ns | -91.71% | -86.97% |
| `full_200` | 25,150.5 ns | 114,683.2 ns | 39,864.7 ns | 3,301.0 ns | -91.72% | -86.88% |
| `static_200_actors` | 25,281.3 ns | — | 32,069.7 ns | 6,070.3 ns | -81.07% | -75.99% |
| `visible_100_actors` | 13,044.1 ns | — | 19,826.8 ns | 1,843.3 ns | -90.70% | -85.87% |
| `reactive_cached_frame` | 255.0 ns | 399.6 ns | 104.1 ns | 110.9 ns | +6.53% | -56.51% |
| `geometry_rect_count_v1__static_repeated_time__256` | — | 27,575.6 ns | 1,545.0 ns | 1,644.2 ns | +6.42% | — |
| `geometry_rect_count_v1__animated_varying_time__256` | — | — | 1,352,337.2 ns | 212,869.9 ns | -84.26% | — |
| `layout_invalidation_v1__static__64` | — | 15,638.7 ns | 4,437.2 ns | 2,874.1 ns | -35.23% | — |
| `layout_invalidation_v1__color__64` | — | — | 83,865.9 ns | 25,328.1 ns | -69.80% | — |
| `layout_invalidation_v1__size__64` | — | — | 124,405.5 ns | 85,207.1 ns | -31.51% | — |
| `reactive_evaluate_100frames` | 1,383,608.1 ns | 3,787,347.2 ns | 1,142,245.1 ns | 712,719.1 ns | -37.60% | -48.49% |
| `reactive_playback_100frames` | 1,374,868.5 ns | 3,826,324.5 ns | 1,142,652.2 ns | 710,180.4 ns | -37.85% | -48.35% |
| `equation_frame_100frames` | 797,360.4 ns | 2,282,821.7 ns | 798,444.3 ns | 637,026.8 ns | -20.22% | -20.11% |
| `scrub_many_actors_100frames` | 692,473.3 ns | 1,741,434.5 ns | 834,210.5 ns | 202,470.5 ns | -75.73% | -70.76% |
| `scrub_layout_scene_100frames` | 95,469.9 ns | 175,272.2 ns | 103,728.0 ns | 76,990.7 ns | -25.78% | -19.36% |
| `stage__rebuild` | 2,913,225.0 ns | 1,457,160.8 ns | 1,113,213.3 ns | 748,023.9 ns | -32.80% | -74.32% |
| `stage__eval_total` | 26,894.3 ns | 34,709.8 ns | 28,883.6 ns | 18,841.6 ns | -34.77% | -29.94% |
| `stage__sample` | 22,555.6 ns | 26,055.1 ns | 23,606.3 ns | 15,819.2 ns | -32.99% | -29.87% |
| `stage__build_frame_env` | 1,516.5 ns | 1,992.3 ns | 1,844.8 ns | 938.9 ns | -49.11% | -38.09% |
| `stage__modifier_exec` | 918.2 ns | — | 1,245.0 ns | 859.6 ns | -30.95% | -6.38% |
| `text_rebuild__mixed_48_warm` | 577,873,818.0 ns | 1,917,992.4 ns | 639,327.0 ns | 430,464.5 ns | -32.67% | -99.93% |
| `full_pipeline__modules_full` | 7,454,047.0 ns | 20,966,481.2 ns | 20,092,359.2 ns | 12,971,945.8 ns | -35.44% | +74.03% |
| `full_pipeline__components_source_full_v2` | — | — | 13,347,402.5 ns | 9,282,795.7 ns | -30.45% | — |
| `full_pipeline__showcase_source_full_v2` | — | 4,322,973.8 ns | 4,024,748.5 ns | 3,027,752.1 ns | -24.77% | — |
| `full_pipeline__reactive_build_only_v2` | — | 364,532.8 ns | 273,011.6 ns | 179,850.4 ns | -34.12% | — |
| `full_pipeline__reactive_source_full_v2` | — | 1,522,766.4 ns | 1,437,322.5 ns | 658,578.1 ns | -54.18% | — |
| `full_pipeline__simple_source_full_v2` | — | — | 950,535.7 ns | 351,709.9 ns | -63.00% | — |
| `analyzer_update__small` | 432,087.0 ns | 700,289.1 ns | 707,439.8 ns | 4,615.8 ns | -99.35% | -98.93% |
| `analyzer_update__medium` | — | — | 3,183,188.6 ns | 115,119.0 ns | -96.38% | — |
| `analyzer_update__large` | 2,443,877.9 ns | — | 3,605,836.3 ns | 136,761.0 ns | -96.21% | -94.40% |
| `storage_build_only__1000` | — | 96,987,282.5 ns | 50,853,717.0 ns | 25,290,780.5 ns | -50.27% | — |
| `storage_parse_and_build__1000` | — | 132,588,236.9 ns | 89,372,299.0 ns | 55,843,251.0 ns | -37.52% | — |
| `storage_clone__1000` | — | 7,521,080.5 ns | 5,779,589.2 ns | 2,004,600.2 ns | -65.32% | — |
| `storage_evaluate__1000` | — | 65,051,598.4 ns | 8,329.4 ns | 8,271.5 ns | -0.70% | — |
| `storage_mutate__1000` | — | 3,466.8 ns | 4,016.0 ns | 21.5 ns | -99.47% | — |

Policy screen (`perf-bench.sh compare quick` vs saved `6bd74e35`, mean-based interval checks): **117/117 compared, 0 material regressions, 0 inconclusive rows, PASS**. Notable caveats for honest interpretation:

- **`analyzer_update/{small,medium,large}` (`-96.2%..-99.4%`)**: `crates/animatix-analyzer/benches/editor_intelligence.rs`'s `edited()` helper simulates typing by appending `\n// keystroke N\n`, which now hits `Analyzer::update`'s new comment/whitespace-only fast path rather than performing a structural rebuild. Full parse + symbol/typecheck + build improvements on real structural edits are instead measured by `full_pipeline/*` (`-24.8%` to `-63.0%` end-to-end, `-6.7%` to `-8.1%` mean on parse-only rows). `full_pipeline__modules_full` (`12.97 ms`) beats `9b65be31` (`20.97 ms`) and `6bd74e35` (`20.09 ms`), remaining above pre-redesign `Nov16` (`7.45 ms`) solely due to syntax-redesign module/stdlib expansion.
- **Leaf-level trade-off (`property_track_evaluate` & `property_plan_lookup_and_sample`)**: Removing `Keyframes::Two` and `PropertyTrack::last_evaluated` in Wave 3 shifted `property_track_evaluate` (`signal_only`, median `2.6 ns -> 12.0 ns`, `+9.4 ns`) and `property_plan_lookup_and_sample` (`sentinel`, median `11.0 ns -> 15.6 ns`, `+4.6 ns` vs `10,000 ns` sentinel budget) due to general keyframe sampling replacing the 2-keyframe inline fast path, in exchange for shrinking `PropertyTrack<f32>` by 61.5%, `ShapeTracks` by 79.1%, `storage_build_only__1000` by `-50.3%`, and `storage_clone__1000` by `-65.3%`. Small cached-frame leaves (`evaluate_10_actors` `+17.9 ns`, `modifier_evaluate_at_0s` `+19.4 ns`) likewise sit orders of magnitude below the `167 µs` frame materiality budget.

### ECS struct footprints & `dhat` allocation profiles (`c83a844c`)

Measured component track and timeline sizes pinned in `crates/animatix/src/timeline/animation_track/tests.rs` (`cold_track_boxing_keeps_tier_structs_compact`):

| Type | Before Wave 3 | Wave 3 (`c83a844c`) | Test Pin (`+64 B` headroom) |
|---|---:|---:|---:|
| `PropertyTrack<f32>` | 104 B | 40 B (-61.5%) | `<= 104 B` |
| `PropertyTrack<[f32; 2]>` | 120 B | 56 B (-53.3%) | `<= 120 B` |
| `ShapeTracks` | 1,376 B | 288 B (-79.1%) | `<= 352 B` |
| `GeometryTracks` | 752 B | 432 B (-42.6%) | `<= 496 B` |
| `StyleTracks` | 616 B | 312 B (-49.4%) | `<= 376 B` |
| `TextTracks` | 880 B | 528 B (-40.0%) | `<= 592 B` |
| `EntityMeta` | 16 B | 16 B (0%) | `== 16 B` |
| `Timeline` | 9,408 B | 7,168 B (-23.8%) | `<= 7,232 B` |

Steady-state frame evaluation (`alloc_driver`, 10,000 frames cycling `(i % 100) * 0.01`, 60-actor scene):

- **`9b65be31` -> `6bd74e35` -> `c83a844c`**: Total `384,688,400 B (907,200 blk; 38,468.8 B/frame)` -> `44,208,400 B (187,200 blk; 4,420.8 B/frame)` -> **`0 B (0 blk; 0.0 B/frame, 0 B live/peak)`**.
- **Methodology note**: Because `scenario::frame_time(i)` repeats the same 100 timestamps after the 2,000-frame warmup, every measured frame in `alloc_driver` hits `frame_cache`; pooling `FrameCacheEntry`'s bounds buffer (`W1-EcsStopBleed`) together with CoW `Scene` eliminated the last per-hit heap allocations. Uncached / varying-time frame evaluation gains are instead reflected in Criterion (`evaluate_200_actors_no_cache` `-91.7%`, `stage__eval_total` `-34.8%`, `stage__sample` `-33.0%`, `geometry_rect_count_v1__animated_varying_time__256` `-84.3%`).

ECS build & clone (`ecs_alloc_driver`, 200 actors):

| Window / Metric | `9b65be31` | `6bd74e35` | `c83a844c` (HEAD) | vs `6bd74e35` |
|---|---:|---:|---:|---:|
| Build live | 9.80 MB | 4,023,802 B (10,296 blk) | 2,492,923 B (5,981 blk) | -38.05% B |
| Build churn (total) | 81.22 MB | 34,769,922 B (125,638 blk) | 20,627,856 B (102,323 blk) | -40.67% B |
| Clone live | 4.00 MB | 1,528,534 B (6,364 blk) | 568,326 B (2,526 blk) | -62.82% B |
| Run total | 85,219,525 B (149,759 blk) | 36,298,456 B (132,002 blk) | 21,196,182 B (104,849 blk) | -41.61% B |
| Peak (`t-gmax`) / `t-end` | 13,802,402 B (16,725 blk) | peak 4,999,294 B / `t-end` 5,552,336 B (16,660 blk) | peak 3,468,415 B (10,972 blk) / `t-end` 3,061,249 B (8,507 blk) | -44.87% `t-end` B |

### Hardware GPU (`c83a844c`), Web SDK size, and Chromium WebGPU

Native GPU (`ANIMATIX_REQUIRE_GPU=1 VK_ICD_FILENAMES=/run/opengl-driver/share/vulkan/icd.d/nvidia_icd.json __NV_PRIME_RENDER_OFFLOAD=1 cargo bench -p animatix --bench gpu`, RTX 4060 Vulkan):

| Demo workload | `6bd74e35` Median | `c83a844c` Median | 95% Median CI | Change |
|---|---:|---:|---|---:|
| `demo_frame/basics/01_shapes` | 2.3665 ms | 2.6490 ms | [2.4232 ms, 2.9128 ms] | +11.94% |
| `demo_frame/data/23_plot_kinds` | 1.2543 ms | 794.44 µs | [783.83 µs, 807.10 µs] | -36.66% |
| `demo_frame/gallery/dashboard_story` | 1.4581 ms | 761.55 µs | [747.14 µs, 780.02 µs] | -47.77% |
| `demo_frame/gallery/sorting_theatre` | 1.2171 ms | 740.10 µs | [726.70 µs, 769.65 µs] | -39.19% |
| `demo_frame/generation/28_generation_reactive` | 1.2934 ms | 1.0031 ms | [970.41 µs, 1.0470 ms] | -22.44% |
| `demo_frame/projects/fft_explain` | 833.59 µs | 736.72 µs | [722.02 µs, 747.68 µs] | -11.62% |

Web SDK (`tools/ci/ci.sh gate web-build`, build ID `cf362cd416e98d96080e5920514a5539b295eeb674f538f71732c3845cd29297`, `content-sync` exit 0, plus all 8 `web-ci` gates passed):

- `primary` Wasm: `8,986,631 B` (budget `9,000,000 B` — **only 13,369 B / 13.4 KB headroom remaining**; grew +56,326 B from `aa3fca4c`'s `8,930,305 B`, driven primarily by upstream spatial features + typed override dispatch codegen).
- `primary_gzip`: `3,458,937 B` (budget `3,500,000 B`), `font_gzip`: `2,740,964 B` (budget `2,900,000 B`), `sdk`: `16,766,828 B` (budget `17,500,000 B`), `site`: `36,891,921 B` (budget `58,000,000 B`, 71 HTML files).

Chromium hardware WebGPU (`web/tools/test/web-page-perf.mjs`, `/dev/multi-probe.html`, `nvidia/lovelace` RTX 4060, `fallback: false`, `--ozone-platform=x11`, 60 Hz display):

| Viewport / Visible | Frames (5s) | FPS | p50 | p95 | p99 | Max | long > 33 ms | First draw completed range |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| Natural (`1265×1336 @1.0`, 1 visible) | 301 | 59.96 | 16.7 ms | 16.8 ms | 16.8 ms | 16.8 ms | 0 | 1181.5–1402.7 ms |
| `WPP_ALL_VISIBLE=1` (`1440×5748 @1.0`, 4 visible) | 301 | 59.96 | 16.7 ms | 16.8 ms | 16.8 ms | 16.8 ms | 0 | 901.7–1102.7 ms |

## Third optimization wave: Wasm slimming, `modules_full` pipeline, & blended `RetainedPrefix` (`c83a844c` -> `27d521fd`)

Four zero-conflict streams landed cleanly on `main` at `27d521fd`:

1. **Wasm size hygiene (`d041b956`, merged `3ca31c18`)**: Set `log`/`tracing` `release_max_level_off` in `crates/animatix-web`, disabled `usvg` default features, moved `wgpu/parking_lot` and `fontdb/{fs,memmap,fontconfig}` to `not(target_arch = "wasm32")`, routed `wasm32` PNG encoding (`encode/raster.rs`) through `png` without linking `image`'s encoders into Wasm, trimmed/minified shader text and deduplicated the shared `EFFECT_HEADER` across portable effect WGSLs, replaced `taffy/grid` with direct prefix-sum grid track sizing and `gltf` with a self-contained GLB reader, converted `animatix_core::builtins::callable` to a static `CALLABLES` catalog, and enabled `wasm-opt --zero-filled-memory` in `web/tools/build/build-web.sh` + `web/tools/sdk.mjs`.
2. **Syntax/analyzer pipeline & Wasm trim (`f8caa005`, merged `9d3adbc8`)**: Type-erased `AstVisitor`/`AstFolder` and `walk` closures (`&mut dyn FnMut`), severed `format_core` from `animatix-syntax` diagnostics/`ParamInfo`/import formatting, shared the Chumsky parser graph per parse with first-token dispatch and an owned-token `include_tokens = false` path, added reverse `#` comment scanning and linear comment cursor attachment, and cut `ModuleGraph`/`typecheck` clones with pre-scans, leaf import stripping, `Cow` positional properties, and scoped undo journals.
3. **Timeline build speedups & Wasm compaction (`9da652c0`, merged `e1b31b77`)**: Stopped `referenced_roots` from wildcard-injecting built-in action targets (`fade_in`, etc.), shared `Value::Object` maps via `Arc<HashMap<..>>`, evaluated `Expr::Construct`/constant `let`/containers/built-in actions without full `build_eval_env` clones, seeded only referenced namespaces in `fn_eval`, returned `Cow<[Stmt]>` from speech keyframe lowering, outlined cold panic/sparse growth helpers, factored monomorphic track accessors, table-drove defaults/builtins/colorscheme, gated `#[inline(always)]` on `FastScalarExpr::eval` to native targets, and severed the last `animatix-web`-reachable `format_core` edge at `build/entry/validate.rs`.
4. **Depth-balanced blended `RetainedPrefix` (`a7cc19f2`, merged `94dca0b5`)**: Allowed balanced `Push`/`Pop` blend groups (such as `StageFloor`'s `blend: "screen"` background layers) inside the offscreen `RetainedPrefix`, falling back to a single direct pass only when the suffix contains a backdrop blend, with GPU pixel-parity tests in `crates/animatix-render/src/frame_gpu/retained_tests.rs` and `crates/animatix-render/tests/raster_reuse.rs`.

### Verified Web SDK sizes and CI status at `27d521fd`

`build_id`: `0f25580fde073fb30f3eabc49ee26be6da2f1cd240da9d0a61189b524ea1eca5` (`wasm_opt`: `Oz+strip-debug+strip-producers+converge+zero-filled-memory`):

| Artifact (`web-size-report.mjs`) | `c83a844c` | `27d521fd` | Budget | Delta / Headroom |
|---|---:|---:|---:|---:|
| `primary` Wasm | `8,986,631 B` | **`8,146,405 B`** | `9,000,000 B` | `-840,226 B` (`-9.35%`) / `853,595 B` left |
| `primary_gzip` | `3,458,937 B` | **`3,206,710 B`** | `3,500,000 B` | `-252,227 B` (`-7.29%`) / `293,290 B` left |
| `font_gzip` | `2,740,964 B` | `2,740,964 B` | `2,900,000 B` | `0 B` / `159,036 B` left |
| `sdk` | `16,766,828 B` | **`15,644,730 B`** | `17,500,000 B` | `-1,122,098 B` (`-6.69%`) / `1,855,270 B` left |
| `site` (71 HTML pages) | `36,891,921 B` | **`35,769,823 B`** | `58,000,000 B` | `-1,122,098 B` (`-3.04%`) / `22.23 MB` left |

- **CI gates**: All `tools/ci/ci.sh` gates across `shell=none`, `shell=nix`, `shell=web-ci`, and `content-sync` passed after merging onto `main` at `27d521fd`.
- **Deferred idle-host benchmark re-baseline**: Full idle-host Criterion `quick` (`--bench`/`--compare`), `dhat` allocation drivers, native RTX 4060 `--bench gpu`, and Chromium WebGPU measurements on the merged `27d521fd` tree were deferred because non-benchmark host background load remained active (`loadavg > 3.3`) at push time; per-stream spot measurements remain recorded in commits `f8caa005`, `9da652c0`, and `a7cc19f2`.

## Remaining directions

- **Idle-host re-baseline on `27d521fd`**: Capture clean idle-host Criterion `quick` (notably `full_pipeline/modules_full` and `components_source_full_v2`), `dhat`, native RTX 4060 `--bench gpu` (notably `demo_frame/basics/01_shapes`), and Chromium WebGPU numbers against `c83a844c` once the host is idle.
- **Arbitrary dynamic `Value` slot-table frame environment (`roadmap.md` §4)**: `FrameOverrides` + sparse `EnvInjectionPlan` moved `stage__build_frame_env` (`1,844.8 -> 938.9 ns`) and `filtered_frame_env__60_fixed_reads` (`13,405.2 -> 10,924.1 ns`), leaving arbitrary non-numeric dynamic `Value` lookups as future work if scenes exceed budget.
- **Dawn GPU-side capture & `video` export benchmark**: RenderDoc/Dawn capture on the browser-vs-native pass gap (`performance_evaluation.md` §3.7) and dedicated `cargo bench -p animatix --features video` runs remain open.
