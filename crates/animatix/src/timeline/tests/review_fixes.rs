use super::*;
use crate::diagnostics::DiagnosticCode;
use crate::primitives::RenderCommand;
use crate::timeline::property_engine::PropertyValue;

#[test]
fn filter_effect_param_yoyo_and_hold_return_to_baseline() {
    let src = r#"
fx: Filter {
    ca: ChromaticAberration, offset: 0
    dot: Circle, radius: 40, color: #ffffff
}
#0s
fx.ca.offset = 12 [1s, yoyo, hold: 0.2s]
"#;
    let report = support::build(src);
    let (timeline, diags) = (report.output, report.diagnostics);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let fx_id = timeline.world().get_id("fx").expect("fx entity");
    let stage = timeline
        .world()
        .effects(fx_id)
        .and_then(|chain| chain.stage("ca"))
        .expect("ca stage");
    let track = stage.params.get("offset").expect("offset track");

    let start = match track.sample(0) {
        Some(PropertyValue::F32(v)) => v,
        other => panic!("expected F32 at 0ms, got {other:?}"),
    };
    let peak = match track.sample(500) {
        Some(PropertyValue::F32(v)) => v,
        other => panic!("expected F32 at 500ms, got {other:?}"),
    };
    let end = match track.sample(1000) {
        Some(PropertyValue::F32(v)) => v,
        other => panic!("expected F32 at 1000ms, got {other:?}"),
    };

    assert!(start.abs() < 1e-3, "expected 0 at start, got {start}");
    assert!((peak - 12.0).abs() < 1e-3, "expected 12 at peak, got {peak}");
    assert!(end.abs() < 1e-3, "expected return to 0 at end, got {end}");
}

#[test]
fn connector_and_callout_apply_dash_pattern_and_offset() {
    let src = r#"
a: Circle, radius: 20, at: (-100, 0)
b: Circle, radius: 20, at: (100, 0)
link: Connector, from: a, to: b, dash_pattern: {8, 4}, dash_offset: 3, stroke_color: #ffffff
note: Callout, target: a, label: "A", dash_pattern: {6, 3}, dash_offset: 2, stroke_color: #ffffff
"#;
    let report = support::build(src);
    let (timeline, diags) = (report.output, report.diagnostics);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let program = timeline.evaluate_program_with_debug(0.0, SceneDimensions::default(), DebugRenderOptions::default(), &mut None);
    let link_item = program.items.iter().find(|i| i.label == "link").expect("link item");
    let link_paths: Vec<_> = link_item
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            RenderCommand::Paths { paths } => Some(paths.as_slice()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!link_paths.is_empty(), "connector should emit paths");
    assert_eq!(link_paths[0].dash_pattern.as_deref(), Some(&[8.0, 4.0][..]));
    assert!((link_paths[0].dash_offset - 3.0).abs() < 1e-4);
    if link_paths.len() > 1 {
        assert_eq!(link_paths[1].dash_pattern, None, "arrowhead must stay solid");
    }

    let note_item = program.items.iter().find(|i| i.label == "note").expect("note item");
    let note_paths: Vec<_> = note_item
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            RenderCommand::Paths { paths } => Some(paths.as_slice()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!note_paths.is_empty(), "callout should emit arrow path");
    assert_eq!(note_paths[0].dash_pattern.as_deref(), Some(&[6.0, 3.0][..]));
    assert!((note_paths[0].dash_offset - 2.0).abs() < 1e-4);
}

#[test]
fn counter_aligns_comma_to_digit_baseline_and_preserves_affix_space() {
    let font_ctx = crate::renderer::text::FontContext::new();
    let pre_spaced = crate::primitives::counter::prebake_counter(
        "sans-serif",
        48.0,
        400.0,
        "normal",
        1.2,
        [1.0, 1.0, 1.0, 1.0],
        1860.0,
        0,
        true,
        "$ ",
        " GFLOP/s",
        &font_ctx,
    )
    .expect("prebake spaced");
    let pre_tight = crate::primitives::counter::prebake_counter(
        "sans-serif",
        48.0,
        400.0,
        "normal",
        1.2,
        [1.0, 1.0, 1.0, 1.0],
        1860.0,
        0,
        true,
        "$",
        "GFLOP/s",
        &font_ctx,
    )
    .expect("prebake tight");

    assert!(
        pre_spaced.data.suffix.1 > pre_tight.data.suffix.1 + 4.0,
        "leading space in suffix must widen advance: spaced={}, tight={}",
        pre_spaced.data.suffix.1,
        pre_tight.data.suffix.1
    );
    assert!(
        pre_spaced.data.prefix.1 > pre_tight.data.prefix.1 + 4.0,
        "trailing space in prefix must widen advance: spaced={}, tight={}",
        pre_spaced.data.prefix.1,
        pre_tight.data.prefix.1
    );

    // Comma bottom should sit at or below the digit baseline (not lifted to mid-height).
    let digit_max_y = pre_spaced.data.digits[0]
        .iter()
        .map(|p| p.bounds.y1)
        .fold(f64::NEG_INFINITY, f64::max);
    let comma_max_y = pre_spaced.data.comma.0
        .iter()
        .map(|p| p.bounds.y1)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        comma_max_y >= digit_max_y - 2.0,
        "comma bottom ({comma_max_y:.2}) should sit near/below digit baseline ({digit_max_y:.2})"
    );
}

#[test]
fn callout_accepts_dotted_target_path_and_filter_child_at_does_not_warn() {
    let src = r#"
stages: Row, gap: 24 {
    stage_a: Col, padding: 12 {
        Text, text: "A"
    }
    stage_b: Col, padding: 12 {
        Text, text: "B"
    }
}
note: Callout, target: stages.stage_b, label: "Target", place: "top"
fx: Filter {
    Bloom, intensity: 0.4
    orb: Circle, radius: 30, at: (120, -40)
}
"#;
    let report = support::build(src);
    let (_timeline, diags) = (report.output, report.diagnostics);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "dotted Callout.target should resolve cleanly: {errors:?}");
    let layout_warns: Vec<_> = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::AbsolutePositionOnLayoutManagedChild)
        .collect();
    assert!(
        layout_warns.is_empty(),
        "Filter child using `at:` must not warn AbsolutePositionOnLayoutManagedChild: {layout_warns:?}"
    );
}

#[test]
fn connector_curved_routing_emits_cubic_bezier_and_arrowhead() {
    let src = r#"
a: Circle, radius: 20, at: (-160, -60)
b: Circle, radius: 20, at: (160, 60)
arc: Connector, from: a, to: b, routing: "curved", stroke_color: #ffffff
"#;
    let report = support::build(src);
    let (timeline, diags) = (report.output, report.diagnostics);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let program = timeline.evaluate_program_with_debug(
        0.0,
        SceneDimensions::default(),
        DebugRenderOptions::default(),
        &mut None,
    );
    let item = program.items.iter().find(|i| i.label == "arc").expect("arc item");
    let paths: Vec<_> = item
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            RenderCommand::Paths { paths } => Some(paths.as_slice()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(paths.len(), 2, "expected curved shaft + arrowhead");
    assert!(
        paths[0].path.elements().iter().any(|el| matches!(el, kurbo::PathEl::CurveTo(..))),
        "curved connector shaft must emit a cubic Bézier CurveTo segment"
    );
}

#[test]
fn spatial_material_tracks_and_shading_response() {
    let source = r#"
#0s
stage: Space3D, at: (200, 150), view: (20, 20), light_dir: (0, 0, 1) {
    orb: Sphere, xyz: (0, 0, 0), radius: 40, color: #e0b354, metallic: 0.9, roughness: 0.2, rim: 0.5, emissive: 0.4, surface_pattern: "brushed"
}
#1s
stage.orb.roughness = 0.8 [1s]
"#;
    let tl = build_timeline(source);
    let mat_default = crate::scene::SpatialMaterial::default();
    assert!(mat_default.is_legacy_diffuse());
    let mat_gold = crate::scene::SpatialMaterial {
        metallic: 0.9,
        roughness: 0.2,
        rim: 0.5,
        emissive: 0.4,
        pattern: crate::scene::SpatialPattern::Brushed,
    };
    assert!(!mat_gold.is_legacy_diffuse());
    let base = [0.88_f32, 0.70, 0.33];
    let n = [0.0, 0.0, 1.0];
    let l = [0.0, 0.0, 1.0];
    let v = [0.0, 0.0, 1.0];
    let lit_gold = mat_gold.shade_rgb(base, n, l, v, false);
    let lit_matte = mat_default.shade_rgb(base, n, l, v, false);
    assert!(
        lit_gold[0] > lit_matte[0] || lit_gold[1] > lit_matte[1],
        "glossy metallic highlight should brighten direct reflection: gold={lit_gold:?} matte={lit_matte:?}"
    );
    let _ = tl;
}
