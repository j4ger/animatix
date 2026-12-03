use animatix::timeline::SceneDimensions;
use egui::{Pos2, Rect, vec2};

use super::PreviewContext;

#[test]
fn clamp_pan_respects_visible_scene_bounds_at_each_zoom() {
    let scene = SceneDimensions {
        width: 1920,
        height: 1080,
    };
    let view = Rect::from_min_size(Pos2::ZERO, vec2(960.0, 540.0));
    let tiny = Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0));
    for (case, viewport, zoom, pan, expected) in [
        ("whole scene", view, 1.0, vec2(500.0, 300.0), vec2(960.0, 540.0)),
        ("right and bottom", view, 2.0, vec2(2000.0, 1000.0), vec2(1440.0, 810.0)),
        ("left and top", view, 2.0, vec2(-100.0, -100.0), vec2(480.0, 270.0)),
        ("minimum viewport", tiny, 1.0, vec2(500.0, 300.0), vec2(960.0, 540.0)),
        ("in bounds at high zoom", view, 10.0, vec2(100.0, 100.0), vec2(100.0, 100.0)),
    ] {
        assert_eq!(PreviewContext::clamp_pan_value(pan, viewport, scene, zoom), expected, "{case}");
    }
}

#[test]
fn clamp_pan_centers_a_scene_smaller_than_the_preview() {
    let scene = SceneDimensions {
        width: 100,
        height: 50,
    };
    let preview = Rect::from_min_size(Pos2::ZERO, vec2(500.0, 500.0));
    assert_eq!(
        PreviewContext::clamp_pan_value(vec2(0.0, 0.0), preview, scene, 1.0),
        vec2(50.0, 25.0)
    );
}
