use std::collections::HashMap;

use super::*;
use crate::ast::{Expr, Stmt};
use crate::test_support::parse;
use crate::timeline::builtins::standard_environment;
use crate::timeline::env::CapturedEnv;
use crate::timeline::evolve::{BakedData, BakedTrackState};
use crate::timeline::plot::color_palettes::ColorPalette;

fn source_for(expr: Expr) -> FuncSource {
    FuncSource::Compiled(
        vec!["x".to_string(), "y".to_string()],
        std::sync::Arc::new(expr),
        CapturedEnv::default(),
    )
}

fn parse_field_source(src: &str) -> FuncSource {
    let wrapped = format!("let __x = {src}\n");
    let stmts = parse(&wrapped);
    let Some(Stmt::LetDecl { value, .. }) = stmts.into_iter().next() else {
        panic!("expected LetDecl");
    };
    source_for(value)
}

fn parse_fn_value(src: &str) -> (String, Value) {
    let stmts = parse(src);
    let (name, params, return_type, body) = crate::timeline::fn_eval::collect_user_fns(&stmts)
        .into_iter()
        .next()
        .expect("expected user fn");
    let val = Value::UserFn {
        name: name.clone(),
        params: Arc::new(params),
        return_type,
        body: Arc::new(body),
        function_context: None,
        definition_path: None,
        component_scope: None,
    };
    (name, val)
}

#[test]
fn heatmap_constant_fields_are_visible_and_respect_color_alpha() {
    for value in [-7.0, 0.0, 1.0] {
        let paths = build_heatmap_paths(
            &mut Environment::new(),
            &source_for(Expr::Num(value)),
            [-1.0, 1.0],
            [-1.0, 1.0],
            [100.0, 100.0],
            2,
            [1.0, 0.0, 0.0, 0.8],
        );
        assert_eq!(paths.len(), 4);
        assert!(
            paths
                .iter()
                .all(|path| { path.fill == Some(peniko::Color::from_rgba8(255, 0, 0, 102)) })
        );
    }
}

#[test]
fn heatmap_missing_samples_stay_transparent() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let paths = build_heatmap_paths(
            &mut Environment::new(),
            &source_for(Expr::Num(value)),
            [-1.0, 1.0],
            [-1.0, 1.0],
            [100.0, 100.0],
            2,
            [1.0, 0.0, 0.0, 1.0],
        );
        assert!(
            paths
                .iter()
                .all(|path| { path.fill == Some(peniko::Color::from_rgba8(255, 0, 0, 0)) })
        );
    }
}

#[test]
fn heatmap_invalid_cells_do_not_change_the_finite_color_range() {
    for (invalid, finite, expected_alpha) in [
        (f64::INFINITY, Expr::Ident("x".into()), [0, 0, 255]),
        (f64::NAN, Expr::Num(1.0), [127, 0, 127]),
    ] {
        let body = Expr::Conditional(
            Box::new(Expr::Binary(
                Box::new(Expr::Ident("x".into())),
                crate::ast::BinaryOp::Eq,
                Box::new(Expr::Num(0.0)),
            )),
            Box::new(Expr::Num(invalid)),
            Box::new(finite),
        );
        let paths = build_heatmap_paths(
            &mut Environment::new(),
            &source_for(body),
            [-1.5, 1.5],
            [-1.5, 1.5],
            [100.0, 100.0],
            3,
            [1.0, 0.0, 0.0, 1.0],
        );
        assert_eq!(paths.len(), 9);
        for (index, path) in paths.iter().enumerate() {
            assert_eq!(
                path.fill,
                Some(peniko::Color::from_rgba8(255, 0, 0, expected_alpha[index % 3]))
            );
        }
    }
}

#[test]
fn heatmap_normalization_preserves_small_and_extreme_ranges() {
    for (min, max) in [(0.0, 1.0), (0.0, 1e-100), (-f64::MAX, f64::MAX)] {
        assert_eq!(heatmap_intensity(min, min, max), 0.0);
        assert_eq!(heatmap_intensity(max, min, max), 1.0);
        let midpoint = min * 0.5 + max * 0.5;
        assert!((heatmap_intensity(midpoint, min, max) - 0.5).abs() < 1e-12);
        assert_eq!(heatmap_intensity(f64::NAN, min, max), 0.0);
        assert_eq!(heatmap_intensity(f64::INFINITY, min, max), 0.0);
    }
}

#[test]
fn fast_vector_field_matches_generic_evaluator() {
    let source = source_for(Expr::Tuple(vec![
        Expr::Binary(
            Box::new(Expr::Ident("x".to_string())),
            crate::ast::BinaryOp::Add,
            Box::new(Expr::Ident("y".to_string())),
        ),
        Expr::Binary(
            Box::new(Expr::Ident("x".to_string())),
            crate::ast::BinaryOp::Sub,
            Box::new(Expr::Ident("y".to_string())),
        ),
    ]));
    let env = Environment::new();
    let mut fast = FastVectorField::compile(&source, &env).expect("fast vector field");
    let mut slow_env = env.clone();
    for (x, y) in [(0.0, 0.0), (1.5, -2.0), (-3.25, 4.5)] {
        let fast_value = fast.eval(x, y);
        let slow_value = eval_vec2_field_source(&source, &mut slow_env, x, y);
        assert_eq!(fast_value, slow_value);
    }
}

#[test]
fn fast_scalar_field_matches_generic_evaluator() {
    let source = source_for(Expr::Binary(
        Box::new(Expr::Ident("x".to_string())),
        crate::ast::BinaryOp::Mul,
        Box::new(Expr::Ident("y".to_string())),
    ));
    let env = Environment::new();
    let mut fast = FastScalarField::compile(&source, &env).expect("fast scalar field");
    let mut slow_env = env.clone();
    for (x, y) in [(0.0, 0.0), (1.5, -2.0), (-3.25, 4.5)] {
        let fast_value = fast.eval(x, y);
        let slow_value = eval_scalar_field_source(&source, &mut slow_env, x, y);
        assert_eq!(fast_value, slow_value);
    }
}

#[test]
fn vector_field_user_fn_baked_series_matches_slow_and_single_pass_equivalence() {
    let mut env = standard_environment();
    let mut signals = HashMap::new();
    signals.insert(
        "swirl".to_string(),
        BakedTrackState::Baked(BakedSeries {
            start_s: 0.0,
            end_s: 2.0,
            sample_rate_hz: 2.0,
            data: BakedData::Number(Arc::from([0.5_f64, 1.0, 1.5, 2.0, 2.5])),
        }),
    );
    env.baked_signals = Some(Arc::new(signals));

    let (fn_name, fn_val) = parse_fn_value(
        "fn flow(u, v) {\n    let s = swirl(abs(u))\n    return (-v * s, u * s + 0.25)\n}\n",
    );
    env.set(&fn_name, fn_val);

    let source = parse_field_source("flow(x, y)");
    let mut fast = FastVectorField::compile(&source, &env)
        .expect("UserFn + BakedSeries Vec2 field should compile to Dual-Rail VM");
    let mut slow_env = env.clone();
    for (x, y) in [(-1.25, 0.5), (0.0, 0.0), (0.75, -1.5), (1.6, 0.9)] {
        let fast_v = fast.eval(x, y);
        let slow_v = eval_vec2_field_source(&source, &mut slow_env, x, y);
        assert!((fast_v[0] - slow_v[0]).abs() < 1e-12);
        assert!((fast_v[1] - slow_v[1]).abs() < 1e-12);
    }

    // Vec3-returning expression must be rejected by the `.z` guard so it stays on the slow path.
    let vec3_source = parse_field_source("(x, y, x + y)");
    assert!(FastVectorField::compile(&vec3_source, &env).is_none());

    // Single-pass grid sampling must produce identical range & paths as two-pass sampling.
    let x_domain = [-2.0, 2.0];
    let y_domain = [-2.0, 2.0];
    let full_size = [200.0, 200.0];
    let density = 6;
    let (vectors, range) =
        sample_vector_field_grid(&mut env.clone(), &source, x_domain, y_domain, density);
    let expected_range = super::super::field_eval::sample_vector_field_data_range(
        &mut env.clone(),
        &source,
        x_domain,
        y_domain,
        density,
    );
    assert_eq!(range, expected_range);

    let scale = ResolvedColorScale {
        palette: ColorPalette::from_name("viridis").expect("viridis"),
        domain: range.expect("finite range"),
        out_of_range: OutOfRangePolicy::Clamp,
        is_diverging: false,
    };
    let single_pass = vector_field_paths_from_grid(
        &vectors,
        x_domain,
        y_domain,
        full_size,
        density,
        [1.0, 1.0, 1.0, 0.9],
        2.0,
        Some(&scale),
    );
    let direct = build_vector_field_paths_with_scale(
        &mut env,
        &source,
        x_domain,
        y_domain,
        full_size,
        density,
        [1.0, 1.0, 1.0, 0.9],
        2.0,
        Some(&scale),
    );
    assert_eq!(single_pass.len(), direct.len());
    for (a, b) in single_pass.iter().zip(direct.iter()) {
        assert_eq!(a.stroke, b.stroke);
        assert_eq!(a.path.elements(), b.path.elements());
    }
}

#[test]
fn contour_set_user_fn_baked_series_and_shared_scalar_grid_cache_with_heatmap() {
    let mut env = standard_environment();
    let mut signals = HashMap::new();
    signals.insert(
        "gain".to_string(),
        BakedTrackState::Baked(BakedSeries {
            start_s: 0.0,
            end_s: 2.0,
            sample_rate_hz: 2.0,
            data: BakedData::Number(Arc::from([1.0_f64, 1.25, 1.5, 1.75, 2.0])),
        }),
    );
    env.baked_signals = Some(Arc::new(signals));

    let (fn_name, fn_val) = parse_fn_value(
        "fn potential(u, v) {\n    let g = gain(abs(u))\n    return (u * u + v * v) * g\n}\n",
    );
    env.set(&fn_name, fn_val);

    let source = parse_field_source("potential(x, y)");
    let x_domain = [-2.0, 2.0];
    let y_domain = [-2.0, 2.0];
    let full_size = [200.0, 200.0];
    let res = 16;

    // Heatmap populates SCALAR_GRID_CACHE; subsequent lookup & ContourSet share the exact Arc.
    let _ = build_heatmap_raster_with_scale(
        &env,
        &source,
        x_domain,
        y_domain,
        full_size,
        res,
        [1.0, 1.0, 1.0, 1.0],
        None,
    );
    let grid_after_heatmap =
        sample_heatmap_grid_values_readonly(&env, &source, x_domain, y_domain, res);
    let grid_second = sample_heatmap_grid_values_readonly(&env, &source, x_domain, y_domain, res);
    assert!(
        Arc::ptr_eq(&grid_after_heatmap, &grid_second),
        "Heatmap and ContourSet with identical plan/domain/resolution must share Arc<SampledScalarGrid>"
    );

    let different_res =
        sample_heatmap_grid_values_readonly(&env, &source, x_domain, y_domain, res + 2);
    assert!(!Arc::ptr_eq(&grid_after_heatmap, &different_res));

    let levels = [0.5, 2.0, 4.0, 999.0];
    let contours = build_contour_set_paths_with_scale(
        &mut env,
        &source,
        &levels,
        x_domain,
        y_domain,
        full_size,
        res,
        [1.0, 1.0, 1.0, 1.0],
        1.5,
        None,
    );
    // First 3 levels intersect the field; 999.0 is outside [min_val, max_val] and skipped.
    assert_eq!(contours.len(), 3);
    assert!(contours.iter().all(|vp| !vp.path.elements().is_empty()));
}

#[test]
fn heatmap_raster_quadrant_orientation_matches_cell_paths_exactly() {
    use kurbo::Shape as _;

    // Asymmetric field: func(x, y) = x + 10 * y on [0, 2] × [0, 2] (2×2 grid).
    // Cell centers:
    //   (xi=0, yi=0): (0.5, 0.5) -> 5.5   => screen bottom-left  (x<0, y>0) => raster (row=1, col=0)
    //   (xi=1, yi=0): (1.5, 0.5) -> 6.5   => screen bottom-right (x>0, y>0) => raster (row=1, col=1)
    //   (xi=0, yi=1): (0.5, 1.5) -> 15.5  => screen top-left     (x<0, y<0) => raster (row=0, col=0)
    //   (xi=1, yi=1): (1.5, 1.5) -> 16.5  => screen top-right    (x>0, y<0) => raster (row=0, col=1)
    let expr = Expr::Binary(
        Box::new(Expr::Ident("x".to_string())),
        crate::ast::BinaryOp::Add,
        Box::new(Expr::Binary(
            Box::new(Expr::Num(10.0)),
            crate::ast::BinaryOp::Mul,
            Box::new(Expr::Ident("y".to_string())),
        )),
    );
    let source = source_for(expr);
    let scale = ResolvedColorScale {
        palette: ColorPalette::from_name("viridis").expect("viridis"),
        domain: [5.5, 16.5],
        out_of_range: OutOfRangePolicy::Clamp,
        is_diverging: false,
    };

    let mut env = Environment::new();
    let paths = build_heatmap_paths_with_scale(
        &mut env,
        &source,
        [0.0, 2.0],
        [0.0, 2.0],
        [200.0, 120.0],
        2,
        [1.0, 1.0, 1.0, 0.85],
        Some(&scale),
    );
    let (image, rect) = build_heatmap_raster_with_scale(
        &env,
        &source,
        [0.0, 2.0],
        [0.0, 2.0],
        [200.0, 120.0],
        2,
        [1.0, 1.0, 1.0, 0.85],
        Some(&scale),
    );

    assert_eq!(rect, kurbo::Rect::new(-100.0, -60.0, 100.0, 60.0));
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!(paths.len(), 4);

    let raw = image.data.as_ref();
    for vp in &paths {
        let bbox = vp.path.bounding_box();
        let col = usize::from(bbox.center().x > 0.0);
        let row = usize::from(bbox.center().y > 0.0);
        let idx = (row * 2 + col) * 4;
        let expected = vp.fill.expect("cell fill").to_rgba8();
        assert_eq!(
            &raw[idx..idx + 4],
            &[expected.r, expected.g, expected.b, expected.a],
            "mismatch at quadrant (row={row}, col={col}) bbox={bbox:?}"
        );
    }
    // Verify all 4 quadrants produced distinct RGBA colors so row/col swaps cannot alias.
    let q00 = &raw[0..4];
    let q01 = &raw[4..8];
    let q10 = &raw[8..12];
    let q11 = &raw[12..16];
    assert_ne!(q00, q01);
    assert_ne!(q00, q10);
    assert_ne!(q01, q10);
    assert_ne!(q10, q11);
}
