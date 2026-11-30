//! Backdrop filters at the scene recording and backend boundaries.
//!
//! Queue order determines the composition order. The backdrop pass comes
//! first, and the scope's children composite above it.

use super::support::{build_ignoring_warnings, build_timeline};
use crate::timeline::SceneDimensions;
use crate::timeline::effects::{EffectChain, EffectRegion, FilterBackend, PendingBackdrop};
use crate::timeline::image::SceneImage;

#[test]
fn removed_glass_primitive_reports_unknown_actor_type() {
    let (_, diagnostics) = build_ignoring_warnings("#0s\ncard: Glass, size: (200, 100)\n");
    assert!(
        diagnostics.iter().any(|diag| {
            diag.is_error()
                && diag.code == crate::diagnostics::DiagnosticCode::UnknownActorType
                && diag.message.contains("Glass")
        }),
        "{diagnostics:?}"
    );
}

#[derive(Default)]
struct SpyBackend {
    backdrops: Vec<PendingBackdrop>,
    overlays: usize,
    in_scene_calls: usize,
}

impl FilterBackend for SpyBackend {
    fn render_scene_to_image_gpu_filtered(
        &mut self,
        _scene: &crate::scene::Scene,
        _dimensions: SceneDimensions,
        _region: Option<EffectRegion>,
        _chain: &EffectChain,
    ) -> Result<SceneImage, String> {
        self.in_scene_calls += 1;
        Err("spy backend does not render".to_string())
    }

    fn enqueue_backdrop(&mut self, backdrop: &PendingBackdrop) -> Result<(), String> {
        self.backdrops.push(backdrop.clone());
        Ok(())
    }

    fn enqueue_scene_composite(
        &mut self,
        _scene: &crate::scene::Scene,
        _dimensions: SceneDimensions,
        _origin: [f32; 2],
        _alpha: f32,
    ) -> Result<(), String> {
        self.overlays += 1;
        Ok(())
    }
}

#[derive(Default)]
struct RecordingBackend;

impl FilterBackend for RecordingBackend {
    fn records_scene_effects(&self) -> bool {
        true
    }

    fn render_scene_to_image_gpu_filtered(
        &mut self,
        _scene: &crate::scene::Scene,
        _dimensions: SceneDimensions,
        _region: Option<EffectRegion>,
        _chain: &EffectChain,
    ) -> Result<SceneImage, String> {
        Err("scene recorder does not execute effects".to_string())
    }
}

fn scene_dims() -> SceneDimensions {
    SceneDimensions {
        width: 640,
        height: 360,
    }
}

#[test]
fn filter_resolves_backdrop_children_once_and_carries_its_plan() {
    use animatix_core::actor_query::{Access, Operation, Restriction, Support};
    use animatix_core::caps::ChildProcessingKind;

    let (mut timeline, diagnostics) = build_ignoring_warnings(
        r#"
config { canvas_size: (640, 360) }
#0s
card: Filter, at: (320, 180), size: (200, 100), corner_radius: 12 {
    warm: ColorGrade, contrast: 1.3
    for r in {18} {
        BackdropBlur, radius: r, enabled: false
    }
}
local: Filter, bounds: (10, 10, 80, 80) {
    Blur, radius: 6
}
#1s
card: Filter, corner_radius: 20
"#,
    );
    assert!(
        diagnostics
            .iter()
            .all(|d| !d.is_error() && !d.message.contains("corner_radius")),
        "{diagnostics:?}"
    );
    let card = timeline.get_entity_id("card").expect("backdrop scope");
    let local = timeline.get_entity_id("local").expect("content scope");
    assert_eq!(timeline.world.actor_type(card), "Filter");
    assert_eq!(timeline.world.caps(card).child_processing, ChildProcessingKind::Backdrop);
    assert_eq!(timeline.world.caps(local).child_processing, ChildProcessingKind::Filter);
    let rounded_clip = |access| Operation::Property("corner_radius", access);
    assert_eq!(timeline.world.supports(card, rounded_clip(Access::Declare)), Support::Allowed);
    assert_eq!(
        timeline.world.supports(card, rounded_clip(Access::FrameWrite)),
        Support::Denied(Restriction::AccessMode)
    );
    assert_eq!(
        timeline.world.supports(local, rounded_clip(Access::Declare)),
        Support::Denied(Restriction::MissingMember)
    );
    assert!(timeline.world.hierarchy(card).children.is_empty());
    let chain = timeline.world.effects(card).expect("effect chain");
    let ids: Vec<_> = chain.stages.iter().map(|stage| stage.kind.as_str()).collect();
    assert_eq!(ids, ["ColorGrade", "Blur"]);
    assert_eq!(chain.build_chain(0).instances.len(), 1);
    let plan = timeline.world.property_plan(card);
    assert!(plan.get(crate::timeline::property_id("corner_radius").unwrap()).is_some());
    assert!(plan.get(crate::timeline::property_id("bounds").unwrap()).is_none());

    timeline.set_persistence_flag("card", true);
    let bag = timeline.compute_carry_bag(1000, true);
    let mut carried = crate::timeline::Timeline::new();
    carried.inject_carry_bag(&bag, &timeline, 0, [640.0, 360.0], &mut Vec::new());
    let card = carried.get_entity_id("card").expect("carried scope");
    assert_eq!(carried.world.actor_type(card), "Filter");
    assert_eq!(carried.world.caps(card).child_processing, ChildProcessingKind::Backdrop);
    let mut spy = SpyBackend::default();
    carried.evaluate_program_with_debug(0.0, scene_dims(), Default::default(), &mut Some(&mut spy));
    assert_eq!(spy.backdrops.len(), 1);
    assert_eq!(spy.backdrops[0].corner_radius, 20.0);
    assert_eq!(spy.overlays, 0);
}

const BACKDROP_SCENE: &str = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
plate: Rect, size: (600, 200), at: (320, 180), color: accent.primary
card: Filter, at: (320, 180), size: (200, 100), corner_radius: 12 {
    frost: BackdropBlur, radius: 18
    label: Text, text: "sharp", font_size: 20, at: (0, 0)
}
"#;

#[test]
fn a_backdrop_filter_queues_one_backdrop_and_one_overlay() {
    let timeline = build_timeline(BACKDROP_SCENE);
    let mut spy = SpyBackend::default();
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut spy);
    timeline.evaluate_program_with_debug(
        0.0,
        scene_dims(),
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );

    assert_eq!(spy.backdrops.len(), 1, "the panel must ask for exactly one backdrop pass");
    assert_eq!(spy.overlays, 1, "the scope's children ride in one overlay");
    assert_eq!(spy.in_scene_calls, 0, "a backdrop must not go through the readback path");
    let card_id = timeline.get_entity_id("card").expect("the backdrop scope has a track");
    let card_children: Vec<&str> = timeline.world.child_labels(card_id).collect();
    assert_eq!(
        card_children,
        vec!["label"],
        "the build must attach the panel's content children to the scope, or the          overlay composites an empty scene and the text disappears"
    );
}

#[test]
fn recorded_backdrop_stays_in_deferred_order_with_its_children() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
plate: Rect, size: (600, 200), at: (320, 180), color: accent.primary
card: Filter, at: (320, 180), size: (200, 100), corner_radius: 12 {
    frost: BackdropBlur, radius: 18
    label: Text, text: "sharp", font_size: 20
}
hud: Rect, size: (80, 20), at: (60, 40), color: accent.warning
"#,
    );
    let mut recorder = RecordingBackend;
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut recorder);
    let program = timeline.evaluate_program_with_debug(
        0.0,
        scene_dims(),
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );

    let draws = program.scene.draws();
    let backdrop_index = draws
        .iter()
        .position(|draw| matches!(draw, crate::scene::Draw::Backdrop { .. }))
        .expect("The backdrop must be represented in the scene");
    let later_sibling = draws
        .iter()
        .rposition(|draw| matches!(draw, crate::scene::Draw::Fill { .. }))
        .expect("later sibling must be represented");
    assert!(
        backdrop_index < later_sibling,
        "the stream preserves the backdrop's walk position"
    );
    let crate::scene::Draw::Backdrop { children, backdrop } = &draws[backdrop_index] else {
        unreachable!();
    };
    assert!(
        !children.draws().is_empty(),
        "The backdrop keeps its child scene with the deferred op"
    );
    assert_eq!(backdrop.alpha, 1.0);
}

#[test]
fn recorded_filter_keeps_painter_order_or_marks_safe_tail_composites() {
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
plate: Rect, size: (600, 200), at: (320, 180), color: accent.primary
fx: Filter, at: (320, 180) {
    soft: Blur, radius: 12
    content: Rect, size: (200, 100), color: accent.warning
}
hud: Rect, size: (80, 20), at: (60, 40), color: accent.warning
"#;
    let timeline = build_timeline(source);
    let mut recorder = RecordingBackend;
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut recorder);
    let program = timeline.evaluate_program_with_debug(
        0.0,
        scene_dims(),
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );

    let draws = program.scene.draws();
    let filter_index = draws
        .iter()
        .position(|draw| matches!(draw, crate::scene::Draw::Filter { .. }))
        .expect("Filter must be represented in the scene");
    let later_sibling = draws
        .iter()
        .rposition(|draw| matches!(draw, crate::scene::Draw::Fill { .. }))
        .expect("later sibling must be represented");
    assert!(filter_index < later_sibling, "inline Filter preserves painter order");
    assert!(matches!(
        draws[filter_index],
        crate::scene::Draw::Filter {
            placement: crate::scene::CompositePlacement::Inline,
            ..
        }
    ));

    let tail_timeline = build_timeline(
        &source.replace("hud: Rect, size: (80, 20), at: (60, 40), color: accent.warning", ""),
    );
    let mut recorder = RecordingBackend;
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut recorder);
    let tail_program = tail_timeline.evaluate_program_with_debug(
        0.0,
        scene_dims(),
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );
    assert!(
        tail_program.scene.draws().iter().any(|draw| matches!(
            draw,
            crate::scene::Draw::Filter {
                placement: crate::scene::CompositePlacement::AfterScene,
                ..
            }
        )),
        "a tail Filter may safely use post-scene compositing"
    );
}

#[test]
fn the_backdrop_region_pads_beyond_the_panel_it_clips_to() {
    let timeline = build_timeline(BACKDROP_SCENE);
    let mut spy = SpyBackend::default();
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut spy);
    timeline.evaluate_program_with_debug(
        0.0,
        scene_dims(),
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );

    let backdrop = spy.backdrops.first().expect("a backdrop scope queues a backdrop");
    // The panel: at (320, 180) with size (200, 100) on a 640x360 stage.
    assert_eq!(backdrop.clip.origin, [220.0, 130.0]);
    assert_eq!((backdrop.clip.size.width, backdrop.clip.size.height), (200, 100));
    assert!(
        backdrop.region.size.width >= backdrop.clip.size.width,
        "the sampled region must reach past the panel edge so the blur has real \
         pixels to read: {:?}",
        backdrop.region.size
    );
    assert!(
        backdrop.region.origin[0] <= backdrop.clip.origin[0],
        "the sampled region starts at or before the panel"
    );
    assert_eq!(
        backdrop.corner_radius, 12.0,
        "the composite is clipped to the panel's own corners"
    );
    let blur = backdrop
        .chain
        .instances
        .iter()
        .find(|instance| instance.enabled)
        .expect("the declared stage reaches the chain");
    assert_eq!(blur.id.as_str(), "Blur", "the frost is the scope's chain");
}

/// A backdrop filter samples the completed base even with a later root.
#[test]
fn a_backdrop_filter_still_frosts_when_something_renders_after_it() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
plate: Rect, size: (600, 200), at: (320, 180), color: accent.primary
card: Filter, at: (320, 180), size: (200, 100), corner_radius: 12 {
    frost: BackdropBlur, radius: 18
    label: Text, text: "sharp", font_size: 20
}
hud: Rect, size: (80, 20), at: (60, 40), color: accent.warning
"#,
    );
    assert_ne!(
        timeline
            .world
            .root_entities()
            .last()
            .and_then(|&id| timeline.get_entity_label(id)),
        Some("card"),
        "the scene must actually put something after the scope, or this test          measures the case that already worked"
    );

    let mut spy = SpyBackend::default();
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut spy);
    timeline.evaluate_program_with_debug(
        0.0,
        scene_dims(),
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );

    assert_eq!(spy.backdrops.len(), 1, "a later sibling must not cost the panel its frost");
    assert_eq!(spy.overlays, 1, "and its children still ride above it");
}

#[test]
fn a_backdrop_filter_with_identity_chain_costs_no_backdrop() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
plain: Filter, at: (320, 180), size: (200, 100) {
    BackdropBlur, radius: 0
    label: Text, text: "no frost", font_size: 20
}
"#,
    );
    let mut spy = SpyBackend::default();
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut spy);
    timeline.evaluate_program_with_debug(
        0.0,
        scene_dims(),
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );

    assert!(spy.backdrops.is_empty(), "an empty chain must not pay for a copy and a pass");
    assert_eq!(spy.overlays, 0);
}

/// A scope that paints nothing must not invite the paint properties.
///
/// The backdrop clip supplies bounds without giving the scope a painted surface.
#[test]
fn a_backdrop_filter_names_the_surface_properties_it_cannot_use() {
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (320, 200) }
c: Filter, at: (160, 100), size: (120, 60), color: rgb(1, 0, 0), fill_opacity: 0.5, stroke_width: 3 {
    f: BackdropBlur, radius: 10
}
"#;
    let report = build_ignoring_warnings(source);
    let named: Vec<String> = report
        .1
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::InapplicableProperty)
        .map(|d| d.message.clone())
        .collect();
    let joined = named.join("\n");
    for dropped in ["color", "fill_opacity", "stroke_width"] {
        assert!(
            joined.contains(dropped) && joined.contains("Filter"),
            "Filter must name the surface property it drops ({dropped}): {named:?}"
        );
    }
    assert_eq!(named.len(), 3, "exactly the three surface properties: {named:?}");

    // And the property it *does* consume stays quiet: `corner_radius` is the
    // frost's clip, not a paint.
    let rounded = source
        .replace("color: rgb(1, 0, 0), fill_opacity: 0.5, stroke_width: 3", "corner_radius: 12");
    let rrep = build_ignoring_warnings(&rounded);
    assert!(
        rrep.1
            .iter()
            .all(|d| d.code != crate::diagnostics::DiagnosticCode::InapplicableProperty),
        "corner_radius is consumed by the frost clip: {:?}",
        rrep.1
    );
}
