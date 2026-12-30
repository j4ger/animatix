# Timeline ECS Architecture

> [!IMPORTANT]
> **Status:** complete and normative. [`architecture.md`](architecture.md) §2 is the summary; when the two disagree, this file wins.

## Contents

- [1. Why](#1-why)
- [2. Model](#2-model)
- [3. Access layer](#3-access-layer)
- [4. Systems](#4-systems)
- [5. Snapshots and serialization](#5-snapshots-and-serialization)
- [6. Adding a component](#6-adding-a-component)
- [7. Structure gate](#7-structure-gate)

## 1. Why

The timeline started as a per-actor monolith (`AnimationTrack`) plus a growing
set of label-keyed side tables on `Timeline`. Two identities existed for every
actor (label and `EntityId`), the hierarchy was stored twice, and the frame path
could fall back to string lookups.

Animatix uses a small, dependency-free ECS: **entities are stable integer ids,
components are typed data stores indexed by id, systems are free functions or
`Timeline` methods that take ids, and labels exist only at the language /
serialization / UI boundary.**

## 2. Model

```mermaid
flowchart LR
    eid["EntityId (u32)"] --> es["EntityStore (label ↔ id maps)"]
    es --> req["Required stores (hierarchy, caps, behavior, geometry, style)"]
    es --> opt["Optional stores (text, shape, plot, media, 3D, layout, shadows)"]
    es --> memo["Memo cells & instance ID (shape_memos, World::instance_id)"]
```

```text
EntityId(u32) ── tracks: EntityStore { label ↔ id maps }
                   │
                   ├── Required stores:
                   │   ├── hierarchy:       RequiredStore<SceneHierarchyComponent>
                   │   ├── actor_types:     RequiredStore<Cow<'static, str>>
                   │   ├── caps:            RequiredStore<ActorCaps>
                   │   ├── behavior:        RequiredStore<BehaviorId>
                   │   ├── meta:            RequiredStore<EntityMeta>
                   │   ├── is_root:         RequiredStore<bool>
                   │   ├── geometry:        RequiredStore<GeometryTracks>
                   │   ├── style:           RequiredStore<StyleTracks>
                   │   └── memo/id state:   shape_memos (lazy slot; resets on clone)
                   │                        + World::instance_id (fresh on new/clone/clear)
                   │
                   └── Optional stores:
                       ├── text:            ComponentStore<TextTracks>
                       ├── shape:           ComponentStore<ShapeTracks>
                       ├── highlight:       ComponentStore<HighlightTracks>
                       ├── plot_payload:    ComponentStore<PlotPayload>
                       ├── svg_payload:     ComponentStore<SvgPayload>
                       ├── image_payload:   ComponentStore<ImagePayload>
                       ├── container_layout:ComponentStore<ContainerMetadata>
                       ├── child_order:     ComponentStore<ChildOrderComponent>
                       ├── contact_shadows: ComponentStore<ContactShadow> (caster → receiver)
                       ├── contact_casters: ComponentStore<Vec<EntityId>> (receiver paint index)
                       ├── coordinate_frame:ComponentStore<CoordinateFrameComponent>
                       ├── local_bounds:    ComponentStore<LocalBoundsComponent>
                       ├── snapshots:       ComponentStore<Box<Snapshot>>
                       ├── emitters:        ComponentStore<Emitter>
                       ├── video_clips:     ComponentStore<VideoClip>
                       ├── along_paths:     ComponentStore<AlongPath>
                       ├── text_subunits:   ComponentStore<TextSubUnitTracks>
                       ├── persistence:     ComponentStore<PersistenceComponent>
                       ├── plan_ownership:  ComponentStore<PlanOwnership>
                       ├── method_table_id: ComponentStore<MethodTableId>
                       ├── public_props:    ComponentStore<PublicPropsComponent>
                       ├── auto_color:      ComponentStore<AutoColorComponent>
                       ├── transcript:      ComponentStore<TranscriptComponent>
                       ├── legend:          ComponentStore<LegendTracks>
                       ├── effects:         ComponentStore<EffectChainTrack>
                       ├── property_plan:   ComponentStore<PropertyPlan>
                       ├── decl_span:       ComponentStore<Span>
                       ├── provenance:      ComponentStore<ActorProvenance>
                       └── caps_overrides:  ComponentStore<ActorCaps>
```

`World` owns the entity store and the component stores. `Timeline` owns the
`World` plus scene-level resources (environment, colorscheme, camera, assets,
font context, style preset, layout engine, `audio_segments`, …) and the frame caches.
The build resolves visual role defaults into existing text, style, and geometry
components. The role's canonical name remains a tagged entity property for
inspection and review.

### 2.1 Storage contract

| Store | Layout | Use |
|---|---|---|
| `EntityStore` | `HashMap<Arc<str>, EntityId>` + `Vec<Arc<str>>` | entity identity (label ↔ id); append-only, labels shared |
| `RequiredStore<C>` | `Vec<C>` | components every entity has (default-initialised on spawn) |
| `ComponentStore<C>` | sparse set (`sparse` index + dense values/ids) | components only some entities have |

`ComponentStore<C>` maps an entity's slot index to a dense position (or a
sentinel when absent). `len()` is the slot count (grown by `ensure_len`/`insert`/
`get_or_insert_with`/`reset_at`, never shrunk except by `clear`), `present()` is
the number of components actually carried, `iter()`/`iter_mut()` walk the dense
values in dense order (insertion order until a removal swaps the last entry into
the hole), and `iter_by_id()` returns `(EntityId, &C)` sorted
ascending by id for cold, order-observed callers.

An entity's identity *is* its slot index: a label is live exactly while its
index is below `EntityStore::len()`, so there is no dense element to keep in
sync and no free list. All per-entity data lives in `World`'s component stores.
`SceneHierarchyComponent`, `World::roots`, and the build-time
`pending_parents`/`pending_roots` buffers carry the scene graph. `add_node`
records the relation before the primitive creates the child's entity, so the
link is buffered by label and adopted (as an id) by `World::spawn`;
`World::finish_hierarchy()` resolves anything created outside `World::spawn`.
The buffers are empty after a completed build and are not runtime storage.

Rules:

- **Append-only.** The GUI rebuilds a whole `Timeline` for structural deletes,
  so entity slots are never reused and `EntityId.index()` stays valid for the
  life of the timeline. `World::clear()` is for a whole rebuild only. There is
  no free list or generation counter.
- **Aligned required stores, lazy optional stores.** `World::spawn` grows every
  required store to `entities.len()` and fills it with `C::default()`. Optional
  `ComponentStore`s grow their `sparse` array lazily on first write (`insert` /
  `get_or_insert_with`), so unused stores allocate nothing. `spawn_replacing(label, ...)`
  clears the entity's optional components and resets required components,
  matching the old insert-replacement semantics used by carry injection.
- **Required means present.** An entity that exists has every `RequiredStore`
  entry. Tests pin this (`every_entity_has_required_components`).
- **One source of truth per domain.** Per-entity state exists in exactly one
  component store; a new label-keyed `Timeline` map or a duplicate field is a
  design bug. No dual writes across a merge boundary.
- **Plan ownership is entity metadata.** `PlanOwnership` is an optional
  `World` component keyed by `EntityId`; it marks actors created by one mounted
  reusable plan. Carry walks read this component and never infer ownership
  from generated labels. The mount token is build identity only.
- **Method dispatch uses typed handles.** `MethodTableId` is an optional
  `World` component keyed by `EntityId`; the immutable callable registry is
  keyed by that handle. Frame evaluation must not recover component methods by
  parsing actor labels.
- **Mutation invalidates the frame cache.** Every writable entry point
  (`Timeline::world_mut`, `entity_mut`, `spawn_entity`, component helpers)
  calls `invalidate_frame_cache` first. Build-time writes go through the same
  entry points; there is no cache to invalidate yet, but the invariant is
  uniform. Once construction finishes, the new document's content epoch is
  reset to zero: it counts subsequent edits, not initialization writes.
- **Lexical build scopes are not entity state.** Expanded indexed method blocks
  carry an `InstanceScope` in the syntax AST. The build resolves its captured
  index and specializes property reads before lowering expressions/modifiers.
  `Timeline::block_scope` stores variable names and previous environment
  overrides only, restores them on return, and is empty after building. Reactive
  local values use the existing single-iteration IR scope; no actor side map or
  frame-time string lookup is introduced for instance specialization.
- **Frame caches are not components — but memo cells live in `World`.**
  Timeline-level caches (frame cache, transform/static-subtree flags,
  precise-bounds table indexed directly by `EntityId.index()`, env-injection plan,
  lazy scene flags) belong to `EvalCaches` and reset on `Clone`; `Timeline`'s
  manual `Clone` also resets `layout_children_cache`, `layout_engine`, `env_pool`,
  and `plot_path_cache`. Per-node memo cells (`shape_memos` as a lazy
  `ShapeCommandMemoSlot` resetting on `World::clone`, paired with a monotonic
  `World::instance_id` rotated on `new`/`clone`/`clear` for cross-world cache
  isolation while per-evaluation bounds hints flow explicitly through
  `EvaluateCtx::shape_bounds_hint` and `EvaluatedNodeDraw::Commands { memo_bounds }`;
  `vector_paths_memo`/`shape_path_memo`/
  `polygon_centroid_memo`/`shape_type_switches` on `ShapeTracks`) must be
  reachable from `&World`, because frame-path systems write memos through a
  shared borrow — so they sit next to the data they memoize as interior-mutable
  cells. The shape memos that depend on track content (`vector_paths_memo`,
  `polygon_centroid_memo`, `shape_type_switches`) key on the single
  `World::shape_epoch`, bumped once per `invalidate_frame_cache`;
  `shape_path_memo` is self-validating on the sampled `KurboShape`. A component
  is authored/build data; a cache or memo cell is disposable state invalidated
  by `invalidate_frame_cache`.

### 2.2 Components

| Component | Data | Presence |
|---|---|---|
| `EntityMeta` | first_seen_ms, parallax, visible, locked, camera_follow, hidden_by_default (16 bytes, field order selected for alignment) | every entity (`RequiredStore<EntityMeta>`; `EntityMeta::DEFAULT`) |
| `decl_span` | Original `animatix_syntax::ast::Span` of the actor declaration (absent when the parser had none). A subsequent reparent keeps its own diagnostic location on the hierarchy component | optional |
| `ActorCaps` | category, child_processing, shape, text, flags | every entity (`RequiredStore<ActorCaps>`) |
| `BehaviorId` | Enabled `BUILT_INS` row indices; extensions are assigned after the built-in rows | every entity (`RequiredStore<BehaviorId>`) |
| `SceneHierarchyComponent` | `parent: Option<EntityId>`, `children: Vec<EntityId>` | every entity (`RequiredStore<SceneHierarchyComponent>`) |
| `RootSet` | `Vec<EntityId>` (insertion order) | resource |
| `GeometryTracks` | position/size/layout_size/rotation/scale/transform/optional orthographic model tracks/placement/callout/connector/volume | every entity (`RequiredStore<GeometryTracks>`) |
| `StyleTracks` | color/opacity/stroke/fill/gradient/blend/morph_options | every entity (`RequiredStore<StyleTracks>`) |
| `ShapeTracks` | shape type, from/to and named endpoint tracks, arc, points, commands, vector paths | optional (`ComponentStore<ShapeTracks>`; falls back to `default_shape`) |
| `TextTracks` | text content, typography, paths, metrics, split reveal | optional (`ComponentStore<TextTracks>`; falls back to `default_text`) |
| `HighlightTracks` | `Math` highlight color/opacity/padding/radius/blend and per-term highlights | optional (`ComponentStore<HighlightTracks>`; falls back to `default_highlight`) |
| `PropertyPlan` | plan-backed built-in (`Tagged`, including `legend`) and extension property slots, allocated lazily on first write; an absent slot reads the schema default | optional (`ComponentStore<PropertyPlan>`; falls back to `default_property_plan`) |
| `PlotPayload` | plot curves, surfaces, fields, domains, axis options | optional (`ComponentStore<PlotPayload>`) |
| `SvgPayload` | parsed SVG tree and asset source metadata | optional (`ComponentStore<SvgPayload>`) |
| `ImagePayload` | texture asset handle, dimensions, image source metadata | optional (`ComponentStore<ImagePayload>`) |
| `Snapshot` | scene-local source and optional ancestor entity IDs, ordered shutter times, and reusable vector artwork per exposure, dimensions, runtime input key and content epoch | optional, ends at scene boundary |
| `Emitter` | finite-lifetime particle style or shared compiled component artwork, indexed emission schedules and birth anchor | optional (`ComponentStore<Emitter>`), scoped to the declaring scene |
| `VideoClip` | prepared asset reference, start, source range, fit, crop and end behavior | optional (`ComponentStore<VideoClip>`), scoped to the declaring scene |
| `LocalBoundsComponent` | declaration-time local-space bounds used by frame evaluation | optional (`ComponentStore<LocalBoundsComponent>`) |
| `ContainerMetadata` | layout type/gap/padding/align/cols/child order (`EntityId`s) | optional containers (`ComponentStore<ContainerMetadata>`) |
| `CoordinateFrameComponent` | domain/scale/padding/grid/ticks/tick labels | optional (plot hosts; sole source for hosted-child coordinate resolution) |
| `PersistenceComponent` | `persistent: bool` | optional (`ComponentStore<PersistenceComponent>`) |
| `PlanOwnership` | unique plan-mount identity | optional for actors declared by a mounted local plan (`ComponentStore<PlanOwnership>`) |
| `MethodTableId` | handle to an immutable, instance-bound callable table | optional for expanded component instances (`ComponentStore<MethodTableId>`) |
| `PublicPropsComponent` | exported part-property alias table (`alias -> (EntityId, property)`) | optional for expanded component instances (`ComponentStore<PublicPropsComponent>`) |
| `AutoColorComponent` | auto-color slot | optional (`ComponentStore<AutoColorComponent>`) |
| `ChildOrderComponent` | `PropertyTrack<Vec<EntityId>>` | optional (`ComponentStore<ChildOrderComponent>`) |
| `TranscriptComponent` | speech transcript | optional (`ComponentStore<TranscriptComponent>`) |
| `LegendTracks` | legend entries | optional (`ComponentStore<LegendTracks>`) |
| `EffectChainTrack` | canonical effect stages and named Vignette center tracks for filter scopes | optional (`ComponentStore<EffectChainTrack>`) |
| `ActorCaps` (overrides) | explicit capability overrides for extension primitives | optional (`ComponentStore<ActorCaps>`, `caps_overrides`) |

`caps` is stored as `RequiredStore<ActorCaps>` initialized at `spawn`/`set_identity`
from the catalog, making frame-time checks true `Copy` field reads without catalog
scans; `caps_overrides` remains available for extension overrides with `World::set_caps`.
`behavior` is stored as `RequiredStore<BehaviorId>` initialized at `spawn`/`set_identity`,
providing $O(1)$ indexable lookup of `BehaviorDef` in `BehaviorRegistry`.
`TextTracks`, `ShapeTracks`, and `HighlightTracks` are optional component stores populated
only when an entity's behavior family requires them (`ShapeTracks` for vector shapes, `TextTracks`
for `Text`/`Code`/`Math`/`Counter`/`Captions`, `HighlightTracks` for `Math` actors). Fallback static default
tracks (`default_shape`, `default_text`, `default_highlight`) serve unchanged read accessors when absent.
Payload stores (`PlotPayload`, `SvgPayload`, `ImagePayload`) are separate optional stores.
`World::actor_type(id)` and `World::label(id)` are the identity accessors; `visible`, `locked`,
`camera_follow`, `parallax`, `hidden_by_default` and `first_seen_ms` read through `World::meta(id)`.
`property_plan` is sparse; `World::property_plan(id)` returns `default_property_plan` when absent,
and `World::property_plan_mut(id)` allocates on first write. Tagged properties (including `legend`)
route through this plan; `callout_place` keeps its dedicated typed track.

### 2.3 Resources (deliberately not components)

- `Environment` / `env_base` / `env_pool`: the language reads actors by label.
- Modifier `Overrides`: keyed by expression targets, including synthesized
  array labels (`base__n`); it is per-frame evaluation state.
- `audio_segments`: ordered export list consumed by `animatix-render` as
  `&[AudioSegment]`. An optional `actor_id` links a segment to its volume
  track in `World`; the segment does not duplicate the actor's component data.
  A segment can have a nonzero source offset for clipped video audio.
  Carry bags do not serialize audio segments or their ids.
- `background_color`, `camera`, colorschemes, asset cache, font context,
  layout engine/caches, `variable_tracks`, `action_events`, config/duration,
  modifier programs.
- `referenced_roots` / `wildcard_actors` / `referenced_properties`: the
  build's expression-analysis tables, keyed by label because expressions name
  actors by label; they seed the frame-env injection plan.
- `modifier_written_targets` / `frame_written_vars`: which actor labels and
  variables modifier blocks write — the label set is authored in the source.
- `block_scope` / `build_loop_scopes` / `build_plan_ownership`: build-only
  lexical/mount stacks, empty after building.
- The immutable component-method registry holds pre-bound callable tables by
  `MethodTableId`. Frame actor references carry derived entity/table handles;
  isolated function environments share only actor-reference bindings as lexical
  values.
- Layout admission (`ContainerLayoutChild`) and resolved positions
  (`LayoutPositions`) are keyed by `EntityId` end to end; labels appear only
  at the GUI/call boundary.

Adding a resource instead of a component is a decision to document in the PR:
"looked up by label/order, not by entity id".

### Local timeline plans

`#{ ... }` and user functions that return `Timeline` build immutable
local-time plans. Their actor references are scoped to each mount; the engine
resolves them into the current host timeline only when it mounts the plan.
Plans lower into the host's ordinary timeline rather than running as per-frame
nested schedulers. Local markers must resolve to finite build-time durations;
runtime inputs cannot change the plan's schedule.

Mount-local actors use an internal label namespace that source declarations
cannot spell. Their ownership is a `World` component keyed by `EntityId`,
independent of their spatial parent. Passing an existing actor into a plan does
not transfer its ownership. Private actors stay in the host after the local
clock ends, but cannot be persisted or included indirectly in a parent's carry
snapshot. Nested mounts retain their own ownership tokens.

### 2.4 Behavior Layer: Family Systems and Extension Adapter

The behavior layer decouples actor identity and lifecycle from monolithic trait objects. Every entity in `World` has a required `BehaviorId` component that maps in $O(1)$ time to an immutable `BehaviorDef` stored in `BehaviorRegistry`.

#### BehaviorId and BehaviorDef
- `BehaviorId(u16)`: Compact, Copy-friendly integer handle. Enabled rows of `BUILT_INS` occupy the initial contiguous range in canonical order; runtime extensions receive IDs after those rows in registration order.
- `BehaviorDef`: Stores `id: BehaviorId`, `name: Box<str>`, `caps: ActorCaps`, and `source: BehaviorSource` (`Family(FamilyBehavior)` for built-ins, `Extension(Arc<dyn Primitive>)` for extensions).

#### Family Systems (`timeline/behavior/builtin/`)
Built-in primitives are organized into 8 domain family systems under `timeline/behavior/builtin/`:
1. **`shape`**: Vector shape geometry rendering and state evaluation (`Rect`, `Ellipse`, `Line`, `Arrow`, `Polygon`, `Path`).
2. **`text`**: Typographic rendering, font compilation, `Math` OpenType layout, and `Code` syntax highlighting (`Text`, `Code`, `Math`, `Counter`).
3. **`media`**: Asset and streaming payloads (`Image`, `Svg`, `Audio`, `Video`, `Snapshot`, `Emitter`).
4. **`plot`**: Mathematical function and coordinate plotting (`Graph`, `PlotCurve`, `VectorField`, `Heatmap`, `ContourSet`, `NumberPlane`, `BarChart`).
5. **`container`**: Layout-constrained flex containers (`Row`, `Col`, `Grid`, `Stack`), structural grouping (`Group`), and `Anchor`.
6. **`effect`**: GPU shader compositing and offscreen scopes (`Filter`, `Mask`).
7. **`captions`**: Speech-synchronized subtitles and cues (`Captions`, `Cue`).
8. **`annotation`**: Targeted UI and diagram elements (`Callout`, `Legend`, `Connector`).

#### Direct Function Pointers vs. Extension Adapter
- **Built-in primitives**: Execute via direct, unboxed function pointers stored in `FamilyBehavior` (`EvaluateFn` and optional `BuildExtraFn`), eliminating dynamic trait-object dispatch on the inner frame loop.
- **Extension primitives**: Rust extensions implement `Primitive` and register via `BehaviorRegistry::register_extension` as `BehaviorSource::Extension(Arc<dyn Primitive>)`. `BehaviorDef::evaluate` adapts them by calling `Primitive::evaluate`, keeping the internal hot path monomorphic.

#### Retention of Render Recursion
Scene evaluation (`render_actor_node_by_id`, `evaluate_node_by_id`) deliberately retains hierarchical tree recursion rather than a flat linear loop for three reasons:
1. **Static Subtree Caching**: Subtrees with no animated properties or active modifier targets are cached into pre-rendered renderer-neutral `crate::scene::Scene` buffers and blitted in one operation.
2. **Camera and Coordinate Scopes**: Ancestor transforms, camera projections, and layout offsets accumulate naturally along recursive descent without intermediate stack allocations.
3. **Filter input and compositing order**: A content filter rasterizes its children to a region texture and composites in painter order; a backdrop filter samples the rendered base and composites content above the effect; `Mask` clips its child stream.

## 3. Access layer

`EntityRef<'w>` (Copy) and `EntityMut<'w>` are the only entity access surface for
call sites outside `world/`:

```rust
let e = timeline.entity("card").unwrap();
let size = timeline.world().geometry(e.id()).size.get(time_ms, DEFAULT_LAYOUT_HALF_SIZE);
let children = e.hierarchy().children.clone();

if let Some(mut e) = timeline.entity_mut("card") {
    e.meta_mut().locked = true;
    timeline.world_mut().geometry_mut(e.id()).size.ensure(default)
        .add_keyframe(t, v, Easing::Linear);
}
```

- Required-component accessors are infallible; optional ones return `Option`.
- `Timeline::entity(label)` is the boundary conversion from the language's
  label to `EntityId`. Inside a system, pass `EntityId` and use
  `entity_by_id`.
- Code that needs two components mutably at once uses `World::split_*_mut(id)`
  helpers rather than interior mutability.
- Tier data is reached through `World` id accessors or `World::fields(id)`;
  there is no aggregate per-actor struct.

## 4. Systems

| System | Location | Input |
|---|---|---|
| Build | `timeline/build/*` | `&mut World`, build resources, diagnostics |
| Property write | `timeline/property_engine/`, `assignments/*` | `&mut World` + `EntityId` |
| Frame evaluation | `timeline/scene_eval/*`, `primitives/*` | `&World` + `EvalCaches` |
| Layout | `timeline/layout.rs`, `timeline/taffy_layout/` | `&World` (hierarchy + container + geometry) |
| Persistence | `timeline/persistence/`, `snapshot/*` | `&World` → `EntitySnapshot` |
| GUI | `crates/animatix-gui` | `EntityRef` for inspection; source editor changes trigger rebuilds. No semantic AST-edit API. |

Evaluation must never allocate a label `String` or hash a label per node. The
only label touch points are build, expression env construction, diagnostics and
serialization. Two label-keyed structures deliberately remain at frame
boundaries: `SceneProgram::items`/`precise_bounds` (built once per evaluated
frame for tooling/GUI) and modifier `Overrides` (keyed by authored expression
targets).

## 5. Snapshots and serialization

`CarryBag`/`CarryEntry` serialize one entry per actor, with each property tier
as its own field (`CarryEntry::style`, `geometry`, `shape`, `text`, `highlight`,
`property_plan`, `payload`, …) collapsed to a single t=0 keyframe by its per-tier
helper (`snapshot_style_at`, `snapshot_geometry_at`, …).

- `CarryEntry::container_layout` carries container metadata as a whole;
  `CarryEntry::child_order` carries animated `swap`/`reorder` state as labels
  remapped to destination ids on injection.
- `CarryEntry::caps` carries extension capability overrides; `CarryEntry::meta`
  carries declaration-authored `EntityMeta` fields when non-default (`visible`,
  `camera_follow`, `parallax`, `hidden_by_default`, excluding `locked` and
  `first_seen_ms`).
- `CarryEntry::local_bounds` carries declaration-time local bounds;
  `CarryEntry::coordinate_frame` carries a persistent `Graph`'s domains, scales,
  and padding.
- `inject_entry` is two-pass: create every entity and component first, then
  link hierarchy / child order by label.
- `CarryBag` stays label-keyed on the wire; `EntityId` is never serialized.
- Plan-local entities and `MethodTableId` handles are excluded from carry
  snapshots. Counter glyph data is derived and rebuilt on injection using the
  destination font context.
- New snapshot fields carry `#[serde(default)]` and extend the `timeline/persistence/`
  and `extension_context/` round-trip tests.

## 6. Adding a component

1. Define `pub struct XComponent` in `timeline/components.rs`
   (`Clone`, `Debug`; `Serialize/Deserialize` behind `feature = "serde"` when
   it belongs in a snapshot).
2. Choose the store: `RequiredStore<X>` if every entity must have it, otherwise
   `ComponentStore<X>`. Add it to `World` plus `for_each_required_store!` or
   `for_each_optional_store!`.
3. Add `EntityRef::x()` (and `EntityMut::x_mut()` when writable). Keep the
   accessor `#[inline]`.
4. Remove any old field/table and its label lookup in the same change; update
   every call site to the accessor.
5. Extend the per-tier snapshot helper (`snapshot_*_at`) / `inject_entry` and
   the round-trip test.
6. Add a test for component presence, snapshot round-trip, and frame-cache
   invalidation on write.
7. Update this table and `docs/architecture.md` §2; if it is a new resource
   instead, record why in §2.3.

## 7. Structure gate

`tools/ci/ci.sh gate structure` runs `tools/quality/structure.sh`, capping file
size and function length directly:

- **Files.** Hard ceilings: production files ≤ 1500 lines; test files
  (`*/tests/*`, `*/tests.rs`, `*_tests.rs`) ≤ 2000 lines. Non-blocking soft
  watermarks (`PROD_FILE_WARN=1200`, `TEST_FILE_WARN=1400`, set `0` to disable)
  emit `WARN` diagnostics so files are split before parallel PRs collide with
  the ceiling.
- **Functions.** Production functions ≤ 250 lines; test functions (in test paths,
  `#[cfg(test)] mod`, or `#[test]`-family attributes) ≤ 300 lines, counted from
  the `fn` line through the closing brace inclusive.
- **Function allowlist.** Over-limit functions are frozen in
  `tools/quality/function-size-allowlist.tsv` as `path<TAB>fn_name<TAB>max_lines`.
  This is a ratchet: delete a row when shortened/split/moved, never add a row for
  new code or raise one. `tools/quality/structure.sh --seed` re-freezes without
  raising rows. Stale rows fail the gate.
- **`mod.rs`.** A `mod.rs` over 100 lines may not declare `impl` or a
  body-bearing `fn`; declaration-only `mod.rs` files are unrestricted.
- **Output.** Violations fail with `FAIL path:line fn name: N lines > max M` or
  `FAIL stale row <allowlist>:<line>: …`; a clean run prints
  `structure: ok (X files, Y functions, Z allowlisted)`.

Splitting rules: pure moves plus `pub use` re-exports, no behaviour change in
the same commit; `foo.rs` becomes `foo/mod.rs` + domain modules. For unit tests,
never append to a test file over 1200 lines; convert `foo/tests.rs` into
`foo/tests/mod.rs` (declaration-only, ≤ 100 lines) + `helpers.rs` (shared
fixtures) + themed submodules (~300–600 lines each).

### Orthographic model evaluation

Each catalog entry declares its spatial role. The syntax checker, completions and
timeline builder use those declarations to derive the domain of each child. The
geometry component stores the resolved model-space tracks and optional path,
surface or swept tube. Hosts that declare a section plane store a normalized
local normal and a signed offset track. The renderer inherits section planes
along the model hierarchy. A named Anchor exposes the projected point through
the same geometric member lookup that resolves mounted face centers. Style, timing and entity hierarchy use the existing components.

The surrounding Space3D supplies the camera. A Plane or box face projects its
children through an affine map. Scene evaluation compares depths from box and sphere
intersections, interpolated stroke segments and surface triangles. The same depth
query clips vector artwork and determines the pick target. Model-space samples can
be reused when only the camera moves. The resulting image and vector operations
use the existing Scene boundary. Snapshot and carry sample the pose, plot function
and camera at the source time.
