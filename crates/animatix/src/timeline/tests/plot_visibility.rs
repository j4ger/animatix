use super::support::build_clean;
use super::*;
use crate::scene::{Draw, Scene};

const VIEW: SceneDimensions = SceneDimensions {
    width: 960,
    height: 540,
};

fn graph(position: &str, geometry: &str, curve: &str, tail: &str) -> Timeline {
    build_clean(&format!(
        "#0s\ng: Graph, at: {position}, {geometry}, padding: 0, x_domain: (-4, 4), \
         y_domain: (-2, 2) {{\n wave: PlotCurve, stroke_width: 7, {curve}\n}}\n{tail}"
    ))
}

fn has_curve(scene: &Scene, width: f64) -> bool {
    scene
        .draws()
        .iter()
        .any(|draw| matches!(draw, Draw::Stroke { style, .. } if style.width == width))
}

const CARTESIAN: &str = "func: (u) => sin(t + u)";
const SIZE: &str = "size: (640, 360)";

#[test]
fn offscreen_cartesian_skips_paint_but_keeps_program_picking_and_capture() {
    let mut tl = graph("(3000,270)", SIZE, CARTESIAN, "");
    // The CLI installs a context even with no plugins requested.
    tl.extensions = Some(std::sync::Arc::new(crate::extension_context::ExtensionContext::new()));
    assert!(!has_curve(&tl.evaluate(0.1, VIEW), 7.));
    let program =
        tl.evaluate_program_with_debug(0.1, VIEW, DebugRenderOptions::default(), &mut None);
    assert!(program.precise_bounds.contains_key("wave"));
    let picking = DebugRenderOptions {
        compute_hit_regions: true,
        ..Default::default()
    };
    assert!(has_curve(&tl.evaluate_with_debug(0.2, VIEW, picking, &mut None), 7.));
    tl.eval_caches.capturing_subtree.set(true);
    assert!(has_curve(&tl.evaluate(0.3, VIEW), 7.));
    tl.eval_caches.capturing_subtree.set(false);
    tl.world_mut().spawn("annotation", "Connector");
    assert!(has_curve(&tl.evaluate(0.4, VIEW), 7.));
}

#[test]
fn offscreen_centers_keep_ink_from_camera_scale_rotation_and_function_output() {
    // The host origin is outside but the camera magnifies the width into view.
    let tl = graph("(1000,270)", SIZE, CARTESIAN, "camera.zoom = 2");
    assert!(has_curve(&tl.evaluate(0.1, VIEW), 7.));
    // Current Graph layout size is not the sampled plot size.
    let resized = graph("(1400,270)", "size:(1280,360)", CARTESIAN, "#1s\ng.size = (120,40)");
    assert!(has_curve(&resized.evaluate(2., VIEW), 7.));
    // After a quarter turn, unbounded function y determines screen x.
    let rotated = graph("(1350,270)", SIZE, "func:(u) => -8 + t", "g.rotation = pi / 2");
    assert!(has_curve(&rotated.evaluate(0.1, VIEW), 7.));
    // A Cartesian curve can return on-screen y even when its entire graph is above the viewport.
    let vertical = graph("(480,-480)", SIZE, "func:(u) => -8 + t", "");
    assert!(has_curve(&vertical.evaluate(0.1, VIEW), 7.));
    // A parametric curve may return arbitrary x outside its host.
    let parametric =
        graph("(1400,270)", SIZE, "kind:\"parametric\", func:(u) => (u - 10, sin(u + t))", "");
    assert!(has_curve(&parametric.evaluate(0.1, VIEW), 7.));
}

#[test]
fn culling_includes_scaled_frame_stroke_and_retains_annotation_bounds() {
    let thick = graph(
        "(1800,270)",
        "scale:2, size:(640,360)",
        CARTESIAN,
        "always { wave.stroke_width = 480 + t }",
    );
    assert!(has_curve(&thick.evaluate(1., VIEW), 481.));
    let annotation =
        graph("(3000,270)", SIZE, CARTESIAN, "note: Callout, label:\"Offscreen\", target:wave");
    assert!(has_curve(&annotation.evaluate(0.1, VIEW), 7.));
}
