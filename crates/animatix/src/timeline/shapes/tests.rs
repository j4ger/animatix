use super::*;

#[test]
fn ellipse_default_size_is_standard() {
    use crate::primitives::Primitive;
    let mut state = VectorShapeState::Ellipse(EllipseState {
        size: [50.0, 50.0],
        arc_angles: [0.0, 0.0],
        rotation: 0.0,
        ..EllipseState::default()
    });
    crate::primitives::ELLIPSE.apply_defaults(&mut state);
    // Ellipse uses standard size defaults
    assert_eq!(state.size(), [50.0, 50.0]);
}

#[test]
fn line_reports_tip_lookup_support() {
    assert!(vector_shape_exposes_tip_size(ShapeType::Line));
    assert!(!vector_shape_exposes_tip_size(ShapeType::Rect));
}

#[test]
fn ellipse_sector_builds_arc_wedge_and_ring() {
    use kurbo::PathEl;

    let open_arc = crate::timeline::behavior::builtin::shape::build_ellipse_sector_path(
        50.0,
        50.0,
        0.0,
        std::f64::consts::FRAC_PI_2,
        0.0,
        false,
        0.0,
    );
    assert!(!matches!(open_arc.elements().last(), Some(PathEl::ClosePath)));
    assert!(open_arc.elements().iter().any(|e| matches!(e, PathEl::CurveTo(..))));

    let wedge = crate::timeline::behavior::builtin::shape::build_ellipse_sector_path(
        50.0,
        50.0,
        0.0,
        std::f64::consts::FRAC_PI_2,
        0.0,
        true,
        0.0,
    );
    assert!(
        matches!(wedge.elements().first(), Some(PathEl::MoveTo(p)) if p.x == 0.0 && p.y == 0.0)
    );
    assert!(matches!(wedge.elements().last(), Some(PathEl::ClosePath)));

    let ring = crate::timeline::behavior::builtin::shape::build_ellipse_sector_path(
        50.0,
        50.0,
        0.0,
        std::f64::consts::PI,
        25.0,
        true,
        0.0,
    );
    assert!(matches!(ring.elements().last(), Some(PathEl::ClosePath)));
    let curve_count = ring.elements().iter().filter(|e| matches!(e, PathEl::CurveTo(..))).count();
    assert_eq!(curve_count, 4, "outer + inner half-circle = 4 cubic segments");
}

#[test]
fn polygon_shapes_report_custom_path_usage() {
    assert!(vector_shape_uses_custom_path(ShapeType::Polygon));
    assert!(vector_shape_uses_custom_path(ShapeType::Path));
    assert!(!vector_shape_uses_custom_path(ShapeType::Rect));
}

#[test]
fn stroke_drawn_plots_get_a_default_width() {
    // Regression: VectorField/ContourSet draw arrows/contours via `stroke`,
    // so a zero default stroke width made them invisible when the user set
    // only `color:` (which is used as their stroke color).
    assert_eq!(default_stroke_width("VectorField"), 2.0);
    assert_eq!(default_stroke_width("ContourSet"), 2.0);
    // Filled shapes stay stroke-less by default.
    assert_eq!(default_stroke_width("Rect"), 0.0);
    assert_eq!(default_stroke_width("Ellipse"), 0.0);
}
