# Animatix Roadmap

Canonical source of truth for **remaining** work. Completed, resolved, and
closed work lives in git history — do not re-add it here.

## Delivery Plan (Planned, Not Scheduled)

| Priority | Milestone | User outcome | Dependency |
|---|---|---|---|
| P0 | First-run project and video delivery | Install, create an independent project, preview, and export a narrated MP4 without Rust or a repository checkout | Cross-platform packaging/encoding acceptance |
| P0 | Reliable editing and language behavior | Format, edit in the GUI, and animate documented properties without unexplained source or visual changes | Runs alongside first-run work |
| P2 | Video footage & workbench acceptance | Validate `Video` clips and workbench workflows across distributed desktop packages and web runtimes | Stable media/export contract; real-device acceptance |

### P0 — First-run delivery & editing reliability
- **Desktop acceptance:** Exercise release artifacts (Linux AppImage, macOS `.dmg`, Windows portable single-file `.exe`) on clean machines without developer SDKs to install, run `animatix doctor --install`, create an external project, preview, and export a 30s narrated MP4 without Rust.
- **Narration/caption timing acceptance:** Validate one shared cue/time source for captions, scene holds, and recorded audio across holds, boundaries, and forward/reverse seeks on an actual output device.
- **Workbench source write-back (policy):** Keep the workbench source-only; require comment-preserving diffs before any timeline write-back.

### P2 — Video footage & workbench acceptance
- **Video acceptance:** Validate the [Video actor](video.md) in distributed desktop packages (real-time playback, audible seeking, decode/cache memory) and measure mobile/long-clip seek and transfer costs on web.
- **Workbench acceptance:** Verify audible preview/seeking and narration sync on a real audio device; run Windows/macOS acceptance and screen-reader verification.

## Known Engine Bugs & Design Gaps

| Area | Issue | Notes |
|---|---|---|
| Effects / `Mask` | Overlapping backdrop scope merging | Backdrop reads live target sequentially (no automatic union merging across overlapping `BackdropBlur`/`BackdropColorGrade` scopes). Trigger only if real GPU traces show overlapping backdrop copy bottlenecks. |
| `Code` | Standalone per-role syntax palettes & `.tmTheme` | `HighlightPalette` already derives per-role colors from active `theme.color.*` tokens (including custom TOML themes). Standalone per-role overrides and `.tmTheme` import remain deferred until authors need code colors decoupled from scene themes. |
| `evolve` / Physics | Higher-order adaptive stepping & event root-finding | Follow-up: `rk45` Dormand–Prince adaptive step control and sub-step collision zero-crossing root-finding for stiff ODEs and fast contacts in `evolve` blocks (beyond current fixed-step `rk4`/`verlet`). |

## Governance & Architecture Follow-Ups

### Structure gate (active)
Governed by [`ecs.md`](ecs.md#7-structure-gate): `gate_structure` in `tools/ci/ci.sh` runs `tools/quality/structure.sh` (failing on a production file >1500 lines, tests >2000, a production function >250 lines, tests >300, or any stale row in `tools/quality/function-size-allowlist.tsv`, currently at 0 rows), `tools/quality/analyzer-guardrails.py`, and zero-exception `tools/quality/ecs-guardrails.py` (5 invariants blocking raw effect/actor/transition/property-list drift).

### Extension follow-ups (primitive abstraction gaps)
Current dispatch paths and accepted boundaries live in [`architecture.md`](architecture.md). Only pursue these gaps when driven by a concrete extension, feature, or profile — not for purity:

| # | Gap | Current state | Ideal (if pursued) |
|---|---|---|---|
| G1 | Build side not unified | Built-in lowering lives in `BehaviorDef` family `build_extra` under `crates/animatix/src/timeline/behavior/builtin/` and `crates/animatix/src/timeline/build/actor/`; `Primitive::build` is the extension path. | Each primitive's `build()` owns its logic; shapes/containers route through the trait. |
| G2 | Property system is partly kind-centric | `PropertyFlags` in `crates/animatix-core/src/property.rs` owns SSOT shared sets (`COMMON`, `INSTANCE_FORWARDED`, `COUPLED_TRANSFORM`) and `PrimitiveInfo::own_properties` / `Applicable::PrimitiveOwned` handle actor-exclusive properties; remaining gap is `Applicable::includes` and runtime defaults in `crates/animatix/src/timeline/property_registry/` and `crates/animatix/src/timeline/property_engine/`. | Shared applicability and runtime defaults declared on the primitive; `kind` reduced to an internal cache key. |
| G3 | Overlapping taxonomies | `ActorCaps` and `PrimitiveArchetype` are in place and zero-exception guarded by `tools/quality/ecs-guardrails.py`, while `ShapeKind`, `ActorCategory`, `PrimitiveCategory`, `ChildProcessingKind`, and `PrimitiveFamilyDescriptor` remain mutually mapped. | One capability description per primitive with derived views. |
| G4 | Shape semantics partly outside trait | `vector_shape_uses_custom_path`, `vector_shape_exposes_tip_size`, and `vector_shape_is_arrow` live as `ShapeType` free functions in `crates/animatix/src/timeline/shapes/defaults.rs`. | Shape behavior on the primitive (or `ShapeType` as a primitive view). |
| G5 | Fixed child strategy enum | `ChildProcessingKind::{Generic,Filter,Backdrop,Mask,Captions}` is a closed set. | Keep as-is pending a concrete extension need. |
| G6 | Fixed `RenderCommand` ABI | `#[non_exhaustive]` enum with manual `execute`/`execute_for_picking`/`local_bounds` dispatch in `crates/animatix/src/primitives/commands.rs`. | Extensible draw primitives if extensions need custom commands. |

Recommended order if pursued: **G2 → G1 → G3/G4/G6** (opportunistic); keep **G5** as-is.

### Review workflow follow-ups
- Collect reproducible human review notes tied to source, actor, time, and frame.
- External/on-device AI critic and review dataset export remain deferred until human review yields reusable evidence with stable source and frame identities.

## Browser & Web Playback Performance

Method and baselines live in [`performance_evaluation.md`](performance_evaluation.md). Pin `set_render_scale` and prefer `web/dev/perf-probe.html` for A/B comparisons.

| Item | Scope | Status |
|---|---|---|
| Hardware page & multi-player cadence | Re-run `web/tools/test/web-page-perf.mjs` and 1/3/6-player fixed-raster measurements on weaker hardware and after rendering changes; validate real-rAF cadence on real GPU hardware. | Needs weaker-hardware / post-change runs |
| Rich-content startup attribution | Profile preparation and font loading with paired startup/long-task measurements before changing concurrency. | Measurement first |
| Attribute GPU-side Web vs native gap | Narrowed away from fill rate, present blit, and pass count; sits inside Dawn's dispatch/barrier handling + per-frame upload (~0.22 ms/MB). Needs RenderDoc or Dawn trace capture. | Not started |
| Post-`wasm-opt` `-O2`/`-O3` shipping budget check | Host V8 `simd128` micro-benchmarks show 1.24–2.50× faster CPU frame evaluation at `opt-level=3` (+13.2% pre-`wasm-opt` gzip); verify post-`wasm-opt` primary gzip size (`ANIMATIX_WEB_FAST_PACK=0`) against the 3.5 MB budget in `nix develop .#web-build` before switching `web/tools/build/build-web.sh` off `-Oz` or applying per-crate `opt-level=3`. | Needs post-`wasm-opt` size check |
| Scale-animated `Filter` browser A/B | Re-run browser A/B for `FilterBackend::set_raster_scale` and `EffectParamUnit::Pixel`. | Needs browser A/B |
| Hardware WebGPU backdrop & mixed-capability smoke | Measure backdrop filter timing ([smoke fixture](../web/dev/vello-gpu-backdrop.amx)) and mount mixed plain/`Text`/`Math`/`Code`/`Image`/`Svg`/raster players on one page under hardware WebGPU. | Open |
| Fixed per-embed frame cost & non-disjoint filter chains | Remaining per-embed fixed overhead and non-disjoint filter chains beyond `FilterAtlas` ROI coalescing; needs hardware re-measurement on Intel UHD 770 on a current multi-scope effects fixture. | Not scheduled |

### GPU-less Dev-Container Performance Estimation (Evaluate in Container)
In dev containers without hardware GPUs, direct software-raster (`SwiftShader` / `Lavapipe`) `gpu_drain` timings distort fragment-heavy `Blur`/`Bloom` scenes by ~20–72× and invert real-GPU bottleneck ordering:
- **Container browser SwiftShader discipline**: Use `web/tools/bench-wasm-exec.mjs` (`bench-wasm-simd.sh --exec`) for host V8 `wasm32+simd128` CPU build/eval A/Bs, and when running headless Chromium + SwiftShader in containers, evaluate only `cpu_submit_ms`, startup/build timings, `wasm_memory_bytes`, and `FrameDedup` hit rates — never use SwiftShader `gpu_drain` / `batch_ms` for GPU performance ranking.

## Release validation still requiring live evidence

The release process requires an explicitly chosen version and tag with finalized release notes at `docs/releases/<version>.md` (see [Prepare a versioned release](contributing.md#prepare-a-versioned-release)).

- Validate the next authorized versioned release end to end (tag identity, release notes, artifacts, publication) and verify downloaded native binaries on target platforms (including Linux portability outside Nix).
- Compare published site and SDK manifests with release source identity; verify Vello GPU packages and Web SDK on remaining target platforms while keeping previous immutable builds for rollback.

## Engine Performance Backlog

- **Text shaping & layout (trigger-gated):** Measure cache misses, dynamic wrapping, grouped `Math` compilation, and precomputed line clips for stable kinetic text if a real scene regresses past existing fast-layout paths.
- **GPU procedural curves & chart strips (trigger-gated):** Benchmark GPU curve evaluation vs CPU sampling (`crates/animatix/src/timeline/plot/` & `crates/animatix-render/src/instanced_line.rs`, currently unreferenced in production) on dense animated fixtures before integrating or pruning.
- **GPU `Heatmap` scalar-field evaluation (low-priority renderer fast path, non-general):** CPU `FastScalarField` evaluation (`crates/animatix/src/timeline/build/plot/fields.rs`) is row-parallelized and remains the canonical deterministic evaluator; do **not** expose general-purpose GPU expression evaluation or GPU→CPU readbacks in the ECS timeline layer. Only if interactive 60fps high-resolution (`>= 256×256`) live preview becomes a bottleneck, lower pure `HirModule` 2D scalar fields (`crates/animatix/src/timeline/compiler/hir.rs`) to a renderer-internal WGSL fast path with a GPU colormap LUT texture and seamless CPU fallback.
- **In-frame parallel root-subtree evaluation (trigger-gated):** Deferred until evaluate-only CPU cost approaches a few milliseconds (current `tools/quality/cpu-budget.json` ceilings sit at 0.17–1.45 ms); requires `World: Sync` and per-thread scratch caches.
- **Timeline storage & `frame_env` tail items (trigger-gated):** Cold track extras (`GeometryExtras`/`StyleExtras`) and direct `(EntityId, PropertyId)` fast-path reads are already in place; only split `GeometryTracks`/`StyleTracks` into sparse components if they exceed 30% of live heap bytes, move `shape_memos` off `World` if profiling shows material per-entity overhead, or slot-lower remaining dynamic `Value` reads if `build_frame_env` dominates a real scene.
