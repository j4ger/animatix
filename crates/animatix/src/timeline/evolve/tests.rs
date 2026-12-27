//! Unit tests for Stage 2C (`evolve` lowering, SROA fast-slot VM, and sampling).

use std::collections::HashMap;

use animatix_syntax::ast::Stmt;
use animatix_syntax::parser::parse_source;

use super::lower::lower_evolve_block;
use super::{
    BakedData, BakedSeries, BakedTrackState, EvolveBakeConfig, EvolveBakeOutcome,
    PendingEvolveBlock, bake_evolve_blocks,
};
use crate::diagnostics::Diagnostic;
use crate::timeline::Timeline;
use crate::timeline::env::{Environment, Value};
use crate::timeline::types::VariableTrack;

fn parse_evolve_blocks(source: &str, env: &Environment) -> Vec<PendingEvolveBlock> {
    let (ast, errors) = parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let stmts = ast.expect("parsed AST");
    let mut blocks = Vec::new();
    for stmt in stmts {
        if let Stmt::Evolve {
            modifiers,
            body,
            span,
        } = stmt
        {
            let pub_state_names = body
                .iter()
                .filter_map(|s| match s {
                    Stmt::StateDecl {
                        is_pub: true, name, ..
                    } => Some(name.clone()),
                    _ => None,
                })
                .collect();
            blocks.push(PendingEvolveBlock {
                modifiers,
                body,
                span,
                at_ms: 0,
                initial_env: env.clone(),
                pub_state_names,
            });
        }
    }
    blocks
}

fn bake_source(
    source: &str,
    config: EvolveBakeConfig,
) -> (Timeline, EvolveBakeOutcome, Vec<Diagnostic>) {
    let env = crate::timeline::builtins::standard_environment();
    bake_source_with_env(source, env, config)
}

fn bake_source_with_env(
    source: &str,
    env: Environment,
    config: EvolveBakeConfig,
) -> (Timeline, EvolveBakeOutcome, Vec<Diagnostic>) {
    let blocks = parse_evolve_blocks(source, &env);
    let mut timeline = Timeline::new();
    for b in &blocks {
        for name in &b.pub_state_names {
            std::sync::Arc::make_mut(&mut timeline.variable_tracks)
                .insert(name.clone(), VariableTrack::from_pending_evolve(b.at_ms, Value::Num(0.0)));
        }
    }
    let mut diagnostics = Vec::new();
    let outcome = bake_evolve_blocks(&blocks, &mut timeline, &config, None, &mut diagnostics);
    (timeline, outcome, diagnostics)
}

fn baked_series<'a>(timeline: &'a Timeline, name: &str) -> &'a BakedSeries {
    match timeline.variable_tracks.get(name).and_then(|t| t.baked.as_ref()) {
        Some(BakedTrackState::Baked(s)) => s,
        other => panic!("expected baked series for `{name}`, got {other:?}"),
    }
}

fn num_at(series: &BakedSeries, t: f64) -> f64 {
    match series.evaluate(t) {
        Value::Num(n) => n,
        other => panic!("expected Value::Num at t={t}, got {other:?}"),
    }
}

fn vec2_at(series: &BakedSeries, t: f64) -> [f64; 2] {
    match series.evaluate(t) {
        Value::Vec2(v) => v,
        other => panic!("expected Value::Vec2 at t={t}, got {other:?}"),
    }
}

fn vec3_at(series: &BakedSeries, t: f64) -> [f64; 3] {
    match series.evaluate(t) {
        Value::Vec3(v) => v,
        other => panic!("expected Value::Vec3 at t={t}, got {other:?}"),
    }
}

#[test]
fn harmonic_oscillator_symplectic_euler_energy_conservation() {
    let src = r#"
evolve [dt: 1/240, from: 0s, to: 10s, sample_rate: 60] {
    pub state x = 1.0
    pub state v = 0.0
    let k = 4.0
    v += (-k * x) * dt
    x += v * dt
}
"#;
    let (timeline, outcome, diagnostics) = bake_source(src, EvolveBakeConfig::default());
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
    assert_eq!(outcome.blocks_baked, 1);
    assert_eq!(outcome.total_steps, 2400);

    let sx = baked_series(&timeline, "x");
    let sv = baked_series(&timeline, "v");
    let energy = |t: f64| {
        let x = num_at(sx, t);
        let v = num_at(sv, t);
        0.5 * v * v + 0.5 * 4.0 * x * x
    };
    let e0 = energy(0.0);
    let e10 = energy(10.0);
    let rel_err = (e10 - e0).abs() / e0;
    assert!(
        rel_err < 0.01,
        "expected energy drift < 1%, got e0={e0}, e10={e10}, rel={rel_err}"
    );
}

#[test]
fn bouncing_ball_fast_vm_branch_and_flash() {
    let src = r#"
evolve [dt: 1/120, from: 0s, to: 2s, sample_rate: 60] {
    pub state y = 2.0
    state vy = 0.0
    pub state flash = 0.0
    vy += -9.8 * dt
    y += vy * dt
    flash = max(0.0, flash - 2.0 * dt)
    if y < 0.0 {
        y = 0.0
        vy = -vy * 0.8
        flash = 1.0
    }
}
"#;
    let env = crate::timeline::builtins::standard_environment();
    let blocks = parse_evolve_blocks(src, &env);
    let timeline = Timeline::new();
    let mut diags = Vec::new();
    let lowered = lower_evolve_block(
        &blocks[0],
        &timeline,
        timeline.playback_duration_seconds(),
        &EvolveBakeConfig::default(),
        &HashMap::new(),
        &mut diags,
    )
    .expect("lowering should succeed");
    assert!(!lowered.has_fallback, "bouncing ball must run 100% in fast-slot VM");

    let (timeline, outcome, diagnostics) = bake_source(src, EvolveBakeConfig::default());
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
    assert_eq!(outcome.blocks_baked, 1);

    let sy = baked_series(&timeline, "y");
    let sflash = baked_series(&timeline, "flash");
    // Drop from y=2.0 under g=9.8 hits ground around t = sqrt(4/9.8) ~= 0.639s.
    let mut max_flash = 0.0_f64;
    let mut post_bounce_peak = 0.0_f64;
    for i in 0..=120 {
        let t = i as f64 / 60.0;
        let y = num_at(sy, t);
        let f = num_at(sflash, t);
        assert!(y >= -1e-6, "ball penetrated floor at t={t}: y={y}");
        if t > 0.6 && t < 0.85 {
            max_flash = max_flash.max(f);
        }
        if t > 0.7 && t < 1.5 {
            post_bounce_peak = post_bounce_peak.max(y);
        }
    }
    assert!(max_flash > 0.8, "expected flash trigger on impact, max_flash={max_flash}");
    // Restitution 0.8 -> rebound height ~= 0.64 * 2.0 = 1.28.
    assert!(
        (post_bounce_peak - 1.28).abs() < 0.08,
        "expected rebound peak near 1.28, got {post_bounce_peak}"
    );
}

#[test]
fn prev_snapshot_symmetry_jacobi_swap() {
    let src = r#"
evolve [dt: 0.1, from: 0s, to: 0.5s, sample_rate: 10] {
    pub state a = 1.0
    pub state b = 10.0
    a = prev(b)
    b = prev(a)
}
"#;
    let (timeline, _outcome, diagnostics) = bake_source(src, EvolveBakeConfig::default());
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");

    let sa = baked_series(&timeline, "a");
    let sb = baked_series(&timeline, "b");
    // Even steps: (1, 10), odd steps: (10, 1).
    assert!((num_at(sa, 0.0) - 1.0).abs() < 1e-9);
    assert!((num_at(sb, 0.0) - 10.0).abs() < 1e-9);
    assert!((num_at(sa, 0.1) - 10.0).abs() < 1e-9);
    assert!((num_at(sb, 0.1) - 1.0).abs() < 1e-9);
    assert!((num_at(sa, 0.2) - 1.0).abs() < 1e-9);
    assert!((num_at(sb, 0.2) - 10.0).abs() < 1e-9);
    assert!((num_at(sa, 0.5) - 10.0).abs() < 1e-9);
    assert!((num_at(sb, 0.5) - 1.0).abs() < 1e-9);
}

#[test]
fn vec2_and_vec3_sroa_scalarization_fast_path() {
    let src = r#"
evolve [dt: 0.01, from: 0s, to: 1s, sample_rate: 20] {
    pub state pos = (0.0, 0.0)
    state vel = (3.0, 4.0)
    pub state dist = 0.0
    pub state p3 = (1.0, 2.0, 3.0)
    pos += vel * dt
    dist = length(pos)
    let dir = normalize(pos)
    p3 += (dir.x, dir.y, 1.0) * dt
}
"#;
    let env = crate::timeline::builtins::standard_environment();
    let blocks = parse_evolve_blocks(src, &env);
    let timeline = Timeline::new();
    let mut diags = Vec::new();
    let lowered = lower_evolve_block(
        &blocks[0],
        &timeline,
        timeline.playback_duration_seconds(),
        &EvolveBakeConfig::default(),
        &HashMap::new(),
        &mut diags,
    )
    .expect("lowering should succeed");
    assert!(!lowered.has_fallback, "Vec2/Vec3 SROA must run 100% in fast-slot VM");

    let (timeline, _outcome, diagnostics) = bake_source(src, EvolveBakeConfig::default());
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");

    let pos = vec2_at(baked_series(&timeline, "pos"), 1.0);
    assert!((pos[0] - 3.0).abs() < 1e-6 && (pos[1] - 4.0).abs() < 1e-6, "pos={pos:?}");
    let dist = num_at(baked_series(&timeline, "dist"), 1.0);
    assert!((dist - 5.0).abs() < 1e-6, "dist={dist}");
    let p3 = vec3_at(baked_series(&timeline, "p3"), 1.0);
    assert!(
        (p3[0] - 1.6).abs() < 1e-5 && (p3[1] - 2.8).abs() < 1e-5 && (p3[2] - 4.0).abs() < 1e-5,
        "p3={p3:?}"
    );
}

#[test]
fn bool_state_step_hold_and_boundary_accuracy() {
    let src = r#"
evolve [dt: 0.1, from: 0s, to: 1s, sample_rate: 10] {
    state count = 0.0
    pub state active = false
    count += 1.0
    if count >= 5.0 {
        active = true
    }
}
"#;
    let (timeline, _outcome, diagnostics) = bake_source(src, EvolveBakeConfig::default());
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");

    let s = baked_series(&timeline, "active");
    assert!(matches!(s.data, BakedData::Bool(_)));
    // Step 5 occurs at t_curr = 0.5s; at t_sample == 0.5s, alpha == 1.0 so `active` is true!
    assert_eq!(s.evaluate(0.0), Value::Bool(false));
    assert_eq!(s.evaluate(0.45), Value::Bool(false));
    assert_eq!(s.evaluate(0.5), Value::Bool(true));
    assert_eq!(s.evaluate(1.0), Value::Bool(true));
}

#[test]
fn coupled_evolve_blocks_a_to_b() {
    let src = r#"
evolve [dt: 0.01, from: 0s, to: 1s, sample_rate: 50] {
    pub state driver = 0.0
    driver += 2.0 * dt
}
evolve [dt: 0.01, from: 0s, to: 1s, sample_rate: 50] {
    pub state follower = 0.0
    follower += driver * dt
}
"#;
    let (timeline, outcome, diagnostics) = bake_source(src, EvolveBakeConfig::default());
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
    assert_eq!(outcome.blocks_baked, 2);

    // driver(t) = 2*t -> integral from 0 to 1 of 2*t dt = 1.0 (left Riemann sum at dt=0.01 is 0.99).
    let d1 = num_at(baked_series(&timeline, "driver"), 1.0);
    let f1 = num_at(baked_series(&timeline, "follower"), 1.0);
    assert!((d1 - 2.0).abs() < 1e-6, "driver(1.0)={d1}");
    assert!((f1 - 0.99).abs() < 0.02, "follower(1.0)={f1}");
}

#[test]
fn numerical_divergence_guard_stops_cleanly() {
    let src_inf = r#"
evolve [dt: 0.1, from: 0s, to: 5s, sample_rate: 10] {
    pub state x = 2.0
    x = pow(x, 10.0)
}
"#;
    let (timeline, outcome, diagnostics) = bake_source(src_inf, EvolveBakeConfig::default());
    assert_eq!(outcome.blocks_baked, 1);
    assert!(
        diagnostics.iter().any(|d| d.message.contains("diverged")),
        "expected Inf divergence diagnostic, got {diagnostics:?}"
    );
    let BakedData::Number(samples) = &baked_series(&timeline, "x").data else {
        panic!("expected numeric series");
    };
    assert!(!samples.is_empty());
    assert!(samples.iter().all(|v| v.is_finite()), "non-finite sample leaked: {samples:?}");

    let src_nan = r#"
evolve [dt: 0.1, from: 0s, to: 2s, sample_rate: 10] {
    pub state y = 1.0
    y = sqrt(-1.0)
}
"#;
    let (tl_nan, outcome_nan, diags_nan) = bake_source(src_nan, EvolveBakeConfig::default());
    assert_eq!(outcome_nan.blocks_baked, 1);
    assert!(
        diags_nan.iter().any(|d| d.message.contains("diverged")),
        "expected NaN divergence diagnostic, got {diags_nan:?}"
    );
    let BakedData::Number(nan_samples) = &baked_series(&tl_nan, "y").data else {
        panic!("expected numeric series");
    };
    assert!(nan_samples.iter().all(|v| v.is_finite()), "NaN sample leaked: {nan_samples:?}");
}

#[test]
fn per_block_step_cap_and_memory_cap_diagnostics() {
    let src = r#"
evolve [dt: 0.001, from: 0s, to: 10s, sample_rate: 60] {
    pub state x = 0.0
    x += dt
}
"#;
    let cfg_steps = EvolveBakeConfig {
        per_block_step_cap: 50,
        ..EvolveBakeConfig::default()
    };
    let (_tl, outcome, diags) = bake_source(src, cfg_steps);
    assert_eq!(outcome.total_steps, 50);
    assert!(
        diags.iter().any(|d| d.message.contains("exceeding per-block cap")),
        "expected per-block cap diagnostic, got {diags:?}"
    );

    let cfg_mem = EvolveBakeConfig {
        scene_memory_cap_bytes: 64,
        ..EvolveBakeConfig::default()
    };
    let (tl_mem, outcome_mem, diags_mem) = bake_source(src, cfg_mem);
    assert_eq!(outcome_mem.total_steps, 0);
    assert!(
        diags_mem.iter().any(|d| d.message.contains("scene memory cap")),
        "expected memory cap diagnostic, got {diags_mem:?}"
    );
    assert_eq!(baked_series(&tl_mem, "x").len(), 1);
}

#[test]
fn sub_sample_tail_segment_interpolation() {
    let src = r#"
evolve [dt: 0.01, from: 0s, duration: 1.05s, sample_rate: 10] {
    pub state x = 0.0
    x += 10.0 * dt
}
"#;
    let (timeline, _outcome, diagnostics) = bake_source(src, EvolveBakeConfig::default());
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");

    let sx = baked_series(&timeline, "x");
    // Samples at 0.0, 0.1, ..., 1.0, and tail 1.05 -> 12 samples.
    assert_eq!(sx.len(), 12);
    assert!((sx.end_s - 1.05).abs() < 1e-9);
    // Midpoint of tail segment [1.0, 1.05] is 1.025 -> x = 10.25.
    let mid = num_at(sx, 1.025);
    assert!((mid - 10.25).abs() < 1e-6, "expected 10.25, got {mid}");
    let end = num_at(sx, 1.05);
    assert!((end - 10.5).abs() < 1e-6, "expected 10.5, got {end}");
}

#[test]
fn fallback_statement_sparse_slot_sync() {
    // List indexing `{1.0, 2.0, 3.0}[1]` is not lowered to FastScalarExpr,
    // so the assignment exercises `EvolveOp::FallbackStmt` with sync_in/sync_out.
    let src = r#"
evolve [dt: 0.1, from: 0s, to: 0.5s, sample_rate: 10] {
    pub state x = 0.0
    let weights = {1.0, 2.0, 3.0}
    x = x + weights[1] * dt
}
"#;
    let env = crate::timeline::builtins::standard_environment();
    let blocks = parse_evolve_blocks(src, &env);
    let timeline = Timeline::new();
    let mut diags = Vec::new();
    let lowered = lower_evolve_block(
        &blocks[0],
        &timeline,
        timeline.playback_duration_seconds(),
        &EvolveBakeConfig::default(),
        &HashMap::new(),
        &mut diags,
    )
    .expect("lowering should succeed");
    assert!(!lowered.has_fallback, "list literal/indexing should compile to unified VM");

    let (timeline, _outcome, diagnostics) = bake_source(src, EvolveBakeConfig::default());
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
    let x_end = num_at(baked_series(&timeline, "x"), 0.5);
    // 5 steps * (2.0 * 0.1) = 1.0.
    assert!((x_end - 1.0).abs() < 1e-6, "expected 1.0, got {x_end}");
}

#[test]
fn pure_numeric_user_fn_inlining_in_fast_vm() {
    let mut env = crate::timeline::builtins::standard_environment();
    let (fn_ast, errors) = parse_source("fn spring_force(x, k) { return -k * x }");
    assert!(errors.is_empty());
    let Some(Stmt::FnDecl {
        name,
        params,
        return_type,
        body,
        ..
    }) = fn_ast.unwrap().into_iter().next()
    else {
        panic!("expected FnDecl");
    };
    env.set(
        &name,
        Value::UserFn {
            name: name.clone(),
            params: std::sync::Arc::new(params),
            return_type,
            body: std::sync::Arc::new(body),
            function_context: None,
            definition_path: None,
            component_scope: None,
        },
    );

    let src = r#"
evolve [dt: 1/120, from: 0s, to: 1s, sample_rate: 60] {
    pub state x = 1.0
    state v = 0.0
    v += spring_force(x, 4.0) * dt
    x += v * dt
}
"#;
    let blocks = parse_evolve_blocks(src, &env);
    let timeline = Timeline::new();
    let mut diags = Vec::new();
    let lowered = lower_evolve_block(
        &blocks[0],
        &timeline,
        timeline.playback_duration_seconds(),
        &EvolveBakeConfig::default(),
        &HashMap::new(),
        &mut diags,
    )
    .expect("lowering should succeed");
    assert!(!lowered.has_fallback, "pure numeric UserFn should inline into fast-slot VM");

    let (timeline, _outcome, diagnostics) =
        bake_source_with_env(src, env, EvolveBakeConfig::default());
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
    // Analytical solution for x'' = -4x, x(0)=1, v(0)=0 is cos(2t). At t=1.0, cos(2) ~= -0.4161.
    let x1 = num_at(baked_series(&timeline, "x"), 1.0);
    assert!(
        (x1 - 2.0_f64.cos()).abs() < 0.02,
        "expected cos(2)={:.4}, got {x1:.4}",
        2.0_f64.cos()
    );
}

fn bake_source_cached(
    source: &str,
    env: Environment,
    config: EvolveBakeConfig,
    cache: &super::EvolveBakeCache,
) -> (Timeline, EvolveBakeOutcome, Vec<Diagnostic>) {
    let blocks = parse_evolve_blocks(source, &env);
    let mut timeline = Timeline::new();
    for b in &blocks {
        for name in &b.pub_state_names {
            std::sync::Arc::make_mut(&mut timeline.variable_tracks)
                .insert(name.clone(), VariableTrack::from_pending_evolve(b.at_ms, Value::Num(0.0)));
        }
    }
    let mut diagnostics = Vec::new();
    let outcome =
        bake_evolve_blocks(&blocks, &mut timeline, &config, Some(cache), &mut diagnostics);
    (timeline, outcome, diagnostics)
}

fn series_number_bits(series: &BakedSeries) -> Vec<u64> {
    match &series.data {
        BakedData::Number(xs) => xs.iter().map(|v| v.to_bits()).collect(),
        other => panic!("expected numeric series, got {other:?}"),
    }
}

#[test]
fn cache_hits_across_line_and_comment_edits_with_bit_identical_series() {
    let cache = super::EvolveBakeCache::default();
    let env = crate::timeline::builtins::standard_environment();

    let src_v1 = r#"
evolve [dt: 1/120, from: 0s, to: 2s, sample_rate: 60] {
    pub state x = 1.0
    state v = 0.0
    v += (-4.0 * x) * dt
    x += v * dt
}
"#;
    let (tl1, out1, d1) =
        bake_source_cached(src_v1, env.clone(), EvolveBakeConfig::default(), &cache);
    assert!(d1.is_empty());
    assert_eq!(out1.blocks_baked, 1);
    assert_eq!(out1.cache_hits, 0);
    assert!(tl1.has_evolve_tracks);
    assert_eq!(cache.misses(), 1);
    assert_eq!(cache.hits(), 0);

    // Add blank lines and comments above and inside the evolve block.
    let src_v2 = r#"
// Unrelated header comment
// Another comment shifting spans


evolve [dt: 1/120, from: 0s, to: 2s, sample_rate: 60] {
    // Inner comment should be ignored by normalized AST hash
    pub state x = 1.0
    state v = 0.0
    v += (-4.0 * x) * dt
    x += v * dt
}
"#;
    let (tl2, out2, d2) = bake_source_cached(src_v2, env, EvolveBakeConfig::default(), &cache);
    assert!(d2.is_empty());
    assert_eq!(out2.blocks_baked, 1);
    assert_eq!(out2.cache_hits, 1);
    assert_eq!(out2.total_steps, out1.total_steps);
    assert_eq!(out2.total_memory_bytes, out1.total_memory_bytes);
    assert!(tl2.has_evolve_tracks);
    assert_eq!(cache.hits(), 1);
    assert_eq!(cache.misses(), 1);

    assert_eq!(
        series_number_bits(baked_series(&tl1, "x")),
        series_number_bits(baked_series(&tl2, "x")),
        "cached BakedSeries must be bit-identical to cold bake"
    );
}

#[test]
fn cache_invalidates_on_env_var_config_body_and_upstream_change() {
    let cache = super::EvolveBakeCache::default();
    let base_src = r#"
evolve [dt: 1/120, from: 0s, to: 1s, sample_rate: 60] {
    pub state a = 1.0
    state va = 0.0
    va += (-k * a) * dt
    a += va * dt
}
evolve [dt: 1/120, from: 0s, to: 1s, sample_rate: 60] {
    pub state b = 0.0
    state vb = 0.0
    vb += (5.0 * (a - b)) * dt
    b += vb * dt
}
"#;

    let mut env1 = crate::timeline::builtins::standard_environment();
    env1.set("k", Value::Num(4.0));
    let (tl1, out1, d1) =
        bake_source_cached(base_src, env1.clone(), EvolveBakeConfig::default(), &cache);
    assert!(d1.is_empty());
    assert_eq!(out1.blocks_baked, 2);
    assert_eq!(out1.cache_hits, 0);

    // Warm coupled rebuild hits cache for both upstream and downstream blocks.
    let (tl1_warm, out1_warm, d1_warm) =
        bake_source_cached(base_src, env1.clone(), EvolveBakeConfig::default(), &cache);
    assert!(d1_warm.is_empty());
    assert_eq!(out1_warm.cache_hits, 2);
    assert_eq!(
        series_number_bits(baked_series(&tl1, "b")),
        series_number_bits(baked_series(&tl1_warm, "b")),
    );

    // Mutating outer captured `k` invalidates block 1 AND Merkle-chained block 2.
    let mut env2 = crate::timeline::builtins::standard_environment();
    env2.set("k", Value::Num(9.0));
    let (tl2, out2, d2) = bake_source_cached(base_src, env2, EvolveBakeConfig::default(), &cache);
    assert!(d2.is_empty());
    assert_eq!(out2.cache_hits, 0, "both upstream and downstream coupled blocks must miss");
    assert_ne!(
        series_number_bits(baked_series(&tl1, "a")),
        series_number_bits(baked_series(&tl2, "a")),
    );
    assert_ne!(
        series_number_bits(baked_series(&tl1, "b")),
        series_number_bits(baked_series(&tl2, "b")),
    );

    // Changing BuildQuality / EvolveBakeConfig invalidates cache.
    let draft_cfg = EvolveBakeConfig::for_quality(crate::timeline::types::BuildQuality::Draft);
    let (_tl3, out3, d3) = bake_source_cached(base_src, env1, draft_cfg, &cache);
    assert!(d3.is_empty());
    assert_eq!(out3.cache_hits, 0, "BuildQuality change must miss cache");
}

#[test]
fn cache_byte_cap_evicts_lru_entries_without_unbounded_growth() {
    // 1s @ 60 Hz => 61 f64 samples = 488 bytes per block.
    // Cap at 1024 bytes so at most 2 entries fit simultaneously.
    let cache = super::EvolveBakeCache::new(1024);
    let env = crate::timeline::builtins::standard_environment();

    let make_src = |k: f64| {
        format!(
            r#"
evolve [dt: 1/120, from: 0s, to: 1s, sample_rate: 60] {{
    pub state x = {k}
    x += 0.1 * dt
}}
"#
        )
    };

    let src1 = make_src(1.0);
    let src2 = make_src(2.0);
    let src3 = make_src(3.0);

    let _ = bake_source_cached(&src1, env.clone(), EvolveBakeConfig::default(), &cache);
    let _ = bake_source_cached(&src2, env.clone(), EvolveBakeConfig::default(), &cache);
    assert_eq!(cache.len(), 2);
    assert!(cache.total_bytes() <= 1024);

    // Touch src1 so src2 becomes LRU.
    let (_, out_hit, _) =
        bake_source_cached(&src1, env.clone(), EvolveBakeConfig::default(), &cache);
    assert_eq!(out_hit.cache_hits, 1);

    // Inserting src3 must evict src2 (LRU) while keeping total_bytes <= max_bytes.
    let (_, out3, _) = bake_source_cached(&src3, env.clone(), EvolveBakeConfig::default(), &cache);
    assert_eq!(out3.cache_hits, 0);
    assert!(cache.total_bytes() <= 1024);
    assert_eq!(cache.len(), 2);

    // src1 is still cached; src2 was evicted and must miss.
    let (_, out1_again, _) =
        bake_source_cached(&src1, env.clone(), EvolveBakeConfig::default(), &cache);
    assert_eq!(out1_again.cache_hits, 1);

    let (_, out2_evicted, _) = bake_source_cached(&src2, env, EvolveBakeConfig::default(), &cache);
    assert_eq!(out2_evicted.cache_hits, 0);
    assert!(cache.total_bytes() <= 1024);
}

#[test]
fn fallback_statement_eval_error_surfaces_diagnostic() {
    // Out-of-bounds index inside a fallback statement must surface a runtime
    // diagnostic instead of being silently swallowed.
    let src = r#"
evolve [dt: 0.1, from: 0s, to: 0.5s, sample_rate: 10] {
    pub state x = 0.0
    let weights = {1.0, 2.0}
    x = x + weights[9] * dt
}
"#;
    let (_timeline, _outcome, diagnostics) = bake_source(src, EvolveBakeConfig::default());
    assert!(
        diagnostics.iter().any(|d| {
            d.code == crate::diagnostics::DiagnosticCode::ModifierRuntimeError
                && (d.message.contains("diverged to a non-finite value")
                    || d.message.contains("fallback statement failed"))
        }),
        "expected ModifierRuntimeError diagnostic for out-of-bounds list index, got: {diagnostics:?}"
    );
}

#[test]
fn newly_lowered_math_curve_and_physics_builtins_compile_to_vm_and_match_ast() {
    let src = r#"
evolve [dt: 0.1, from: 0s, to: 0.2s, sample_rate: 10] {
    pub state s_remap = 0.0
    pub state s_remap_zero = 0.0
    pub state s_pulse = 0.0
    pub state s_pulse_hard = 0.0
    pub state s_ang = 0.0
    pub state s_ang_zero = 0.0
    pub state v_rot2 = (1.0, 0.0)
    pub state v_refl = (0.0, 0.0)
    pub state v_proj = (0.0, 0.0)
    pub state v_proj_zero = (0.0, 0.0)
    pub state v_damp = (0.0, 0.0)
    pub state v_clen = (0.0, 0.0)
    pub state v_polar = (0.0, 0.0)
    pub state v_sph = (0.0, 0.0, 0.0)
    pub state v_refr = (0.0, 0.0)
    pub state v_refr_tir = (0.0, 0.0)
    pub state v_rot3 = (0.0, 0.0, 0.0)
    pub state v_bz2 = (0.0, 0.0)
    pub state v_bz3 = (0.0, 0.0, 0.0)
    pub state v_cr = (0.0, 0.0)

    s_remap = remap(1.5, 0.0, 1.0, 10.0, 20.0) + remap_clamped(1.5, 0.0, 1.0, 10.0, 20.0)
    s_remap_zero = remap(5.0, 2.0, 2.0, 7.0, 9.0) + remap_clamped(5.0, 2.0, 2.0, 3.0, 9.0)
    s_pulse = curve::smooth_pulse(0.0, 1.0, 0.25, 0.125)
    s_pulse_hard = curve::smooth_pulse(0.0, 1.0, 0.0, 0.5) + curve::smooth_pulse(0.0, 1.0, -0.1, 1.5)
    s_ang = angle_between((1.0, 0.0), (0.0, 2.0))
    s_ang_zero = angle_between((0.0, 0.0, 0.0), (1.0, 2.0, 3.0))
    v_rot2 = rotate_vec2((1.0, 0.0), 1.5707963267948966)
    v_refl = reflect((1.0, -1.0), (0.0, 2.0))
    v_proj = project((3.0, 4.0), (2.0, 0.0))
    v_proj_zero = project((3.0, 4.0), (0.0, 0.0))
    v_damp = phys::damp((0.0, 0.0), (10.0, 20.0), 4.0, dt)
    v_clen = phys::clamp_length((3.0, 4.0), 2.5) + phys::clamp_length((3.0, 4.0), -1.0)
    v_polar = phys::from_polar(2.0, 0.5)
    v_sph = phys::from_spherical(3.0, 0.4, 0.7)
    v_refr = phys::refract((0.6, -0.8), (0.0, 1.0), 0.75)
    v_refr_tir = phys::refract((0.8, -0.6), (0.0, 1.0), 1.5)
    v_rot3 = phys::rotate_vec3((1.0, 0.0, 0.0), (0.0, 0.0, 2.0), 1.5707963267948966)
    v_bz2 = curve::bezier2((0.0, 0.0), (1.0, 2.0), (3.0, 0.0), 0.4)
    v_bz3 = curve::bezier3((0.0, 0.0, 0.0), (1.0, 2.0, 3.0), (2.0, 1.0, 0.0), (3.0, 0.0, 1.0), 0.35)
    v_cr = curve::catmull_rom((0.0, 0.0), (1.0, 2.0), (3.0, 1.0), (4.0, -1.0), 0.5)
}
"#;
    let env = crate::timeline::builtins::standard_environment();
    let blocks = parse_evolve_blocks(src, &env);
    let tmp_tl = Timeline::new();
    let mut lower_diags = Vec::new();
    let program = lower_evolve_block(
        &blocks[0],
        &tmp_tl,
        tmp_tl.playback_duration_seconds(),
        &EvolveBakeConfig::default(),
        &HashMap::new(),
        &mut lower_diags,
    )
    .expect("lower evolve block");
    assert!(lower_diags.is_empty(), "unexpected lower diags: {lower_diags:?}");
    assert!(
        !program.has_fallback,
        "all 16 newly lowered math/curve/physics builtins must compile directly to VM without AST fallback"
    );

    let (tl, _out, diags) = bake_source(src, EvolveBakeConfig::default());
    assert!(diags.is_empty(), "unexpected bake diags: {diags:?}");

    let eval_ast = |expr_src: &str| -> Value {
        let (ast, errs) = parse_source(&format!("let r = {expr_src}"));
        assert!(errs.is_empty());
        let Some(Stmt::LetDecl { value, .. }) = ast.unwrap().into_iter().next() else {
            panic!("expected LetDecl");
        };
        let mut e = env.clone();
        e.set("dt", Value::Num(0.1));
        crate::timeline::utils::evaluate_expr(&value, &e).expect("AST eval")
    };

    let check_num = |state_name: &str, expr_src: &str| {
        let Value::Num(got) = baked_series(&tl, state_name).evaluate(0.1) else {
            panic!("{state_name} not Num");
        };
        let Value::Num(exp) = eval_ast(expr_src) else {
            panic!("{expr_src} not Num");
        };
        assert!((got - exp).abs() <= 1e-12, "{state_name}: got {got}, expected {exp}");
    };
    let check_vec2 = |state_name: &str, expr_src: &str| {
        let Value::Vec2(got) = baked_series(&tl, state_name).evaluate(0.1) else {
            panic!("{state_name} not Vec2");
        };
        let Value::Vec2(exp) = eval_ast(expr_src) else {
            panic!("{expr_src} not Vec2");
        };
        assert!(
            (got[0] - exp[0]).abs() <= 1e-12 && (got[1] - exp[1]).abs() <= 1e-12,
            "{state_name}: got {got:?}, expected {exp:?}"
        );
    };
    let check_vec3 = |state_name: &str, expr_src: &str| {
        let Value::Vec3(got) = baked_series(&tl, state_name).evaluate(0.1) else {
            panic!("{state_name} not Vec3");
        };
        let Value::Vec3(exp) = eval_ast(expr_src) else {
            panic!("{expr_src} not Vec3");
        };
        assert!(
            (got[0] - exp[0]).abs() <= 1e-12
                && (got[1] - exp[1]).abs() <= 1e-12
                && (got[2] - exp[2]).abs() <= 1e-12,
            "{state_name}: got {got:?}, expected {exp:?}"
        );
    };

    check_num(
        "s_remap",
        "remap(1.5, 0.0, 1.0, 10.0, 20.0) + remap_clamped(1.5, 0.0, 1.0, 10.0, 20.0)",
    );
    check_num(
        "s_remap_zero",
        "remap(5.0, 2.0, 2.0, 7.0, 9.0) + remap_clamped(5.0, 2.0, 2.0, 3.0, 9.0)",
    );
    check_num("s_pulse", "curve::smooth_pulse(0.0, 1.0, 0.25, 0.125)");
    check_num(
        "s_pulse_hard",
        "curve::smooth_pulse(0.0, 1.0, 0.0, 0.5) + curve::smooth_pulse(0.0, 1.0, -0.1, 1.5)",
    );
    check_num("s_ang", "angle_between((1.0, 0.0), (0.0, 2.0))");
    check_num("s_ang_zero", "angle_between((0.0, 0.0, 0.0), (1.0, 2.0, 3.0))");
    check_vec2("v_rot2", "rotate_vec2((1.0, 0.0), 1.5707963267948966)");
    check_vec2("v_refl", "reflect((1.0, -1.0), (0.0, 2.0))");
    check_vec2("v_proj", "project((3.0, 4.0), (2.0, 0.0))");
    check_vec2("v_proj_zero", "project((3.0, 4.0), (0.0, 0.0))");
    check_vec2("v_damp", "phys::damp((0.0, 0.0), (10.0, 20.0), 4.0, dt)");
    check_vec2(
        "v_clen",
        "phys::clamp_length((3.0, 4.0), 2.5) + phys::clamp_length((3.0, 4.0), -1.0)",
    );
    check_vec2("v_polar", "phys::from_polar(2.0, 0.5)");
    check_vec3("v_sph", "phys::from_spherical(3.0, 0.4, 0.7)");
    check_vec2("v_refr", "phys::refract((0.6, -0.8), (0.0, 1.0), 0.75)");
    check_vec2("v_refr_tir", "phys::refract((0.8, -0.6), (0.0, 1.0), 1.5)");
    check_vec3(
        "v_rot3",
        "phys::rotate_vec3((1.0, 0.0, 0.0), (0.0, 0.0, 2.0), 1.5707963267948966)",
    );
    check_vec2("v_bz2", "curve::bezier2((0.0, 0.0), (1.0, 2.0), (3.0, 0.0), 0.4)");
    check_vec3(
        "v_bz3",
        "curve::bezier3((0.0, 0.0, 0.0), (1.0, 2.0, 3.0), (2.0, 1.0, 0.0), (3.0, 0.0, 1.0), 0.35)",
    );
    check_vec2(
        "v_cr",
        "curve::catmull_rom((0.0, 0.0), (1.0, 2.0), (3.0, 1.0), (4.0, -1.0), 0.5)",
    );
}

#[test]
fn fallback_supports_for_match_return_and_block_lexical_scoping() {
    // `list_set` forces AST fallback while exercising `for`, `match`, `return`,
    // and inner-block `let` shadowing restoration.
    let src = r#"
evolve [dt: 0.1, from: 0s, to: 0.3s, sample_rate: 10] {
    pub state acc = 0.0
    let outer = 10.0
    let arr = list_set({1.0, 2.0, 3.0}, 1, 5.0)
    if step >= 0.0 {
        let outer = 999.0
        acc += outer - 999.0
    }
    for v, idx in arr {
        match idx {
            0 => { acc += v }
            1 => { acc += v }
            _ => {
                acc += outer
                return
            }
        }
    }
    // Unreachable because `idx == 2` executed `return`!
    acc += 10000.0
}
"#;
    let env = crate::timeline::builtins::standard_environment();
    let blocks = parse_evolve_blocks(src, &env);
    let tmp_tl = Timeline::new();
    let mut lower_diags = Vec::new();
    let program = lower_evolve_block(
        &blocks[0],
        &tmp_tl,
        tmp_tl.playback_duration_seconds(),
        &EvolveBakeConfig::default(),
        &HashMap::new(),
        &mut lower_diags,
    )
    .expect("lower fallback block");
    assert!(program.has_fallback, "list_set must route to AST fallback");

    let (tl, _out, diags) = bake_source(src, EvolveBakeConfig::default());
    assert!(diags.is_empty(), "unexpected fallback diags: {diags:?}");
    // Each step adds `1.0 + 5.0 + 10.0 = 16.0` (inner `let outer = 999.0` did not clobber
    // `outer = 10.0`, and `return` exited the step before `acc += 10000.0`).
    // 3 steps (0.0 -> 0.3 at dt=0.1) => 48.0.
    let Value::Num(final_acc) = baked_series(&tl, "acc").evaluate(0.3) else {
        panic!("acc not Num");
    };
    assert!((final_acc - 48.0).abs() < 1e-9, "expected 48.0, got {final_acc}");
}

#[test]
fn fallback_rejects_unsupported_timeline_stmt_with_diagnostic() {
    let src = r#"
evolve [dt: 0.1, from: 0s, to: 0.2s, sample_rate: 10] {
    pub state x = 1.0
    let arr = list_set({1.0, 2.0}, 0, 3.0)
    state stray = 2.0
    x = x + arr[0]
}
"#;
    let (_tl, _out, diags) = bake_source(src, EvolveBakeConfig::default());
    assert!(
        diags.iter().any(|d| {
            d.code == crate::diagnostics::DiagnosticCode::ModifierRuntimeError
                && d.message.contains("unsupported statement")
        }),
        "expected ModifierRuntimeError for stray state declaration in step body, got: {diags:?}"
    );
}
