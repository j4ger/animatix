use super::*;
use crate::scene::Draw;

fn build_amx(source: &str) -> Timeline {
    crate::timeline::tests::build_timeline(source)
}

#[test]
fn root_z_index_keeps_static_run_and_span_hints_and_invalidates_on_reorder() {
    let mut source = String::from("config { canvas_size: (640, 360) }\n#0s\n");
    for i in 0..400 {
        let x = (i % 25) * 24 + 16;
        let y = (i / 25) * 20 + 16;
        source.push_str(&format!(
            "s{i}: Rect, size: (14, 14), color: (0.2, 0.4, 0.7, 1.0), at: ({x}, {y})\n"
        ));
    }
    source.push_str(
        "hero: Circle, radius: 18, color: (0.95, 0.35, 0.2, 1.0), at: (80, 180), z_index: 1\n             hud0: Rect, size: (40, 16), color: (0.9, 0.9, 0.95, 1.0), at: (560, 24), z_index: 2\n             hud1: Rect, size: (40, 16), color: (0.8, 0.85, 0.95, 1.0), at: (560, 48), z_index: 2\n             #0.1s\nhero.at = (420, 180) [0.8s]\n             #1.0s\nhero.z_index = -1\nhero.at = (540, 180) [0.5s]\n",
    );
    let tl = build_amx(&source);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };

    let f0 = tl.evaluate_for_presentation(0.2, dims, &mut None);
    let f1 = tl.evaluate_for_presentation(0.5, dims, &mut None);
    let p0 = f0.static_prefix().expect("z_index on hero must not veto root static_prefix");
    let p1 = f1.static_prefix().expect("warm frame with z_index must preserve static_prefix");
    assert_eq!(p0, p1);
    assert_eq!(p0.len, 401, "bg + 400 static background rects");

    let suf0 = f0
        .static_suffix()
        .expect("trailing z_index: 2 static HUD roots must emit static_suffix");
    let suf1 = f1.static_suffix().expect("warm static_suffix");
    assert_eq!(suf0, suf1);
    assert_eq!(suf0.len, 2);
    assert!(
        !tl.eval_caches.static_run_cache.borrow().is_empty(),
        "StaticRunCache must populate even when roots carry z_index tracks"
    );

    // At t >= 1.0s, hero.z_index becomes -1 (moves before s0..s399):
    // static_prefix drops cleanly and s0..s399 + hud0..hud1 become static_suffix (402 draws).
    let f_reordered = tl.evaluate_for_presentation(1.2, dims, &mut None);
    assert!(
        f_reordered.static_prefix().is_none(),
        "animated z_index moving hero to front must invalidate static_prefix"
    );
    let suf_reordered = f_reordered
        .static_suffix()
        .expect("s0..s399 + hud0..hud1 behind hero must form new static_suffix");
    assert_eq!(suf_reordered.len, 402);
    assert_ne!(suf_reordered.signature, suf0.signature);
}

#[test]
fn group_with_static_shapes_and_2d_booleans_caches_runs_and_propagates_prefix() {
    let mut source = String::from("config { canvas_size: (640, 360) }\n#0s\nboard: Group {\n");
    for i in 0..400 {
        let x = (i % 25) * 24 + 16;
        let y = (i / 25) * 20 + 16;
        source.push_str(&format!(
            "  s{i}: Rect, size: (12, 12), color: (0.25, 0.45, 0.75, 1.0), at: ({x}, {y})\n"
        ));
    }
    for b in 0..4 {
        let bx = 80 + b * 120;
        source.push_str(&format!(
            "  b{b}: Boolean, op: subtract, at: ({bx}, 280), color: #ee8844 {{\n                     outer{b}: Rect, size: (50, 50)\n                     hole{b}: Circle, radius: 12\n                   }}\n"
        ));
    }
    source.push_str(
        "  hero: Circle, radius: 16, color: #55cc88, at: (40, 180)\n             }\n             #0.1s\nboard.hero.at = (580, 180) [0.9s]\n",
    );
    let tl = build_amx(&source);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };

    let cold = tl.evaluate_for_presentation(0.2, dims, &mut None);
    let computes_after_cold = tl.eval_caches.hier_eval.boolean_2d_compute_count.get();
    assert_eq!(computes_after_cold, 4, "cold frame computes 4 static 2D Booleans once");

    let prefix_cold = cold
        .static_prefix()
        .expect("unisolated static-shell root Group must propagate static_prefix");
    assert_eq!(prefix_cold.len, 405, "bg + 400 static rects + 4 static 2D Booleans");

    for step in 1..=5 {
        let t = 0.2 + f64::from(step) * 0.1;
        let warm = tl.evaluate_for_presentation(t, dims, &mut None);
        assert_eq!(
            tl.eval_caches.hier_eval.boolean_2d_compute_count.get(),
            computes_after_cold,
            "warm frame {step} must perform 0 Boolean CSG recomputes"
        );
        assert_eq!(
            warm.static_prefix(),
            Some(prefix_cold),
            "propagated root Group static_prefix must remain identical on warm frame {step}"
        );
    }
}

#[test]
fn moving_group_replays_cached_local_static_children_at_updated_transform() {
    let source = "config { canvas_size: (400, 300) }
#0s
rig: Group, at: (40, 50) {
  a: Rect, size: (20, 10), stroke_width: 0, color: (0.8, 0.2, 0.2, 1.0), at: (10, 20)
  b: Boolean, op: union, color: #44aaee, at: (60, 30) {
b0: Rect, size: (24, 24)
b1: Circle, radius: 12, at: (10, 0)
  }
}
#0.0s
rig.at = (240, 150) [1.0s, ease: linear]
";
    let tl = build_amx(source);
    let dims = SceneDimensions {
        width: 400,
        height: 300,
    };

    let p0 = tl.evaluate_program_with_debug(0.0, dims, DebugRenderOptions::default(), &mut None);
    assert_eq!(tl.eval_caches.hier_eval.boolean_2d_compute_count.get(), 1);
    let a_bounds_0 = p0.precise_bounds.get("a").copied().expect("rig.a bounds at t=0");
    assert!((a_bounds_0.center().x - 50.0).abs() < 1e-3);
    assert!((a_bounds_0.center().y - 70.0).abs() < 1e-3);

    // At t = 0.5s, rig.at = (140, 100) (+100, +50 shift): cached local run must replay
    // without recomputing the Boolean child, and must not emit a false static_prefix!
    let p_mid = tl.evaluate_program_with_debug(0.5, dims, DebugRenderOptions::default(), &mut None);
    assert_eq!(
        tl.eval_caches.hier_eval.boolean_2d_compute_count.get(),
        1,
        "moving Group must replay cached local static run with 0 Boolean recomputes"
    );
    assert!(
        p_mid.scene.static_prefix().is_none(),
        "moving Group draws change world position every frame and must not claim static_prefix"
    );
    let a_bounds_mid = p_mid.precise_bounds.get("a").copied().expect("rig.a bounds at t=0.5");
    assert!((a_bounds_mid.center().x - 150.0).abs() < 1e-3);
    assert!((a_bounds_mid.center().y - 120.0).abs() < 1e-3);

    let rect_tx: Vec<[f64; 2]> = p_mid
        .scene
        .draws()
        .iter()
        .skip(1)
        .filter_map(|d| match d {
            Draw::FillRect { transform, .. } | Draw::Fill { transform, .. } => {
                let c = transform.as_coeffs();
                Some([c[4], c[5]])
            },
            _ => None,
        })
        .collect();
    assert_eq!(rect_tx.len(), 2);
    assert!((rect_tx[0][0] - 150.0).abs() < 1e-3 && (rect_tx[0][1] - 120.0).abs() < 1e-3);
    assert!((rect_tx[1][0] - 200.0).abs() < 1e-3 && (rect_tx[1][1] - 130.0).abs() < 1e-3);
}

#[test]
fn standalone_moving_2d_boolean_hits_memo_and_invalidates_on_operand_motion() {
    let source = "config { canvas_size: (320, 240) }
#0s
badge: Boolean, op: subtract, at: (80, 120), color: #55cc88 {
  plate: Rect, size: (60, 60)
  punch: Circle, radius: 15, at: (0, 0)
}
#0.0s
badge.at = (220, 120) [0.5s, ease: linear]
#0.6s
badge.punch.at = (18, 0) [0.4s, ease: linear]
";
    let tl = build_amx(source);
    let dims = SceneDimensions {
        width: 320,
        height: 240,
    };

    let s0 = tl.evaluate(0.0, dims);
    assert_eq!(tl.eval_caches.hier_eval.boolean_2d_compute_count.get(), 1);
    let s1 = tl.evaluate(0.25, dims);
    let s2 = tl.evaluate(0.5, dims);
    assert_eq!(
        tl.eval_caches.hier_eval.boolean_2d_compute_count.get(),
        1,
        "translating 2D Boolean container with static operands must hit Boolean memo"
    );

    let extract_fill_path = |scene: &crate::scene::Scene| -> std::sync::Arc<kurbo::BezPath> {
        scene
            .draws()
            .iter()
            .find_map(|d| match d {
                Draw::Fill { path, .. } => Some(std::sync::Arc::clone(path)),
                _ => None,
            })
            .expect("Boolean Draw::Fill")
    };
    assert!(std::sync::Arc::ptr_eq(&extract_fill_path(&s0), &extract_fill_path(&s1)));
    assert!(std::sync::Arc::ptr_eq(&extract_fill_path(&s1), &extract_fill_path(&s2)));

    // Moving child operand `punch` at t=0.8s changes operand Affine digest -> recomputes CSG!
    let s3 = tl.evaluate(0.8, dims);
    assert_eq!(tl.eval_caches.hier_eval.boolean_2d_compute_count.get(), 2);
    assert!(!std::sync::Arc::ptr_eq(&extract_fill_path(&s2), &extract_fill_path(&s3)));
}

#[test]
fn dynamic_row_replays_cached_local_static_sibling_at_shifted_layout_pos() {
    let source = "config { canvas_size: (640, 360) }
#0s
row: Row, at: (320, 180), gap: 16 {
  grow: Rect, size: (60, 40), color: #38bdf8
  badge: Boolean, op: subtract, color: #55cc88 {
plate: Rect, size: (44, 44)
punch: Circle, radius: 12
  }
}
#0.0s
grow.size = (180, 40) [1.0s, ease: linear]
";
    let tl = build_amx(source);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };

    let p0 = tl.evaluate_program_with_debug(0.0, dims, DebugRenderOptions::default(), &mut None);
    assert_eq!(tl.eval_caches.hier_eval.boolean_2d_compute_count.get(), 1);
    let badge_0 = p0.precise_bounds.get("badge").copied().expect("badge at t=0");

    let p1 = tl.evaluate_program_with_debug(0.5, dims, DebugRenderOptions::default(), &mut None);
    let p2 = tl.evaluate_program_with_debug(1.0, dims, DebugRenderOptions::default(), &mut None);
    assert_eq!(
        tl.eval_caches.hier_eval.boolean_2d_compute_count.get(),
        1,
        "static Boolean sibling in dynamic Row must replay local-space StaticRunEntry with 0 recomputes"
    );
    let badge_1 = p1.precise_bounds.get("badge").copied().expect("badge at t=0.5");
    let badge_2 = p2.precise_bounds.get("badge").copied().expect("badge at t=1.0");
    assert!(
        badge_1.center().x > badge_0.center().x + 25.0
            && badge_2.center().x > badge_1.center().x + 25.0,
        "replayed badge bounds should shift right as grow.size expands: t0={} t0.5={} t1={}",
        badge_0.center().x,
        badge_1.center().x,
        badge_2.center().x
    );

    // Verify hit regions still track the shifted world position when requested.
    let hit_opts = DebugRenderOptions {
        compute_hit_regions: true,
        ..DebugRenderOptions::default()
    };
    let _ = tl.evaluate_program_with_debug(1.0, dims, hit_opts, &mut None);
    let (_, hit_bounds) = tl
        .hit_regions()
        .into_iter()
        .find(|(label, _)| label == "badge")
        .expect("badge hit region");
    assert!(
        (hit_bounds.center().x - badge_2.center().x).abs() < 1.5,
        "hit region should match shifted badge center: hit={} bounds={}",
        hit_bounds.center().x,
        badge_2.center().x
    );
}

fn normalize_draw_for_parity(draw: &Draw) -> Draw {
    use kurbo::Shape as _;
    match draw {
        Draw::FillRect {
            rect,
            rule,
            transform,
            brush,
            brush_transform,
        } => Draw::Fill {
            path: std::sync::Arc::new(rect.to_path(0.1)),
            rule: *rule,
            transform: *transform,
            brush: brush.clone(),
            brush_transform: brush_transform.clone(),
        },
        Draw::StrokeRect(boxed) => Draw::Stroke {
            path: std::sync::Arc::new(boxed.rect.to_path(0.1)),
            style: boxed.style.clone(),
            transform: boxed.transform,
            brush: boxed.brush.clone(),
            brush_transform: boxed.brush_transform.clone(),
        },
        other => other.clone(),
    }
}

fn assert_fast_vs_slow_parity(source: &str, sample_times: &[f64]) {
    let tl_fast = build_amx(source);
    let tl_slow = build_amx(source);
    tl_slow.eval_caches.set_force_slow_paths(true);

    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    let hit_opts = DebugRenderOptions {
        compute_hit_regions: true,
        ..DebugRenderOptions::default()
    };
    let empty_transient = std::collections::HashMap::new();

    for &t in sample_times {
        let fast_scene = tl_fast.evaluate_with_transient_overrides(
            t,
            dims,
            hit_opts,
            &mut None,
            &empty_transient,
        );
        let slow_scene = tl_slow.evaluate_with_transient_overrides(
            t,
            dims,
            hit_opts,
            &mut None,
            &empty_transient,
        );

        let fast_draws: Vec<Draw> =
            fast_scene.draws().iter().map(normalize_draw_for_parity).collect();
        let slow_draws: Vec<Draw> =
            slow_scene.draws().iter().map(normalize_draw_for_parity).collect();
        assert_eq!(
            fast_draws.len(),
            slow_draws.len(),
            "draw count mismatch between fast and slow path at t={t}"
        );
        for (idx, (fd, sd)) in fast_draws.iter().zip(slow_draws.iter()).enumerate() {
            assert!(fd == sd, "draw[{idx}] diverged between fast and slow path at t={t}");
        }

        let fast_hits = tl_fast.hit_regions();
        let slow_hits = tl_slow.hit_regions();
        assert_eq!(fast_hits.len(), slow_hits.len(), "hit_regions count mismatch at t={t}");
        for ((fl, fr), (sl, sr)) in fast_hits.iter().zip(slow_hits.iter()) {
            assert_eq!(fl, sl, "hit_region label order mismatch at t={t}");
            assert!(
                (fr.x0 - sr.x0).abs() < 1e-3
                    && (fr.y0 - sr.y0).abs() < 1e-3
                    && (fr.x1 - sr.x1).abs() < 1e-3
                    && (fr.y1 - sr.y1).abs() < 1e-3,
                "hit_region bounds mismatch for '{fl}' at t={t}: fast={fr:?} slow={sr:?}"
            );
        }
    }
}

#[test]
fn fast_paths_match_forced_slow_paths_across_shapes_static_runs_and_dynamic_layouts() {
    // 1. DirectShapeDraw with non-default line_join/line_cap + always override + static runs
    let shape_and_runs = r#"
config { canvas_size: (640, 360), duration: 2 }
#0s
s0: Rect, at: (80, 90), size: (50, 40), color: #38bdf8, stroke: #f8fafc, stroke_width: 6, line_join: round
s1: Rect, at: (170, 90), size: (50, 40), corner_radius: 8, color: #22c55e, stroke: #0f172a, stroke_width: 5, line_join: bevel
s2: Ellipse, at: (270, 90), size: (30, 20), color: #f59e0b, stroke: #ffffff, stroke_width: 4, line_cap: round, line_join: round
dyn_rect: Rect, at: (400, 90), size: (60, 44), color: #ef4444, stroke: #ffffff, stroke_width: 6
row: Row, at: (320, 240), gap: 14 {
    grow: Rect, size: (50, 36), color: #6366f1
    badge: Boolean, op: subtract, color: #14b8a6 {
        plate: Rect, size: (40, 40)
        hole: Circle, radius: 10
    }
    label: Text, text: "Static Label", font_size: 20
}
always {
    dyn_rect.line_join = if t < 0.5 { bevel } else { round }
}
#0s
grow.size = (150, 36) [1.0s, ease: linear]
"#;
    assert_fast_vs_slow_parity(shape_and_runs, &[0.0, 0.25, 0.75, 1.0]);
}

#[test]
fn filter_post_composite_respects_always_z_index_overrides_and_nested_container_order() {
    struct RecordingFilterBackend;
    impl crate::timeline::effects::FilterBackend for RecordingFilterBackend {
        fn records_scene_effects(&self) -> bool {
            true
        }
        fn render_scene_to_image_gpu_filtered(
            &mut self,
            _scene: &crate::scene::Scene,
            _dimensions: SceneDimensions,
            _region: Option<crate::timeline::effects::EffectRegion>,
            _chain: &crate::timeline::effects::EffectChain,
        ) -> Result<crate::timeline::image::SceneImage, String> {
            Err("unused".into())
        }
    }

    let source = r#"
config { canvas_size: (640, 360), duration: 2 }
#0s
under_or_over: Rect, at: (320, 180), size: (120, 120), color: #ef4444
grp: Group {
    fx_first: Filter, at: (200, 180) {
        b1: Blur, radius: 8
        c1: Rect, size: (80, 80), color: #38bdf8
    }
    after_in_group: Rect, at: (220, 180), size: (60, 60), color: #22c55e
    fx_tail: Filter, at: (420, 180) {
        b2: Blur, radius: 8
        c2: Rect, size: (80, 80), color: #eab308
    }
}
always {
    under_or_over.z_index = if t < 0.5 { 0 } else { 10 }
}
"#;
    let tl = build_amx(source);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };

    let placements_at = |t: f64| -> Vec<crate::scene::CompositePlacement> {
        let mut rec = RecordingFilterBackend;
        let mut backend: Option<&mut dyn crate::timeline::effects::FilterBackend> = Some(&mut rec);
        let prog =
            tl.evaluate_program_with_debug(t, dims, DebugRenderOptions::default(), &mut backend);
        prog.scene
            .draws()
            .iter()
            .filter_map(|d| match d {
                Draw::Filter(f) => Some(f.placement),
                _ => None,
            })
            .collect()
    };

    // At t=0.1: `fx_first` has a later sibling inside `grp` -> MUST be Inline;
    // `fx_tail` is last in `grp` and `grp` is last root -> AfterScene.
    assert_eq!(
        placements_at(0.1),
        vec![
            crate::scene::CompositePlacement::Inline,
            crate::scene::CompositePlacement::AfterScene,
        ]
    );

    // At t=0.8: `always` raises `under_or_over.z_index = 10` above `grp` -> `fx_tail`
    // is no longer the final root in effective z-order and MUST switch to Inline!
    assert_eq!(
        placements_at(0.8),
        vec![
            crate::scene::CompositePlacement::Inline,
            crate::scene::CompositePlacement::Inline,
        ]
    );
}

#[test]
fn transparent_background_clears_alpha_and_skips_bg_rect_fill() {
    let source = "config { canvas_size: (320, 240), background: #112233 }
#0s
box: Rect, size: (40, 40), stroke_width: 0, color: #ff5500, at: (160, 120)
";
    let tl = build_amx(source);
    let dims = SceneDimensions {
        width: 320,
        height: 240,
    };

    let opaque = tl.evaluate(0.0, dims);
    let opaque_fills = opaque.draws().iter().filter(|d| matches!(d, Draw::FillRect { .. })).count();
    assert!(opaque_fills >= 2, "opaque scene should emit bg_rect + actor rect");

    tl.set_transparent_background(true);
    assert!(tl.transparent_background());
    let transparent = tl.evaluate(0.0, dims);
    let transparent_prog = tl.evaluate_program_with_paint_omissions(
        0.0,
        dims,
        DebugRenderOptions::default(),
        &mut None,
        &[],
        &[],
    );
    assert_eq!(transparent_prog.background[3], 0.0);
    let trans_fills = transparent
        .draws()
        .iter()
        .filter(|d| matches!(d, Draw::FillRect { .. }))
        .count();
    assert_eq!(trans_fills, opaque_fills - 1, "transparent scene must skip root bg_rect fill");
}
