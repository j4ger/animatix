use super::support::{build, build_timeline};
use crate::scene::Draw;
use crate::timeline::{SceneDimensions, Timeline};
use kurbo::{BezPath, Shape};

const DIMS: SceneDimensions = SceneDimensions {
    width: 360,
    height: 180,
};

fn assert_two_clips(timeline: &Timeline) {
    let scene = timeline.evaluate(0.0, DIMS);
    let paths: Vec<_> = scene
        .draws()
        .iter()
        .filter_map(|draw| match draw {
            Draw::Push { clip, .. } => Some(clip),
            _ => None,
        })
        .collect();
    assert_eq!(paths.len(), 2);
    for path in &paths {
        assert_eq!(path.bounding_box(), kurbo::Rect::new(-55.0, -40.0, 55.0, 40.0));
        assert_rounded(path);
    }
    assert_ne!(paths[0].elements(), paths[1].elements());
    assert!(matches!(
        scene.draws(),
        [
            Draw::Fill { .. } | Draw::FillRect { .. }, // canvas background
            Draw::Push { .. },
            Draw::Fill { .. } | Draw::FillRect { .. },
            Draw::Pop,
            Draw::Push { .. },
            Draw::Fill { .. } | Draw::FillRect { .. },
            Draw::Pop,
        ]
    ));
}

fn assert_rounded(path: &BezPath) {
    assert!(
        path.elements()
            .iter()
            .any(|element| matches!(element, kurbo::PathEl::CurveTo(..)))
    );
}

#[test]
fn explicit_mask_clips_are_independent() {
    assert_two_clips(&build_timeline(
        r#"
#0s
left: Mask, at: (90, 90), clip: left_clip {
  left_clip: Rect, size: (110, 80), corner_radius: 8
  left_content: Rect, size: (130, 100)
}
right: Mask, at: (270, 90), clip: right_clip {
  right_clip: Rect, size: (110, 80), corner_radius: 24
  right_content: Rect, size: (130, 100)
}
"#,
    ));
}

#[test]
fn component_instances_remap_mask_clip_to_their_own_child() {
    use animatix_syntax::module::ModuleGraph;
    let mut modules = ModuleGraph::new();
    let program = modules
        .load_program_with_source(
            std::path::Path::new("virtual:///component-mask.amx"),
            Some(
                r#"
component Tile(r: Num) {
  tile: Mask, clip: window {
    window: Rect, size: (110, 80), corner_radius: r
    content: Rect, size: (130, 100)
  }
}
#0s
first: Tile, at: (90, 90), r: 8
second: Tile, at: (270, 90), r: 24
"#,
            ),
        )
        .expect("load component scene");
    let expanded = program.expand_components().expect("expand component scene");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    assert_two_clips(&report.output);
}

#[test]
fn mask_rejects_a_clip_in_another_mask() {
    let report = build(
        r#"
#0s
left: Mask {
  left_clip: Rect, size: (110, 80)
}
right: Mask, clip: left_clip {
  right_content: Rect, size: (130, 100)
}
"#,
    );
    assert!(
        report.diagnostics.iter().any(|diagnostic| {
            diagnostic.is_error()
                && diagnostic.message.contains("must be one of its direct children")
                && diagnostic.location.subject.as_deref() == Some("right.clip")
        }),
        "{:?}",
        report.diagnostics
    );
}

#[test]
fn graph_and_group_overflow_clip_push_plot_and_container_clip_layers() {
    let report = build(
        r#"
#0s
plot: Graph, at: (120, 90), size: (160, 100), x_domain: (-2, 2), y_domain: (-1, 1), overflow: clip {
  curve: PlotCurve, func: (x) => x * x * 3.0
}
box_group: Group, at: (280, 90), size: (100, 70), overflow: clip {
  dot: Circle(60), at: (0, 0), color: #38bdf8
}
"#,
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let scene = report.output.evaluate(0.0, DIMS);
    let clips: Vec<_> = scene
        .draws()
        .iter()
        .filter_map(|draw| match draw {
            Draw::Push { clip, .. } => Some(clip.bounding_box()),
            _ => None,
        })
        .collect();
    assert_eq!(
        clips,
        vec![
            kurbo::Rect::new(-80.0, -50.0, 80.0, 50.0),
            kurbo::Rect::new(-50.0, -35.0, 50.0, 35.0),
        ]
    );
    let curve_bounds = report.output.precise_bounds_for("curve").expect("clipped curve bounds");
    assert!(
        curve_bounds.y0 >= 40.0 - 1e-3 && curve_bounds.y1 <= 140.0 + 1e-3,
        "overflow: clip on Graph must clip child precise_bounds: {curve_bounds:?}"
    );
    let dot_bounds = report.output.precise_bounds_for("dot").expect("clipped dot bounds");
    assert!(
        dot_bounds.y0 >= 55.0 - 1e-3 && dot_bounds.y1 <= 125.0 + 1e-3,
        "overflow: clip on Group must clip child precise_bounds: {dot_bounds:?}"
    );
}

#[test]
fn mask_supports_invert_cutout_keep_clip_corner_radius_and_text_math_clips() {
    use kurbo::Shape;
    let report = build(
        r#"
config { canvas_size: (400, 300) }
#0s
spotlight: Mask, at: (200, 150), size: (240, 180), clip: hole, invert: true, keep_clip: true {
  dimmer: Rect((240, 180)), color: #0f172a
  hole: Circle(40), fill_opacity: 0, stroke: #38bdf8, stroke_width: 3
}
rounded_win: Mask, at: (100, 80), size: (120, 80), corner_radius: 18 {
  fill_bar: Rect((160, 100)), color: #22c55e
}
text_mask: Mask, at: (300, 80), clip: word {
  word: Text("HI"), font_size: 48
  wash: Rect((200, 100)), color: #f59e0b
}
math_mask: Mask, at: (300, 220), clip: formula {
  formula: Math("x^2 + 1"), font_size: 36
  glow: Rect((200, 100)), color: #a855f7
}
"#,
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let scene = report.output.evaluate(0.0, DIMS);
    assert!(
        report.output.runtime_diagnostics().is_empty(),
        "Text and Math clips must not emit missing-geometry warnings"
    );

    let clips: Vec<_> = scene
        .draws()
        .iter()
        .filter_map(|draw| match draw {
            Draw::Push { clip, .. } => Some(clip.as_ref().clone()),
            _ => None,
        })
        .collect();
    assert_eq!(clips.len(), 4, "expected 4 Mask clip layers");

    // 1. spotlight (invert: true): center (0, 0) inside Circle(40) is punched out; (90, 0) inside 240x180 box is kept!
    assert!(!clips[0].contains(kurbo::Point::new(0.0, 0.0)));
    assert!(clips[0].contains(kurbo::Point::new(90.0, 0.0)));

    // 2. keep_clip: true renders `hole` stroke in addition to `dimmer`, `fill_bar`, `wash`, `glow`.
    let stroke_count =
        scene.draws().iter().filter(|draw| matches!(draw, Draw::Stroke { .. })).count();
    assert!(stroke_count >= 1, "keep_clip: true must render the clip shape's stroke");

    // 3. rounded_win (corner_radius: 18) emits cubic curves on corners and excludes sharp corner (-59, -39).
    assert!(
        clips[1].elements().iter().any(|el| matches!(el, kurbo::PathEl::CurveTo(..))),
        "corner_radius on Mask must produce rounded Bezier corners"
    );
    assert!(!clips[1].contains(kurbo::Point::new(-59.0, -39.0)));
    assert!(clips[1].contains(kurbo::Point::new(0.0, 0.0)));

    // 4. text_mask & math_mask extract non-empty glyph outline paths.
    assert!(clips[2].elements().len() > 8, "Text clip must contain glyph contours");
    assert!(clips[3].elements().len() > 8, "Math clip must contain formula glyph contours");
}

#[test]
fn mask_feather_and_alpha_luminance_mattes_emit_draw_mask_and_preserve_fast_path() {
    use crate::scene::{MaskMode, Scene};
    use crate::timeline::effects::{EffectChain, EffectRegion, FilterBackend};
    use crate::timeline::image::SceneImage;

    struct RecordingBackend;
    impl FilterBackend for RecordingBackend {
        fn records_scene_effects(&self) -> bool {
            true
        }
        fn render_scene_to_image_gpu_filtered(
            &mut self,
            _: &Scene,
            _: SceneDimensions,
            _: Option<EffectRegion>,
            _: &EffectChain,
        ) -> Result<SceneImage, String> {
            Err("recording only".into())
        }
    }

    let timeline = build_timeline(
        r#"
#0s
hard_clip: Mask {
    @clip { Circle(50) }
    Rect { size: (120, 120), color: red }
}

soft_clip: Mask, feather: 14 {
    @clip { Circle(50) }
    Rect { size: (120, 120), color: blue }
}

alpha_matte: Mask, mask_mode: alpha {
    @clip { Circle(50) { color: (1.0, 1.0, 1.0, 0.5) } }
    Rect { size: (120, 120), color: green }
}

luma_matte: Mask, mask_mode: luminance, invert: true {
    @clip { Rect { size: (80, 80), color: #202020 } }
    Rect { size: (120, 120), color: yellow }
}

frosted_star: Mask, feather: 8 {
    @clip { Polygon { sides: 6, radius: 70 } }
    glass: Filter, size: (160, 160) {
        frost: BackdropBlur, radius: 16
        Rect { size: (160, 160), color: (1.0, 1.0, 1.0, 0.15) }
    }
}

#1s
soft_clip.feather = 28 [1s]
"#,
    );

    let mut recorder = RecordingBackend;
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut recorder);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    let program = timeline.evaluate_program_with_debug(
        0.0,
        dims,
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );
    let scene = &program.scene;

    // 1. `hard_clip` stays on the zero-overhead Draw::Push / Draw::Pop fast path.
    let push_count = scene.draws().iter().filter(|d| matches!(d, Draw::Push { .. })).count();
    assert_eq!(push_count, 1, "only hard_clip should emit top-level Draw::Push");

    // 2. `soft_clip`, `alpha_matte`, and `luma_matte` emit inline `Draw::Mask`.
    let masks: Vec<_> = scene
        .draws()
        .iter()
        .filter_map(|d| match d {
            Draw::Mask(m) => Some(m.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(masks.len(), 3, "expected 3 inline Draw::Mask scopes");
    assert_eq!(masks[0].mask.mode, MaskMode::Clip);
    assert!((masks[0].mask.feather - 14.0).abs() < 1e-3);
    assert!(!masks[0].mask.invert);

    assert_eq!(masks[1].mask.mode, MaskMode::Alpha);
    assert!(!masks[1].mask.matte.draws().is_empty());

    assert_eq!(masks[2].mask.mode, MaskMode::Luminance);
    assert!(masks[2].mask.invert);

    // 3. `frosted_star` attaches its vector/feathered MaskSpec onto `Draw::Backdrop`
    //    and wraps `BackdropDraw.children` in the same mask!
    let backdrops: Vec<_> = scene
        .draws()
        .iter()
        .filter_map(|d| match d {
            Draw::Backdrop(b) => Some(b.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(backdrops.len(), 1, "expected 1 Draw::Backdrop for frosted_star");
    assert_eq!(backdrops[0].backdrop.masks.len(), 1);
    assert_eq!(backdrops[0].backdrop.masks[0].mode, MaskMode::Clip);
    assert!((backdrops[0].backdrop.masks[0].feather - 8.0).abs() < 1e-3);
    assert!(
        backdrops[0].children.draws().iter().any(|d| matches!(d, Draw::Mask(_))),
        "BackdropDraw.children must also be masked by the enclosing feathered Mask"
    );

    // 4. Keyframe animation at t=2.0s updates `soft_clip.feather` to 28.0.
    let program_t2 = timeline.evaluate_program_with_debug(
        2.0,
        dims,
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );
    let soft_t2 = program_t2
        .scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Mask(m) => Some(m.as_ref()),
            _ => None,
        })
        .expect("soft_clip at t=2s");
    assert!((soft_t2.mask.feather - 28.0).abs() < 1e-3);
}

#[test]
fn masked_backdrop_inside_clipped_or_translucent_group_preserves_inner_layers() {
    use crate::scene::{MaskMode, Scene};
    use crate::timeline::effects::{EffectChain, EffectRegion, FilterBackend};
    use crate::timeline::image::SceneImage;

    struct RecordingBackend;
    impl FilterBackend for RecordingBackend {
        fn records_scene_effects(&self) -> bool {
            true
        }
        fn render_scene_to_image_gpu_filtered(
            &mut self,
            _: &Scene,
            _: SceneDimensions,
            _: Option<EffectRegion>,
            _: &EffectChain,
        ) -> Result<SceneImage, String> {
            Err("recording only".into())
        }
    }

    let timeline = build_timeline(
        r#"
#0s
bg: Rect, at: (160, 90), size: (300, 160), color: #2563eb
outer_mask: Mask, feather: 6 {
    @clip { Circle(80), at: (160, 90) }
    inner_group: Group, at: (160, 90), size: (100, 70), overflow: clip, opacity: 0.5 {
        glass: Filter, size: (180, 130) {
            frost: BackdropBlur, radius: 10
            badge: Rect, size: (60, 30), color: #ffffff
        }
    }
}
"#,
    );
    let mut recorder = RecordingBackend;
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut recorder);
    let program = timeline.evaluate_program_with_debug(
        0.0,
        DIMS,
        crate::timeline::DebugRenderOptions::default(),
        &mut backend,
    );
    let backdrops: Vec<_> = program
        .scene
        .draws()
        .iter()
        .filter_map(|d| match d {
            Draw::Backdrop(b) => Some(b.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(backdrops.len(), 1);
    assert!((backdrops[0].backdrop.alpha - 0.5).abs() < 1e-4);
    assert_eq!(backdrops[0].backdrop.clip.size.width, 100);
    assert_eq!(backdrops[0].backdrop.clip.size.height, 70);
    assert_eq!(
        backdrops[0].backdrop.masks.len(),
        2,
        "expected inner Group clip MaskSpec plus outer feathered MaskSpec"
    );
    assert_eq!(backdrops[0].backdrop.masks[0].mode, MaskMode::Clip);
    assert!((backdrops[0].backdrop.masks[1].feather - 6.0).abs() < 1e-3);
    let child_mask = backdrops[0]
        .children
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Mask(m) => Some(m.as_ref()),
            _ => None,
        })
        .expect("outer feathered MaskDraw on Backdrop.children");
    assert!(
        child_mask
            .content
            .draws()
            .iter()
            .any(|d| matches!(d, Draw::Push { .. })),
        "Backdrop.children must preserve enclosing inner Group Draw::Push layers"
    );
}
