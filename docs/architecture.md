# Animatix Architecture

## Overview

Animatix is a layout-first animation system with four core components:

1. **Parser** (Chumsky parser over a single lossless tokenizer) — Converts `.amx` source into an AST
2. **Timeline** — Compiles AST into animated property tracks
3. **Composition** — Orchestrates multi-scene timelines with transitions
4. **Renderers** (Vello/WGPU, PNG, Frame sequences) — Rasterizes evaluated scenes

---

## 0. Crate Layering

The principal rendering and tooling dependencies point from consumers to their
dependencies.

```
animatix-syntax → animatix-core
animatix-text → animatix-core
animatix → animatix-core + animatix-syntax + animatix-text
animatix-lsp → animatix-analyzer → animatix-syntax
GUI / CLI / Web → animatix-render → animatix
```

- `animatix-core` defines the capability vocabulary, effect trait, identity
  types, icon glyphs, and `RenderError`. Its `builtins` module owns the
  effect definitions, callable signatures, and primitive identity cards.
- `animatix-syntax` — the language front-end: tokenizer, parser, AST, module
  system, source write-back, symbol table, semantic diagnostics, and the
  property/type layer. Its contract tables derive from `animatix_core::builtins`.
- `animatix-text` provides unified text shaping (`ttf-parser` + `rustybuzz`),
  pure-Rust OpenType `MATH` formula layout (`Fira Math`), and lightweight
  zero-regex syntax highlighting for `Code`.
- `animatix` — the engine: timeline, build, evaluation, layout, persistence,
  the plugin host, and primitive behaviour. Its `renderer` module holds only
  frame vocabulary (`error`, `types`, `text`). Evaluation emits a
  renderer-neutral `Scene` containing owned `Draw` commands. The
  `FilterBackend` seam carries engine types and no Vello or wgpu handles.
- `animatix-render` — the GPU presentation layer: Vello/wgpu renderer core,
  the scene recorder that implements the engine's `FilterBackend` trait,
  offscreen frames, transition compositing, and the export encoders (including
  FFmpeg video behind the `video` feature). The dependency is **one-way** —
  the engine only defines the `FilterBackend` seam; it never names this crate
  in `src/` (the `animatix-render` edge in the engine's manifest is a
  dev-dependency for the export-path examples).
- The analyzer and LSP resolve author-visible metadata through core and syntax
  without loading the engine.

---

## 1. File Processing Pipeline

### Source ↔ AST

```
.amx File → Chumsky semantic parser
         ↓
     AST (Expr, Stmt hierarchy)
         ↓
     to_source::stmts_to_source()  (re-serialization for GUI write-back)
```

The AST is round-trippable, including named call arguments, namespace paths,
receiver methods, and local timeline-plan expressions. Source write-back keeps
those structures as AST nodes and formatting normalizes their surface syntax.
The GUI workbench edits source through its code editor; the Inspector, preview,
and timeline are read-only review surfaces. `parser::parse_source_complete` is
the semantic parse entry point used by module loading and the runtime
(`parse_source`/`parse_source_with_occurrences` expose narrower views of the
same parse). The analyzer keeps the token stream plus AST for positions,
completions, hover, and references.

The full source editor draws cells around scene and timing headers. Absolute keyframes use a diamond, relative keyframes add a leading stroke, and the active marker uses the timeline playhead color. Line numbers refer to the AMX file,
including when lines wrap in a narrow pane. Alt+Up and Alt+Down move the caret between headers.
Click the gutter marker to seek a built cue. The filled marker follows the preview.
Typing, selection, find and undo span the entire file.

### Module System

The `ModuleGraph` manages file dependencies, resolves relative paths, and
collects `pub` exports: components, values, type aliases, and top-level
functions. An aliased import exposes a public function as `alias::function`;
private sibling functions remain in the defining module's function scope.
Component methods use `instance.method(...)` and cross-component calls require
`pub fn`.

`LoadedProgram::expand_components()` and `FunctionContext::expand_scene(&scene)`
return `Result<ExpandedProgram, ExpansionError>`. Expansion is atomic: a failure
returns structured diagnostics, not a partial or apparently successful empty
program. Hosts stop before building failed expansion and retain failures in their
expansion caches so a cache hit cannot hide an error. The guarded component depth
budget remains 64; this is not unlimited recursive-component support.

Successful expansion produces an `ExpandedProgram`: the expanded statements plus
method registries for unscoped instances and for each named scene. Hosts pass
that object through `BuildOptions::with_expanded`; it also carries the function
context compiled over expanded module statements. When a caller supplies an
unexpanded context, apply `with_expanded` after it so the expanded context is
used. The composition builder selects the exact scene's registry for its
timeline build. A method template keeps its definition module and
indexed-instance binding so normal function lookup and array specialization
still work after expansion. These registries resolve names during the build;
frame-time pure method calls use entity-bound callable handles with the instance
index already specialized. The owning entity stores its method-table handle in
`World`; the immutable callable registry is shared scene metadata. No frame-time
actor-label normalization or instance-index parsing is needed. `Timeline`, `Sequence`, and
`Stagger` expressions also carry their own instance scopes, so equal labels in
separate plan values do not collide.

### Type Checking

After parsing and module expansion, the gradual type checker validates
component properties and callable arguments against one signature model.
Standard and extension signatures come from `CallableDescriptor`; user
functions contribute AST-derived parameter signatures. Positional arguments
must precede named arguments. Unannotated user parameters accept any value, and
an optional function result annotation checks the inferred result. The checker
produces type diagnostics shared by CLI and LSP.

### Timeline Compilation

`BuildTarget::build_with_options(...)` is the compilation entry for both shapes: it detects `# SceneName` markers and returns either a `Timeline` or a `Composition`. Underneath, `Timeline::build_with_options(...)` is the one lowering pass; `Composition` orchestrates one such build per scene.

### Composition (Multi-Scene)

The `Composition` type in `composition/` manages multiple scenes:

- **Build**: Extracts scenes from AST, builds per-scene `Timeline` instances, resolves `play` edges
- **Time mapping**: `Composition::evaluate(global_time_s)` → `(scene_name, local_time_s, transition_blend)`
- **Edge resolution**: Follows explicit `play` edges; falls back to declaration order
- **Cycle detection**: Reports diagnostics on `play` edge cycles
- **Routing**: `BuildTarget` enum automatically detects single vs multi-scene and dispatches

Presentation step commands and the forward pause crossing rule `(old, next]`
live in `composition::presentation`. Studio and Web provide their own
clock, looping, and controls; the transport decision comes from the engine.

Web preview, Studio preview, and native export share the renderer's
`TransitionPlan` and batched GPU pass: sample the composition clock, suppress both copies of
matched actors, blend the scene textures, and draw the floating overlay once.
The hosts still own surface presentation and export readback. Studio projects
transition actor bounds into the displayed frame, using the compositor's
eased progress, source visibility, wipe feather, and push/zoom geometry. Point
picks test iris and clock coverage at the pointer; marquee keeps its visible
centre rule. Actor boxes and guides remain approximate, not pixel-accurate
silhouettes. Floating FLIP actors participate only when painted and retain
frontmost picking priority.

See [§16 Multi-Scene Composition](#16-multi-scene-composition) below.

---

## 2. Data Structures

### Timeline and the ECS world

`Timeline` owns a dependency-free `World` of stable `EntityId`s and typed
component stores, plus scene-level resources, layout state, and evaluation
caches. Required and sparse component stores hold per-actor state; systems
operate on entity ids, while labels remain at source, serialization, and UI
boundaries. Per-actor snapshots are stored by component tier in `CarryBag`.

`docs/ecs.md` is the normative storage contract: it lists the component stores,
explains spawn/hierarchy and snapshot behavior, and defines the component-change
checklist and structure gate. This overview intentionally omits that inventory;
update `ecs.md` when the ECS model changes.

Actors declared in local timeline plans carry an optional ownership component.
Their spatial parent remains the ordinary scene hierarchy; ownership only
controls identity and the persistence boundary. A persistent caller-owned
container excludes private plan actors when producing its carry snapshot.

The plot host's `CoordinateFrameComponent` is the sole source for a hosted
child's coordinate resolution. `{label}_x_domain`, `_y_domain`, and `_padding`
env entries are derived from it at build time for authored expressions; build
and rebuild paths do not fall back to those values.

### Behavior Family Systems and Extension Adapter

Actor evaluation and build-time customization are decoupled from monolithic trait objects:
- **`BehaviorId`**: A compact integer stored on every entity (`RequiredStore<BehaviorId>`). Enabled `BUILT_INS` rows define the initial IDs in canonical order; runtime plugins receive IDs after those rows in registration order.
- **`BehaviorDef`**: Immutable behavior descriptor registered in `BehaviorRegistry`, containing capability projections (`ActorCaps`), the family function pointers or extension adapter, and the evaluation source.
- **Family Systems (`timeline/behavior/builtin/`)**: Built-ins are organized into 8 domain family systems (`shape`, `text`, `media`, `plot`, `container`, `effect`, `captions`, `annotation`). Built-in behaviors evaluate through direct, unboxed function pointers (`EvaluateFn`, `BuildExtraFn`), eliminating dynamic dispatch overhead on frame hot paths.
- **Extension Adapter**: Plugins implement `Primitive` and are adapted as `BehaviorSource::Extension(Arc<dyn Primitive>)`, keeping extension build and evaluation calls behind the host-owned behavior descriptor.
- **Tree Recursion**: Frame evaluation retains hierarchical tree traversal (`render_actor_node_by_id`) to support static subtree caching, hierarchical coordinate/camera accumulation, and offscreen compositing order for content filters, backdrop filters, and masks.

### Orthographic model spaces

`Space3D` places a local orthographic or perspective camera on the 2D canvas. Model-space
entities sample rigid poses from their geometry tracks and compose through the
ordinary hierarchy. A Plane projects its 2D child tree through an affine
transform. The engine intersects camera rays with boxes and spheres, then
combines tiled color images with depth-clipped vector artwork in `Scene`.
Box slabs and face colors are prepared per camera sample. Tiles that are
entirely on one unoccluded face use its constant color, while boundary tiles
keep the regular subsamples. A bounded cache reuses images and depth clips
when the sampled geometry matches. The mounted vector artwork still updates
at the requested time. Each space composites at its canvas layer.

The Web player can request a renderer-owned `Draw::Spatial` for opaque
solids, round-ended strokes, arrows, sampled curves and meshes. Adjacent
untextured quads share an instanced draw. The instance holds four corners and
one copy of the paint and depth parameters. Sphere fragments solve their surface depth and
normal. A bounded device buffer cache keeps model-space mesh positions and
face normals across camera changes. Flush face art and independent planes
share textures keyed by local artwork and density. Independent planes blend
in depth order over the opaque pass with depth writes disabled. Intersecting
translucent planes, ambiguous depth ties, picking, authored blending and
oversized layers use the reference projection path.

Web playback retains the last successfully presented draw list. Advancing
time or seeking to a visibly identical frame can skip surface acquisition,
rasterization and submission. Evaluation still samples ordinary timeline
inputs on every new time. Surface size, render quality and document/input
generations invalidate reuse. Video sampling and active transitions retain
their own rendering paths. Effect commands carrying a new shader time also
trigger a draw. Glyph runs reuse a weakly cached font handle while the same
font allocation is live, so unchanged labels compare equal.

The frame renderer retains a leading run of evaluated 2D paints when it
covers a substantial area and draws match across frames. The key includes
the raster transform, target size and clear color. Consecutive spatial layers
following that run can composite their cropped GPU textures directly.
When a moving 2D mark sits between the stable paints and a final spatial
layer, the renderer copies the stable background into a reusable target,
adds the changed vector suffix there, then composites the spatial layer.
This preserves their original paint order. If more paints become stable, an
existing prefix remains valid and can still supply the background. In live
presentation, the final spatial composite can target a 1:1 RGBA8/BGRA8
surface directly. Above the retention limit, consecutive spatial draws over
an opaque rectangle covering the viewport can use the surface's clear color
for their backdrop.

Stable ordinary draws after a spatial layer can share a transparent foreground
texture. The renderer composites it at its original position in the draw order.
Runs of filled paths use a crop in device pixels. The renderer checks the
evaluated paints, raster transform and target size before reusing the texture.

The GPU applies the spatial draw's placement before rasterizing its geometry
on the destination pixel grid. Each pixel resolves the same four subpixel
samples, including at tile boundaries and during fractional motion. A small
layer can combine resolve and blending in the direct compositor. Larger
layers resolve their tiles into one destination-density texture. The renderer
reuses transient color and depth attachments rounded to a 64-texel capacity
and samples only their active regions.

Web playback can explicitly reduce spatial sampling density independently of the
canvas raster. Diagnostics and editing hit regions use the full target density.
See the [model geometry and backend measurements](space3d-design.md).

### PropertyTrack

```rust
struct PropertyTrack<T> {
    keyframes: InlineKeyframes<T>,  // Zero-heap stack container for 0-2 keyframes, spilling to SmallVec
    default_value: T,
}
```

---

## 3. Runtime Evaluation

### Frame-Time Pipeline

```
evaluate(time_s):
  1. clear scene
  2. sample scene background color
  3. recursively evaluate scene hierarchy from root entities:
       accumulate transform and opacity
       if static subtree cached: blit cached scene
       else:
         evaluate node via BehaviorDef (direct function pointer or extension adapter)
         recurse into children
  4. flatten to render list
  5. push to vello::Scene
```

### Sampling Logic

`PropertyTrack::evaluate(time_ms)`:
1. Find keyframes bracketing `time_ms`
2. Interpolate between prev and next using stored easing
3. Return interpolated value via `Interpolate` trait

---

## 4. Layout System

Animatix uses a **parent-driven layout system** with an explicit manual-placement escape hatch.

### Placement Modes

| Mode | Description |
|------|-------------|
| **Layout-managed** | Parent container owns placement (Row, Col, Grid, Stack) |
| **Scene-relative** | `anchor: scene.top` + `offset`, or percentage `at: (50%, 60%)` |
| **Manual absolute** | `at: (1180, 80)` — direct authored placement |

### Container Types

- **Row/Col**: Taffy-backed linear layout with `gap`, `padding`, and cross-axis `align`
- **Grid**: Taffy-backed grid with explicit `cols`, `gap`, and `padding`
- **Stack**: Special-cased; all admitted children share the same origin (supports `padding`)
- **Group**: Scene-graph grouping only; no layout algorithm

### Layout Measurement

Layout consumes a dedicated `layout_size` track per child:
- Shapes seed from authored geometry
- Text/Math/Code seed from measured glyph bounds
- Image seeds from intrinsic or authored size

Children without seeded `layout_size` are excluded from layout admission. Legacy `size` still exists for rendering compatibility.

**Warning:** Children of layout containers with explicit `at`/`position` emit `AbsolutePositionOnLayoutManagedChild` warnings at build time. The `transform` property is the correct mechanism for visual offsets inside managed layouts — it applies a local affine transform without removing the child from the layout flow.

### Dynamic Layout

When `config { dynamic_layout: true }` is enabled, admitted children are re-sampled from `layout_size` per frame and positions are recomputed. Membership remains static (build-time admission only); `gap`, `padding`, `align`, `cols` do not animate.

### Layout Order in the Workbench

Author layout order and `swap`/`reorder` callable invocations in `.amx`. The GUI displays the
result but does not offer canvas reordering or inspector property edits. Its
command boundary rejects these mutations; see [GUI workbench](gui-workbench.md).

---

## 5. Animation System

### Keyframe Timing

- **Absolute**: `#2s` — At 2 seconds
- **Relative**: `#+1s` — 1 second after last absolute keyframe
- **Stagger**: Offsets children by fixed interval

### Easing

Standard easing curves (`Linear`, `EaseIn`, `EaseOut`, `EaseInOut`, `Bounce`, etc.) transform animation progress.

### Path Morphing

Re-declaring an actor at a later keyframe triggers automatic path interpolation. The pipeline runs at 4 levels in `timeline/morph/`:

1. **List alignment** — match path count between source/target
2. **Subpath alignment** — match subpath count (centroid sort when `strategy: match`)
3. **Segment alignment** — equalize segment count by splitting longest Beziers
4. **Interpolation** — lerp points with optional arc curvature and bounds normalization

Shipped morph modifiers: `strategy: auto|match|fade`, `path_arc`, `stretch`. Text and vector-path tracks lazily retain one aligned endpoint pair per actor. Each sample checks the endpoint outlines and alignment options, then interpolates for the current progress. Edits to either outline refresh the memo, and snapshots start with an empty memo.

---

## 6. Rendering

### Vello Pipeline

Evaluation produces a renderer-neutral `Scene` for Web, CLI and GUI.
`FrameGpu` rasterizes the scene as sparse strips with Vello GPU, runs built-in
effects through fragment pipelines, and composites the result on the GPU.
Web, Studio and export use the same frame encoder. Each submission can carry
one Vello raster and one effect chain alongside copies and compositing. The
encoder submits before reusing Vello staging or overwriting an effect chain's
uniforms. The shared transition encoder blends the two rasterized sides and
paints any FLIP overlay supplied by the caller. Web appends its surface blit
to the final submission. Native export appends canvas fitting, any required
straight-alpha conversion, and the copy to a rotating readback buffer.
Web playback presents through WebGPU or WebGL2. Native preview and exports
use the available wgpu adapter.

### Export

- **PNG/WebP**: CPU-side RGBA buffer for single frames
- **Video/GIF**: Parallel frame rendering + FFmpeg muxing

The GUI samples an `Rgba8UnormSrgb` view of its current `Rgba8Unorm` render or
transition-composite texture. This preserves the preview's sRGB interpretation
without a full-frame copy into a separate sampling texture. Rendering uses the
Unorm view; egui's registered texture is updated when the active target changes.

### Resource and editor host boundaries

`resource_paths::resource_kind` classifies authored paths for native source
binding and Web prefetch. A media path uses its source file or the literal
argument's source. `Code` source/diff files and project fonts use the project entry even
through component defaults and forwarding. Native reads files; Web resolves
URLs and fetches the same references before installing the document.

The Playground and Studio use `animatix-analyzer` for static editor feedback,
including recovery beyond malformed statements. The Web host provides imported
sources from memory and combines editor diagnostics with compiler diagnostics
without letting editor lints veto a preview that built successfully. Runtime
and resource errors remain separate from static analysis.

### Post-Processing (Filter)

`Filter` is a **compositing scope**: it renders its content children to an
offscreen texture, applies its declared **effect chain** in order, and
composites the result back into the parent scene. Effects are labelled children
of the scope; they are not primitives, and they create no scene-graph node, no
layout entry, and no hit region.

```animatix
bg: Filter {
  soft: Blur, radius: 40
  warm: ColorGrade, contrast: 1.15, saturate: 0.9
  img: Image, url: "photo.jpg", size: fill
}
#1.5s
bg.soft.radius = 24 [1.5s, ease: ease_out]
```

The normative contract — pass layout, bind group, uniform rules, identity
semantics, ROI, failure policy, and plugin authoring — lives in
`docs/effects.md`. The author-facing surface is in `docs/spec.md`.

#### Effect catalog

Built-in effects are unit structs implementing the `Effect` trait (parameter
schema, WGSL passes, `pack`, and `support` in one file each), registered once in
the `EFFECTS` bootstrap array. Plugin effects wrap FFI-declared data
(`PluginEffectData`) in the same trait, so the renderer only ever sees
`&dyn Effect`.

| File | Role |
|------|------|
| `primitives/filter.rs` | `FilterPrimitive` — the container that owns a chain |
| `animatix-core/src/effect.rs` | `Effect` trait, `EffectId`, parameter schema types, `identity_for` / `kind_layout` / `uniform_size_for` |
| `animatix-core/src/builtins/mod.rs` | `EFFECTS` bootstrap array and registry exports |
| `animatix-core/src/builtins/registry.rs` | Effect lookup, `pack_generic`, and plugin registry |
| `animatix-core/src/builtins/effects/` | Effect definitions, including Blur, ColorGrade, and ChromaticAberration |
| `timeline/effects/track.rs` | `EffectChainTrack` / `EffectStage` — animatable storage (`DynTrack`-backed parameters) |
| `timeline/effects/chain.rs` | `EffectChain`, `EffectRegion`, `PendingComposite`, `FilterBackend` |
| `timeline/build/effect.rs` | Lowering: effect children become stages on the owning scope's chain |
| `animatix-render/src/frame_gpu.rs` and `effects_gpu.rs` | Record scopes, rasterize and composite the frame, and execute effect passes on the GPU |
| `timeline/scene_eval/` | Renders the scope's content to a sub-scene, samples the chain, derives the ROI, dispatches the backend |

Adding a built-in kernel is one new file plus one `EFFECTS` entry. `EffectId`
stores its canonical name. The parser's `effect_specs()` derives parameters
from the same kernel table, including authoring aliases in `EFFECT_ALIASES`.
During child lowering, backdrop aliases resolve to the existing kernel and
select the owning Filter entity's backdrop capability.

#### Pipeline

- The engine samples each scope's chain and computes its region from the
  evaluated content and effect support or from authored bounds. Identity and
  disabled chains draw their children directly.
- `SceneRecorder` stores the effect scope in the renderer-neutral scene.
  `FrameGpu` rasterizes the scope into a translated, region-sized target.
  `EffectsGpu` runs the ordered passes and samples the original input where
  the effect declares that binding.
- Inline content filters use GPU textures in painter order. Tail content
  filters composite after the base scene. Backdrop filters sample the padded
  backdrop and composite the clipped result before drawing their children.
- The browser's plain and Mask-only frames share an encoder and submit for
  scene rasterization and presentation. One backdrop chain with an empty
  foreground draw stream can use the same submission. Further raster or
  effect encodes may start another batch. Presentation stays on the GPU.
- The injected `FilterBackend` seam carries engine types. Evaluation without
  a backend reports a render diagnostic for scopes that need it. The host
  supports native compute effects from plugins through the existing ABI.
- Filter child labels are scene-global. Reusing a label across scopes
  re-parents the shared actor into the later scope (`duplicate-label` warning).


---

### Video input

Native hosts install a `VideoLoader` on the existing asset cache. A prepared
asset exposes display metadata and a timestamp-indexed frame interface. The
engine keeps clip scheduling and viewport geometry in the ECS and issues an
ordinary image draw with a clip. The `time_dependent` capability excludes
video subtrees from static caching. The native provider in
`animatix-render` decodes through rsmpeg and retains a bounded pool of
seekable reader sessions. The native audio mix consumes the same trimmed
source interval through `AudioSegment`. The Web host prepares source
metadata before building, then uses `<video>` to seek to the active clips'
source times and supplies the resulting RGBA frames to the synchronous
renderer. See the [authoring guide](video.md).

## 7. Expression Evaluation

Expressions are evaluated via `evaluate_expr` using an `Environment` (`Rc<RefCell<HashMap<String, Value>>>`). Build-time expressions are lowered to a typed tree IR via `compile_expr` and executed by the unified tree-walking VM (`evaluate_compiled_expr`), sharing the exact same VM, operator semantics, and built-ins as runtime modifier code and plot closures. The IR is optimized before execution (constant folding, dead-branch elimination, let-chain propagation); numeric modifier assignments and plot closures additionally compile to unboxed `FastScalarExpr` slot programs.

Key expression variants for compound values:
- `Expr::Tuple` — Tuple/vector literal `(x, y)`. Fixed-size: Vec2, Vec4.
- `Expr::List` — List literal `{a, b, c}`. Variadic array, always inferred as `List<T>`.

Built-ins: `sin`, `cos`, `lerp`, `rand`, `format`. Closures use arrow syntax `(x) => x^2`.

The plotting system (`PlotCurve` with `kind: cartesian|polar|parametric|implicit`) samples closure `func` at discrete points with adaptive refinement.

---

## 8. Reactive System

The reactive system provides per-frame dynamic behavior on top of the static keyframe base layer.

### Per-Frame Pipeline

1. **Advance Time** — determine requested timeline time
2. **Evaluate Keyframe Tracks (Base Layer)** — sample all tracks at current time
3. **Execute Reactive Blocks (Modifier Layer)** — run stateless `always` evaluation
4. **Render** — commit final values

### Constructs

| Construct | When Resolved | Runtime Cost |
|-----------|---------------|--------------|
| `for` | Compile time | Zero |
| `always` | Per requested frame | Full re-evaluation |

`always` has no hidden memory between frames. Repeated behavior uses explicit time math:

```animatix
always {
  pulse.size = if (t % 1.0) < 0.5 { (120, 120) } else { (180, 180) }
}
```

### Composition Rules

When both a keyframe track and an `always` block affect the same property, the modifier wins (`always` overrides keyframes).

### Language Promise

> For pure authored scenes, the frame at time `t` is a random-access function of the source, the requested time, and the render dimensions.

---

## 9. Property System

The property system uses a **registry-driven generic engine** to eliminate N×M match-block explosion.

### Actor and slot queries

A slot describes the coordinate domain offered to a child and can represent a
named solid face. Space3D supplies model coordinates through its default slot.
Plane supplies surface coordinates through its default slot. Cylinder and
Box3D supply surface coordinates through their named face slots. Group
inherits its host's coordinates. An instance can use a different domain than
its children.

`animatix_core::actor_query` resolves insertion, property access, and supported
standard actions from those spatial facts and actor capabilities. The engine
adapts live hierarchy and capabilities through `World::actor_query` and
`World::insertion_slot`. Syntax and completion supply source-local facts,
including the cursor's enclosing slot when the code is incomplete. An
unresolved fact yields `Unknown`; callers retain the ability to diagnose it
later when the target is resolved. Property access distinguishes declarations,
build and frame reads, timed assignments, and frame overrides.

The editor caches built-in candidate names by type, domain, and access. It
applies extension metadata to the current document and formats documentation
after applying the member prefix. The frame environment's existing
`EnvInjectionPlan` stores preselected built-in property schemas for fixed read
filters. Values are sampled from the current frame, including emitter rates.

### Schema

The property contract has three views with distinct owners:

- `animatix-core::property::PROPERTY_DESCRIPTORS` declares the canonical name,
  applicability, coarse `PropertyValueKind`, `AuthoredTypeHint`, and access flags. The hint
  preserves source-language forms that cannot be inferred from the coarser
  storage kind; `Default` derives the historical mapping.
- `animatix-syntax` derives its type-system view from those descriptors. It
  does not maintain a second property-type row.
- `animatix::timeline::property_registry::BINDINGS` declares each runtime
  `ValueType`, storage field, default, and frame-time read source.
  `PROPERTY_REGISTRY` joins descriptors and bindings by name into a
  process-wide `LazyLock<Vec<PropertySchema>>`, sorted by name and paired with cached name/id indexes.

`PropertyValueKind`, syntax `Type`, and engine `ValueType` serve different
consumers and have different precision. In particular, an authored `Any` stays
unconstrained in syntax even when its engine binding has a concrete runtime
representation.

`ValueType::Sum` models named variants with optional payloads. Parsing selects a variant by literal
or payload type, and `PropertyValue::Variant` stores the selected name plus payload. This lets
semantic properties such as `legend` share generic storage, persistence, animation, and inspector
editors instead of requiring a bespoke core enum and GUI enum per property. `ValueType::Enum` covers
fixed no-payload choices with the same generic editor path.

User-facing aliases (`type LegendMode = Bool | Str`) are parsed into `Stmt::TypeAlias` and resolved
by the type environment before callable parameter checking, so aliases can compose primitives,
unions, lists, and other aliases.

### ReadSource — separating write from read

A property's `field` says where to write at BUILD time (parsing, keyframing).
`read_source` says where to read at FRAME time (env injection for `always` blocks,
animation-state flags via `env_keys::animating_flag`). Most properties use the same storage for both, but some differ:

| Variant | Meaning | Example |
|---------|---------|---------|
| `Field(f)` | Read from same field as write target | `rotation`, `opacity` |
| `Alias(f)` | Write target is a group handler; read from `f` | `at` → `Position` |
| `Component { field, index, scale }` | Extract scalar from Vec2 field | `width` = `Size.x × 2` |
| `None_` | Not readable at frame time | `anchor`, `offset` |

### Frame-time env injection

Every frame, `inject_property_into_env()` iterates the registry and injects every
`INJECTABLE` property into the evaluation environment (`{label}.{name}`) along
with its animation-state flag (see §5 Reactive). The read_source dispatches
between direct field reads, aliases, and component extraction — no special cases.

### Engine

A single `process_declaration_property()` function handles all declaration-time property writes:
- Validates property against actor kind
- Deferrs compound properties to group handlers
- Executes build-time-only properties immediately
- Writes animated properties as keyframes

Assignment-time properties use `process_assignment_property()` with the same schema → field mapping.

### Group Handlers

Compound properties that need cross-property coordination:
- **PositionBinding**: `at` + `anchor` + `offset` → resolved binding
- **VectorShapeState**: `radius`, `sides`, `from`, `to`, `start_angle`, `sweep_angle`, `points`, `commands` → shape geometry
- **PlotDomain**: `x_domain`, `y_domain`, `t_domain`, `func`, etc. → plot curve builder
- **ContainerLayout**: `gap`, `padding`, `align`, `cols` → container metadata

---

## 10. Non-Interpolatable Property Transitions

### The Problem

Most animatable properties in Animatix (f32, Vec2, Color, etc.) implement the
`Interpolate` trait, which allows `PropertyTrack<T>` to compute in-between
values automatically between keyframes. However, some property types cannot
meaningfully implement `Interpolate`:

- **Closures / function bodies** — `(x) => sin(x * freq)` — there is no
  meaningful way to "lerp" two AST expression trees.
- **Bar datasets** — match bars by label across datasets before blending their heights.
- **Arbitrary AST nodes** — structural rather than numeric values.
- **External resource handles** — image URLs, file paths that require loading.

### The Solution: Side-Channel Pattern

Instead of forcing these types into the `Interpolate` model, Animatix uses a
**parallel side-channel** for transitions. The key idea is to store transition
metadata (time range, easing, from/to values) in a separate `Vec<YourTransition>`
field on the owning payload component (`PlotPayload` for plot actors),
completely outside the standard `PropertyTrack<T>` keyframe system.

At frame evaluation time, the evaluation code checks for active transitions,
evaluates both the `from` and `to` sources independently, and blends their
*outputs* by the eased progress value — rather than interpolating the sources
themselves.

### Example: `func` Transitions

The `func` property on plot actors is the primary example of this pattern:

```rust
// On PlotPayload (primitives/payload.rs):
pub func_transitions: Vec<FuncTransition>,
```

```rust
// FuncTransition (plot.rs):
pub struct FuncTransition {
    pub start_ms: u64,
    pub end_ms: u64,
    pub easing: Easing,
    pub from: FuncSource,
    pub to: FuncSource,
    pub blend_mode: FuncBlendMode, // Output (default) or Opacity
}
```

At render time, [`sample_procedural_plot_at`](../crates/animatix/src/timeline/plot/procedural.rs):
1. Finds the active transition via `active_at(time_ms)`.
2. Constructs a `PlotFuncRef::Blended { from, to, progress }` for output blending.
3. Evaluates both functions at each sample point and lerps: `from + (to - from) * progress`.
4. For `blend: opacity`, builds the two endpoint path sets and cross-fades their alpha instead.

### When to Use This Pattern

| Approach | When to Use |
|----------|-------------|
| **Standard `PropertyTrack<T>`** | Type implements `Interpolate` (all numeric types, strings, colors, etc.) |
| **Side-channel transitions** | Type cannot implement `Interpolate` (closures, AST nodes, resource handles) |

### Implementation Checklist

To add transitions for a new non-interpolatable property type:

1. Define a transition struct with `start_ms`, `end_ms`, `easing`, `from`, `to`.
2. Define a source enum with variants for raw values and mid-transition blends.
3. Add a `Vec<YourTransition>` field to the owning payload component.
4. Include transition end times in `World::max_keyframe_time(id)`.
5. Include non-empty transitions in `World::has_any_keyframes(id)`.
6. At frame evaluation, find the active transition and blend the *outputs*
   of `from` and `to` by eased progress.

---

## 11. Colorscheme System

Colorschemes provide declarative color contracts with two pieces:

1. **Semantic tokens** — `scene.background`, `text.primary`, `accent.primary`, `surface.primary`, `stroke.default`
2. **Auto color pool** — deterministic distinct-color assignment via `color: auto`

### Precedence (lowest to highest)

1. Runtime hardcoded default
2. Colorscheme primitive-type defaults
3. Alias-based declaration defaults
4. `color: auto`
5. Explicit declaration values
6. Later timed assignments
7. Frame-local `always` overrides

### Surface

- Built-in schemes: `default-dark`, `default-light`, `editorial-dark`, `vivid`,
  `paper`, `neon-night` (described in `spec.md` §5)
- Inline definition: `let ocean = Colorscheme { extends: "default-dark", ... }`
- Aliased module imports: `import "theme.amx" as theme` (see `spec.md` §11)

---

## 12. Source Editing and the GUI Boundary

The workbench is code-first: scene changes come from the source editor or an
external editor. Inspection, canvas selection, timeline navigation and source
jumps do not mutate the scene. The command vocabulary contains source-editor,
file, playback and review operations; legacy property, keyframe, insertion-palette
and structural-edit commands and their GUI writers have been retired.
See [GUI workbench](gui-workbench.md) for the current UI.

The unused GUI semantic `source_edit/` API has been retired. Source text is the
editing model; ordinary edits do not pass through AST mutation and serialization.
Explicit formatting still uses the syntax crate's formatter. Any future timeline
write-back must preserve unrelated source and resolve source locations
unambiguously. See [source formatting](spec.md#appendix-a-source-formatting-specification).

---

## 13. Module & Component System

### Imports

- `import "path"` — flattens imported statements into current scene
- `import "path" as name` — creates namespace for `pub let` exports (`name::export_name`)

### Components

```animatix
pub component MetricCard(title: "Metric") {
    frame: Rect, size: (240, 120), color: blue
    title_text: Text { text: title, at: (0, -20) }
}
```

- `pub` required for cross-file visibility
- Instance props bind by name to component params
- Nested labels are instance-prefixed (isolated per instance)
- External dotted assignment: `left.badge.color = red`
- Slots: `@slot` markers inside containers, filled via `@slotname { items }`

---

## 14. Analyzer & LSP

Language intelligence is shared via `animatix-analyzer`:

```
animatix-syntax (parser, AST, diagnostics, ModuleGraph)
    ↓
animatix-analyzer (SymbolTable, Completer, Diagnostics, Hover, Definitions)
    ↓
animatix-gui (direct calls)    animatix-lsp (tower-lsp, JSON-RPC)
```

- **No I/O** in analyzer — the workspace facade runs `ModuleGraph` in
  `SourceAccess::SourcesOnly` mode, so only explicitly registered in-memory
  sources are resolved.
- **Shared resolved-program model**: `ModuleGraph` owns parsing, symbols,
  imports, namespaces, and source-map identity for both the runtime/module
  pipeline and the analyzer workspace. `Workspace` is a thin facade over that
  graph, so analyzer and runtime resolution cannot drift.
- **Canonical parser API**: Chumsky remains the semantic AST source of truth; the analyzer uses the lossless token stream plus AST for position queries
- **LSP capabilities**: completion (context-aware callable, named parameter,
  namespace, and component-method completions), signature hover, goto-definition, document symbols, workspace symbols,
  references, rename (`prepareRename` + scope-aware `rename`), code actions
  (spelling quick-fixes for `undefined-label`/`unknown-callable`), semantic
  tokens, formatting, and diagnostics. Watched-file notifications
  (`workspace/didChangeWatchedFiles`) refresh import and plugin-manifest
  symbols when a file changes on disk outside the editor.
- **Clean boundary**: `animatix-analyzer` depends only on `animatix-syntax`, not the full runtime engine

---

## 15. Primitive Architecture

### Identity and capabilities

Actors and effects share one identity model:

- **Identity is the authored type name** (`World::actor_type`, `EffectId`). It is what `.amx` source writes, what the registry keys on, and
  what persistence (`CarryBag`) stores — so a saved project keeps resolving to
  the same primitive or plugin effect across runs. There are no identity
  enums to extend when a new primitive or effect is added.
- **The engine dispatches on `ActorCaps`**, a `Copy` capability projection
  derived once at identity time from the primitive's identity card
  (`category`, `child_processing`, `shape`, `text`, the `PrimitiveCapabilities`
  bits, `group_like`). Frame-time checks are field reads
  (`caps.is_effect_scope()`, `caps.layout_container`, `caps.text`), and
  extension primitives derive the same projection from their registration
  info as built-ins do from the catalog.
- **The capability vocabulary stays a small closed set**
  (`ActorCategory`, `ChildProcessing`, `ShapeKind`, `TextKind`): it grows only
  when the engine learns a new *behaviour*, which is when the compiler should
  force every dispatch site to be revisited.
- **Author-visible metadata comes from `animatix_core::builtins`**, which
  holds `CATALOG` identity cards and full effect definitions. The runtime
  links it for behaviour. The parser crate derives its contract tables —
  `builtin_primitive_specs()` and `effect_specs()` — from it, and
  `builtins::types()` derives from those. Plugins provide the same shapes
  through their manifest (`[[effects]]`, primitives) or the FFI, and
  `ExtensionManifest::from_runtime` bridges runtime registrations into
  manifest form.

### Adding a new built-in primitive

Built-ins pair an `animatix_core::builtins` identity card with an engine behaviour row.
Their frame evaluation goes through family function pointers; extension
primitives use the `Primitive` adapter. The `BUILT_INS` row binds the two by
symbol and is also the stable built-in `BehaviorId` order.

1. Add the identity card to `animatix-core/src/builtins/catalog/mod.rs` and `CATALOG`.
   This owns author-visible identity, display, category, and capabilities.
2. Implement behavior in `animatix/src/primitives/` and the relevant family
   system in `timeline/behavior/builtin/`; add a `BuiltIn::new` row with its
   evaluation function and optional custom build hook. Registration tests pin
   the identity/behavior pairing and row order.
3. If the primitive adds properties, append its rows to
   `animatix_core::property::PROPERTY_DESCRIPTORS`. Set a non-default
   `AuthoredTypeHint` only when the source-language type differs from the
   value-kind default and set the access flags in the descriptor. Add matching
   runtime rows to `BINDINGS` with the `ValueType`, storage, default, and read source. The syntax view
   derives from the descriptors; there is no separate syntax row.
4. `PropertyId` is the descriptor row index and serialized plans store those
   ids: append rows, never reorder or remove them. The id/type snapshot tests
   guard both ordering and authored type behavior.
5. Update `docs/primitives.md` and `docs/spec.md` for author-visible behavior;
   include rendering and hit-region coverage when the primitive draws.

A capability-shaped applicability predicate can admit future actor types
without another primitive-specific edit. External primitives register through
`PrimitiveRegistry`/`ExtensionContext` with an identity card and the extension
adapter; their dynamic properties use `PropertyPlan`/`DynTrack` slots.

### When to group primitives

Not every visual variation needs its own primitive. The rule of thumb:

- **Same property schema + same rendering path + only internal sampling logic differs** → use a single primitive with a `kind` property.
- **Different property schema or fundamentally different rendering** → separate primitive.

**Example — plot curves:** The former `CartesianPlot`, `PolarPlot`, `ParametricPlot`, and `ImplicitPlot` primitives all exposed `func`, `x_domain`, `y_domain`, `t_domain`, `tolerance`, `max_depth`, and `resolution`. They differed only in how the closure was sampled. These were merged into `PlotCurve` with a `kind` property. This keeps the primitive catalog lean and avoids `PROPERTY_REGISTRY` bloat.

**Counter-example — `VectorField`:** It exposes `func` that returns a 2-D vector, plus `density` / `grid_size`, and renders arrows rather than a single stroke path. It stays as a separate primitive.

**Counter-example — `NumberPlane`:** NumberPlane is a standalone coordinate system that auto-generates axes, grid lines, and tick marks. Unlike `Graph`, it does not host child plots. `Graph` is a coordinate container for hosting child actors (`PlotCurve`, etc.) with optional grid/ticks.

### Callout Geometry Helper

Targeted `Callout` actors (those with a `target` property) need to compute the arrow attach point from another actor's bounds. This geometry is centralised in `timeline/callout_geometry.rs`:

- `derive_callout_geometry` computes `from`, `to`, `label_point`, attach side, and standoff for rendering.
- `Timeline` implements `TargetResolver`, which exposes the target's world-space bounding box. It prefers the bounds derived from render commands for a target already evaluated on the current frame. Otherwise it transforms the declared size through `actor_world_affine` or falls back to the sampled position and size when the transform is unavailable.
- Named actor points use the target's layout geometry. After the hierarchy is finalized, the build folds referenced points whose actors and ancestors have static tracks and absolute positioning. The memo is keyed by entity and point kind. Edits clear it, and subsequent reads can repopulate it. Viewport bindings, dynamic layout, camera projection, and frame overrides use live sampling.
- Modifier lowering produces scene-independent IR. The editor supplies it before the next lowering pass when rebuilding a document. Each build then prepares fixed loops and indexed assignments for the current actor hierarchy. Preparation propagates proven constants within ordered statements and uses bounded expansion for short constant lists. At evaluation time, guards check the folded environment values. Indexed writes continue through the frame override API, so subsequent statements observe them immediately.
- Prepared modifier programs can use local slots when all accesses are visible to the compiler and calls are guarded pure math or frozen numeric closures. Intermediate writes stay in the slots, and the last successful value of each binding is published to the frame environment for later programs and procedural plots. Fixed-loop iterator bindings can be omitted when all their remaining uses have folded away.
- Numeric closures in the frozen scene environment can compile to scalar expressions with argument and capture slots. The evaluator verifies the named binding and calls the specialization for numeric positional arguments. Other bindings and argument types use the general closure evaluator.
- A missing target name is diagnosed at build time (`CalloutTargetNotFound`) so the error surfaces in the editor rather than producing per-frame render log spam.

---

## 16. Multi-Scene Composition

Core concepts:
- `# SceneName` declares a scene; `play SceneName [transition, duration]` declares edges.
- `BuildTarget::build_with_options()` routes single- vs multi-scene; the composition path (`Composition::build_with_options`) creates per-scene `Timeline` instances, resolves `play` edges, detects cycles, and warns on orphan scenes and multiple play targets.
- `Composition::evaluate(global_time_s)` maps global time → `(scene_name, local_time_s, transition_blend)` with eased progress.
- `BuildTarget` auto-routes single-scene vs multi-scene for CLI/GUI.

**Config merge:** The shared prelude (imports, `pub let`, top-level `config`) is prepended to every scene body before timeline compilation. Scene-scoped config keys (`colorscheme`, `dynamic_layout`) override the prelude; composition-scoped keys (`canvas_size`, `strict_types`) are ignored with a warning. See [`spec.md`](spec.md) §Config Merge Semantics for the full key-scope table.

**Diagnostics:**
- `DuplicateSceneName` — error on repeated scene names
- `PlayTargetNotFound` — error when `play` references a missing scene
- `PlayCycleDetected` — error when play edges form a cycle
- `MultiplePlayTargets` — error when a scene has >1 `play` statement (first wins)
- `OrphanScene` — warning when a scene is not the target of any `play` edge
- `InvalidConfigValue` — warning when a scene config sets a composition-scoped key

**GUI:** The workbench shows scene strips and supports scene selection, playback,
scrubbing and source navigation. Scene order, duration and transitions are edited
in `.amx`, not through inspector controls. The legacy semantic scene-edit API
has been retired.

---

## 16.1 Scene Persistence Architecture

Scene persistence uses a **build-time carry bag** mechanism to transport actors across scene transitions.

### Carry Bag

A `CarryBag` (`timeline/persistence/`) is a collection of `CarryEntry` objects, each containing:
- Per-tier snapshots of the actor at the scene's end time (all keyframes collapsed to t=0)
- Recursive snapshots of child actors (for containers)
- The persistence flag (sticky — propagates automatically until `remove`)
- Optional auto-color slot index (for `color: auto` actors)
- Optional speech transcript (for `Audio`/`Captions` actors)
- Optional container layout metadata (for `Row`/`Col`/`Grid`/`Stack` actors)
- Optional coordinate frame (for `Graph`/plot-host actors)

### Build Process

1. **Parse scenes**: Extract scene declarations and play edges.
2. **Compute walk order**: Topological sort of scenes via play edges (with cycle detection).
3. **First-pass build**: Each scene is compiled without carry injection.
4. **Walk-order carry loop** (`composition::build::timing::resolve_timing`): For each scene (index ≥ 1):
   - Compute carry bag from predecessor timeline at its exit time.
   - If bag is non-empty, rebuild the scene's timeline through `Timeline::build_with_options` with carry input, which calls `inject_carry_bag` before processing statements.
5. **Carry injection** (`inject_carry_bag`): Re-creates the carried entities in `timeline.world` via `spawn_replacing`, adds them to the root set, restores the per-tier snapshots and the `ContainerMetadata`, `PersistenceComponent`, `AutoColorComponent`, `TranscriptComponent`, and `CoordinateFrameComponent` components on each carried entity.

### Snapshot Semantics

`snapshot_{style,geometry,shape,text,highlight,payload,property_plan}_at(..., time_ms)` each collapse all keyframes of their tier to a single t=0 keyframe holding the sampled value at `time_ms`. Non-animated payload metadata (`procedural_plot`, `svg_paths`, `image`) is preserved by clone. `func_transitions` are cleared (they represent live animation transitions, not static state).

### Layout Re-rooting

When a layout-managed child is carried, its position binding is rewritten to `Absolute` using the world-space position computed from the source scene's layout engine via `actor_world_affine`. This decouples the carried actor from the source container so it renders correctly in the destination scene without an active layout pass.

### Auto-Color Preservation

Actors declared with `color: auto` receive an integer slot in their `AutoColorComponent`. When carried, the slot is stored in `CarryEntry.auto_color_slot` and re-injected into the destination entity's component, ensuring the actor keeps the same auto-cycle color across scenes. `Timeline::next_auto_color_index` is bumped to `max(existing, slot + 1)` to prevent slot collisions with newly declared actors in the destination scene.

### Coordinate Frame Preservation

A plot host keeps its `CoordinateFrameComponent` (domains, scales, padding, grid/ticks settings) on the entity. `CarryEntry.coordinate_frame` snapshots it, and `inject_carry_bag` restores it through `Timeline::set_coordinate_frame`, so a persistent `Graph` still resolves its child plots' coordinates in the successor scene. Domain values are scene-relative, so carry does not remap entity ids.

Hosted plot children read the host's frame through `Timeline::coordinate_frame_for` / `resolve_coordinate_context`; there is no `_x_domain` fallback. The `{label}_*` env entries are derived from the component at build time for authored expressions only.

### Transition Rendering

No changes to the GPU compositor. During a fade transition, the carried actor is present in both the outgoing and incoming scene textures at identical world positions; the blend produces no visual artifact for that actor.

### Diagnostics

- `PersistIgnoresDuration` — `persist` given a duration modifier (ignored)
- `PersistLayoutManagedChild` — persisting a layout-managed leaf directly
- `PersistTargetNotCarried` — persist in last scene or single-scene file
- `CarryAmbiguousPredecessor` — scene has multiple predecessors (diamond topology)
- `PersistAfterRemove` — `persist` follows `remove` for the same actor in the same scene

---

## 17. File Structure

```
crates/
├── animatix-core/         # Shared vocabulary and built-in catalog
├── animatix-syntax/       # Syntax layer — parser, AST, module system
│   └── src/
│       ├── ast/           # AST types (expr, stmt, span, types)
│       ├── parser/        # Chumsky parser (consumes the token stream)
│       ├── token/       # Lossless tokenizer
│       ├── diagnostics/   # Diagnostic model + formatting
│       ├── easing.rs      # Easing function registry
│       ├── source_index.rs# Source location mapping
│       ├── to_source.rs   # AST re-serialization
│       ├── formatter.rs   # Source formatting
│       ├── transition_registry.rs
│       ├── icon_glyphs.rs
│       ├── typecheck/     # Gradual type checker (callable, expr, property, stmt)
│       ├── walk.rs        # Shared AST traversal primitives
│       └── module/        # Module system (discovery, expand, rewrite)
│
├── animatix-text/         # Pure-Rust text shaping, OpenType MATH, and Code highlight service
├── animatix/              # Runtime engine — timeline, build/evaluate, primitives
│   └── src/
│       ├── lib.rs         # Re-exports syntax modules
│       ├── composition/   # Multi-scene composition engine (mod, build, time, tests)
│       ├── timeline/      # Timeline compilation, actions, morphing, plotting
│       │   ├── world/     # EntityStore, component stores, EntityRef/EntityMut
│       │   └── …          # build/, scene_eval/, actions/, layout, property_engine
│       ├── renderer/      # Frame vocabulary only (error, types, text re-export)
│       ├── primitives/    # Actor primitive system
│       └── ir.rs          # Re-export: timeline modifier runtime IR
│
├── animatix-render/       # GPU presentation — Vello/WGPU core, filters, encoders
├── animatix-analyzer/     # Shared language intelligence (depends on syntax)
├── animatix-lsp/          # LSP server (tower-lsp)
├── animatix-cli/          # CLI binaries (`animatix` check/build/image/video/...)
├── animatix-gui/          # Desktop GUI (eframe/egui)
├── animatix-web/          # wasm32 playback driver + `<amx-player>` glue
├── animatix-plugin-api/   # Native plugin C ABI (cdylib surface)
├── animatix-plugin-demo/  # Example plugin built against that ABI
├── animatix-plugin-tooling/ # Plugin packaging/inspection helpers
└── eparts/                # Themed egui widget framework
```

The browser player is distributed as one SDK package with a `runtime-manifest.json`
that identifies the versioned entry module, unified Wasm bundle
(`animatix_web_bg.<build_id>.wasm`), and external font faces (`fonts/<face>.<sha>.gz`
from `web/fonts`). Playback loads the single shared Wasm runtime containing all
built-in capabilities (text shaping, `Math`, `Code`, `Image` decoding, `Svg`
loading, and PNG raster encoding); this is one unified runtime, not split
capability chunks or separate slim/assets/full engines. Scene loading prepares
imports, assets, and required external fonts before building the replacement
document.

The static Astro site creates a player on an explicit poster click or Playground
Run. Work, lesson and technique pages retain their poster until the player emits
`amxready` after drawing the initial frame. In automatic mode the SDK tries
WebGPU and falls back to WebGL2. If live playback fails, the site surfaces the
error and offers the Showcase recording where one is authored. The MP4 request
starts after the visitor chooses it. See [Animatix Web](../web/README.md).

The player shell treats a load or in-place document update as a generation-scoped
transaction. New source, font, quality, or variable operations supersede older
work; fetches receive an abort signal where they are operation-owned, and the
generation check prevents a stale completion from replacing the current scene.
An in-place build installs only after preparation and build succeed, preserving
the last committed document on failure. `setVars()` batches writes during its
debounce interval and settles all promises for that batch on success or failure.
Detaching an element is a reparentable lifecycle event, while explicit
`destroy()` invalidates operations and releases player resources.

The SDK manifest describes the entry module, unified Wasm bundle
(`animatix_web_bg.<build_id>.wasm`), and external font faces (`fonts/<face>.<sha>.gz`
from `web/fonts`) with content hashes and sizes for build and archive
verification (`sdk.mjs verify`). At runtime, the browser imports the bundled
entry module via native ESM, stream-compiles the gzipped Wasm bundle (falling back to
buffered compilation when needed), verifies `runtime_build_id()` against the manifest,
and shares size-checked font bytes fetched on demand in a bounded page cache with
reference-counted cancellation across consumers. The build and archive
verifiers also reject unlisted SDK files, so the same complete package can be
staged for a site or shipped as a standalone SDK.

### Shared Walk Layer

The `walk.rs` module in `animatix-syntax` provides shared AST traversal primitives
(`walk_stmts`, `walk_expr`, `walk_inline_items`, etc.). These use a visitor pattern
(`FnMut(&T) -> ()`).

**Not all walk sites can use these primitives.** The following patterns are
incompatible:

- **Value-returning recursion**: Functions that walk and return a value (e.g.,
  `format_expr` returns `String`, `infer_expr_type` returns `typing::Type`)
- **Owned tree transformation**: Functions that take ownership and produce new
  trees (e.g., `LoadedProgram::expand_components`)

These sites use guardrail tests (in `format_core.rs` and `apply.rs`) to ensure
variant coverage is reviewed when new AST variants are added.

## 18. Crate Split

`animatix-syntax` was extracted from the core `animatix` crate. `animatix-analyzer` now depends only on `animatix-syntax`, eliminating WGPU/Vello from the LSP compile graph.

### Modules in `animatix-syntax`

`ast/`, `parser/`, `module/`, `diagnostics/`, `semantic_diagnostics/`, `easing`, `source_index`, `module/source_map`, `to_source`, `formatter`, `transition_registry`, `icon_glyphs`, `token/`, `typecheck/`, `typing`, `walk`

### Modules That Stay in `animatix`

`timeline/`, `composition`, `primitives/`, `ir` (re-export), and `renderer/` as frame vocabulary only (`error`, `types`, `text` re-export). The GPU pipeline lives in `animatix-render` (see §0).

### Dependency Changes

| Crate | Before | After |
|-------|--------|-------|
| `animatix-syntax` | — | `chumsky`, `tracing` |
| `animatix` | `chumsky` + 20+ deps | `animatix-syntax` + runtime deps |
| `animatix-analyzer` | `animatix`, `chumsky` | `animatix-syntax` only |
| `animatix-gui` | `animatix` | `animatix` + `animatix-syntax` |

---

*For language details, see [`spec.md`](spec.md). For work items, see [`roadmap.md`](roadmap.md).*

## 19. Design Decisions (Current)

### Frontend
- One lossless tokenizer (`crates/animatix-syntax/src/token/`) is the only lexical definition. The parser consumes its token stream; the analyzer, LSP, and GUI use the same tokens for positions and highlighting.

### Evaluation and IR
- Closures capture lexical scope at creation: `Value::Closure` carries a `CapturedEnv` that snapshots only the build-time override layer; the shared stdlib base is re-provided at render time.
- Nested plot blends are flattened into a linear weighted sum (`flatten_blend`), evaluating depth-N blends in O(N) per sample.
- `Value::NativeFn` is non-serializable by design; persistence errors on it instead of silently dropping stdlib functions.
- For-loop and index variables are scoped to their loop; closure capture-at-creation keeps that clearing safe.

### Plot and Graph Coordinates
- Graph domain/scale are static `GraphScaleConfig`; `size`/`at`/`padding` are dynamic `GraphGeometry`, so layout-driven graph geometry stays animatable.
- Per-graph `graph.map` / `graph.map_inverse` are `Value::NativeFn` closures that capture static config and read dynamic geometry from the frame environment.
- Func transitions blend function outputs per sample (`lerp(f(x), g(x), p)`) rather than morphing sampled paths; the per-sample cache is keyed per source body.

### Scene Persistence
- `persist` and `remove` are ordinary `Expr::Call` plan expressions with standard descriptors. Persisted state is a build-time carry bag of single-keyframe track snapshots taken at scene end time.
- Persistence is sticky until explicit `remove`; re-declaring a carried actor morphs from its carried state. Carried children re-root to `Absolute`, and colors carry as baked RGBA while preserving the auto-color slot index.

### Text and Charts
- Text content changes should interpolate cached glyph paths with `Fade`; typography changes (font/size/weight/spacing/color) recompile glyphs per frame. Typewriter `draw_in` is preferred for entrances.
- BarChart `data` and `bar_colors` use brace-list `{...}` syntax; build-time-static paths resolve through shared eval helpers.

### eparts Widget Framework
- Runtime theme lives in egui Memory and is read via `eparts::theme(ui)`; it stays `Copy`. Density and reduced-motion are sibling runtime preferences.
- eparts keeps one crate with the feature-gated `theme-json` surface; default deps are `egui` + `egui-phosphor`.
- Widgets expose one primary entry point: `impl egui::Widget` (Tier 1) or `pub fn show()` (Tier 2). Cross-frame state lives in `ctx.data` or app-owned structs.
- Colors are only defined in the token layer; component-scoped slot taxonomy has no gradients in the core model. Density scales only spacing, row heights, and control dimensions (Default is identity; Compact is 0.875 rounded once).
- Overlay layering is a managed priority ladder (`Dialog < Popover < Tooltip`); default cursor is arrow, `PointingHand` only for links.

### GUI Shell
- Destructive document-replacement commands route through one Save/Discard/Cancel dialog and replay the follow-up via `pending_action`.
- Keyframe identity is scene-qualified `KeyframeId { scene, actor, property, time_ms }`; panels emit commands rather than mutating shared stores.
- Canvas manipulation and property/keyframe mutations are disabled by the workbench command boundary; retained snapping helpers are not an active editing surface.
