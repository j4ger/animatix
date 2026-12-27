//! End-to-end integration tests for stateful `evolve` simulations wired through
//! the full syntax -> typecheck -> component expansion -> timeline build -> scene
//! evaluation pipeline.

use std::path::Path;

use animatix::timeline::scene_program::SceneProgram;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode};
use animatix_syntax::module::{ModuleGraph, SourceAccess};

const DIMS: SceneDimensions = SceneDimensions {
    width: 1280,
    height: 720,
};

fn load_and_typecheck(source: &str) -> (animatix_syntax::module::LoadedProgram, Vec<Diagnostic>) {
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    let entry = Path::new("virtual:///evolve_simulation.amx");
    graph.upsert_source(entry.to_path_buf(), source.to_string());
    let mut program = graph.load_program(entry).expect("fixture should parse and load");
    let type_diags = program.typecheck();
    (program, type_diags)
}

fn build_with_diagnostics(source: &str) -> (Timeline, Vec<Diagnostic>) {
    let (program, type_diags) = load_and_typecheck(source);
    assert!(type_diags.is_empty(), "unexpected type diagnostics: {type_diags:?}");
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        animatix::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    (report.output, report.diagnostics)
}

fn build_clean(source: &str) -> Timeline {
    let (timeline, diagnostics) = build_with_diagnostics(source);
    assert!(diagnostics.is_empty(), "unexpected build diagnostics: {diagnostics:?}");
    timeline
}

fn frame(timeline: &Timeline, time_s: f64) -> SceneProgram {
    let mut backend = None;
    timeline.evaluate_program_with_debug(time_s, DIMS, DebugRenderOptions::default(), &mut backend)
}

fn actor_center(program: &SceneProgram, actor: &str) -> (f64, f64) {
    let rect = program.precise_bounds.get(actor).unwrap_or_else(|| {
        panic!(
            "expected bounds for `{actor}`; present items: {:?}",
            program.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>()
        )
    });
    ((rect.x0 + rect.x1) * 0.5, (rect.y0 + rect.y1) * 0.5)
}

#[test]
fn harmonic_oscillator_symplectic_euler_conserves_energy_and_interpolates_sub_ms() {
    // Undamped harmonic oscillator: x'' = -k * x, k = 4 (omega = 2 rad/s),
    // x(0) = 200, v(0) = 0 => E(0) = 0.5 * k * x0^2 = 80_000.
    let source = r#"
config { duration: 8s }

evolve [dt: 0.005s, to: 8s, sample_rate: 120] {
  pub state x = 200.0
  pub state v = 0.0
  v -= 4.0 * x * dt
  x += v * dt
}

#0s
bob: Circle, radius: 14, at: (640, 360), color: blue
vel_probe: Circle, radius: 4, at: (640, 360), color: white

always {
  bob.at = (640 + x, 360)
  vel_probe.at = (640 + v, 200)
}
"#;
    let timeline = build_clean(source);

    // UI keyframe markers must only include start/end of baked series, not 961 dense samples.
    let kf_times = timeline.keyframe_times_s();
    assert!(
        kf_times.len() <= 4,
        "expected sparse UI keyframe markers for baked series, got {} markers: {kf_times:?}",
        kf_times.len()
    );
    assert!(kf_times.contains(&0.0) && kf_times.contains(&8.0));

    let k = 4.0_f64;
    let energy_at = |t_s: f64| {
        let p = frame(&timeline, t_s);
        let x = actor_center(&p, "bob").0 - 640.0;
        let v = actor_center(&p, "vel_probe").0 - 640.0;
        0.5 * v * v + 0.5 * k * x * x
    };

    let e0 = energy_at(0.0);
    let e_end = energy_at(8.0);
    let rel_drift = (e_end - e0).abs() / e0;
    assert!(
        rel_drift < 0.01,
        "expected symplectic Euler energy conservation (< 1% drift over 8s), e0={e0:.2}, e_end={e_end:.2}, drift={rel_drift:.5}"
    );

    // Sub-millisecond evaluation must interpolate smoothly without 1ms quantization plateaus.
    let x_a = actor_center(&frame(&timeline, 0.5001), "bob").0;
    let x_b = actor_center(&frame(&timeline, 0.5005), "bob").0;
    let x_c = actor_center(&frame(&timeline, 0.5009), "bob").0;
    assert!(
        (x_a - x_b).abs() > 1e-4 && (x_b - x_c).abs() > 1e-4,
        "expected distinct sub-ms positions, got x_a={x_a}, x_b={x_b}, x_c={x_c}"
    );
    assert!(
        (x_a > x_b && x_b > x_c) || (x_a < x_b && x_b < x_c),
        "expected monotone sub-ms trajectory across [0.5001s, 0.5009s], got {x_a}, {x_b}, {x_c}"
    );
}

#[test]
fn bouncing_ball_with_gravity_floor_collision_and_flash_decay() {
    let source = r#"
config { duration: 4s }

evolve [dt: 0.005s, to: 4s] {
  pub state y = 120.0
  state vy = 0.0
  pub state flash = 0.0
  vy += 900.0 * dt
  y += vy * dt
  if y > 580.0 {
    y = 580.0
    vy = -vy * 0.78
    flash = 1.0
  }
  flash = flash * exp(-6.0 * dt)
}

#0s
ball: Circle, radius: 18, at: (640, 120), color: orange
flash_gauge: Circle, radius: 6, at: (100, 100), color: yellow

always {
  ball.at = (640, y)
  ball.opacity = 0.4 + 0.6 * flash
  flash_gauge.at = (100 + flash * 200, 100)
}
"#;
    let timeline = build_clean(source);

    // At t=0: ball starts at y=120, flash=0.
    let f0 = frame(&timeline, 0.0);
    assert!((actor_center(&f0, "ball").1 - 120.0).abs() < 1.0);
    assert!((actor_center(&f0, "flash_gauge").0 - 100.0).abs() < 1.0);

    // First floor impact occurs at t = sqrt(2 * (580 - 120) / 900) ~= 1.011s.
    // Sample across [0.0, 2.5] to confirm ball hits floor, rebounds upward, and flash peaks then decays.
    let mut max_y = 0.0_f64;
    let mut peak_flash_x = 100.0_f64;
    let mut rebound_min_y = 600.0_f64;
    for step in 0..=250 {
        let t = step as f64 * 0.01;
        let p = frame(&timeline, t);
        let y = actor_center(&p, "ball").1;
        let fx = actor_center(&p, "flash_gauge").0;
        assert!(y <= 581.0, "ball penetrated below floor at t={t:.2}s: y={y:.2}");
        if y > max_y {
            max_y = y;
        }
        if fx > peak_flash_x {
            peak_flash_x = fx;
        }
        if (1.15..=1.8).contains(&t) && y < rebound_min_y {
            rebound_min_y = y;
        }
    }

    assert!(max_y > 570.0, "expected ball to reach floor (y~580), max_y={max_y:.2}");
    assert!(
        rebound_min_y < 400.0,
        "expected ball to rebound upward, rebound_min_y={rebound_min_y:.2}"
    );
    assert!(
        peak_flash_x > 220.0,
        "expected flash spike on floor impact, peak_flash_x={peak_flash_x:.2}"
    );

    // Half a second after first impact (~1.5s), flash should have decayed significantly.
    let fx_decayed = actor_center(&frame(&timeline, 1.55), "flash_gauge").0;
    assert!(
        fx_decayed < 140.0,
        "expected flash to decay after impact, got flash_gauge x={fx_decayed:.2}"
    );
}

#[test]
fn prev_snapshot_preserves_step_start_symmetry() {
    // Symmetric Jacobi-style update: both `a` and `b` read `prev(...)` of the other.
    // Starting from (100, -100) with symmetric damping/coupling:
    //   a = prev(a) + (-0.5 * prev(a) + 0.5 * prev(b)) * dt
    //   b = prev(b) + (-0.5 * prev(b) + 0.5 * prev(a)) * dt
    // Symmetry invariant: a(t) == -b(t) for all t!
    let source = r#"
config { duration: 3s }

evolve [dt: 0.01s, to: 3s] {
  pub state a = 100.0
  pub state b = -100.0
  a = prev(a) + (-0.5 * prev(a) + 0.5 * prev(b)) * dt
  b = prev(b) + (-0.5 * prev(b) + 0.5 * prev(a)) * dt
}

#0s
dot_a: Circle, radius: 8, at: (640, 360), color: red
dot_b: Circle, radius: 8, at: (640, 360), color: blue

always {
  dot_a.at = (640 + a, 300)
  dot_b.at = (640 + b, 420)
}
"#;
    let timeline = build_clean(source);

    for t in [0.0, 0.5, 1.25, 2.5, 3.0] {
        let p = frame(&timeline, t);
        let a = actor_center(&p, "dot_a").0 - 640.0;
        let b = actor_center(&p, "dot_b").0 - 640.0;
        assert!((a + b).abs() < 1e-3, "prev() symmetry broken at t={t}s: a={a:.5}, b={b:.5}");
    }
    // Verify it actually decayed toward 0 over 3s (exp(-3) * 100 ~= 4.98).
    let a_end = actor_center(&frame(&timeline, 3.0), "dot_a").0 - 640.0;
    assert!(a_end > 2.0 && a_end < 10.0, "expected decayed amplitude ~5, got {a_end:.2}");
}

#[test]
fn coupled_evolve_blocks_a_to_b_drive_actors() {
    let source = r#"
config { duration: 3s }

evolve [dt: 0.01s, to: 3s] {
  pub state leader = 0.0
  leader += 100.0 * dt
}

evolve [dt: 0.01s, to: 3s] {
  pub state follower = 0.0
  follower += (leader - follower) * 4.0 * dt
}

#0s
lead_dot: Circle, radius: 10, at: (100, 300), color: green
follow_dot: Circle, radius: 10, at: (100, 420), color: yellow

always {
  lead_dot.at = (100 + leader, 300)
  follow_dot.at = (100 + follower, 420)
}
"#;
    let timeline = build_clean(source);

    let p2 = frame(&timeline, 2.0);
    let lx = actor_center(&p2, "lead_dot").0 - 100.0;
    let fx = actor_center(&p2, "follow_dot").0 - 100.0;
    // leader(2.0) = 200.0; follower lags behind by ~v/k = 100/4 = 25 -> ~175.
    assert!((lx - 200.0).abs() < 1.5, "expected leader ~200, got {lx:.2}");
    assert!(fx > 165.0 && fx < 185.0, "expected follower ~175, got {fx:.2}");
    assert!(fx < lx, "follower must trail leader");
}

#[test]
fn reactive_binding_and_plot_curve_read_pub_state() {
    let source = r#"
config { duration: 2s }

evolve [dt: 0.01s, to: 2s] {
  pub state amp = 0.5
  amp += 0.5 * dt
}

#0s
marker: Circle, radius: 10, at: (200, 360), color: blue
marker.at := (200 + amp * 200, 360)

graph: Graph, at: (640, 360), size: (500, 300), x_domain: (0, 6.28), y_domain: (-2, 2) {
  wave: PlotCurve, func: x => amp * sin(x), color: yellow, stroke_width: 3
}
"#;
    let timeline = build_clean(source);

    let p0 = frame(&timeline, 0.0);
    let p2 = frame(&timeline, 2.0);
    let x0 = actor_center(&p0, "marker").0;
    let x2 = actor_center(&p2, "marker").0;
    // amp(0) = 0.5 -> x = 300; amp(2) = 1.5 -> x = 500.
    assert!((x0 - 300.0).abs() < 1.5, "expected marker.x ~300 at t=0, got {x0:.2}");
    assert!((x2 - 500.0).abs() < 1.5, "expected marker.x ~500 at t=2, got {x2:.2}");

    // PlotCurve bounds height should grow as amp increases from 0.5 to 1.5.
    let h0 = p0.precise_bounds.get("wave").expect("wave bounds at t=0").height();
    let h2 = p2.precise_bounds.get("wave").expect("wave bounds at t=2").height();
    assert!(
        h2 > h0 * 2.5,
        "expected PlotCurve amplitude to scale ~3x with pub state `amp`, h0={h0:.2}, h2={h2:.2}"
    );
}

#[test]
fn seamless_loop_validation_accepts_periodic_and_rejects_non_periodic_evolve() {
    // Periodic oscillator: omega = pi => period = 2s, exact wrap over 2s with fine dt.
    let periodic_source = r#"
config { duration: 2s, seamless_loop: true }

evolve [dt: 0.0005s, to: 2s] {
  state phase = 0.0
  pub state x = 1.0
  phase = t * pi
  x = cos(phase)
}

#0s
dot: Circle, radius: 10, at: (640, 360), color: blue
always {
  dot.at = (640 + x * 100, 360)
}
"#;
    let (_tl_ok, diags_ok) = build_with_diagnostics(periodic_source);
    let loop_warns_ok: Vec<_> =
        diags_ok.iter().filter(|d| d.code == DiagnosticCode::LoopNotSeamless).collect();
    assert!(
        loop_warns_ok.is_empty(),
        "expected periodic evolve to pass seamless_loop check, got {loop_warns_ok:?}"
    );

    // Non-periodic drift: x grows linearly from 0 to 200 over 2s -> seam jump!
    let non_periodic_source = r#"
config { duration: 2s, seamless_loop: true }

evolve [dt: 0.01s, to: 2s] {
  pub state x = 0.0
  x += 100.0 * dt
}

#0s
dot: Circle, radius: 10, at: (640, 360), color: blue
always {
  dot.at = (640 + x, 360)
}
"#;
    let (_tl_bad, diags_bad) = build_with_diagnostics(non_periodic_source);
    assert!(
        diags_bad.iter().any(|d| d.code == DiagnosticCode::LoopNotSeamless),
        "expected LoopNotSeamless warning for non-periodic evolve, got {diags_bad:?}"
    );
}

#[test]
fn diagnostics_cover_divergence_step_cap_typecheck_and_runtime_input_collision() {
    // 1. NaN / Inf divergence emits diagnostic without panicking.
    let diverge_src = r#"
config { duration: 2s }
evolve [dt: 0.01s, to: 2s] {
  pub state x = 1.0
  x = exp(x * 10.0)
}
#0s
dot: Circle, radius: 10, at: (640, 360), color: red
always { dot.at = (640 + x, 360) }
"#;
    let (tl_div, diags_div) = build_with_diagnostics(diverge_src);
    assert!(
        diags_div.iter().any(|d| d.code == DiagnosticCode::ModifierRuntimeError),
        "expected divergence diagnostic, got {diags_div:?}"
    );
    let _ = frame(&tl_div, 1.0);

    // 2. Step budget exceeded (> 200,000 steps per block) emits diagnostic without panicking.
    let budget_src = r#"
config { duration: 10s }
evolve [dt: 0.00001s, to: 10s] {
  pub state x = 0.0
  x += dt
}
#0s
dot: Circle, radius: 10, at: (640, 360), color: red
always { dot.at = (640 + x, 360) }
"#;
    let (tl_budget, diags_budget) = build_with_diagnostics(budget_src);
    assert!(
        diags_budget.iter().any(|d| d.code == DiagnosticCode::ModifierRuntimeError),
        "expected step-budget diagnostic, got {diags_budget:?}"
    );
    let _ = frame(&tl_budget, 1.0);

    // 3. Actor-property write inside `evolve` rejected by typecheck.
    let actor_write_src = r#"
#0s
dot: Circle, radius: 10, at: (640, 360), color: red
evolve [dt: 0.01s, to: 1s] {
  pub state x = 0.0
  x += dt
  dot.x = x
}
"#;
    let (_, type_diags_actor) = load_and_typecheck(actor_write_src);
    assert!(
        type_diags_actor
            .iter()
            .any(|d| d.code == DiagnosticCode::EvolveCannotWriteActorProperty),
        "expected EvolveCannotWriteActorProperty, got {type_diags_actor:?}"
    );

    // 4. Mutating exported `pub state` in `always` rejected by typecheck.
    let mutate_always_src = r#"
config { duration: 2s }
evolve [dt: 0.01s, to: 2s] {
  pub state x = 0.0
  x += dt
}
#0s
dot: Circle, radius: 10, at: (640, 360), color: red
always {
  x = 5.0
  dot.at = (640 + x, 360)
}
"#;
    let (_, type_diags_mutate) = load_and_typecheck(mutate_always_src);
    assert!(
        type_diags_mutate
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidAssignmentTarget),
        "expected EvolveCannotMutateOuterVar when mutating pub state in always, got {type_diags_mutate:?}"
    );

    // 5. `runtime_input` colliding with `pub state` rejected at build time.
    let collision_src = r#"
config { duration: 2s, runtime_inputs: {x} }
evolve [dt: 0.01s, to: 2s] {
  pub state x = 0.0
  x += 10.0 * dt
}
#0s
dot: Circle, radius: 10, at: (640, 360), color: red
always { dot.at = (640 + x, 360) }
"#;
    let (_, diags_collision) = build_with_diagnostics(collision_src);
    assert!(
        diags_collision.iter().any(|d| d.code == DiagnosticCode::InvalidConfigValue),
        "expected InvalidConfigValue for runtime_input colliding with pub state, got {diags_collision:?}"
    );
}

#[test]
fn component_multi_instance_and_loop_instantiated_evolve_isolation() {
    let source = r#"
config { duration: 3s }

component Pendulum(theta0: Num, pivot_x: Num) {
  evolve [dt: 0.005s, to: 3s] {
    pub state theta = theta0
    state omega = 0.0
    omega -= 9.81 * sin(theta) * dt
    theta += omega * dt
  }
  bob: Circle, radius: 12, at: (pivot_x, 200), color: blue
  always {
    bob.at = (pivot_x + 150 * sin(theta), 200 + 150 * cos(theta))
  }
}

#0s
p1: Pendulum, theta0: 0.3, pivot_x: 260
p2: Pendulum, theta0: 1.1, pivot_x: 620

for i in {0, 1, 2} {
  pend[i]: Pendulum, theta0: 0.2 + i * 0.4, pivot_x: 900 + i * 120
}
"#;
    let timeline = build_clean(source);

    // Direct multi-instance isolation: p1 (theta0=0.3) vs p2 (theta0=1.1).
    let f0 = frame(&timeline, 0.0);
    let p1_dx0 = actor_center(&f0, "p1.bob").0 - 260.0;
    let p2_dx0 = actor_center(&f0, "p2.bob").0 - 620.0;
    assert!((p1_dx0 - 150.0 * 0.3_f64.sin()).abs() < 1.5, "p1 initial dx={p1_dx0:.2}");
    assert!((p2_dx0 - 150.0 * 1.1_f64.sin()).abs() < 1.5, "p2 initial dx={p2_dx0:.2}");

    let f1 = frame(&timeline, 0.6);
    let p1_dx1 = actor_center(&f1, "p1.bob").0 - 260.0;
    let p2_dx1 = actor_center(&f1, "p2.bob").0 - 620.0;
    assert!(
        (p1_dx1 - p2_dx1).abs() > 10.0,
        "expected distinct trajectories for p1 and p2 at t=0.6s: p1={p1_dx1:.2}, p2={p2_dx1:.2}"
    );

    // Loop-instantiated isolation: pend__0, pend__1, pend__2 with theta0 = 0.2, 0.6, 1.0.
    let expected_theta0 = [0.2_f64, 0.6_f64, 1.0_f64];
    let mut dx_at_mid = Vec::new();
    for (i, &theta0) in expected_theta0.iter().enumerate() {
        let pivot_x = 900.0 + (i as f64) * 120.0;
        let label = format!("pend__{i}.bob");
        let dx0 = actor_center(&f0, &label).0 - pivot_x;
        let expected_dx0 = 150.0 * theta0.sin();
        assert!(
            (dx0 - expected_dx0).abs() < 1.5,
            "{label} initial dx: expected {expected_dx0:.2}, got {dx0:.2}"
        );
        dx_at_mid.push(actor_center(&f1, &label).0 - pivot_x);
    }
    assert!(
        (dx_at_mid[0] - dx_at_mid[1]).abs() > 5.0 && (dx_at_mid[1] - dx_at_mid[2]).abs() > 5.0,
        "expected distinct loop-instantiated pendulum trajectories at t=0.6s, got {dx_at_mid:?}"
    );
}

#[test]
fn multi_evolve_blocks_with_branching_and_always_projection_evaluate_cleanly() {
    let source = r#"
config { canvas: (1280, 720), duration: 4 }

evolve [duration: 4s, dt: 1/240] {
  pub state theta1 = 2.1
  pub state theta2 = 2.5
  state omega1 = 0.0
  state omega2 = 0.0
  let delta = theta1 - theta2
  let denom = 3.0 - cos(2.0 * delta)
  let alpha1 = (-9.81 * 3.0 * sin(theta1) - 9.81 * sin(theta1 - 2.0 * theta2)) / denom
  let alpha2 = (2.0 * sin(delta) * (2.0 * omega1 * omega1 + 2.0 * 9.81 * cos(theta1))) / denom
  omega1 += alpha1 * dt
  omega2 += alpha2 * dt
  theta1 += omega1 * dt
  theta2 += omega2 * dt
}

evolve [duration: 4s, dt: 1/240] {
  pub state ball_y = 220.0
  pub state ball_vy = 0.0
  pub state flash = 0.0
  ball_vy += -980.0 * dt
  ball_y += ball_vy * dt
  flash = max(0.0, flash - 3.2 * dt)
  if ball_y <= 0.0 {
    ball_y = 0.0
    if ball_vy < -45.0 {
      ball_vy = -ball_vy * 0.82
      flash = 1.0
    } else {
      ball_vy = 0.0
    }
  }
}

#0s
  bob1: Circle(12), at: (340, 400), color: #38bdf8
  bob2: Circle(14), at: (340, 500), color: #f59e0b
  ball: Circle(20), at: (940, 340), color: #22c55e

always {
  let x1 = 340.0 + 100.0 * sin(theta1)
  let y1 = 360.0 + 100.0 * cos(theta1)
  bob1.at = (x1, y1)
  bob2.at = (x1 + 100.0 * sin(theta2), y1 + 100.0 * cos(theta2))
  ball.at = (940.0, 560.0 - ball_y)
  ball.opacity = 0.6 + 0.4 * flash
}
"#;
    let (timeline, diags) = build_with_diagnostics(source);
    assert!(
        diags.is_empty(),
        "multi-evolve scene should build without diagnostics: {diags:?}"
    );
    for t in [0.0_f64, 1.0, 2.0, 3.0, 4.0] {
        let scene = timeline.evaluate(t, DIMS);
        assert!(
            !scene.draws().is_empty(),
            "multi-evolve scene should emit draw commands at t={t}"
        );
    }
}

fn build_with_cache(
    source: &str,
    cache: std::sync::Arc<animatix::timeline::EvolveBakeCache>,
    quality: animatix::timeline::BuildQuality,
) -> Timeline {
    let (program, type_diags) = load_and_typecheck(source);
    assert!(type_diags.is_empty(), "unexpected type diagnostics: {type_diags:?}");
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        animatix::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded)
            .with_quality(quality)
            .with_evolve_bake_cache(cache),
    );
    assert!(
        report.diagnostics.is_empty(),
        "unexpected build diagnostics: {:?}",
        report.diagnostics
    );
    report.output
}

#[test]
fn evolve_bake_cache_hot_reload_hits_on_unrelated_edits_and_invalidates_on_deps() {
    let cache = std::sync::Arc::new(animatix::timeline::EvolveBakeCache::default());

    let src_v1 = r#"
config { duration: 4s }
let stiffness = 4.0
fn accel(pos: Num) -> Num {
  return -stiffness * pos
}

evolve [dt: 1/120, from: 0s, to: 4s, sample_rate: 60] {
  pub state x = 120.0
  state v = 0.0
  v += accel(x) * dt
  x += v * dt
}

#0s
title: Text, text: "v1", at: (640, 80), color: white
bob: Circle, radius: 14, at: (640, 360), color: blue

always {
  bob.at = (640 + x, 360)
}
"#;
    let tl1 = build_with_cache(src_v1, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(cache.misses(), 1);
    assert_eq!(cache.hits(), 0);

    // 1. Edit unrelated styling, text, and shift line numbers above `evolve`.
    let src_v2 = r#"
// Extra comment lines shifting spans
// Another comment line
config { duration: 4s }
let stiffness = 4.0
fn accel(pos: Num) -> Num {
  return -stiffness * pos
}

evolve [dt: 1/120, from: 0s, to: 4s, sample_rate: 60] {
  pub state x = 120.0
  state v = 0.0
  v += accel(x) * dt
  x += v * dt
}

#0s
title: Text, text: "v2 edited title", at: (640, 100), color: yellow
bob: Circle, radius: 22, at: (640, 360), color: red

always {
  bob.at = (640 + x, 360)
}
"#;
    let tl2 = build_with_cache(src_v2, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(cache.hits(), 1, "unrelated styling/line edits must hit EvolveBakeCache");
    assert_eq!(cache.misses(), 1);
    assert_eq!(
        actor_center(&frame(&tl1, 1.0), "bob").0.to_bits(),
        actor_center(&frame(&tl2, 1.0), "bob").0.to_bits(),
        "warm rebuild must produce bit-identical simulation position"
    );

    // 2. Edit captured outer `let stiffness` -> cache miss and updated trajectory.
    let src_v3 = src_v2.replace("let stiffness = 4.0", "let stiffness = 9.0");
    let tl3 = build_with_cache(&src_v3, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(cache.misses(), 2, "editing captured outer let must invalidate cache");
    assert!(
        (actor_center(&frame(&tl3, 1.0), "bob").0 - actor_center(&frame(&tl1, 1.0), "bob").0).abs()
            > 5.0,
        "re-baked simulation should reflect new stiffness"
    );

    // 3. Edit referenced pure `fn accel` body -> cache miss.
    let src_v4 = src_v3.replace("return -stiffness * pos", "return -stiffness * pos * 0.5");
    let _tl4 = build_with_cache(&src_v4, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(cache.misses(), 3, "editing referenced user fn body must invalidate cache");

    // 4. Edit `dt` modifier -> cache miss.
    let src_v5 = src_v4.replace("dt: 1/120", "dt: 1/240");
    let _tl5 = build_with_cache(&src_v5, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(cache.misses(), 4, "editing dt modifier must invalidate cache");

    // 5. Switch BuildQuality (Draft -> Production) -> cache miss.
    let _tl6 =
        build_with_cache(&src_v5, cache.clone(), animatix::timeline::BuildQuality::Production);
    assert_eq!(cache.misses(), 5, "changing BuildQuality must invalidate cache");
}

#[test]
fn evolve_bake_cache_merkle_chains_coupled_blocks() {
    let cache = std::sync::Arc::new(animatix::timeline::EvolveBakeCache::default());

    let src_v1 = r#"
config { duration: 3s }

evolve [dt: 1/120, from: 0s, to: 3s, sample_rate: 60] {
  pub state leader = 100.0
  state vl = 0.0
  vl += (-4.0 * leader) * dt
  leader += vl * dt
}

evolve [dt: 1/120, from: 0s, to: 3s, sample_rate: 60] {
  pub state follower = 0.0
  state vf = 0.0
  vf += (8.0 * (leader - follower) - 0.5 * vf) * dt
  follower += vf * dt
}

#0s
dot: Circle, radius: 10, at: (640, 360), color: blue
always { dot.at = (640 + follower, 360) }
"#;
    let tl1 = build_with_cache(src_v1, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(cache.misses(), 2);
    assert_eq!(cache.hits(), 0);

    // Edit only downstream actor color -> both blocks hit cache.
    let src_color = src_v1.replace("color: blue", "color: green");
    let _tl_hit =
        build_with_cache(&src_color, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(cache.hits(), 2);

    // Edit upstream leader block -> both upstream AND downstream coupled block miss.
    let src_upstream = src_color.replace("pub state leader = 100.0", "pub state leader = 180.0");
    let tl2 =
        build_with_cache(&src_upstream, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(
        cache.misses(),
        4,
        "editing upstream block must also invalidate downstream block"
    );
    assert!(
        (actor_center(&frame(&tl2, 1.5), "dot").0 - actor_center(&frame(&tl1, 1.5), "dot").0).abs()
            > 5.0
    );
}

#[test]
fn state_var_time_signal_evaluates_in_always_reactive_fn_and_plot_curve() {
    let source = r#"
config { duration: 4s }

evolve [dt: 0.005s, from: 0s, to: 4s, sample_rate: 120] {
  pub state theta1 = 1.0
  pub state pos = (0.0, 0.0)
  pub state passed = false
  state omega = 0.0
  omega += -4.0 * theta1 * dt
  theta1 += omega * dt
  pos = (theta1 * 50.0, omega * 20.0)
  passed = t >= 1.5
}

fn probe_pos(s) {
  return (640 + theta1(s) * 100.0, 360 + pos(s).y)
}

#0s
now_dot: Circle, radius: 8, at: (640, 360), color: blue
call_dot: Circle, radius: 8, at: (640, 360), color: green
lag_dot: Circle, radius: 8, at: (640, 360), color: yellow
dur_dot: Circle, radius: 8, at: (640, 360), color: red
flag_dot: Circle, radius: 8, at: (640, 360), color: white

dur_dot.at := (640 + theta1(1s) * 100.0, 360)

always {
  now_dot.at = (640 + theta1 * 100.0, 360 + pos.y)
  call_dot.at = probe_pos(t)
  lag_dot.at = (640 + theta1(max(0, t - 0.5)) * 100.0, 360)
  flag_dot.opacity = if passed(2.0) { 1.0 } else { 0.2 }
}
"#;
    let timeline = build_clean(source);

    // Bare `theta1` + `pos` must match `probe_pos(t)` (which calls `theta1(t)` and `pos(t)`).
    for t_s in [0.0, 0.75, 1.5, 2.345, 3.8] {
        let p = frame(&timeline, t_s);
        let now_c = actor_center(&p, "now_dot");
        let call_c = actor_center(&p, "call_dot");
        assert!(
            (now_c.0 - call_c.0).abs() < 1e-6 && (now_c.1 - call_c.1).abs() < 1e-6,
            "at t={t_s}: bare state ({now_c:?}) should match state_var(t) ({call_c:?})"
        );
    }

    // `lag_dot` at t=2.0 must match `now_dot` at t=1.5.
    let p_15 = frame(&timeline, 1.5);
    let p_20 = frame(&timeline, 2.0);
    assert!(
        (actor_center(&p_20, "lag_dot").0 - actor_center(&p_15, "now_dot").0).abs() < 1e-6,
        "theta1(t - 0.5) at t=2.0 should equal theta1 at t=1.5"
    );

    // `dur_dot` queries `theta1(1s)` (Duration argument) and stays equal to `now_dot` at t=1.0.
    let p_10 = frame(&timeline, 1.0);
    assert!(
        (actor_center(&p_20, "dur_dot").0 - actor_center(&p_10, "now_dot").0).abs() < 1e-6,
        "theta1(1s) should equal theta1 at t=1.0"
    );
}

fn curve_endpoints(program: &SceneProgram, actor: &str) -> Option<(kurbo::Point, kurbo::Point)> {
    let item = program.items.iter().find(|i| i.label == actor)?;
    let first_vp = item.commands.iter().find_map(|cmd| match cmd {
        animatix::primitives::RenderCommand::Paths { paths } => paths.first(),
        _ => None,
    })?;
    let elems = first_vp.path.elements();
    let start = elems.iter().find_map(|el| match *el {
        kurbo::PathEl::MoveTo(pt) => Some(pt),
        _ => None,
    })?;
    let end = elems.iter().rev().find_map(|el| match *el {
        kurbo::PathEl::LineTo(pt) | kurbo::PathEl::MoveTo(pt) => Some(pt),
        _ => None,
    })?;
    Some((start, end))
}

#[test]
fn parametric_plot_curve_dynamic_domain_and_sliding_window_align_with_bob_and_preserve_bake_cache()
{
    let cache = std::sync::Arc::new(animatix::timeline::EvolveBakeCache::default());

    let source = r#"
config { duration: 4s }

let l1 = 1.0
let l2 = 1.0

evolve [dt: 0.005s, from: 0s, to: 4s, sample_rate: 120] {
  pub state theta1 = 1.4
  pub state theta2 = 2.1
  state w1 = 0.0
  state w2 = 0.0
  // Non-uniform-speed coupled oscillator driving both angles.
  w1 += (-6.0 * sin(theta1) - 0.15 * w1) * dt
  w2 += (-9.0 * sin(theta2) + 2.0 * sin(theta1 - theta2) - 0.1 * w2) * dt
  theta1 += w1 * dt
  theta2 += w2 * dt
}

fn bob2_pos(s) {
  let x = l1 * sin(theta1(s)) + l2 * sin(theta2(s))
  let y = -l1 * cos(theta1(s)) - l2 * cos(theta2(s))
  return (x, y)
}

#0s
graph: Graph, at: (640, 360), size: (400, 400), x_domain: (-2.5, 2.5), y_domain: (-2.5, 2.5) {
  full_trail: PlotCurve, kind: parametric, func: (s) => bob2_pos(s), stroke: cyan, stroke_width: 2
  window_trail: PlotCurve, kind: parametric, func: (s) => bob2_pos(s), stroke: yellow, stroke_width: 2
}
bob: Circle, radius: 6, at: (640, 360), color: white

full_trail.domain := (0, t)
window_trail.domain := (max(0, t - 1.5), t)

always {
  let p = bob2_pos(t)
  // Map math coords in [-2.5, 2.5] to Graph screen coords centered at (640, 360) with full size (800, 800):
  // Graph `size: (400, 400)` has half-extents 400 -> full 800x800, so local coords span [-400, 400].
  bob.at = (640 + (p.x / 2.5) * 200.0, 360 - (p.y / 2.5) * 200.0)
}
"#;

    let tl1 = build_with_cache(source, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(cache.misses(), 1);
    assert_eq!(cache.hits(), 0);

    // At t=0, domain is (0, 0) -> no path segments emitted.
    let f0 = frame(&tl1, 0.0);
    assert!(
        curve_endpoints(&f0, "full_trail").is_none(),
        "zero-width domain (0, 0) should emit empty path"
    );
    assert!(
        curve_endpoints(&f0, "window_trail").is_none(),
        "zero-width sliding window (0, 0) should emit empty path"
    );

    // Helper: local-to-world screen point for `graph` centered at (640, 360).
    let to_world = |pt: kurbo::Point| (640.0 + pt.x, 360.0 + pt.y);

    let bob_at_0 = actor_center(&f0, "bob");

    for t_s in [0.75, 2.25, 3.5] {
        let f = frame(&tl1, t_s);
        let bob_now = actor_center(&f, "bob");

        let (full_start, full_end) = curve_endpoints(&f, "full_trail")
            .expect("full_trail should have path elements for t > 0");
        let full_start_w = to_world(full_start);
        let full_end_w = to_world(full_end);

        // Full trail starts at bob2_pos(0) and ends at bob2_pos(t).
        let start_err = (full_start_w.0 - bob_at_0.0).hypot(full_start_w.1 - bob_at_0.1);
        let end_err = (full_end_w.0 - bob_now.0).hypot(full_end_w.1 - bob_now.1);
        assert!(
            start_err < 1.5,
            "at t={t_s}: full_trail start {full_start_w:?} diverged from bob(0) {bob_at_0:?} by {start_err:.3}px"
        );
        assert!(
            end_err < 1.5,
            "at t={t_s}: full_trail tip {full_end_w:?} diverged from bob(t) {bob_now:?} by {end_err:.3}px"
        );

        let (win_start, win_end) = curve_endpoints(&f, "window_trail")
            .expect("window_trail should have path elements for t > 0");
        let win_start_w = to_world(win_start);
        let win_end_w = to_world(win_end);

        let tail_t = (t_s - 1.5).max(0.0);
        let bob_tail = actor_center(&frame(&tl1, tail_t), "bob");
        let win_start_err = (win_start_w.0 - bob_tail.0).hypot(win_start_w.1 - bob_tail.1);
        let win_end_err = (win_end_w.0 - bob_now.0).hypot(win_end_w.1 - bob_now.1);
        assert!(
            win_start_err < 1.5,
            "at t={t_s}: window_trail start {win_start_w:?} diverged from bob({tail_t}) {bob_tail:?} by {win_start_err:.3}px"
        );
        assert!(
            win_end_err < 1.5,
            "at t={t_s}: window_trail tip {win_end_w:?} diverged from bob(t) {bob_now:?} by {win_end_err:.3}px"
        );
    }

    // Editing only trail styling/window width must NOT invalidate EvolveBakeCache.
    let edited = source
        .replace("stroke: yellow", "stroke: orange")
        .replace("max(0, t - 1.5)", "max(0, t - 0.8)");
    let _tl2 = build_with_cache(&edited, cache.clone(), animatix::timeline::BuildQuality::Draft);
    assert_eq!(cache.hits(), 1, "editing PlotCurve domain/style must hit EvolveBakeCache");
    assert_eq!(cache.misses(), 1, "editing PlotCurve domain/style must not re-bake evolve");
}

#[test]
fn rk4_non_autonomous_forced_oscillator_achieves_fourth_order_accuracy() {
    // dy/dt = -y + cos(t), y(0) = 0
    // Exact solution: y(t) = 0.5 * (sin(t) + cos(t) - exp(-t))
    // Explicitly tests stage timestamps `t`, `t + dt/2`, `t + dt`!
    let make_src = |dt: f64| {
        format!(
            r#"
config {{ duration: 4s }}
evolve [dt: {dt}] {{
  pub state y = 0.0
  rk4 {{
    d(y) = -y + cos(t)
  }}
}}
#0s
probe: Circle, radius: 10, at: (0, 0)
always {{ probe.at = (y * 100.0, 0) }}
"#
        )
    };

    let exact_at_4 = 0.5 * (4.0_f64.sin() + 4.0_f64.cos() - (-4.0_f64).exp());

    let tl_coarse = build_clean(&make_src(0.1));
    let tl_fine = build_clean(&make_src(0.05));
    let y_coarse = actor_center(&frame(&tl_coarse, 4.0), "probe").0 / 100.0;
    let y_fine = actor_center(&frame(&tl_fine, 4.0), "probe").0 / 100.0;

    let err_coarse = (y_coarse - exact_at_4).abs();
    let err_fine = (y_fine - exact_at_4).abs();
    assert!(
        err_fine < 1e-6,
        "RK4 with dt=0.05 should be < 1e-6 accurate, got err={err_fine} (y_fine={y_fine}, exact={exact_at_4})"
    );
    let ratio = err_coarse / err_fine;
    assert!(
        ratio > 12.0,
        "expected ~16x fourth-order error reduction (coarse={err_coarse}, fine={err_fine}, ratio={ratio})"
    );
}

#[test]
fn verlet_coupled_binary_star_conserves_energy_over_long_horizon() {
    // 2-body circular binary orbit (8 scalar states = 2 Vec2 positions + 2 Vec2 velocities).
    let src = r#"
config { duration: 20s }
evolve [dt: 1/240] {
  pub state r1 = (-0.5, 0.0)
  pub state r2 = (0.5, 0.0)
  pub state v1 = (0.0, -0.5)
  pub state v2 = (0.0, 0.5)

  verlet (r1: v1, r2: v2) {
    let diff = r2 - r1
    let dist2 = diff.x * diff.x + diff.y * diff.y
    let inv_d3 = 1.0 / (dist2 * sqrt(dist2))
    d(v1) = diff * inv_d3
    d(v2) = diff * -inv_d3
  }
}
#0s
s1: Circle, radius: 4, at: (0, 0)
s2: Circle, radius: 4, at: (0, 0)
p1: Circle, radius: 4, at: (0, 0)
p2: Circle, radius: 4, at: (0, 0)
always {
  s1.at = (r1.x * 100.0, r1.y * 100.0)
  s2.at = (r2.x * 100.0, r2.y * 100.0)
  p1.at = (v1.x * 100.0, v1.y * 100.0)
  p2.at = (v2.x * 100.0, v2.y * 100.0)
}
"#;
    let tl = build_clean(src);
    let energy_at = |t: f64| {
        let prog = frame(&tl, t);
        let r1 = actor_center(&prog, "s1");
        let r2 = actor_center(&prog, "s2");
        let v1 = actor_center(&prog, "p1");
        let v2 = actor_center(&prog, "p2");
        let (r1x, r1y) = (r1.0 / 100.0, r1.1 / 100.0);
        let (r2x, r2y) = (r2.0 / 100.0, r2.1 / 100.0);
        let (v1x, v1y) = (v1.0 / 100.0, v1.1 / 100.0);
        let (v2x, v2y) = (v2.0 / 100.0, v2.1 / 100.0);
        let ke = 0.5 * (v1x * v1x + v1y * v1y + v2x * v2x + v2y * v2y);
        let dx = r2x - r1x;
        let dy = r2y - r1y;
        let pe = -1.0 / (dx * dx + dy * dy).sqrt();
        ke + pe
    };
    let e0 = energy_at(0.0);
    let e_end = energy_at(20.0);
    assert!(
        (e_end - e0).abs() < 1e-4,
        "symplectic Velocity Verlet should conserve binary-star energy over 4800 steps: e0={e0}, e_end={e_end}"
    );
}

#[test]
fn rk4_hybrid_with_discrete_collisions_and_piecewise_if() {
    let src = r#"
config { duration: 3s }
evolve [dt: 1/240] {
  pub state y = 1.0
  pub state vy = 0.0
  pub state bounces = 0.0

  rk4 {
    let drag = if vy < 0.0 { -0.1 * vy } else { -0.05 * vy }
    d(y) = vy
    d(vy) = -9.81 + drag
  }

  if y <= 0.0 {
    y = 0.0
    if vy < -0.5 {
      vy = -vy * 0.8
      bounces += 1.0
    } else {
      vy = 0.0
    }
  }
}
#0s
ball: Circle, radius: 5, at: (0, 0)
always { ball.at = (bounces * 100.0, y * 100.0) }
"#;
    let tl = build_clean(src);
    let (bx, by) = actor_center(&frame(&tl, 3.0), "ball");
    let b_end = bx / 100.0;
    let y_end = by / 100.0;
    assert!(b_end >= 3.0, "expected >= 3 bounces in 3s, got {b_end}");
    assert!(y_end >= -1e-4, "floor clamp should keep y >= 0, got {y_end}");
}

#[test]
fn evolve_inferred_duration_snapshots_before_waves_and_warns_when_empty() {
    // 1. Empty scene with omitted duration/to should emit warning instead of silent 0-step bake.
    let empty_src = r#"
evolve [dt: 1/60] {
  pub state x = 1.0
  rk4 { d(x) = 1.0 }
}
"#;
    let (_, diags) = build_with_diagnostics(empty_src);
    assert!(
        diags.iter().any(|d| {
            d.code == DiagnosticCode::EvolveInvalidModifier
                && d.message.contains("inferred scene end")
        }),
        "expected inferred-empty-duration warning, got {diags:?}"
    );

    // 2. Wave 1 explicit duration (4s) must NOT shift Wave 2's omitted inferred end when config duration is absent.
    let coupled_src = r#"
evolve [duration: 4s, dt: 1/60] {
  pub state a = 0.0
  rk4 { d(a) = 1.0 }
}
evolve [dt: 1/60] {
  pub state b = 0.0
  rk4 { d(b) = a }
}
"#;
    let (_, diags2) = build_with_diagnostics(coupled_src);
    assert!(
        diags2.iter().any(|d| d.message.contains("inferred scene end")),
        "Wave 2 omitting duration without scene duration should see snapshotted 0s and warn, got {diags2:?}"
    );
}

#[test]
fn updated_evolve_examples_build_cleanly_with_rk4_verlet_and_inferred_duration() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for rel in [
        "examples/showcase/double-pendulum.amx",
        "examples/reference/stateful-physics.amx",
        "examples/labs/micro-physics.amx",
    ] {
        let src = std::fs::read_to_string(root.join(rel))
            .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));
        let tl = build_clean(&src);
        let _f0 = frame(&tl, 0.0);
        let _fmid = frame(&tl, 2.5);
    }
}
