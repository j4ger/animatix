//! Track C integration tests: contextual `pose`, `on` event handlers,
//! dual-clock `τ`, `pointer.{x,y,down}`, Layer 6.5 blending, and
//! lightweight `invalidate_interaction_frame` preserving `hit_regions`.

use std::path::Path;

use animatix::timeline::interaction::blend_weighted_pose_values;
use animatix::timeline::scene_program::SceneProgram;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline, Value};
use animatix_syntax::module::{ModuleGraph, SourceAccess};

const DIMS: SceneDimensions = SceneDimensions {
    width: 1280,
    height: 720,
};

fn build_clean(source: &str) -> Timeline {
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    let entry = Path::new("virtual:///track_c_tests.amx");
    graph.upsert_source(entry.to_path_buf(), source.to_string());
    let mut program = graph.load_program(entry).expect("fixture should parse and load");
    let type_diags = program.typecheck();
    assert!(type_diags.is_empty(), "unexpected type diagnostics: {type_diags:?}");
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        animatix::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        report.diagnostics.is_empty(),
        "unexpected build diagnostics: {:?}",
        report.diagnostics
    );
    report.output
}

fn eval_with_hits(timeline: &Timeline, time_s: f64) -> SceneProgram {
    let mut backend = None;
    let opts = DebugRenderOptions {
        compute_hit_regions: true,
        ..DebugRenderOptions::default()
    };
    timeline.evaluate_program_with_debug(time_s, DIMS, opts, &mut backend)
}

fn actor_opacity(program: &SceneProgram, label: &str) -> f64 {
    program
        .items
        .iter()
        .find(|item| item.label == label)
        .map(|item| item.opacity as f64)
        .unwrap_or_else(|| {
            panic!(
                "expected item `{label}`; present: {:?}",
                program.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>()
            )
        })
}

fn actor_center(program: &SceneProgram, label: &str) -> (f64, f64) {
    let rect = program.precise_bounds.get(label).unwrap_or_else(|| {
        panic!(
            "expected bounds for `{label}`; present: {:?}",
            program.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>()
        )
    });
    ((rect.x0 + rect.x1) * 0.5, (rect.y0 + rect.y1) * 0.5)
}

#[test]
fn contextual_pose_on_events_dual_clock_tau_and_pointer_deps() {
    let source = r#"
card: Rect, width: 200, height: 120, at: (640, 360), fill: blue, opacity: 1.0

pose mode = idle {
    idle {
        card.opacity = 0.4
    }
    active {
        card.opacity = 1.0
    }
}

on click(card) {
    if mode == idle {
        mode = active [200ms]
    } else {
        mode = idle [200ms]
    }
}

always {
    card.scale = 1.0 + pointer.x * 0.0
}
"#;
    let timeline = build_clean(source);
    assert!(timeline.has_on_events());

    let deps = timeline.frame_deps();
    assert!(deps.has_pose());
    assert!(deps.reads_pointer());
    assert!(deps.is_idle_when_paused());

    let p0 = eval_with_hits(&timeline, 0.0);
    let (cx, cy) = actor_center(&p0, "card");
    assert!((actor_opacity(&p0, "card") - 0.4).abs() < 1e-3);

    // Clicking card triggers transition to active on τ clock while t stays at 0.
    let changed = timeline.dispatch_pointer_event("click", cx, cy, true);
    assert!(changed, "click on card should trigger pose transition");
    assert!(timeline.has_active_pose_transitions());
    assert!(!timeline.frame_deps().is_idle_when_paused());

    // Mid-transition at τ = 100ms (halfway through 200ms).
    assert!(timeline.advance_tau(100.0));
    let p_mid = eval_with_hits(&timeline, 0.0);
    let op_mid = actor_opacity(&p_mid, "card");
    assert!(
        (op_mid - 0.7).abs() < 0.05,
        "expected blended opacity near 0.7 at τ=100ms, got {op_mid}"
    );

    // Complete transition at τ = 200ms.
    assert!(timeline.advance_tau(100.0));
    assert!(!timeline.has_active_pose_transitions());
    assert!(timeline.frame_deps().is_idle_when_paused());
    let p_end = eval_with_hits(&timeline, 0.0);
    assert!((actor_opacity(&p_end, "card") - 1.0).abs() < 1e-3);
}

#[test]
fn pose_without_always_block_still_evaluates_layer_6_5_and_blends_continuously() {
    let source = r#"
card: Rect, width: 240, height: 140, at: (640, 360), fill: green, opacity: 1.0

pose state = a {
    a {
        card.opacity = 0.2
    }
    b {
        card.opacity = 0.6
    }
    c {
        card.opacity = 1.0
    }
}

on pointer_enter(card) {
    state = b [200ms]
}

on click(card) {
    state = c [200ms]
}
"#;
    let timeline = build_clean(source);
    assert!(timeline.frame_deps().has_pose());
    assert!(!timeline.frame_deps().reads_pointer());

    // Layer 6.5 must apply even with zero `always` blocks.
    let p0 = eval_with_hits(&timeline, 0.0);
    assert!(
        (actor_opacity(&p0, "card") - 0.2).abs() < 1e-3,
        "expected initial pose variant `a` opacity 0.2 without any `always` block"
    );
    let (cx, cy) = actor_center(&p0, "card");

    // Rapid same-frame pointer_move + click: invalidation from pointer_move must
    // preserve last-painted hit_regions so click still hits `card`.
    let entered = timeline.dispatch_pointer_event("pointermove", cx, cy, false);
    assert!(entered, "pointermove entering card should trigger pointer_enter");
    assert!(timeline.advance_tau(100.0)); // halfway A(0.2) -> B(0.6) => 0.4

    let p_ab = eval_with_hits(&timeline, 0.0);
    let op_ab = actor_opacity(&p_ab, "card");
    assert!(
        (op_ab - 0.4).abs() < 0.05,
        "expected midpoint A->B opacity near 0.4, got {op_ab}"
    );

    // Mid-transition retarget to C(1.0): must start continuously from current
    // normalized weights (0.5 A, 0.5 B => 0.4) with zero snap.
    let clicked = timeline.dispatch_pointer_event("click", cx, cy, true);
    assert!(clicked, "same-frame click should still hit card and retarget to c");
    let weights_start = timeline.interaction().current_variant_weights("state", "a");
    let start_samples: Vec<(Value, f64)> = weights_start
        .iter()
        .map(|(v, w)| {
            let val = match v.as_str() {
                "a" => 0.2,
                "b" => 0.6,
                "c" => 1.0,
                _ => 0.0,
            };
            (Value::Num(val), *w)
        })
        .collect();
    let refs: Vec<(&Value, f64)> = start_samples.iter().map(|(v, w)| (v, *w)).collect();
    match blend_weighted_pose_values(&refs) {
        Value::Num(n) => {
            assert!((n - 0.4).abs() < 1e-6, "retarget A->B->C must be continuous from 0.4, got {n}")
        },
        other => panic!("expected Value::Num, got {other:?}"),
    }

    // Complete retarget transition.
    assert!(timeline.advance_tau(200.0));
    let p_c = eval_with_hits(&timeline, 0.0);
    assert!((actor_opacity(&p_c, "card") - 1.0).abs() < 1e-3);
}
