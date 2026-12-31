//! Timeline: the compiled animation package — a parent→children scene graph with
//! keyframed property tracks per actor. The graph drives transform/opacity
//! inheritance; tracks store animated values over time.
//!
//! `build/` lowers the AST into a `Timeline` once; `scene_eval/` samples tracks
//! per frame, runs `always` modifiers, resolves anchors, and emits a
//! `crate::scene::Scene`. The compile target is the post-expansion program, not the raw
//! parser AST.
/// Timeline action processing (hover, click, etc.).
pub mod actions;
mod actor_aliases;
mod hit_region;
mod paint_coverage;
pub use hit_region::HitRegion;
pub mod actor_caps;
/// Asset loading and caching.
pub mod assets;
mod assignments;
pub mod audio_analysis;
pub mod behavior;
pub use behavior::{BehaviorDef, BehaviorId, BehaviorRegistry};
mod build;

pub(crate) fn statements_reference_faces(statements: &[crate::ast::Stmt]) -> bool {
    build::referenced_roots::scan_references(statements).faces_referenced
}
pub(crate) use build::parse_work_input_schema_standalone;
pub use build::{BuildOptions, CarryInput};
pub use evolve::{DEFAULT_EVOLVE_CACHE_MAX_BYTES, EvolveBakeCache};
mod builtins;
pub(crate) mod callable;
pub mod callout_geometry;
pub(crate) mod camera;
pub use camera::follow::review::{CameraFollowPoints, CameraShotInfo, CameraShotSubject};
pub mod colorscheme;
pub mod compiler;
pub mod components;
pub(crate) mod compound_assign;
mod contact_shadow;
mod projection;
pub use components::{
    AutoColorComponent, ChildOrderComponent, CoordinateContext, CoordinateFrameComponent,
    CoordinateFrameTarget, GraphAxisOptions, LocalBoundsComponent, PersistenceComponent,
    TranscriptComponent,
};
pub use projection::{SpatialActorBox, SpatialRenderPathInfo};
pub(crate) mod declarations_text;
/// Post-processing effects, chain storage, and the compositing backend boundary.
pub mod effects;
pub mod entity;
pub use entity::{EntityId, EntityStore};
/// Public timeline data types: build quality, layout, scene dimensions, audio, variable tracks.
mod types;
pub(crate) use types::value_is_interpolatable;
pub use types::{
    AudioSegment, BuildQuality, ContainerLayoutChild, ContainerMetadata, DebugRenderOptions,
    HasDuration, LayoutEngine, LayoutType, SceneDimensions, SpatialDepthMode, SpatialHitMode,
    SubtitleTrack, VariableTrack, collect_all_keyframe_times, gap_uniform, padding_uniform,
};
/// The ECS world: entities, component stores, and entity views.
pub mod world;
pub use world::{ComponentStore, EntityMut, EntityRef, RequiredStore, World};
/// Evaluation environment for expressions.
pub mod env;
pub(crate) mod env_keys;
pub mod eval_shared;
pub(crate) mod evolve;
pub(crate) mod fn_eval;
/// Identifies a presented frame and skips a raster while the previous one is on screen.
pub mod frame_signature;
/// Typed work-level parameter schema, validation policy, and JSON/CSV coercion.
pub mod input_schema;
pub use input_schema::{
    InputSpec, OutOfBoundsPolicy, ValidatedWorkInputs, WorkInputSchema, WorkInputType,
    WorkInputValidationError,
};
mod runtime_inputs;
pub use runtime_inputs::{RuntimeInputError, RuntimeInputs};
/// Image loading utilities.
pub mod image;
pub mod inline_keyframes;
pub mod interaction;
pub mod kurbo_shapes;
pub(crate) mod layout;
mod media;
mod model_asset;
/// Modifier statement execution (Dual-Rail VM with direct-AST fallback).
pub mod modifier_exec;
/// Unified modifier runtime (`block`, `fallback`, `overrides`, `ModifierVmHost`, compilation & execution).
pub mod modifiers;
pub use modifiers::{
    FrameOverrides, ModifierBlock, ModifierCache, ModifierOverrides, NodeOverrides,
};
/// Path morphing between vector shapes.
pub mod morph;
pub(crate) mod particles;
pub mod path;
pub(crate) use path::commands as path_commands;
pub use path::{data as path_data, progress as path_progress};
pub mod plan;
pub(crate) use plan::lowerer as plan_lowerer;
pub use plan::value as plan_value;
pub(crate) mod plot;
pub(crate) mod snapshot;
pub mod video;
pub(crate) use build::plot::{BarChartLayout, parse_bar_chart_data_expr};
pub(crate) use plot::BarDataTransition;
mod position;
pub(crate) mod property_engine;
pub mod property_registry;
pub mod property_track;
pub(crate) mod relative_layout;
pub(crate) mod scene_stats;
pub(crate) mod taffy_layout;
pub mod text_subunits_runtime;
pub(crate) mod value_parser;
pub mod vm;
pub use vm::CompiledProgramCache;
#[doc(hidden)]
pub use vm::bench_support as vm_bench;

pub use plan::{DynTrack, PropertyKind, PropertyPlan, PropertySlot};
pub(crate) use property_engine::values_wrap;
pub use property_engine::{
    PropertyValue, read_property_plan_slot, write_property_field, write_property_plan_slot,
};
pub use property_registry::{
    ActorField, LEGEND_SUM_VARIANTS, PROPERTY_REGISTRY, PropertyFlags, PropertySchema, SumVariant,
    ValueType, allowed_property_indices, lookup_property, property_id, property_name,
    property_schema_by_id,
};
pub(crate) mod actor_points;
/// Plot-host coordinate frame access surface.
mod coordinate_frame;
pub use actor_points::ActorPoint;
/// Frame environment construction ([`Timeline::build_frame_env`]) and modifier execution.
mod frame_env;
mod index;
/// Legend track storage.
pub mod legend;
pub(crate) mod lookup;
mod primitive;
mod scene_eval;
pub mod scene_program;
mod sequence;
pub use legend::{LegendMode, LegendTracks};

pub use plan_value::{
    ActorRef, BoundBuiltinCall, PlanDuration, PlanOp, TimelinePlan, TimelinePlanBuilder,
};
/// Vector shape definitions and rendering.
pub mod shapes;
/// SVG parsing and manipulation utilities.
#[cfg(feature = "svg")]
pub mod svg;
#[cfg(feature = "svg")]
pub mod svg_import;
mod timing;
pub use timing::parse_easing_name;
/// Keyframed property tracks, tier sub-structs, and helpers.
pub mod animation_track;
/// Field dispatch and track access for property animation.
pub mod dispatch;
/// Scene persistence: CarryBag, CarryEntry, snapshot helpers.
pub mod persistence;
pub mod utils;

pub(crate) use assignments::recompile_text_at_assignment;
pub use build::{
    bind_input_loop, extract_work_input_schema, install_input_methods, prepare_input_environment,
    prepare_input_environment_with_inputs,
};
pub use builtins::load_standard_library;
use colorscheme::ResolvedColorscheme;
pub use colorscheme::{ActiveTheme, Appearance, BuiltInTheme, ResolvedCustomTheme, ThemeCatalog};
mod messages;
pub use env::{CapturedEnv, Environment, EvalError, Value};
#[cfg(feature = "image-decode")]
pub use image::load_image;
pub use index::TimelineIndex;
pub use kurbo_shapes::{KurboShape, morph_kurbo_shapes, morph_kurbo_shapes_default};
use lookup::{
    assignment_target_key, best_path_suggestion, evaluate_expr_with_lookup_diagnostic,
    for_iter_values, parse_color_in_env_with_lookup_diagnostic,
    parse_color_value_with_lookup_diagnostic, set_lookup_color_into, set_lookup_vec2_into,
};
pub(crate) use lookup::{
    evaluate_expr_with_lookup_diagnostic as lookup_evaluate_expr_with_lookup_diagnostic,
    parse_numeric_vec2_with_lookup_diagnostic as lookup_parse_numeric_vec2_with_lookup_diagnostic,
};
pub use messages::{FluentResourcePaths, FluentResources};
pub use morph::{
    MorphOptions, MorphStrategy, evaluate_paths_with_options, interpolate_text_paths,
    interpolate_vello_paths,
};
use plot::{sample_recursive_cartesian, sample_recursive_parametric, sample_recursive_polar};
pub(crate) use position::preserve_instant_delayed_value;
pub use position::scene_anchor_point;
use position::{
    apply_explicit_position_binding, mark_track_manual_position,
    preserve_discrete_position_state_before, resolve_position_binding_with_lookup_diagnostic,
    set_track_position_binding,
};
pub(crate) use primitive::PrimitiveFamilyDescriptor;
pub use shapes::{
    ShapeType, VectorShapeState, VectorShapeStyle, apply_vector_shape_defaults,
    apply_vector_shape_property, build_shape_vello_path, build_vector_shape_vello_path,
    default_stroke_width, extract_shape_state_values, finalize_vector_shape_state,
    parse_path_commands_expr, shape_type_for_actor, vector_shape_uses_custom_path,
};
#[cfg(feature = "svg")]
pub use svg::{ParsedSvgNode, parse_svg, parse_svg_node};
#[cfg(feature = "svg")]
pub use svg_import::{SvgImportError, import_svg};
pub(crate) use timing::{
    BlockTimingDefaults, ModifierHost, ParsedTimingModifiers, config_string_value, easing_to_expr,
    parse_block_timing_modifiers, parse_duration_literal, parse_timing_modifiers,
    resolve_timing_with_defaults,
};

use crate::diagnostics::{BuildReport, Diagnostic, DiagnosticCode, DiagnosticPhase};

pub use actor_caps::{ActorCaps, ActorCategory, ShapeKind, TextKind};
pub use animation_track::{
    ActionCategory, ActionEvent, ConnectorEndpoint, ConnectorRouting, DEFAULT_LAYOUT_HALF_SIZE,
    DEFAULT_WHITE, GeometryTracks, PlacementMode, PositionBinding, RelativeEdge, ResizeMode,
    SceneAnchor, ShapeTracks, StyleTracks, TextTracks,
};
pub use animatix_core::builtins::{caps_for_type, caps_from_info};
pub use dispatch::{TrackFieldMut, TrackFieldRef};
pub use property_track::{Easing, Interpolate, PropertyTrack, TrackAccessor};
use timing::{
    ParsedStaggerModifiers, StaggerMetric, StaggerOrigin, has_non_default_morph_options,
    parse_stagger_modifiers, push_modifier_diagnostic, push_unknown_target_path_diagnostic,
    push_unsupported_stagger_statement_diagnostic, sequence_stmt_kind,
};
pub use world::{ActorProvenance, ComponentProvenance, LoopProvenance, SynthesizedOrigin};

pub use crate::primitives::primitive_info_by_name;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub use crate::renderer::types::{
    GradientExtend, GradientShape, GradientSpace, GradientSpec, VelloPath,
};
pub use utils::{
    evaluate_expr, parse_color, parse_color_in_env, resolve_color_in_env, time_to_ms,
    time_to_ms_at_beat,
};

use crate::ast::{Expr, Modifier, Stmt};
use crate::easing::*;

/// Static subtree cache value: scene, precise bounds, observed items, and hit
/// regions. Keyed by `collect_items`, so a scene-only entry is never reused by a
/// program call that must report items.
type StaticSubtreeEntry = (
    kurbo::Affine,
    crate::scene::Scene,
    // Bounds captured for this subtree as `(bounds_slot, rect)` pairs.
    Vec<(u32, kurbo::Rect)>,
    Vec<crate::timeline::scene_program::SceneItem>,
    // Hit regions; only populated when the cache key requested them.
    Vec<HitRegion<EntityId>>,
);

/// Heap-boxed build-only deferred state (handoffs and `evolve` blocks/aliases)
/// so `Timeline` stays within its stack-size budget.
#[derive(Default, Clone)]
pub(crate) struct DeferredBuildState {
    pub(crate) pending_handoffs: Vec<actions::handoff::PendingHandoff>,
    pub(crate) pending_evolve_blocks: Vec<evolve::PendingEvolveBlock>,
    pub(crate) evolve_state_aliases: std::collections::HashMap<String, String>,
    pub(crate) next_anon_decl_id: usize,
    pub(crate) component_origins: crate::module::ComponentOriginRegistry,
    pub(crate) build_component_stack: Vec<world::ComponentProvenance>,
    pub(crate) build_loop_stack: Vec<world::LoopProvenance>,
}

/// Self-contained frame evaluation output for background lookahead workers and
/// pipelined export producers: rendered scene, painted hit regions, and runtime
/// diagnostics bundled together so callers never need to query mutable caches
/// on the worker `Timeline`.
#[derive(Clone)]
pub struct EvaluatedFrame {
    /// Encoded vector/image/effect scene for the evaluated frame.
    pub scene: crate::scene::Scene,
    /// Painted hit regions in front-to-back picking order (empty when disabled).
    pub hit_regions: Vec<HitRegion<String>>,
    /// Runtime diagnostics emitted while evaluating this frame.
    pub diagnostics: Vec<Diagnostic>,
}

/// Compiled animation package: scene graph, tracks, and evaluation state.
pub struct Timeline {
    /// The ECS world. Post-build mutation must go through [`Self::entity_mut`] or
    /// [`Self::world_mut`] so the frame cache is invalidated; direct store access
    /// is for the build phase, which runs before any cached frame exists.
    pub(crate) world: Arc<World>,
    pub(crate) background_color: PropertyTrack<[f32; 4]>,
    pub(crate) env: Environment,
    /// Build-only lexical scopes: local names and the overrides they shadow.
    /// Restored on exit; these are variables, never entity state or scene tracks.
    pub(crate) block_scope: Vec<std::collections::HashMap<String, Option<Value>>>,
    /// Build-only loop names, used to capture reactive bodies at their declaration.
    /// Empty after the build walk; these are lexical variables, not actor state.
    pub(crate) build_loop_scopes: Vec<Vec<String>>,
    /// Per-iteration `let` bindings declared inside build-time `for` loops,
    /// captured into reactive `always` bodies without altering build-time `let`
    /// state carry or `variable_tracks` semantics.
    pub(crate) build_loop_let_captures: Vec<Vec<String>>,
    /// Build-only plan ownership active while one plan body lowers statements.
    /// Each spawned entity receives a typed `PlanOwnership` component; this
    /// stack contains only the current placement tokens, never actor data.
    pub(crate) build_plan_ownership: Vec<world::PlanOwnership>,
    /// Typed placement requests awaiting the scene's completed authored tracks.
    snapshot_ids: Vec<EntityId>,
    /// Build-only deferred relative-position bindings (forward declarations or
    /// missing targets resolved during `finalize_assets_legend`).
    pub(crate) pending_relative_bindings: Vec<relative_layout::PendingRelativeBinding>,
    /// Heap-boxed build-only deferred handoffs and `evolve` state to keep `Timeline` compact.
    pub(crate) deferred_build: Box<DeferredBuildState>,
    /// Runtime primitive registry used by builds that supply extensions.
    pub(crate) primitive_registry: std::sync::Arc<crate::primitives::PrimitiveRegistry>,
    /// Dense, O(1) indexable behavior registry for built-ins and extensions.
    pub(crate) behavior_registry: std::sync::Arc<crate::timeline::behavior::BehaviorRegistry>,
    /// Optional extension context used during build.
    extensions: Option<std::sync::Arc<crate::extension_context::ExtensionRegistry>>,
    /// Frozen base environment entries (stdlib + colorscheme); avoids copying ~90 entries per frame.
    env_base: std::sync::Arc<crate::timeline::env::EnvMap>,
    /// Pooled frame environment handed back after each frame, keeping the
    /// overrides map and key `String`s alive so a steady-state loop allocates
    /// nothing. `invalidate_frame_cache` drops it to restore fresh-build semantics.
    env_pool: std::cell::RefCell<Option<crate::timeline::Environment>>,
    pub(crate) modifiers: Vec<Stmt>,
    /// Bare names any `always` block writes. A plot closure capturing one must
    /// resample per frame so the frame value shadows its build-time capture.
    pub(crate) frame_written_vars: std::sync::Arc<std::collections::HashSet<String>>,
    /// Validated modifier statement blocks. Populated during build.
    pub modifier_programs: Vec<Arc<ModifierBlock>>,
    /// Compiled 8-byte Dual-Rail VM programs for `always` modifiers.
    pub(crate) compiled_modifiers: Vec<modifiers::CompiledModifierPlan>,
    /// Actor targets written by modifier programs (e.g. `"circle0"` or array prefix `"ring"`).
    pub(crate) modifier_written_targets: std::sync::Arc<std::collections::HashSet<String>>,
    /// Actor labels whose layout-affecting sizing/text/counter properties are written by `always`.
    pub(crate) modifier_layout_targets: std::sync::Arc<std::collections::HashSet<String>>,
    /// Contextual `pose` state machine definitions declared in this timeline.
    pub(crate) pose_defs: Vec<interaction::PoseDef>,
    /// Actor labels targeted by any `pose` variant override.
    pub(crate) pose_targets: std::collections::HashSet<String>,
    /// Contextual `on <event>(target) { ... }` handlers declared in this timeline.
    pub(crate) on_events: Vec<interaction::OnEventDef>,
    colorscheme: ResolvedColorscheme,
    style_preset: build::StylePreset,
    pub(crate) theme_catalog: Option<Arc<ThemeCatalog>>,
    pub(crate) export_preset: Option<String>,
    /// `config { bg: color }` override preserved even when `colorscheme` is also set.
    pub(crate) configured_bg_color: Option<[f32; 4]>,
    /// `config { canvas_size: (w, h) }`, which supplies the document layout coordinate space.
    pub(crate) canvas_size: Option<(u32, u32)>,
    /// `config { duration: N }` in seconds. It *overrides* the keyframe-inferred
    /// length rather than extending it, so the timeline ends there even if
    /// keyframes continue past it — see [`Timeline::playback_duration_seconds`].
    pub(crate) declared_duration_s: Option<f64>,
    /// `config { tail: Ns }` in seconds, appended to auto-derived playback duration
    /// when `config { duration }` is omitted.
    pub(crate) tail_seconds: Option<f64>,
    /// Latest authored keyframe marker timestamp in milliseconds, so auto-derived
    /// duration reaches even empty/hold tail markers.
    pub(crate) max_authored_marker_ms: u64,
    /// Build-only maximum end time (in ms) of animations scheduled inside the
    /// currently executing keyframe block; drives `#>` / `#>Ns` resolution.
    pub(crate) current_block_max_end_ms: f64,
    /// `config { ease: ... }` scene-wide default easing for timed animations.
    pub(crate) default_easing: Option<Easing>,
    /// Build-only block-level timing defaults from the enclosing keyframe header
    /// (e.g. `#0.25s [1.75s, in_out]`).
    pub(crate) active_block_timing: Option<BlockTimingDefaults>,
    /// Latest finite end of a lowered local time scope. Reactive `always`
    /// bodies do not create ordinary keyframes, but their scope still extends
    /// the inferred content duration so playback reaches its end boundary.
    pub(crate) local_time_scope_end_ms: u64,
    /// Affine local-clock scale active while lowering a reusable plan.
    pub(crate) plan_clock_rate: f64,
    pub(crate) compiling_particle_clip: bool,
    /// Resolved absolute keyframe marker times indexed by authored source span.
    pub(crate) resolved_markers: Vec<(crate::ast::Span, f64)>,
    /// Named scene times in seconds and their source locations.
    pub(crate) named_cues: std::collections::BTreeMap<String, (f64, Option<crate::ast::Span>)>,
    /// Next auto-color slot for `color: auto`: a scene-level allocation counter,
    /// not per-entity state (the slot itself lives in [`AutoColorComponent`]).
    pub(crate) next_auto_color_index: usize,
    /// Memoized layout-admitted children per container. Cleared by
    /// `invalidate_frame_cache` with the layout engine cache it shares.
    pub(crate) layout_children_cache:
        std::cell::RefCell<std::collections::HashMap<EntityId, Arc<Vec<ContainerLayoutChild>>>>,
    pub(crate) layout_engine: LayoutEngine,
    /// True once any `evolve` simulation track is baked into `variable_tracks`.
    pub(crate) has_evolve_tracks: bool,
    /// `config { seamless_loop: true }`: the build checks that keyframed values wrap at the seam.
    pub(crate) seamless_loop: bool,
    /// `config { bpm: N }` as one beat in milliseconds; `None` uses the default tempo.
    pub(crate) beat_ms: Option<f64>,
    /// `--set NAME=VALUE` names, applied before and after the walk so a template's
    /// own top-level `let` acts as a default rather than a blocker.
    pub(crate) cli_defines: std::collections::HashSet<String>,
    pub(crate) asset_cache: std::sync::Arc<assets::AssetCache>,
    pub(crate) font_context: std::sync::Arc<crate::renderer::text::FontContext>,
    /// Build quality: plot sampling fidelity — Draft for GUI editing, Production for export.
    pub(crate) build_quality: BuildQuality,
    /// Default opacity for first-actor declarations without explicit `opacity`:
    /// 0.0 before the first keyframe (hidden until entrance), 1.0 inside one.
    pub(crate) default_opacity: f32,
    /// `persist camera` flag. The camera is not an entity and owns no track, so
    /// this is a scene resource, not a [`PersistenceComponent`].
    pub(crate) camera_persistent: bool,
    /// Interactive pause points in milliseconds marked by `#step` or `pause`.
    pub pause_points: Vec<u64>,
    /// Runtime text compiler with cache; `always` blocks can change text content, font family, or size.
    text_compiler: std::cell::RefCell<crate::renderer::text::TextCompiler>,
    /// Per-frame evaluation caches and transient state. Reset on clone.
    pub(crate) eval_caches: EvalCaches,
    /// Scene camera transform applied to every root node; written by `camera.*` assignments.
    pub(crate) camera: camera::Camera,
    /// Precomputed flag: whether `self.modifiers` addresses `camera.*`.
    pub(crate) modifiers_address_camera: bool,
    /// Precomputed flag: whether any `always` statement writes the `solo` flag,
    /// so frame evaluation must rescan solo state even without an authored flag.
    pub(crate) modifiers_write_solo: bool,
    /// Precomputed flag: whether `self.modifiers` reads `pointer` / `pointer.*`.
    pub(crate) modifiers_read_pointer: bool,
    /// Precomputed flag: whether `self.modifiers` reads `t`.
    pub(crate) modifiers_read_time: bool,
    /// Keyframe-scoped variable tracks: `let` inside keyframes becomes a
    /// piecewise-constant function of time injected into the frame environment.
    pub(crate) variable_tracks: Arc<BTreeMap<String, VariableTrack>>,
    /// Tracks the highest timestamp written to `variable_tracks` while all
    /// writes remain strictly non-decreasing and untweened. `None` once any
    /// out-of-order write or variable tween occurs.
    pub(crate) variable_tracks_monotonic_ms: Option<u64>,
    /// Numeric names a caller may override through the runtime-input overlay.
    /// Sorted for allocation-free whitelist validation.
    pub(crate) runtime_input_names: Vec<String>,
    /// Optional defaults and `[min, max]` bounds for hot `runtime_inputs`.
    pub(crate) runtime_input_specs: BTreeMap<String, InputSpec>,
    /// Typed work-level parameter schema declared via `config { inputs: { ... } }`.
    pub(crate) work_input_schema: WorkInputSchema,
    /// Effective resolved work-level parameter values (`defaults` merged with overrides).
    pub(crate) effective_work_inputs: BTreeMap<String, Value>,
    /// Actor labels referenced by any expression in the built program
    /// (`build::referenced_roots`). Injecting only these turns env construction
    /// from O(declarations²) into O(declarations × referenced); `None` injects
    /// everything (Timelines built without an AST scan).
    pub(crate) referenced_roots: Option<std::sync::Arc<std::collections::HashSet<String>>>,
    /// Whether any expression in the scene references `scene.stats`.
    pub(crate) stats_used: bool,
    /// Whether `is_animating` or a property reference (`&actor.prop`) was used.
    pub(crate) is_animating_used: bool,
    pub(crate) faces_referenced: bool,
    /// `Box3D` / `Cylinder` entities that own at least one declared `.faces.<slot>`
    /// child, so build-time `eval_env` injects face members in O(face hosts) without
    /// disabling `build_lookup_index`.
    pub(crate) declared_face_hosts: Vec<EntityId>,
    /// Actor labels that appeared as bare identifiers in expressions without a dot accessor.
    pub(crate) wildcard_actors: std::sync::Arc<std::collections::HashSet<String>>,
    /// Actor labels that may require full property injection at frame time
    /// (bare identifiers in frame expressions, method receivers, or aliasing bindings).
    pub(crate) frame_wildcard_actors: std::sync::Arc<std::collections::HashSet<String>>,
    /// Whether a frame expression invokes an opaque (non-stdlib, non-local) callable.
    pub(crate) has_opaque_frame_calls: bool,
    /// Map from actor label to the specific property names referenced in expressions.
    pub(crate) referenced_properties:
        std::sync::Arc<std::collections::HashMap<String, std::collections::HashSet<String>>>,
    /// Audio segments from Audio actors, muxed into video export.
    pub(crate) audio_segments: Vec<AudioSegment>,
    /// Action events collected during build, for GUI timeline visualization.
    pub action_events: Vec<crate::timeline::animation_track::ActionEvent>,
    /// Cache for static plot paths keyed by parameter hash.
    /// Survives across rebuilds when the GUI copies it from the old timeline.
    pub plot_path_cache: std::collections::HashMap<u64, Vec<VelloPath>>,
    /// Scene-independent modifier block cache eligible for reuse in an editor rebuild.
    pub(crate) modifier_cache: Option<Arc<modifiers::ModifierCache>>,
}

/// Cache entry for frame evaluation results.
#[derive(Clone)]
pub(crate) struct FrameCacheEntry {
    time_ms: u64,
    time_s: f64,
    /// Content signature of the read-only runtime-input overlay.
    runtime_input_key: u64,
    dimensions: SceneDimensions,
    spatial_depth: SpatialDepthMode,
    has_modifiers: bool,
    has_child_orders: bool,
    /// Structured frame program, including the authoritative encoded scene.
    /// Scene-only cache hits clone `program.scene` directly; the full program is
    /// cloned only on the observable (`collect_items`) restore path.
    program: Arc<crate::timeline::scene_program::SceneProgram>,
    /// Per-frame world-space bounds as `(bounds_slot, rect)` pairs, so a
    /// scene-only hit can restore `precise_bounds` without re-encoding. Kept
    /// separate from `program.precise_bounds`, which stays empty on that path.
    precise_bounds: Vec<(u32, kurbo::Rect)>,
    /// Whether the cached program was requested with observable item collection.
    collect_items: bool,
    /// Whether the cached frame suppressed the root background fill for alpha export.
    transparent_background: bool,
}

/// Memoized build-fixed classification for one entity: whether its transform
/// inputs are time-invariant and whether its whole subtree is. Both survive
/// until the next invalidation; one slot table halves the per-frame bookkeeping.
#[derive(Clone, Copy, Default)]
pub(crate) struct EntityStaticFlags {
    /// Memoized `is_transform_static` answer.
    pub(crate) transform: Option<bool>,
    /// Memoized `is_static_subtree_id` answer.
    pub(crate) subtree: Option<bool>,
}

/// Keyed by `(body_pointer_as_usize, kind_or_arity)`.
pub(crate) type FastPlotCache = std::cell::RefCell<
    std::collections::HashMap<
        (usize, usize),
        Option<std::sync::Arc<crate::timeline::plot::FastPlotProgram>>,
    >,
>;

/// Scene-wide build/world capabilities computed in a single entity pass and
/// invalidated in O(1) by `EvalCaches::clear()`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SceneCapabilities(u16);

impl SceneCapabilities {
    pub(crate) const HAS_SPATIAL_RASTER: u16 = 1 << 0;
    pub(crate) const BLEND_USED: u16 = 1 << 1;
    pub(crate) const Z_INDEX_USED: u16 = 1 << 2;
    pub(crate) const CAMERA_USED: u16 = 1 << 3;
    pub(crate) const CAMERA_EXEMPT_PRESENT: u16 = 1 << 4;
    pub(crate) const SOLO_SCAN_NEEDED: u16 = 1 << 5;
    pub(crate) const NEEDS_FRAME_ENV: u16 = 1 << 6;
    pub(crate) const NEEDS_FILTER_BACKEND: u16 = 1 << 7;
    pub(crate) const CAN_CULL_PLOT_INK: u16 = 1 << 8;

    #[inline]
    pub(crate) const fn from_bits(bits: u16) -> Self {
        Self(bits)
    }

    #[inline]
    pub(crate) const fn contains(self, flag: u16) -> bool {
        (self.0 & flag) != 0
    }

    #[inline]
    pub(crate) fn insert(&mut self, flag: u16) {
        self.0 |= flag;
    }
}

/// Per-frame evaluation caches and transient state.
///
/// These are deliberately reset (not cloned) when a [`Timeline`] is cloned, so
/// a cloned timeline starts with clean frame state while sharing the compiled
/// scene data. `Clone` therefore returns `Default` rather than copying cache
/// contents.
#[derive(Default)]
pub(crate) struct EvalCaches {
    /// Physical pixels per logical canvas unit for local raster content.
    raster_scale: std::cell::Cell<Option<f64>>,
    gpu_spatial: std::cell::Cell<bool>,
    spatial_quality: std::cell::Cell<Option<f64>>,
    spatial_rasters: std::cell::RefCell<projection::SpatialRasterCache>,
    /// Isolated evaluation state, allocated on the first shutter in a scene.
    exposure_sampler: std::cell::RefCell<Option<snapshot::ExposureSampler>>,
    /// Isolated vector capture includes ink beyond the live viewport.
    capturing_subtree: std::cell::Cell<bool>,
    /// Suppress authored/theme background fill and clear scene alpha to 0 for alpha export.
    pub(crate) transparent_background: std::cell::Cell<bool>,
    pub(crate) frame_time_s: std::cell::Cell<f64>,
    frame_cache: std::cell::RefCell<Option<FrameCacheEntry>>,
    /// Process-unique timeline instance ID for cross-document static-span hint isolation.
    instance_id: caches::TimelineInstanceId,
    /// Bumped by `invalidate_frame_cache`; exported as `Timeline::content_epoch` for frame signatures.
    content_epoch: std::cell::Cell<u64>,
    transform_cache: std::cell::RefCell<Vec<Option<scene_eval::TransformCacheEntry>>>,
    /// Absolute actor points folded after build or on first use. A missing value
    /// in a populated entry marks a point whose geometry must be sampled.
    fixed_actor_points: std::cell::RefCell<
        std::collections::HashMap<(EntityId, ActorPoint), Option<actor_points::FixedActorPoint>>,
    >,
    /// Memoized transform/subtree classification; cleared by `invalidate_frame_cache`.
    static_flags: std::cell::RefCell<Vec<EntityStaticFlags>>,
    // Eligibility hint for held poses; each encoding also checks its own affine.
    last_camera_affine: std::cell::Cell<Option<kurbo::Affine>>,
    static_subtree_cache: std::cell::RefCell<
        std::collections::HashMap<
            (EntityId, SceneDimensions, bool, DebugRenderOptions),
            StaticSubtreeEntry,
        >,
    >,
    /// Coalesced contiguous static root runs (`len >= 2`), invalidated by `EvalCaches::clear()`.
    static_run_cache: caches::StaticRunCache,
    /// True while evaluating a frame with `collect_items == true` (`evaluate_program_with_debug`).
    pub(crate) collecting_items: std::cell::Cell<bool>,
    #[cfg(test)]
    force_slow_paths: std::cell::Cell<bool>,
    scene_buffer: std::cell::RefCell<Option<crate::scene::Scene>>,
    /// Per-frame hit regions by entity id; [`Timeline::hit_regions`] materializes the label view.
    hit_regions: std::cell::RefCell<Vec<HitRegion<EntityId>>>,
    /// Dual-clock interaction state (`tau_ms`, pointer, active pose transitions).
    pub(crate) interaction: std::cell::RefCell<interaction::InteractionState>,
    /// Precise world-space bounds for the current frame, indexed directly by
    /// `EntityId.index()` (flat `Vec` stores, no string keys).
    precise_bounds: std::cell::RefCell<BoundsTable>,
    /// Pooled `(slot, rect)` buffer reused across `FrameCacheEntry` swaps.
    precise_bounds_buffer: std::cell::RefCell<Vec<(u32, kurbo::Rect)>>,
    pub(crate) runtime_diagnostics: std::cell::RefCell<Vec<crate::diagnostics::Diagnostic>>,
    /// Cohesive scene-wide capabilities derived in one world pass and reset in O(1).
    pub(crate) capabilities: std::cell::Cell<Option<SceneCapabilities>>,
    /// Authored solo gate; empty (and allocation-free) when nothing is soloed.
    pub(crate) solo: std::cell::RefCell<SoloState>,
    /// Whether any actor is soloed this frame; a bool load keeps the per-node gate free.
    pub(crate) solo_active: std::cell::Cell<bool>,
    /// Sparse lookup index used only during scene construction.
    build_lookup_index: std::cell::RefCell<Option<frame_env::BuildLookupIndex>>,
    /// Precomputed frame-env injection plan; see `timeline_impl::cache`.
    env_injection_plan: std::cell::RefCell<Option<std::sync::Arc<timeline_impl::EnvInjectionPlan>>>,
    /// The scene's background color for this frame, sampled once and read by the
    /// primitive `EvaluateCtx` (legend label contrast).
    background_color: std::cell::Cell<[f32; 4]>,
    /// Cache for compiled fast plot expressions across frames.
    pub(crate) fast_plot_programs: FastPlotCache,
    /// Pre-sampled frame-invariant parametric curves keyed by actor `EntityId`.
    pub(crate) pre_sampled_parametric: Box<
        std::cell::RefCell<
            std::collections::HashMap<EntityId, std::sync::Arc<plot::PreSampledParametricCurve>>,
        >,
    >,
    /// Content epoch at which `fast_plot_programs` was last verified/cleared.
    pub(crate) fast_plot_epoch: std::cell::Cell<u64>,
    /// Heap-boxed hierarchical static-run state and 2D Boolean CSG memo cache.
    pub(crate) hier_eval: Box<caches::HierarchicalEvalState>,
    /// Lazily derived per-container dynamic layout activity; cleared on invalidation.
    pub(crate) dynamic_layout_analysis: std::cell::RefCell<Option<DynamicLayoutAnalysis>>,
}

/// Per-container dynamic layout analysis derived lazily on demand.
///
/// Indexed densely by `EntityId.0` so per-node checks in render, actor-point,
/// and callout hot paths are O(1) array loads without hashing.
#[derive(Clone, Default)]
pub(crate) struct DynamicLayoutAnalysis {
    /// True iff at least one container in the timeline is dynamically laid out.
    pub(crate) has_any_dynamic: bool,
    /// True iff entity `id` is a layout container whose layout can change over time.
    pub(crate) dynamic_containers: Vec<bool>,
    /// True iff any strict ancestor of `id` is a dynamic layout container.
    pub(crate) has_dynamic_ancestor: Vec<bool>,
    /// True iff any strict ancestor of `id` is a dynamic layout container whose
    /// layout depends on a modifier-targeted entity.
    pub(crate) ancestor_layout_uses_modifiers: Vec<bool>,
}

/// Per-frame resolution of the authored `solo` flags: `visible` holds soloed
/// actors *and their ancestors* (traversal must reach a soloed descendant
/// through a non-drawing container), `soloed` the actors that draw. Both are
/// id-keyed and `None` when nothing is soloed, keeping the common path free of
/// lookups.
#[derive(Default)]
pub(crate) struct SoloState {
    visible: Option<std::collections::HashSet<EntityId>>,
    soloed: Option<std::collections::HashSet<EntityId>>,
}

impl SoloState {
    pub(crate) fn is_active(&self) -> bool {
        self.visible.is_some()
    }

    /// `true` when `id` is a soloed actor itself.
    pub(crate) fn is_soloed(&self, id: EntityId) -> bool {
        self.soloed.as_ref().is_some_and(|set| set.contains(&id))
    }

    /// `true` when `id` is a soloed actor or an ancestor of one.
    pub(crate) fn is_reachable(&self, id: EntityId) -> bool {
        self.visible.as_ref().is_some_and(|set| set.contains(&id))
    }
}

/// Dense per-frame precise-bounds storage (entity-id indexed).
///
/// `slots` is indexed directly by `EntityId.index()`; `written` lists this
/// frame's slots so clear, stash, and restore are flat `Vec<(u32, kurbo::Rect)>`
/// work — no string keys or hashing.
#[derive(Default)]
struct BoundsTable {
    slots: Vec<Option<kurbo::Rect>>,
    written: Vec<u32>,
}

mod bounds;
mod caches;
mod timeline_impl;

#[cfg(test)]
mod tests;
