//! Context types passed to [`Primitive`](super::Primitive) methods and the render recursion.

use crate::diagnostics::Diagnostic;
use crate::easing::Easing;
use crate::timeline::callout_geometry::TargetResolver;
use crate::timeline::{
    EntityId, Environment, SceneDimensions, Timeline, VectorShapeState, VectorShapeStyle, VelloPath,
};

/// Context passed to `Primitive::build()`.
pub struct BuildCtx<'a> {
    /// The timeline being built.
    pub timeline: &'a mut Timeline,
    /// Current time in milliseconds.
    pub time_ms: f64,
    /// Optional parent actor label.
    pub parent_label: Option<&'a str>,
    /// This actor's label (identity lives in `World`).
    pub label: &'a str,
    /// Build diagnostics collector.
    pub diagnostics: &'a mut Vec<Diagnostic>,
    /// Optional active coordinate context from parent host (e.g. `Graph`).
    pub coordinate_context: Option<crate::timeline::CoordinateContext>,
}

/// Timing and resource context for `Primitive::handle_assignment()`.
pub struct AssignmentCtx<'a> {
    /// Animation start time in milliseconds.
    pub t_start_ms: u64,
    /// Current time in milliseconds.
    pub time_ms: u64,
    /// Function blend mode for plot transitions, when authored.
    pub func_blend_mode: Option<crate::timeline::plot::FuncBlendMode>,
    /// This actor's label (identity lives in `World`).
    pub label: &'a str,
    /// Animation end time in milliseconds.
    pub t_end_ms: u64,
    /// Easing function for the animation.
    pub easing: Easing,
    /// Whether the animation is instant but delayed.
    pub instant_delayed: bool,
    /// Animation duration in milliseconds.
    pub duration_ms: f64,
    /// Font rendering context.
    pub font_context: &'a crate::renderer::text::FontContext,
    /// Text compiler for recompilation.
    pub text_compiler: &'a mut crate::renderer::text::TextCompiler,
    /// Shared asset cache for loading media referenced by assignments.
    pub asset_cache: &'a mut crate::timeline::assets::AssetCache,
    /// Math-highlight component for this actor.
    pub highlight: Option<&'a mut crate::timeline::animation_track::HighlightTracks>,
    /// Shape geometry tier for this actor.
    pub shape: Option<&'a mut crate::timeline::animation_track::ShapeTracks>,
    /// Geometry tier for this actor.
    pub geometry: Option<&'a mut crate::timeline::animation_track::GeometryTracks>,
    /// Style tier for this actor.
    pub style: Option<&'a mut crate::timeline::animation_track::StyleTracks>,
    /// Capability projection for this actor.
    pub caps: animatix_core::caps::ActorCaps,
    /// Text tier for this actor.
    pub text: Option<&'a mut crate::timeline::animation_track::TextTracks>,
    /// Registry-driven property plan for this actor.
    pub property_plan: Option<&'a mut crate::timeline::plan::PropertyPlan>,
    /// Primitive payload for this entity (plot/SVG/image state).
    pub payload: Option<&'a mut crate::primitives::PrimitivePayload>,
}

/// Context passed to `Primitive::render()`.
pub struct RenderCtx<'a> {
    /// Current vector shape state.
    pub state: &'a VectorShapeState,
    /// Shape style (color, stroke, fill).
    pub style: VectorShapeStyle,
    /// Current time in milliseconds.
    pub time_ms: u64,
    /// The rendered entity's id (identity lives in `World`).
    pub id: EntityId,
    /// Shape geometry tier — memoization home for the shape→path conversion.
    pub shape: Option<&'a crate::timeline::animation_track::ShapeTracks>,
}

/// Context passed to `Primitive::evaluate()`. All fields are immutable;
/// text-specific mutable state is in [`TextCompileCtx`].
pub struct EvaluateCtx<'a> {
    /// The rendered entity's id (identity lives in `World`).
    pub id: EntityId,
    /// This actor's label (identity lives in `World`).
    pub label: &'a str,
    /// Current time in milliseconds.
    pub time_ms: u64,
    /// Requested time in seconds, including sub-millisecond precision.
    pub time_s: f64,
    /// Local transform (parent * position * rotation * scale).
    pub local_transform: kurbo::Affine,
    /// Inherited opacity multiplier.
    pub opacity: f32,
    /// Scene dimensions.
    pub scene_dimensions: SceneDimensions,
    /// Sampled scene background color at this frame.
    pub background_color: [f32; 4],
    /// Property overrides from modifiers.
    pub overrides: Option<crate::timeline::modifiers::NodeOverrides<'a>>,
    /// Pre-sampled vector paths (includes procedural plot sampling).
    pub vector_paths: &'a [VelloPath],
    /// Shared image cache for native render commands that specify a URL.
    pub asset_cache: &'a crate::timeline::assets::AssetCache,
    /// Math-highlight component for this actor, when present.
    pub highlight: Option<&'a crate::timeline::animation_track::HighlightTracks>,
    /// Shape geometry tier for this actor, when present.
    pub shape: Option<&'a crate::timeline::animation_track::ShapeTracks>,
    /// Geometry tier for this actor.
    pub geometry: &'a crate::timeline::animation_track::GeometryTracks,
    /// Style tier for this actor.
    pub style: &'a crate::timeline::animation_track::StyleTracks,
    /// Text tier for this actor, when present.
    pub text: Option<&'a crate::timeline::animation_track::TextTracks>,
    /// Registry-driven property plan for this actor.
    pub property_plan: &'a crate::timeline::plan::PropertyPlan,
    /// Capability projection for this actor.
    pub caps: animatix_core::caps::ActorCaps,
    /// The owning world, when the caller has one (frame path); tests may omit it.
    pub world: Option<&'a crate::timeline::World>,
    /// Primitive payload for this entity (plot/SVG/image state).
    pub payload: Option<&'a crate::primitives::PrimitivePayload>,
    /// Narrow resolver for target actor bounds (targeted callout mode).
    pub target_resolver: Option<&'a dyn TargetResolver>,
    /// The actor's legend component, when it participates in a legend; supplied by
    /// the frame path so the Legend primitive needs no per-frame world lookup.
    pub legend: Option<&'a crate::timeline::LegendTracks>,
    /// Optional local bounds hint populated by shape evaluation (replaces TLS handoff).
    pub shape_bounds_hint: std::cell::Cell<Option<Option<kurbo::Rect>>>,
}

/// Frame-invariant, read-only state shared by every node rendered this frame;
/// bundling it keeps the recursion's argument list short. Per-container and
/// per-call values (`layout_positions`, `allow_pending_composites`) stay parameters.
#[derive(Clone, Copy)]
pub(crate) struct RenderFrame<'a> {
    /// Current time in milliseconds.
    pub(crate) time_ms: u64,
    /// Scene dimensions for this frame.
    pub(crate) scene_dimensions: SceneDimensions,
    /// Debug overlay options for this frame.
    pub(crate) debug_options: crate::timeline::DebugRenderOptions,
    /// Property overrides produced by modifiers.
    pub(crate) overrides: crate::timeline::modifiers::FrameOverridesRef<'a>,
    /// The frame environment, when modifiers or procedural plots needed one.
    pub(crate) frame_env: Option<&'a Environment>,
    /// Scene-local primitive draws excluded by a paint-only audit pass.
    pub(crate) paint_omissions: &'a [&'a str],
}

/// Mutable outputs of one render call. The table outputs and backend handle are
/// reborrowed unchanged when a container renders into a different scene.
pub(crate) struct RenderOutputs<'s, 'f> {
    /// Scene receiving the draw commands.
    pub(crate) scene: &'s mut crate::scene::Scene,
    /// Hit regions (world bounds) collected for this frame, keyed by entity id.
    pub(crate) hit_regions: &'s mut Vec<crate::timeline::HitRegion<crate::timeline::EntityId>>,
    /// Observable scene items, when collection was requested.
    pub(crate) program_items: &'s mut Option<Vec<crate::timeline::scene_program::SceneItem>>,
    /// The active filter backend, when one is available.
    pub(crate) filter_backend: &'s mut Option<&'f mut dyn crate::timeline::effects::FilterBackend>,
}

impl RenderOutputs<'_, '_> {
    /// Run `f` with the draw target temporarily replaced by `scene`. The Filter
    /// strategy renders into a shorter-lived offscreen scene, so we reborrow.
    pub(crate) fn with_scene<R>(
        &mut self,
        scene: &mut crate::scene::Scene,
        f: impl FnOnce(&mut RenderOutputs<'_, '_>) -> R,
    ) -> R {
        let mut swapped = RenderOutputs {
            scene,
            hit_regions: &mut *self.hit_regions,
            program_items: &mut *self.program_items,
            filter_backend: &mut *self.filter_backend,
        };
        f(&mut swapped)
    }

    /// [`Self::with_scene`] plus a replacement item sink, for the static-subtree
    /// cache that renders into a scratch scene *and* collects per-subtree items.
    pub(crate) fn with_scene_and_items<R>(
        &mut self,
        scene: &mut crate::scene::Scene,
        program_items: &mut Option<Vec<crate::timeline::scene_program::SceneItem>>,
        f: impl FnOnce(&mut RenderOutputs<'_, '_>) -> R,
    ) -> R {
        let mut swapped = RenderOutputs {
            scene,
            hit_regions: &mut *self.hit_regions,
            program_items,
            filter_backend: &mut *self.filter_backend,
        };
        f(&mut swapped)
    }

    /// Evaluate a matte subtree into `scene` without appending hit regions or program items
    /// to the outer frame outputs, returning the temporary hit regions for bounds fallback.
    pub(crate) fn with_isolated_scene(
        &mut self,
        scene: &mut crate::scene::Scene,
        f: impl FnOnce(&mut RenderOutputs<'_, '_>),
    ) -> Vec<crate::timeline::HitRegion<crate::timeline::EntityId>> {
        let mut scratch_hits = Vec::new();
        let mut no_items = None;
        let mut swapped = RenderOutputs {
            scene,
            hit_regions: &mut scratch_hits,
            program_items: &mut no_items,
            filter_backend: &mut *self.filter_backend,
        };
        f(&mut swapped);
        scratch_hits
    }
}

/// Mutable context for [`crate::primitives::Primitive::render_children_by_id`]:
/// a container primitive drives its own recursion instead of the pipeline
/// branching on a `ChildProcessing` value. The outputs are caller-local; the
/// rest is read-only frame state, and frame caches are reached via `timeline`.
pub struct RenderChildrenCtx<'a, 'b, 'c> {
    /// The timeline being rendered.
    pub timeline: &'a Timeline,
    /// Entity ID of the container whose children are being rendered.
    pub host_id: crate::timeline::EntityId,
    /// Label of the container whose children are being rendered.
    pub node_label: &'a str,
    /// Current time in milliseconds.
    pub time_ms: u64,
    /// The container's world transform.
    pub global_transform: kurbo::Affine,
    /// The container's inherited opacity.
    pub global_opacity: f32,
    /// Scene dimensions.
    pub scene_dimensions: SceneDimensions,
    /// Debug overlay options for this frame.
    pub debug_options: crate::timeline::DebugRenderOptions,
    /// Property overrides from modifiers.
    pub(crate) overrides: crate::timeline::modifiers::FrameOverridesRef<'a>,
    /// Resolved child layout positions for this frame (cheap Arc clone).
    pub layout_positions: std::sync::Arc<crate::timeline::layout::LayoutPositions>,
    /// The frame environment, when one was built.
    pub frame_env: Option<&'a Environment>,
    /// Whether the caller may park GPU filter composites for a later blit.
    pub allow_pending_composites: bool,
    /// Output scene for this frame.
    pub scene: &'b mut crate::scene::Scene,
    /// Output hit regions (world bounds) for this frame, keyed by entity id.
    pub hit_regions: &'b mut Vec<crate::timeline::HitRegion<crate::timeline::EntityId>>,
    /// Output observable scene items, when item collection was requested.
    pub program_items: &'b mut Option<Vec<crate::timeline::scene_program::SceneItem>>,
    pub(crate) paint_omissions: &'a [&'a str],
    /// The active filter backend, when one is available.
    pub filter_backend: &'b mut Option<&'c mut dyn crate::timeline::effects::FilterBackend>,
}

impl<'a, 'b, 'c> RenderChildrenCtx<'a, 'b, 'c> {
    /// This context's read-only frame state. The returned frame borrows the *frame
    /// data* (`'a`), not `self`, so the caller can still take the mutable outputs.
    fn render_frame(&self) -> RenderFrame<'a> {
        RenderFrame {
            time_ms: self.time_ms,
            scene_dimensions: self.scene_dimensions,
            debug_options: self.debug_options,
            overrides: self.overrides,
            frame_env: self.frame_env,
            paint_omissions: self.paint_omissions,
        }
    }

    /// Run `f` with bundled [`RenderFrame`] and mutable [`RenderOutputs`].
    pub(crate) fn with_frame_outputs<R>(
        &mut self,
        f: impl FnOnce(&Timeline, &RenderFrame<'_>, &mut RenderOutputs<'_, '_>) -> R,
    ) -> R {
        let frame = self.render_frame();
        let mut out = RenderOutputs {
            scene: &mut *self.scene,
            hit_regions: &mut *self.hit_regions,
            program_items: &mut *self.program_items,
            filter_backend: &mut *self.filter_backend,
        };
        f(self.timeline, &frame, &mut out)
    }

    /// Render one child by its label, forwarding `allow_pending_composites`.
    pub fn render_child(&mut self, child: &str) {
        if let Some(child_id) = self.timeline.world.tracks.get_id(child) {
            self.render_child_by_id(child_id);
        } else {
            let frame = self.render_frame();
            let allow_pending_composites = self.allow_pending_composites;
            let mut out = RenderOutputs {
                scene: &mut *self.scene,
                hit_regions: &mut *self.hit_regions,
                program_items: &mut *self.program_items,
                filter_backend: &mut *self.filter_backend,
            };
            self.timeline.evaluate_node(
                child,
                self.global_transform,
                self.global_opacity,
                &self.layout_positions,
                allow_pending_composites,
                &frame,
                &mut out,
            );
        }
    }

    /// Render one child directly by its `EntityId`, avoiding string hashing on the hot path.
    pub fn render_child_by_id(&mut self, child_id: crate::timeline::EntityId) {
        let frame = self.render_frame();
        let allow_pending_composites = self.allow_pending_composites;
        let mut out = RenderOutputs {
            scene: &mut *self.scene,
            hit_regions: &mut *self.hit_regions,
            program_items: &mut *self.program_items,
            filter_backend: &mut *self.filter_backend,
        };
        self.timeline.evaluate_node_by_id(
            child_id,
            self.global_transform,
            self.global_opacity,
            &self.layout_positions,
            allow_pending_composites,
            &frame,
            &mut out,
        );
    }

    /// Render one child into a caller-provided scene (Filter uses an offscreen sub-scene).
    pub fn render_child_into(&mut self, scene: &mut crate::scene::Scene, child: &str) {
        if let Some(child_id) = self.timeline.world.tracks.get_id(child) {
            self.render_child_into_by_id(scene, child_id);
        } else {
            let frame = self.render_frame();
            let mut out = RenderOutputs {
                scene,
                hit_regions: &mut *self.hit_regions,
                program_items: &mut *self.program_items,
                filter_backend: &mut *self.filter_backend,
            };
            self.timeline.evaluate_node(
                child,
                self.global_transform,
                self.global_opacity,
                &self.layout_positions,
                false,
                &frame,
                &mut out,
            );
        }
    }

    /// Render one child directly by its `EntityId` into a caller-provided scene.
    pub fn render_child_into_by_id(
        &mut self,
        scene: &mut crate::scene::Scene,
        child_id: crate::timeline::EntityId,
    ) {
        let frame = self.render_frame();
        let mut out = RenderOutputs {
            scene,
            hit_regions: &mut *self.hit_regions,
            program_items: &mut *self.program_items,
            filter_backend: &mut *self.filter_backend,
        };
        self.timeline.evaluate_node_by_id(
            child_id,
            self.global_transform,
            self.global_opacity,
            &self.layout_positions,
            false,
            &frame,
            &mut out,
        );
    }

    /// Default child rendering: every child in order into this context's scene.
    pub fn render_children_default(&mut self, children: &[&str]) {
        for child in children {
            self.render_child(child);
        }
    }

    /// Render children directly by `EntityId` into this context's scene.
    pub fn render_children_ids(&mut self, children_ids: &[crate::timeline::EntityId]) {
        let ordered = self.timeline.ordered_siblings(children_ids, self.time_ms, self.overrides);
        for &child_id in ordered.iter() {
            self.render_child_by_id(child_id);
        }
    }

    /// Alias for `render_children_ids`.
    pub fn render_children_by_id(&mut self, children_ids: &[crate::timeline::EntityId]) {
        self.render_children_ids(children_ids);
    }

    /// Render children directly by `EntityId` into a caller-provided scene.
    pub fn render_children_into_by_id(
        &mut self,
        scene: &mut crate::scene::Scene,
        children_ids: &[crate::timeline::EntityId],
    ) {
        let ordered = self.timeline.ordered_siblings(children_ids, self.time_ms, self.overrides);
        for &child_id in ordered.iter() {
            self.render_child_into_by_id(scene, child_id);
        }
    }

    /// Push a runtime render diagnostic (surfaced through the frame's diagnostics).
    pub fn push_diagnostic(&self, diagnostic: Diagnostic) {
        self.timeline.eval_caches.runtime_diagnostics.borrow_mut().push(diagnostic);
    }
}

/// Mutable context for text recompilation; only text primitives need it.
/// Shape, image, and SVG primitives can ignore it entirely.
pub struct TextCompileCtx<'a> {
    /// Text compiler for runtime text recompilation.
    pub text_compiler: &'a mut crate::renderer::text::TextCompiler,
    /// Font context for text rendering.
    pub font_context: &'a crate::renderer::text::FontContext,
}

/// Returned by [`crate::primitives::Primitive::caption_cue`]; the Captions container collects every `Some` in source order.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptionCue {
    /// Cue subtitle text.
    pub text: String,
    /// Cue start time in milliseconds.
    pub start_ms: u64,
    /// Cue end time in milliseconds.
    pub end_ms: u64,
    /// Optional active word highlight color override for this cue.
    pub active_color: Option<[f32; 4]>,
    /// Optional explicit per-word start timestamps (in seconds).
    pub word_timings: Option<Vec<f32>>,
}

impl AssignmentCtx<'_> {
    /// SVG payload for the actor being assigned, when present.
    pub fn svg_payload(&self) -> Option<&crate::primitives::SvgPayload> {
        self.payload.as_ref().and_then(|payload| payload.as_svg())
    }

    /// Ensure and borrow the actor's SVG payload.
    pub fn ensure_svg_payload(&mut self) -> &mut crate::primitives::SvgPayload {
        self.payload
            .as_mut()
            .expect("assignment context always carries a payload")
            .ensure_svg()
    }

    /// Ensure and borrow the actor's image payload.
    pub fn ensure_image_payload(&mut self) -> &mut crate::primitives::ImagePayload {
        self.payload
            .as_mut()
            .expect("assignment context always carries a payload")
            .ensure_image()
    }

    /// Declaration bar dataset.
    pub fn bar_data(&self) -> &[(String, f32)] {
        self.payload
            .as_ref()
            .and_then(|payload| payload.as_plot())
            .map_or(&[], |plot| &plot.bar_data)
    }

    /// Bar data transitions in stamp order.
    pub fn bar_data_transitions(&self) -> &[crate::timeline::plot::BarDataTransition] {
        self.payload
            .as_ref()
            .and_then(|payload| payload.as_plot())
            .map_or(&[], |plot| &plot.bar_data_transitions)
    }

    /// Ensure and borrow the actor's plot payload.
    pub fn ensure_plot_payload(&mut self) -> &mut crate::primitives::PlotPayload {
        self.payload
            .as_mut()
            .expect("assignment context always carries a payload")
            .ensure_plot()
    }
}

impl EvaluateCtx<'_> {
    /// SVG payload for this actor, when present.
    pub fn svg_payload(&self) -> Option<&crate::primitives::SvgPayload> {
        if let Some(world) = self.world {
            world.svg_payload(self.id)
        } else {
            self.payload.as_ref().and_then(|payload| payload.as_svg())
        }
    }

    /// Evaluate the actor's SVG paths at `time_ms`.
    pub fn svg_paths_at(&self, time_ms: u64) -> Option<Vec<VelloPath>> {
        self.svg_payload()?.svg_paths_at(time_ms)
    }

    /// Raster image track for this actor, when present.
    pub fn image_track(
        &self,
    ) -> Option<
        &crate::timeline::property_track::PropertyTrack<Option<crate::timeline::image::SceneImage>>,
    > {
        if let Some(world) = self.world {
            world.image_payload(self.id).and_then(|p| p.image.as_ref())
        } else {
            self.payload.as_ref().and_then(|payload| payload.as_image())?.image.as_ref()
        }
    }
}

impl EvaluateCtx<'_> {
    /// Read one property value for this entity, when the context carries the
    /// owning `World`. Contexts built without one (tests) read nothing: the old
    /// track-only fallback returned `None` for every field once tiers moved.
    pub fn read_property_value(
        &self,
        field: crate::timeline::property_registry::ActorField,
        time_ms: u64,
    ) -> Option<crate::timeline::property_engine::PropertyValue> {
        self.world.and_then(|world| world.read_property_value(self.id, field, time_ms))
    }
}

impl AssignmentCtx<'_> {
    /// Mutable highlight component, when the assignment has one.
    pub fn highlight_mut(
        &mut self,
    ) -> Option<&mut crate::timeline::animation_track::HighlightTracks> {
        self.highlight.as_deref_mut()
    }
}

impl EvaluateCtx<'_> {
    /// Sample an `f32` plan property directly by [`animatix_core::property::PropertyId`].
    #[inline]
    pub fn sample_f32(
        &self,
        id: animatix_core::property::PropertyId,
        time_ms: u64,
        default: f32,
    ) -> f32 {
        self.property_plan.sample_f32(id, time_ms, default)
    }

    /// Sample a color plan property directly by [`animatix_core::property::PropertyId`].
    #[inline]
    pub fn sample_color(
        &self,
        id: animatix_core::property::PropertyId,
        time_ms: u64,
        default: [f32; 4],
    ) -> [f32; 4] {
        self.property_plan.sample_color(id, time_ms, default)
    }

    /// Sample an arbitrary plan property directly by [`animatix_core::property::PropertyId`].
    #[inline]
    pub fn sample_property(
        &self,
        id: animatix_core::property::PropertyId,
        time_ms: u64,
    ) -> Option<crate::timeline::PropertyValue> {
        self.property_plan.sample_property(id, time_ms)
    }

    /// Sample an f32 plan property, falling back when no plan is attached.
    pub fn sample_f32_prop(&self, name: &str, time_ms: u64, default: f32) -> f32 {
        self.property_plan.sample_f32_prop(name, time_ms, default)
    }

    /// Sample a color plan property, falling back when no plan is attached.
    pub fn sample_color_prop(&self, name: &str, time_ms: u64, default: [f32; 4]) -> [f32; 4] {
        self.property_plan.sample_color_prop(name, time_ms, default)
    }

    /// Sample an arbitrary plan property.
    pub fn sample_property_named(
        &self,
        name: &str,
        time_ms: u64,
    ) -> Option<crate::timeline::PropertyValue> {
        self.property_plan.sample_property_named(name, time_ms)
    }
}
