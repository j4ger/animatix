# Animatix Architecture

## Overview

Animatix is a layout-first animation system with four core components:

1. **Parser** (Chumsky parser over a single lossless tokenizer) — Converts `.amx` source into an AST
2. **Timeline** — Compiles AST into animated property tracks
3. **Composition** — Orchestrates multi-scene timelines with transitions
4. **Renderers** (Vello/WGPU, PNG, Frame sequences) — Rasterizes evaluated scenes

## Contents

[0. Crate Layering](#0-crate-layering) · [1. File Processing Pipeline](#1-file-processing-pipeline) · [2. Data Structures](#2-data-structures) · [3. Runtime Evaluation](#3-runtime-evaluation) · [4. Layout System](#4-layout-system) · [5. Animation System](#5-animation-system) · [6. Rendering, Post-Processing & Video](#6-rendering-post-processing--video) · [7. Expression Evaluation & Reactive System](#7-expression-evaluation--reactive-system) · [8. Property System](#8-property-system) · [9. Non-Interpolatable Property Transitions](#9-non-interpolatable-property-transitions) · [10. Theme & Colorscheme System](#10-theme--colorscheme-system) · [11. Source Editing & GUI Boundary](#11-source-editing--gui-boundary) · [12. Module & Component System](#12-module--component-system) · [13. Analyzer & LSP](#13-analyzer--lsp) · [14. Primitive Architecture](#14-primitive-architecture) · [15. Multi-Scene Composition & Persistence](#15-multi-scene-composition--persistence) · [16. File Structure & Web SDK](#16-file-structure--web-sdk) · [17. Design Decisions (Current)](#17-design-decisions-current)

## 0. Crate Layering

Dependencies point one-way from consumers to lower layers:

```mermaid
flowchart BT
    core["animatix-core"]
    syntax["animatix-syntax"] --> core
    text["animatix-text"] --> core
    i18n["animatix-i18n"] --> syntax
    narration["animatix-narration"] --> text
    engine["animatix"] --> core
    engine --> syntax
    engine --> text
    analyzer["animatix-analyzer"] --> core
    analyzer --> syntax
    lsp["animatix-lsp"] --> analyzer
    render["animatix-render"] --> engine
    frontends["GUI / CLI / Web"] --> render
```

- `animatix-core` — capability vocabulary, `Effect` trait, identity types, icon glyphs, `RenderError`, and `builtins` (effect definitions, callable signatures, primitive identity cards).
- `animatix-syntax` — tokenizer, Chumsky parser, AST, `ModuleGraph`, formatter/write-back, symbol table, semantic diagnostics, strict static typechecker (`crates/animatix-syntax/src/typecheck/`), and property/type layer (derived from `animatix_core::builtins`).
- `animatix-text` — unified text shaping (`ttf-parser` + `rustybuzz`), pure-Rust OpenType `MATH` formula layout (`Fira Math`), and zero-regex syntax highlighting for `Code`.
- `animatix-i18n` — embedded Fluent interface and diagnostic translations (`en`, `zh-Hans`) for Rust frontends (depends on `animatix-syntax`).
- `animatix-narration` — native Rust narration synthesis, speech alignment, take caching, and chapter assembly shared by `animatix-cli` and `animatix-gui` (depends on `animatix-text`).
- `animatix` — engine: timeline, ECS world, build, evaluation, layout, persistence, and primitives. Its `renderer` module holds frame vocabulary only (`error`, `types`); evaluation emits a renderer-neutral `Scene` of owned `Draw` commands. `FilterBackend` carries engine types with no Vello/wgpu handles.
- `animatix-render` — GPU presentation: Vello/wgpu renderer core, `SceneRecorder` (`FilterBackend`), offscreen frames, transition compositing, and export encoders (FFmpeg CLI sidecar for MP4/WebM/MOV; pure-Rust `gif`/`image`/`png` crates behind `raster-encode`). One-way dependency: `animatix/src/` never names `animatix-render` (`animatix-render` is only a dev-dependency for export examples).
- `animatix-analyzer` / `animatix-lsp` — depend on `animatix-core` + `animatix-syntax`, keeping WGPU/Vello out of the LSP compile graph.

## 1. File Processing Pipeline

### Source ↔ AST

```mermaid
flowchart LR
    src[".amx File"] --> tok["Lossless Tokenizer"]
    tok --> parser["Chumsky Semantic Parser"]
    parser --> ast["AST (Expr, Stmt)"]
    parser --> fmt["to_source::stmts_to_source()"]
```

The AST is round-trippable (named args, namespace paths, receiver methods, local timeline plans). `parser::parse_source_complete` is the canonical parse entry point; the analyzer retains the token stream plus AST for positions, completions, hover, and references. Studio edits source directly in one text buffer (Inspector, preview, and timeline are read-only; see [GUI workbench](gui-workbench.md)).

### Module System

`ModuleGraph` resolves relative imports and built-in virtual `std/*` modules (`std/layout`, `std/diagram`, `std/media`, `std/fx`, ejectable locally via `animatix eject std/<module>`) and collects `pub` exports (components, values, type aliases, functions). Aliased imports expose public functions as `alias::fn`; component methods use `instance.method(...)` (cross-component calls require `pub fn`).

`LoadedProgram::expand_components()` and `FunctionContext::expand_scene(&scene)` return `Result<ExpandedProgram, ExpansionError>` atomically (depth budget 64; failures are retained in caches and stop builds). `ExpandedProgram` carries expanded statements, scene-scoped method registries, and the expanded function context passed via `BuildOptions::with_expanded`. Method templates retain their definition module and indexed-instance bindings; at frame time, pure method calls dispatch via entity-bound `MethodTableId` handles in `World` without label normalization or index parsing. `Timeline`, `Sequence`, and `Stagger` expressions carry their own instance scopes.

### Type Checking & Compilation

After module expansion, the strict static typechecker in `crates/animatix-syntax/src/typecheck/` validates component properties, callable arguments (`CallableDescriptor` for builtins/extensions and AST-derived user signatures, positional before named), homogeneous list literals, and strict `if`/`else` branch unification:

- **Error recovery (`Type::Error`)**: Invalid or unresolved expressions lower to the internal `Type::Error` recovery sentinel so diagnostics cascade cleanly without falling back to gradual `Any`.
- **Bidirectional closure inference**: Closure parameters infer concrete types from expected call-site or property context (for example, plot `func` closures infer `Num` parameters) rather than defaulting to `Any`.
- **Call-site monomorphization**: Unannotated non-`pub` module helper functions specialize per concrete call-site argument tuple up to `MAX_MONOMORPHIZATIONS_PER_FN` (8) instantiations per helper, with cycle guards against recursive monomorphization.
- **`TypedProgram` side-table (`crates/animatix-syntax/src/typecheck/typed_program.rs`)**: `check_program_typed` returns both diagnostics and a `TypedProgram` recording span-keyed expression types, module symbol types, monomorphized helper signatures, and error status for downstream compilation.

`BuildTarget::build_with_options(...)` detects `# SceneName` markers and returns either a single `Timeline` (`Timeline::build_with_options`) or a multi-scene `Composition` (`composition/`).

### Composition (Multi-Scene)

`Composition` builds per-scene `Timeline` instances, resolves `play` edges (falling back to declaration order, diagnosing cycles), and maps global time via `Composition::evaluate(global_time_s)` → `(scene_name, local_time_s, transition_blend)`. Presentation step commands and the `(old, next]` pause-crossing rule live in `composition::presentation`. Web, Studio, and native export share `TransitionPlan` and a batched GPU transition pass (suppressing matched FLIP actors in both sides, blending scene textures, drawing the floating overlay once). See [§15 Multi-Scene Composition & Persistence](#15-multi-scene-composition--persistence).

## 2. Data Structures

### Timeline and the ECS world

`Timeline` owns a dependency-free `World` of stable `EntityId`s and typed component stores, plus scene-level resources, layout state, and evaluation caches. Required and sparse component stores hold per-actor state; systems operate on entity IDs while labels remain at source, serialization, and UI boundaries. Per-actor snapshots are stored by component tier in `CarryBag`.

`docs/ecs.md` is the normative storage contract (store inventory, spawn/hierarchy rules, snapshots, component checklist, and structure gate); update `ecs.md` when the ECS model changes.

- Actors declared in local timeline plans carry an optional `PlanOwnership` component; persistent caller-owned containers exclude private plan actors from carry snapshots.
- A plot host's `CoordinateFrameComponent` is the sole source for hosted-child coordinate resolution; `{label}_x_domain`/`_y_domain`/`_padding` env entries are derived from it at build time for authored expressions only.

### Behavior Family Systems and Extension Adapter

Actor evaluation and build customization use `BehaviorId` (`RequiredStore<BehaviorId>`) indexing into `BehaviorRegistry`'s immutable `BehaviorDef` table:

- **8 Family Systems (`timeline/behavior/builtin/`)**: `shape`, `text`, `media`, `plot`, `container`, `effect`, `captions`, `annotation`. Built-ins execute through direct, unboxed function pointers (`EvaluateFn`, optional `BuildExtraFn`), eliminating dynamic dispatch on frame hot paths.
- **Extension Adapter**: External Rust primitives implement `Primitive` and register as `BehaviorSource::Extension(Arc<dyn Primitive>)`.
- **Tree Recursion**: `render_actor_node_by_id` retains hierarchical traversal for static subtree caching, transform/camera accumulation, and offscreen compositing order (`Filter`, backdrop filters, `Mask`).

### Orthographic & Perspective Model Spaces (`Space3D`)

`Space3D` places a local orthographic or perspective camera on the 2D canvas. Model-space entities sample rigid poses from `GeometryTracks` and compose through the ordinary hierarchy; `Plane` and face slots project 2D children via an affine map.

- **GPU depth path**: Web, Studio, and native export share a WGPU `Draw::Spatial` (`SpatialLayer`) path for boxes, orthographic and perspective spheres, cylinders/cones/frustums, `Torus`, `Extrude`, `Lathe`, 3D `Boolean`, round-ended strokes, arrows, curves, `SurfacePlot`, UV-textured `Mesh3D`, `Tube`, BSP-split intersecting planes, painter-ordered >64 planes, sortable mounted planes/face slots, and 4096-clamped layers (instanced 96-byte quads, fragment-evaluated sphere depth/normals, 64-texel aligned reusable attachments, tiled resolve for >1024 px layers).
- **Reference path**: Explicit `SpatialDepthMode::Reference` requests, GPU budget overflow, and Studio exact pixel picking (`SpatialHitMode::Pixel`) use the engine's CPU ray-intersection reference rasterizer.
- **Frame reuse**: Web playback retains the last presented draw list (skipping surface acquisition/draw when visibly identical) and caches stable leading 2D background prefixes and trailing foreground overlays around spatial layers.

See [model geometry and coordinate reference](space3d-design.md).

### PropertyTrack

```rust
struct PropertyTrack<T> {
    keyframes: Keyframes<T>,  // Zero-heap stack container (in `timeline/inline_keyframes.rs`) for 0-2 keyframes, spilling to SmallVec
    default_value: T,
}
```

## 3. Runtime Evaluation

```text
evaluate(time_s):
  1. clear scene & sample scene background color
  2. recursively evaluate root entities:
       accumulate transform and opacity
       if static subtree cached: blit cached scene
       else: evaluate node via BehaviorDef (direct fn ptr or extension adapter) & recurse
  3. emit renderer-neutral Scene (Draw commands)
```

`PropertyTrack::evaluate(time_ms)` brackets `time_ms` between adjacent keyframes, applies the stored easing, and interpolates via `Interpolate`.

## 4. Layout System

Animatix uses a **parent-driven layout system** with explicit escape hatches:

| Mode | Description |
|------|-------------|
| **Layout-managed** | Parent container owns placement (`Row`, `Col`, `Grid` via Taffy; `Stack` shares origin) |
| **Scene-relative** | `anchor: scene.top` + `offset`, or percentage `at: (50%, 60%)` |
| **Manual absolute** | `at: (1180, 80)` — direct authored placement (`Group` groups without layout) |

Layout consumes a dedicated `layout_size` track per child (seeded from shape geometry, measured glyph bounds, or image size); children without `layout_size` are excluded from admission. Setting `at`/`position` on a layout-managed child emits `AbsolutePositionOnLayoutManagedChild` — use `transform` for visual offsets inside managed layouts. Containers with animated children resample `layout_size` per frame automatically via per-container analysis, while static containers keep their build-time fast path (membership, `gap`, `padding`, `align`, `cols` stay build-time static).

## 5. Animation System

- **Keyframe timing**: Absolute (`#2s`), relative (`#+1s`, `#>`), and `Stagger` offsets.
- **Easing**: Standard scalar curves (`Linear`, `EaseIn`, `EaseOut`, `EaseInOut`, `Bounce`, etc.).
- **Path morphing (`timeline/morph/`)**: Re-declaring an actor at a later keyframe interpolates paths across 4 alignment levels (list → subpath → Bezier segment split → interpolation with `strategy: auto|match|fade`, `path_arc`, `stretch`). Text and vector tracks lazily memoize one aligned endpoint pair per actor (reset on edit or snapshot).

## 6. Rendering, Post-Processing & Video

### Vello Pipeline & Export

Evaluation produces a renderer-neutral `Scene`. `FrameGpu` rasterizes sparse strips with Vello GPU, executes built-in effects via fragment pipelines, and composites on the GPU. Web, Studio, and native export share the same frame encoder (submitting before reusing staging or overwriting effect uniforms). Web presents via WebGPU or WebGL2; native uses wgpu. Studio samples an `Rgba8UnormSrgb` view of its `Rgba8Unorm` target directly without a full-frame copy. Exports produce PNG/WebP (CPU RGBA buffer), pure-Rust GIF (`gif` crate with dirty-rect deltas), or MP4/WebM/MOV (pipelined `ReadbackRing` + FFmpeg sidecar muxing).

### Resource & Editor Host Boundaries

`resource_paths::resource_kind` classifies authored paths for native file reading and Web URL prefetch (media resolves relative to its declaring file; `Code` files and project fonts resolve relative to the project entry). Studio and Playground share `animatix-analyzer` for static diagnostics while keeping runtime/resource errors separate.

### Post-Processing (Filter)

`Filter` is a **compositing scope** that owns an ordered **effect chain** (`EffectChainTrack` lowered at build time in `timeline/build/effect.rs`). Effects are labeled children of the scope, **not** primitives, actors, or scene-graph nodes — avoiding `ActorField`/`PROPERTY_REGISTRY` entanglement and ensuring built-in effects work identically when `extensions: None`.

```animatix
bg: Filter {
  soft: Blur, radius: 40
  warm: ColorGrade, contrast: 1.15, saturate: 0.9
  img: Image, source: "photo.jpg", size: fill
}
#1.5s
bg.soft.radius = 24 [1.5s, ease: ease_out]
```

Built-in effects are unit structs implementing `Effect` (schema, WGSL passes, `pack`, `support`, and `is_translation_invariant()` for shelf-packed scratch-atlas coalescing of disjoint sibling `Filter` ROIs) registered once in `crates/animatix-core/src/builtins/mod.rs` (`EFFECTS`); adding a kernel is one file plus one `EFFECTS` entry. The parser's `effect_specs()` and `EFFECT_ALIASES` derive from the same table.

| File | Role |
|------|------|
| `primitives/filter.rs` | `FilterPrimitive` — container owning the chain |
| `animatix-core/src/effect.rs` | `Effect` trait, `EffectId`, parameter schema & uniform layout helpers |
| `animatix-core/src/builtins/effects/` | Built-in kernels (`Blur`, `ColorGrade`, `ChromaticAberration`, etc.) |
| `timeline/effects/track.rs` & `chain.rs` | `EffectChainTrack` (`DynTrack`-backed params), `EffectChain`, `EffectRegion`, `FilterBackend` |
| `timeline/build/effect.rs` | Lowers effect children into stages on the scope's chain |
| `animatix-render/src/frame_gpu.rs` & `effects_gpu.rs` | Records scopes, rasterizes region-sized targets, executes GPU passes |

- **On-demand & ROI**: Identity or disabled (`enabled: false`) chains draw children directly. Active scopes size their offscreen target to `content bounds ∪ support` (64-px quantized, or explicit `bounds: (x, y, w, h)`).
- **Content vs backdrop**: Content filters rasterize children into a region texture and composite in painter order; backdrop filters sample the padded live target and composite the clipped result beneath their children.
- **No CPU fallback**: Evaluation without a `FilterBackend` emits a diagnostic and skips effect passes. Filter child labels are scene-global (reusing a label re-parents with `duplicate-label`).

See [`docs/effects.md`](effects.md) for the normative pass, bind-group, uniform, and ROI contract.

### Video Input

Native hosts install a `VideoLoader` (`animatix-render`, backed by `ffmpeg`/`ffprobe` CLI sidecar processes with a bounded frame cache) on the asset cache; `AudioSegment` mixes trimmed clip audio via FFmpeg `-filter_complex`. Web hosts prepare metadata before building and supply RGBA frames from `<video>`. The `time_dependent` capability excludes video subtrees from static caching. See [video authoring](video.md).

## 7. Expression Evaluation & Reactive System

Build-time evaluation, `always` modifiers, stateful `evolve` steps, and plot closures share a unified strict-static-typed compiler and register VM pipeline:

- **Typed Arena HIR & Lowering (`crates/animatix/src/timeline/compiler/`)**:
  - `crates/animatix/src/timeline/compiler/hir.rs` defines the zero-`Dynamic` static type system (`HirTy`: `Unit`, `Scalar`, `Bool`, `Vec2`/`Vec3`/`Vec4`, `Str`, homogeneous `List*`, `Handle`), homogeneous `TypedList` storage, and arena-allocated `HirModule` nodes.
  - `crates/animatix/src/timeline/compiler/lower/` lowers expressions, statements, 2D constant-list `nested_consts`, call-site monomorphized `UserFn`/local `Closure` calls, branch-isolated `sum(list_map(...))` fused `ForList` accumulation, `ListMin`/`ListMax`, and compile-time builtin overloads (`builtins.rs`, `expr.rs`, `stmt.rs`) into statically typed HIR with no runtime type dispatch.
  - `crates/animatix/src/timeline/compiler/opt/` runs a 4-pass HIR optimizer (`optimize_module`): (1) topological and recursive-expression function inlining (`inline.rs`), (2) bounded static `for` loop unrolling up to `<= 64` iterations for `range`, `linspace`, and constant `TypedList` (`unroll.rs`), (3) constant folding, dead `If` pruning, FMA fusion (`a * b + c -> MulAdd`), and algebraic peepholes (`fold.rs`, run before and after unrolling), and (4) straight-line CSE (value numbering) and loop-invariant expression hoisting / LICM (`cse.rs`).
- **8-Byte Dual-Rail Register VM (`crates/animatix/src/timeline/vm/`)**:
  - `isa.rs` and `codegen.rs` compile `HirModule` into strictly 8-byte `#[repr(C)] Instr` instructions with monomorphic 1-byte opcodes and zero runtime type tags, splitting contiguous `f64` F-rail registers (`Scalar`, `Bool`, `Vec2`/`Vec3`/`Vec4`) from typed `ObjVal` O-rail registers (`Str`, `TypedList`, `Handle`).
  - Specialized executors serve each workload without boxing: `exec_scalar` (pure scalar fast path), `exec_batch4` (4-wide batch evaluation for curves/plots), and `exec_full` (full dual-rail execution with host I/O), bridged via `VmHost` (`host.rs`) and reused through `CompiledProgramCache` (`cache.rs`).
- **Compiled Modifier Runtime (`crates/animatix/src/timeline/modifiers/`)**:
  - `overrides.rs` (`FrameOverrides`), `host.rs` (`ModifierVmHost`), and `exec.rs` (`compile_timeline_modifiers`, `execute_compiled_modifier`) deduplicate identical `always` blocks across expanded instances, compile them at build time, and execute them per frame on the dual-rail VM against typed `(EntityId, PropertyId)` overrides (`always` wins over keyframe tracks).

Key language semantics:

- `Expr::Tuple` (`(x, y)`): fixed-size `Vec2`/`Vec3`/`Vec4` or heterogeneous tuple; `Expr::List` (`{a, b}`): homogeneous `List<T>`.
- Static `for` ranges unroll at compile time (`<= 64` iterations); `always` is stateless per-frame evaluation overriding keyframes (`always` wins over tracks).
- Stateful `evolve` blocks (`crates/animatix/src/timeline/evolve/`) compile onto the same HIR/VM pipeline to provide the explicit opt-in counterpart to stateless `always` for accumulated simulation state across timesteps.
- **Language promise**: For pure authored scenes, the frame at time `t` is a random-access function of source, time, and render dimensions.

## 8. Property System

### Actor & Slot Queries

`animatix_core::actor_query` resolves child insertion, property access, and supported actions from coordinate-domain slots (`Space3D` → model, `Plane`/face slots → surface, `Group` → inherited) and `ActorCaps`. `World::actor_query` adapts live state; syntax/completion supply source-local facts (`Unknown` defers diagnosis until resolved).

### Schema & `ReadSource`

- `animatix-core::property::PROPERTY_DESCRIPTORS` owns canonical name, applicability, `PropertyValueKind`, `AuthoredTypeHint`, access flags, and `doc_group` (`animatix-syntax` and `docs/properties.md` derive directly from it); strongly-typed `PropKey<T>` constants (`animatix_core::property::keys`) provide zero-string-lookup access to tagged plan slots.
- Actor-exclusive properties can be declared directly on the owning card's `PrimitiveInfo::own_properties` (paired with `Applicable::PrimitiveOwned` on the descriptor) and are unioned into schema, validation, and inspector applicability via `property_applies_to`.
- `animatix::timeline::property_registry::BINDINGS` pairs each descriptor with runtime `ValueType`, storage field (with concise `tagged!` shorthand for standard tagged properties), default, and `ReadSource`, joined into `PROPERTY_REGISTRY`.
- `ValueType::Sum` (`PropertyValue::Variant`) and `ValueType::Enum` give semantic properties (e.g. `legend`) generic storage, persistence, and animation; `type Alias = ...` resolves in the type environment.

`ReadSource` separates build-time write targets (`field`) from frame-time env reads:

| Variant | Meaning | Example |
|---------|---------|---------|
| `Field(f)` | Read from write target | `rotation`, `opacity` |
| `Alias(f)` | Group-handler write; read from `f` | `at` → `Position` |
| `Component { field, index, scale }` | Scalar component of Vec2 | `width` = `Size.x × 2` |
| `None_` | Not readable at frame time | `anchor`, `offset` |

`process_declaration_property()` and `process_assignment_property()` handle all writes, deferring compound properties to group handlers (`PositionBinding`, `VectorShapeState`, `PlotDomain`, `ContainerLayout`). `inject_property_into_env()` injects `INJECTABLE` properties via `EnvInjectionPlan`.

## 9. Non-Interpolatable Property Transitions

Types that cannot implement `Interpolate` (plot `func` closures, bar datasets, AST nodes, external resources) use a **parallel side-channel**: `Vec<YourTransition>` on the owning payload component (e.g. `PlotPayload::func_transitions`). At frame time, both `from` and `to` sources are evaluated independently and their *outputs* are blended by eased progress (or cross-faded for `blend: opacity`). When adding a new side-channel transition, include its end times in `World::max_keyframe_time(id)` and `World::has_any_keyframes(id)`.

## 10. Theme & Colorscheme System

Built-in bipolar themes (`studio`, `paper`, `chalk`, `blueprint`) and custom themes discovered from global/project `animatix.toml` and `themes/*.toml` (via `animatix-core::theme` and `ThemeCatalog`, with relative-axis neutral projection for omitted tokens) paired with `appearance` (`dark` | `light` | `auto`) provide 16 unified color tokens (`theme.color.*`), layout tokens (`theme.shape.*`), motion rhythm tokens (`theme.motion.*`), and a deterministic `color: auto` pool. Precedence (lowest to highest): hardcoded default → theme primitive defaults → token defaults → `color: auto` → explicit declaration → timed assignments → `always` overrides. Project scaffolding (`animatix init --template minimal|article|explainer|algorithm|architecture|code|derivation|metrics|mechanism-3d|shorts|square|narrated|launch`) pairs these themes with `std/*` virtual modules. Built-in and custom themes and tokens are specified in `docs/spec.md` §5 and Scene styles and roles.

## 11. Source Editing & GUI Boundary

The workbench is code-first: source text is the sole editing model, while preview selection, Inspector, and timeline are read-only review surfaces. Legacy GUI property/keyframe writers and the `source_edit/` AST-edit API have been retired. Explicit formatting uses `animatix-syntax`'s formatter ([Appendix A](spec.md#appendix-a-source-formatting-specification)).

## 12. Module & Component System

- `import "path"` flattens statements; `import "path" as name` creates a namespace (`name::export`).
- `pub component Name(param: default) { ... }` requires `pub` for cross-file visibility, prefixes nested labels per instance, supports external dotted assignment (`left.badge.color = red`), and fills `@slot` markers via `@slotname { ... }`.

## 13. Analyzer & LSP

`animatix-analyzer` shares I/O-free language intelligence (`ModuleGraph` in `SourceAccess::SourcesOnly` mode) between `animatix-gui`, `animatix-web`, and `animatix-lsp` (`tower-lsp`). Capabilities include context-aware completions, signature hover, goto-definition, document/workspace symbols, references, scope-aware rename, spelling quick-fixes, semantic tokens, formatting, diagnostics, live unsaved-buffer cross-file refresh, and `workspace/didChangeWatchedFiles` refresh.

### Layering & Diagnostic Contract

- **Single-source metadata**: built-in types, properties, spatial roles, and callable signatures come from `animatix-core`; extensions bridge via `ExtensionManifest` so `animatix-analyzer` never depends on the `animatix` runtime crate.
- **Shared frontend**: `animatix-syntax` supplies the lossless tokenizer, recovering parser (`parse_tokens_complete`), parser-recorded lexical `Occurrence`s, `semantic_diagnostics`, and `typecheck::TypeEnv`, preventing compiler-vs-editor drift.
- **Unified diagnostic pipeline**: `queries.rs::compute_diagnostics` gathers all passes (parse, semantic, callable, duplicate, unresolved, lexical, motion/icon lints in `motion_lints.rs`, and lazy `OnceLock` type diagnostics) and applies `diagnostics::filter_diagnostics` once at the end, using the closed `AnalyzerDiagnosticCode` registry so `// lint-disable` and parse-error line noise suppression stay consistent across every pass.
- **Cross-file workspace**: `Workspace` reloads evicted dependents on `upsert_source_and_evicted` so queries are independent of file registration order, reads parsed imports from `ModuleGraph::file_imports` (with token-level fallback only on syntax errors), and is mutated in place by `animatix-lsp` while propagating unsaved edits to open transitive dependents via `Analyzer::merge_import_symbols_with_overrides`.

### Architecture Decision: Shared Frontend vs. Salsa / Rowan CST

Unlike `rust-analyzer`, `animatix-analyzer` intentionally uses a shared compiler frontend (`Vec<Token>` + recovering AST + `Occurrence`) with hand-rolled keystroke fast paths (trailing trivia skip, comment/whitespace-only skip, lazy `OnceLock` typechecking) rather than an independent lossless CST (`rowan`) and incremental query database (`salsa`). For typical `.amx` scenes (tens to hundreds of lines), full keystroke rebuilds stay sub-millisecond with zero compiler-editor semantic drift. Revisit this boundary only if either trigger is crossed: (1) grammar nesting complexity makes `completer/context.rs` token scanning brittle to maintain, or (2) large multi-file component libraries push cross-file edit latency past ~10 ms.

## 14. Primitive Architecture

### Identity, Capabilities & Dispatch

- **Identity** is the authored type name (`World::actor_type`, `EffectId`) — no identity enum to extend when adding primitives or effects.
- **`PrimitiveInfo` & `PrimitiveArchetype`**: Each built-in card in `animatix_core::builtins::CATALOG` carries its mutually exclusive `PrimitiveArchetype` (`Shape`, `Text`, `Plot`, `Connector`, `Media`, `Container`, `Generic`), `PrimitiveCapabilities`, and actor-exclusive `own_properties`.
- **`ActorCaps`** is a `Copy` capability projection derived once at `spawn`/`set_identity` from `PrimitiveInfo` via `caps_from_info` (shared by built-ins and extensions). Frame-time checks are direct field reads (`caps.is_effect_scope()`, `caps.layout_container`, `caps.text`).
- **Current dispatch paths** (pinned by tests in `timeline/tests/build/graph.rs`, `primitives/tests.rs`, `primitives/registry.rs`):

| Concern | Entry point | Notes |
|---|---|---|
| Per-actor drawing | `BehaviorDef` family dispatch | `scene_eval::evaluate_node` dispatches; `Primitive::evaluate` is the extension adapter. |
| Child rendering | `ChildProcessing` capability dispatch | `scene_eval::render_node_children` routes content/backdrop filters, `Mask`, `Captions`, or generic children to `Timeline` helpers. |
| Mask clip geometry | Child `BehaviorDef` evaluation | Evaluates clip child, collects path commands, composes transforms. |
| Identity | `World` components | `World::actor_type` + `BehaviorId`; no per-actor aggregate struct or cached primitive handle. |

- **Accepted boundary**: Container strategy bodies (`Filter`, `Mask`) deliberately live in `Timeline::render_*_children_ctx` (`timeline/scene_eval/containers/`), keeping `&mut Option<&mut dyn FilterBackend>` out of the `primitives` layer. Deferred primitive abstraction gaps (G1–G6) are tracked in [`roadmap.md`](roadmap.md#extension-follow-ups-primitive-abstraction-gaps).

### Adding a New Built-In Primitive

1. Add an identity card (`PrimitiveArchetype`, capabilities, and any actor-exclusive `own_properties`) to `crates/animatix-core/src/builtins/catalog/info_impl.rs` and append it to `CATALOG`.
2. Implement behavior in `crates/animatix/src/primitives/` and its family system in `crates/animatix/src/timeline/behavior/builtin/`, appending a `builtin!` symbol-paired row to `BUILT_INS` (row index defines stable `BehaviorId` order; `registry_matches_primitives` pins 1-to-1 pairing with `CATALOG`).
3. Append any new properties to `PROPERTY_DESCRIPTORS` (append-only: `PropertyId` is the row index; set `doc_group`, and `Applicable::PrimitiveOwned` when listed in `own_properties`) and matching runtime rows to `BINDINGS` (using `tagged!` for standard tagged properties).
4. Update `docs/primitives.md` and `docs/spec.md`, refresh generated docs via `cargo xtask sync-docs --write`, and add rendering/hit-region tests.

**Grouping rule**: Same property schema + same rendering path (only sampling differs) → one primitive with `kind` (e.g. `PlotCurve`). Different schema or rendering → separate primitive (e.g. `VectorField`, `NumberPlane`).

### Callout Geometry & Modifier Specialization

- `timeline/callout_geometry.rs` computes targeted `Callout` attachment geometry via `Timeline`'s `TargetResolver`; missing targets emit `CalloutTargetNotFound` at build time.
- Static named actor points fold after hierarchy finalization; dynamic/camera/override targets sample live.
- Modifier lowering produces statically typed `HirModule` programs (`crates/animatix/src/timeline/modifiers/exec.rs`); each build runs the shared 4-pass optimizer (inlining, bounded `<= 64` unrolling, constant folding/FMA/peepholes, CSE/LICM) and emits 8-byte dual-rail VM bytecode executed via `ModifierVmHost` and `FrameOverrides` while keeping frame-override writes immediately observable.

## 15. Multi-Scene Composition & Persistence

- `# SceneName` declares scenes; `play SceneName [transition, duration]` declares edges. Shared prelude (`import`, `pub let`, top-level `config`) prepends to each scene; scene-scoped config keys (`theme`, `appearance`, `duration`) override prelude, while composition-scoped keys (`canvas_size`) warn.
- Diagnostics: `DuplicateSceneName`, `PlayTargetNotFound`, `PlayCycleDetected`, `MultiplePlayTargets`, `OrphanScene`, `InvalidConfigValue`.
- **Persistence (`timeline/persistence/`)**: After topological sort and first-pass builds, `composition::build::timing::resolve_timing` walks scenes in order, builds a `CarryBag` of single-keyframe per-tier snapshots at each predecessor's exit time, and rebuilds successors via `inject_carry_bag`. Carried layout children re-root to `Absolute` world coordinates; `AutoColorComponent` slots and `CoordinateFrameComponent` frames are preserved; persistence is sticky until `remove`. See [`docs/ecs.md`](ecs.md#5-snapshots-and-serialization) for per-tier snapshot rules.
- Persistence diagnostics: `PersistIgnoresDuration`, `PersistLayoutManagedChild`, `PersistTargetNotCarried`, `CarryAmbiguousPredecessor`, `PersistAfterRemove`.

## 16. File Structure & Web SDK

```text
crates/
├── animatix-core/         # Shared vocabulary, Effect trait, built-in catalog
├── animatix-syntax/       # Tokenizer, Chumsky parser, AST, module graph, typecheck, formatter, walk
├── animatix-text/         # Pure-Rust text shaping, OpenType MATH, Code highlighting
├── animatix-i18n/         # Embedded Fluent interface & diagnostic translations (en, zh-Hans)
├── animatix-narration/    # Native Rust narration synthesis, alignment, take caching, chapter assembly
├── animatix/              # Engine: timeline, ECS world, composition, primitives, frame vocabulary
├── animatix-render/       # GPU presentation: Vello/WGPU core, filters, transitions, encoders
├── animatix-analyzer/     # Shared I/O-free language intelligence (depends on animatix-core + animatix-syntax)
├── animatix-lsp/          # LSP server (tower-lsp)
├── animatix-cli/          # CLI binary (`animatix`)
├── animatix-gui/          # Desktop workbench (eframe/egui)
├── animatix-web/          # wasm32 playback driver + `<amx-player>` glue
└── eparts/                # Themed egui widget framework
```

- **Shared walk layer (`animatix-syntax/src/walk.rs`)**: Provides visitor-based AST traversal (`walk_stmts`, `walk_expr`); value-returning and owned-transform passes (`format_expr`, `infer_expr_type`, `expand_components`) use guardrail tests for variant coverage.
- **Unified Web SDK**: Ships as one package (`runtime-manifest.json`, ESM entry, unified `animatix_web_bg.<build_id>.wasm` with all built-in capabilities, and on-demand gzipped fonts from `web/fonts`), verified by `sdk.mjs verify` and `runtime_build_id()`. The Astro site creates players on poster click or Playground Run, retains posters until `amxready`, tries WebGPU then WebGL2, and treats loads/updates as generation-scoped transactions (`setVars()` debounces and settles batched promises; failed in-place builds keep the last committed document). See [Animatix Web](../web/README.md).

## 17. Design Decisions (Current)

- **Frontend**: One lossless tokenizer (`crates/animatix-syntax/src/token/`) feeds parser, analyzer, LSP, and GUI.
- **Evaluation & IR**: `Value::Closure` snapshots only the build-time override layer (`CapturedEnv`); nested plot blends flatten to O(N) weighted sums (`flatten_blend`); `Value::NativeFn` is non-serializable by design; loop variables clear safely because closures capture at creation.
- **Plot & Graph**: `GraphScaleConfig` (domain/scale) is static while `GraphGeometry` (`size`/`at`/`padding`) is dynamic; `graph.map`/`map_inverse` read dynamic geometry from frame env; `func` transitions blend outputs per sample.
- **Persistence**: `persist`/`remove` are ordinary `Expr::Call` plan expressions; carried colors bake RGBA while keeping auto-color slot indices.
- **Text & Charts**: Text content changes interpolate cached glyph paths with `Fade` (typography changes recompile glyphs); `BarChart` uses `{...}` brace lists.
- **eparts**: Runtime theme is `Copy` in egui Memory (`eparts::theme(ui)`); colors live only in tokens (no core gradients); density scales spacing/control dimensions (`Compact` = 0.875 rounded once); overlay ladder is `Dialog < Popover < Tooltip`.
- **GUI Shell**: Destructive document replacements route through one Save/Discard/Cancel dialog (`pending_action`); keyframe identity is scene-qualified `KeyframeId { scene, actor, property, time_ms }`; canvas/property mutations are disabled at the command boundary.

*For language details, see [`spec.md`](spec.md). For work items, see [`roadmap.md`](roadmap.md).*
