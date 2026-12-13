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

    let program = timeline.evaluate_program_with_debug(
        0.0,
        SceneDimensions::default(),
        DebugRenderOptions::default(),
        &mut None,
    );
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
    let comma_max_y = pre_spaced
        .data
        .comma
        .0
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
        paths[0]
            .path
            .elements()
            .iter()
            .any(|el| matches!(el, kurbo::PathEl::CurveTo(..))),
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
        pattern_phase: 0.0,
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

#[test]
fn spatial_tube_taper_pattern_phase_and_surface_plot_uvs() {
    let source = r#"
#0s
stage: Space3D, at: (200, 150), size: (400, 300), scale: 80, view: (25, 25, 10) {
    orbit: Tube, func: (t) => (t * 2.0, 0.3 * sin(t * 3.0), 0), t_domain: (0, 1), radius: 0.2, taper: 0.9, surface_pattern: "trail", pattern_phase: 0.0, color: #ffaa44
    well: SurfacePlot, x_domain: (-2, 2), y_domain: (-2, 2), resolution: 8, surface_pattern: "grid", pattern_phase: 0.25, color: #4488ff, func: (x, y) => -0.2 * (x * x + y * y)
}
stage.orbit.pattern_phase = 2.0 [1s]
"#;
    let report = support::build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let scene = report.output.evaluate_with_debug(
        0.5,
        SceneDimensions::default(),
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let mut saw_tapered_tube = false;
    let mut saw_surface_uv = false;
    let mut stack: Vec<&crate::scene::Scene> = vec![&scene];
    while let Some(cur) = stack.pop() {
        for draw in cur.draws() {
            match draw {
                crate::scene::Draw::Sampled(sampled) => {
                    stack.push(&sampled.scene);
                    if let Some((alt, _)) = &sampled.alternative {
                        stack.push(alt);
                    }
                },
                crate::scene::Draw::Filter(f) => stack.push(&f.scene),
                crate::scene::Draw::Backdrop(b) => stack.push(&b.children),
                crate::scene::Draw::Spatial { layer, .. } => {
                    for patch in &layer.patches {
                        if let crate::scene::SpatialShape::Mesh { material, data, .. } =
                            &patch.shape
                        {
                            if material.pattern == crate::scene::SpatialPattern::Trail {
                                assert!(
                                    (material.pattern_phase - 1.0).abs() < 0.05,
                                    "expected pattern_phase ~1.0 at t=0.5s, got {}",
                                    material.pattern_phase
                                );
                                // First ring is at u=0 (narrow tail), last ring before caps is at u=1 (wide head)
                                let sides = 16;
                                let ring_count = (data.vertices.len() - 2) / sides;
                                let first_ring = &data.vertices[..sides];
                                let last_ring =
                                    &data.vertices[(ring_count - 1) * sides..ring_count * sides];
                                let ring_radius = |ring: &[[f64; 3]]| -> f64 {
                                    let cy =
                                        ring.iter().map(|v| v[1]).sum::<f64>() / ring.len() as f64;
                                    let cz =
                                        ring.iter().map(|v| v[2]).sum::<f64>() / ring.len() as f64;
                                    ring.iter()
                                        .map(|v| ((v[1] - cy).powi(2) + (v[2] - cz).powi(2)).sqrt())
                                        .sum::<f64>()
                                        / ring.len() as f64
                                };
                                let r_start = ring_radius(first_ring);
                                let r_end = ring_radius(last_ring);
                                assert!(
                                    r_start < r_end * 0.4,
                                    "taper=0.9 should narrow start ring vs end ring: r_start={r_start:.3}, r_end={r_end:.3}"
                                );
                                saw_tapered_tube = true;
                            }
                            if material.pattern == crate::scene::SpatialPattern::Grid {
                                let uvs = data
                                    .uv
                                    .as_ref()
                                    .expect("SurfacePlot should emit normalized UVs");
                                assert_eq!(uvs.len(), data.vertices.len());
                                let min_u = uvs.iter().map(|u| u[0]).fold(f32::INFINITY, f32::min);
                                let max_u =
                                    uvs.iter().map(|u| u[0]).fold(f32::NEG_INFINITY, f32::max);
                                let min_v = uvs.iter().map(|u| u[1]).fold(f32::INFINITY, f32::min);
                                let max_v =
                                    uvs.iter().map(|u| u[1]).fold(f32::NEG_INFINITY, f32::max);
                                assert!(
                                    min_u.abs() < 1e-4 && (max_u - 1.0).abs() < 1e-4,
                                    "u range: {min_u}..{max_u}"
                                );
                                assert!(
                                    min_v.abs() < 1e-4 && (max_v - 1.0).abs() < 1e-4,
                                    "v range: {min_v}..{max_v}"
                                );
                                saw_surface_uv = true;
                            }
                        }
                    }
                },
                _ => {},
            }
        }
    }
    assert!(saw_tapered_tube, "expected tapered Tube mesh (diags={:?})", report.diagnostics);
    assert!(saw_surface_uv, "expected SurfacePlot mesh with UVs");
}

#[test]
fn spatial_star_magma_and_keyframed_surface_pattern_switching() {
    let source = r#"
#0s
stage: Space3D, at: (200, 150), size: (400, 300), scale: 80, view: (25, 25, 10) {
    sun: Sphere, xyz: (1.5, 0, 0), radius: 0.4, color: #f59e0b, emissive: 0.5, surface_pattern: "star"
    planet: Sphere, xyz: (0, 0, 0), radius: 0.8, color: #2b5b84, roughness: 0.75, surface_pattern: "marble"
}
#2s
stage.planet.surface_pattern = "magma"
stage.planet.roughness = 0.85 [0.2s]
#4s
stage.planet.surface_pattern = "grain"
stage.planet.roughness = 0.90 [0.2s]
"#;
    let report = support::build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let patterns_at = |t: f64| -> Vec<crate::scene::SpatialPattern> {
        let scene = report.output.evaluate_with_debug(
            t,
            SceneDimensions::default(),
            DebugRenderOptions {
                spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
                ..Default::default()
            },
            &mut None,
        );
        let mut out = Vec::new();
        for draw in scene.draws() {
            if let crate::scene::Draw::Spatial { layer, .. } = draw {
                for patch in &layer.patches {
                    if let crate::scene::SpatialShape::Mesh { material, .. }
                    | crate::scene::SpatialShape::Sphere { material, .. } = &patch.shape
                    {
                        out.push(material.pattern);
                    }
                }
            }
        }
        out
    };

    let planet_id = report
        .output
        .world()
        .get_id("stage.planet")
        .or_else(|| report.output.world().get_id("planet"))
        .expect("planet");
    let proj = report
        .output
        .world()
        .geometry(planet_id)
        .projection
        .as_ref()
        .expect("planet projection");
    assert_eq!(
        proj.read("surface_pattern", 1000),
        Some(crate::timeline::Value::Str("marble".into()))
    );
    assert_eq!(
        proj.read("surface_pattern", 3000),
        Some(crate::timeline::Value::Str("magma".into()))
    );
    assert_eq!(
        proj.read("surface_pattern", 5000),
        Some(crate::timeline::Value::Str("grain".into()))
    );
    let p1 = patterns_at(1.0);
    assert!(p1.contains(&crate::scene::SpatialPattern::Star));
    assert!(p1.contains(&crate::scene::SpatialPattern::Marble));

    let p3 = patterns_at(3.0);
    let p5 = patterns_at(5.0);
    assert!(
        p3.contains(&crate::scene::SpatialPattern::Magma),
        "p1={p1:?} p3={p3:?} p5={p5:?} diags={:?}",
        report.diagnostics
    );

    assert!(
        p5.contains(&crate::scene::SpatialPattern::Grain),
        "p1={p1:?} p3={p3:?} p5={p5:?}"
    );
}

#[test]
fn vector_math_unary_neg_polymorphic_lerp_list_push_and_arc_lengths() {
    let source = r#"
        config { duration: 1s }
        let a = (1.0, 2.0, 3.0)
        let b = (4.0, 6.0, 3.0)
        let neg_a = -a
        let d = dot(a, b)
        let c = cross((1.0, 0.0, 0.0), (0.0, 1.0, 0.0))
        let len_ab = length(b - a)
        let dist_ab = distance(a, b)
        let u = normalize((3.0, 4.0, 0.0))
        let mid = lerp(a, b, 0.5)
        let pts = {(0.0, 0.0, 0.0)}
        let pts = list_push(pts, (3.0, 4.0, 0.0))
        let pts = list_push(pts, (3.0, 4.0, 5.0))
        let fracs = arc_lengths(pts)
        #0s
        out: Text, text: format("{},{},{},{},{},{},{},{},{}",
            neg_a[0], d, c[2], len_ab, dist_ab, u[0], mid[1], fracs[1], fracs[2]),
            at: (100, 100)
    "#;
    let timeline = build_timeline(source);
    let out_id = timeline.get_entity_id("out").expect("out entity");
    let rendered = timeline
        .world
        .text(out_id)
        .expect("text tracks")
        .text_content
        .as_ref()
        .expect("text_content")
        .evaluate(0);
    assert_eq!(rendered, "-1,25,1,5,5,0.6,4,0.5,1");
}

#[test]
fn spatial_tube_accepts_direct_points_polyline() {
    let source = r#"
        config { duration: 1s }
        let pts = {(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.5)}
        #0s
        stage: Space3D, at: (200, 150), size: (400, 300), scale: 80, view: (20, 25, 8) {
            path: Tube, points: pts, radius: 0.08, color: #38bdf8, stroke_progress: 1.0
        }
    "#;
    let report = support::build(source);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let scene = report.output.evaluate_with_debug(
        0.0,
        SceneDimensions::default(),
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let has_mesh = scene.draws().iter().any(|draw| {
        matches!(draw, crate::scene::Draw::Spatial { layer, .. } if !layer.patches.is_empty())
    });
    assert!(has_mesh, "Tube with direct points should emit a spatial mesh patch");
}
