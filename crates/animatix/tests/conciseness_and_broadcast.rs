//! Integration coverage for `with_alpha`, actor-list auto-lifting, compound
//! assignments, `yoyo`/`hold` round-trips, array broadcasts, and `always` reveals.

use std::path::Path;

use animatix::composition::BuildTarget;
use animatix::timeline::modifier_runtime::ir::{
    ModifierIrProgram, ModifierIrStmt, ModifierOverrides, compile_expr, execute_modifier_ir,
};
use animatix::timeline::property_registry::{Applicable, ReadSource};
use animatix::timeline::{
    ActorField, BuildOptions, Environment, PropertyFlags, PropertySchema, PropertyValue,
    SceneDimensions, Timeline, TrackAccessor, Value, ValueType, evaluate_expr,
    load_standard_library, lookup_property,
};
use animatix_syntax::ast::{CallArgument, Expr};
use animatix_syntax::diagnostics::{BuildReport, DiagnosticCode};
use animatix_syntax::module::ModuleGraph;

fn standard_env() -> Environment {
    let mut env = Environment::new();
    load_standard_library(&mut env);
    env
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::call(name.to_string(), args)
}

fn num(value: f64) -> Expr {
    Expr::Num(value)
}

fn rgba(r: f64, g: f64, b: f64, a: f64) -> Expr {
    call("rgba", vec![num(r), num(g), num(b), num(a)])
}

fn assert_color(actual: Value, expected: [f64; 4]) {
    let Value::Color(channels) = actual else {
        panic!("expected a color, got {actual:?}");
    };
    for (index, (actual, expected)) in channels.iter().zip(expected).enumerate() {
        assert!(
            (actual - expected).abs() < 1e-6,
            "channel {index}: expected {expected}, got {actual}"
        );
    }
}

/// Build one single-scene fixture through the same module boundary the CLI
/// uses, so user functions get their definition module context.
fn build_report(source: &str) -> BuildReport<BuildTarget> {
    let mut graph = ModuleGraph::new();
    let program = graph
        .load_program_with_source(
            Path::new("virtual:///conciseness_and_broadcast.amx"),
            Some(source),
        )
        .expect("fixture parses");
    let expanded = program.expand_components().expect("component expansion");
    BuildTarget::build_with_options(
        &expanded.statements,
        &program.namespaces,
        None,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    )
}

/// Build a fixture that must have no build errors.
fn build_scene(source: &str) -> Timeline {
    let report = build_report(source);
    assert!(
        report.diagnostics.iter().all(|diagnostic| !diagnostic.is_error()),
        "unexpected build errors: {:?}",
        report.diagnostics
    );
    let BuildTarget::SingleScene(timeline) = report.output else {
        panic!("fixture must lower to a single scene");
    };
    timeline
}

fn opacity_at(timeline: &Timeline, label: &str, ms: u64) -> f64 {
    let id = timeline.world().get_id(label).unwrap_or_else(|| panic!("no actor '{label}'"));
    timeline.world().style(id).opacity.get(ms, 1.0) as f64
}

fn assert_opacity(timeline: &Timeline, label: &str, ms: u64, expected: f64) {
    let actual = opacity_at(timeline, label, ms);
    assert!(
        (actual - expected).abs() < 1e-3,
        "expected {label}.opacity at {ms}ms to be {expected}, got {actual}"
    );
}

/// Execute this scene's lowered `always` programs at one time and return the
/// frame overrides they wrote.
fn modifier_overrides(timeline: &Timeline, ms: u64) -> ModifierOverrides {
    let dimensions = SceneDimensions::default();
    let mut overrides = ModifierOverrides::default();
    let mut env = timeline.build_frame_env(ms, dimensions, &overrides);
    for program in &timeline.modifier_programs {
        timeline
            .apply_modifier_program(program, ms, dimensions, &mut env, &mut overrides)
            .expect("always program executes");
    }
    overrides
}

#[test]
fn with_alpha_preserves_rgb_and_replaces_alpha() {
    let env = standard_env();
    let expr = call("with_alpha", vec![rgba(0.2, 0.4, 0.6, 0.9), num(0.25)]);

    assert_color(evaluate_expr(&expr, &env).expect("with_alpha evaluates"), [0.2, 0.4, 0.6, 0.25]);
}

#[test]
fn with_alpha_clamps_alpha_to_the_valid_range() {
    let env = standard_env();

    for (input, expected) in [(-0.5, 0.0), (1.5, 1.0)] {
        let expr = call("with_alpha", vec![rgba(0.1, 0.2, 0.3, 0.9), num(input)]);
        assert_color(
            evaluate_expr(&expr, &env).expect("with_alpha evaluates"),
            [0.1, 0.2, 0.3, expected],
        );
    }
}

#[test]
fn with_alpha_accepts_named_arguments() {
    let env = standard_env();
    let expr = Expr::Call(
        Box::new(Expr::Ident("with_alpha".to_string())),
        vec![
            CallArgument::named("color", rgba(0.2, 0.4, 0.6, 0.9)),
            CallArgument::named("alpha", num(0.5)),
        ],
    );

    assert_color(
        evaluate_expr(&expr, &env).expect("named with_alpha evaluates"),
        [0.2, 0.4, 0.6, 0.5],
    );
}

#[test]
fn with_alpha_accepts_named_arguments_out_of_order() {
    let env = standard_env();
    let expr = Expr::Call(
        Box::new(Expr::Ident("with_alpha".to_string())),
        vec![
            CallArgument::named("alpha", num(0.75)),
            CallArgument::named("color", rgba(0.2, 0.4, 0.6, 0.9)),
        ],
    );

    assert_color(
        evaluate_expr(&expr, &env).expect("reordered named with_alpha evaluates"),
        [0.2, 0.4, 0.6, 0.75],
    );
}

#[test]
fn with_alpha_runs_in_an_always_frame_context() {
    let timeline = Timeline::new();
    let mut overrides = ModifierOverrides::default();
    let mut env = timeline.build_frame_env(1000, SceneDimensions::default(), &overrides);
    // A real build freezes the standard library into `env_base` during
    // finalize; this direct frame-environment setup installs it explicitly.
    load_standard_library(&mut env);

    let compiled = compile_expr(&call("with_alpha", vec![rgba(0.2, 0.4, 0.6, 0.9), num(0.4)]))
        .expect("with_alpha compiles for the modifier IR");
    let program = ModifierIrProgram::new(vec![ModifierIrStmt::Let {
        name: "__with_alpha_result".to_string(),
        value: compiled,
    }]);

    execute_modifier_ir(&program, &mut env, &mut overrides)
        .expect("with_alpha executes in a frame-phase always block");

    assert_color(
        env.get("__with_alpha_result").expect("IR result should be stored"),
        [0.2, 0.4, 0.6, 0.4],
    );
}

// ---------------------------------------------------------------------------
// M2: actor-list auto-lifting for entrances and user timeline functions.
// ---------------------------------------------------------------------------

#[test]
fn m2_fade_in_accepts_a_positional_actor_list() {
    let timeline = build_scene(
        r#"
#0s
  a: Rect((40, 40)), at: (100, 100)
  b: Rect((40, 40)), at: (200, 100)
  fade_in({a, b}) [0.5s, linear]
"#,
    );
    assert_opacity(&timeline, "a", 250, 0.5);
    assert_opacity(&timeline, "b", 250, 0.5);
    assert_opacity(&timeline, "a", 500, 1.0);
    assert_opacity(&timeline, "b", 500, 1.0);
}

#[test]
fn m2_fade_in_keeps_named_targets_backwards_compatible() {
    let timeline = build_scene(
        r#"
#0s
  a: Rect((40, 40)), at: (100, 100)
  b: Rect((40, 40)), at: (200, 100)
  fade_in(targets: {a, b}) [0.5s, linear]
"#,
    );
    assert_opacity(&timeline, "a", 250, 0.5);
    assert_opacity(&timeline, "b", 250, 0.5);
    assert_opacity(&timeline, "a", 500, 1.0);
    assert_opacity(&timeline, "b", 500, 1.0);
}

#[test]
fn m2_method_fade_in_still_animates_one_actor() {
    let timeline = build_scene(
        r#"
#0s
  a: Rect((40, 40)), at: (100, 100)
  b: Rect((40, 40)), at: (200, 100)
  a.fade_in() [0.5s, linear]
  b.fade_in() [0.5s, linear]
"#,
    );
    assert_opacity(&timeline, "a", 250, 0.5);
    assert_opacity(&timeline, "b", 250, 0.5);
    assert_opacity(&timeline, "a", 500, 1.0);
    assert_opacity(&timeline, "b", 500, 1.0);
}

const SOFT_ENTRANCE: &str = r#"
fn soft_entrance(target: Actor, delay: Duration = 0ms) {
  return #{ fade_in(target) [200ms, delay: delay, out] }
}
"#;

#[test]
fn m2_user_timeline_function_auto_lifts_over_actors_and_advances_cursor() {
    let timeline = build_scene(&format!(
        r#"{SOFT_ENTRANCE}
#0s
  note: Rect((40, 20)), at: (100, 100)
  point_a: Rect((20, 20)), at: (200, 100)
  probe: Rect((10, 10)), at: (300, 100), opacity: 1
  soft_entrance({{note, point_a}}) [delay: 60ms]
#>
  probe.opacity = 0 [0.5s, linear]
"#
    ));

    // One body evaluation per actor, both starting at the shared cursor with
    // the 60ms call delay and the 200ms authored fade.
    assert_opacity(&timeline, "note", 60, 0.0);
    assert_opacity(&timeline, "point_a", 60, 0.0);
    assert!(opacity_at(&timeline, "note", 160) > 0.5, "`out` easing lifts the midpoint");
    assert_opacity(&timeline, "note", 260, 1.0);
    assert_opacity(&timeline, "point_a", 260, 1.0);

    // `#>` advances by the lifted plan's extent (200ms + 60ms), not by one child only.
    assert_opacity(&timeline, "probe", 260, 1.0);
    assert_opacity(&timeline, "probe", 385, 0.75);
    assert_opacity(&timeline, "probe", 510, 0.5);
}

#[test]
fn m2_user_timeline_function_still_accepts_a_single_actor() {
    let timeline = build_scene(&format!(
        r#"{SOFT_ENTRANCE}
#0s
  note: Rect((40, 20)), at: (100, 100)
  soft_entrance(note) [delay: 60ms]
"#
    ));
    assert_opacity(&timeline, "note", 60, 0.0);
    assert_opacity(&timeline, "note", 260, 1.0);
}

#[test]
fn m2_user_timeline_function_auto_lift_over_an_empty_list_is_a_no_op() {
    let timeline = build_scene(&format!(
        r#"{SOFT_ENTRANCE}
#0s
  probe: Rect((10, 10)), at: (300, 100), opacity: 1
  soft_entrance({{}}) [delay: 60ms]
#>
  probe.opacity = 0 [0.5s, linear]
"#
    ));
    // An empty lift contributes no extent, so `#>` stays at the cursor.
    assert_opacity(&timeline, "probe", 0, 1.0);
    assert_opacity(&timeline, "probe", 250, 0.5);
}

#[test]
fn m2_explicit_actor_list_parameter_does_not_auto_lift() {
    let timeline = build_scene(
        r#"
fn group_entrance(targets: List<Actor>) {
  return #{ fade_in(targets: targets) [0.4s, linear] }
}
#0s
  a: Rect((40, 40)), at: (100, 100)
  b: Rect((40, 40)), at: (200, 100)
  group_entrance({a, b})
"#,
    );
    // An erroneous lift would bind one ActorRef to `List<Actor>` and fail the
    // build; reaching a clean build with both fades proves the list passed through.
    assert_opacity(&timeline, "a", 200, 0.5);
    assert_opacity(&timeline, "b", 200, 0.5);
    assert_opacity(&timeline, "a", 400, 1.0);
    assert_opacity(&timeline, "b", 400, 1.0);
}

#[test]
fn m2_pre_keyframe_actor_revealed_by_always_opacity_write() {
    let report = build_report(
        r#"
note: Rect((40, 20)), at: (100, 100)
#0s
  always {
    let current = note.opacity
    note.opacity = current + 1
  }
"#,
    );
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::NeverRevealed),
        "an `always` opacity write must count as a reveal, got: {:?}",
        report.diagnostics
    );
    assert!(
        report.diagnostics.iter().all(|diagnostic| !diagnostic.is_error()),
        "unexpected build errors: {:?}",
        report.diagnostics
    );

    let BuildTarget::SingleScene(timeline) = report.output else {
        panic!("fixture must lower to a single scene");
    };
    let overrides = modifier_overrides(&timeline, 500);
    assert_eq!(
        overrides.get("note").and_then(|properties| properties.get("opacity")),
        Some(&Value::Num(1.0)),
        "the always block reads the seeded opacity and writes 1.0"
    );

    // Control: without an `always` opacity write the same declaration still
    // warns, so the fix does not suppress genuine never-revealed actors.
    let control = build_report(
        r#"
note: Rect((40, 20)), at: (100, 100)
#0s
  always { note.at = (150, 100) }
"#,
    );
    assert!(
        control
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::NeverRevealed),
        "an unrelated always write must not count as a reveal, got: {:?}",
        control.diagnostics
    );
}

// ---------------------------------------------------------------------------
// M1: animatable variable tracks, compound assignments, and `#>` advancement.
// ---------------------------------------------------------------------------

fn assert_close(actual: f64, expected: f64, label: &str) {
    assert!((actual - expected).abs() < 1e-4, "{label}: expected {expected}, got {actual}");
}

fn phase_at(timeline: &Timeline, ms: u64) -> f64 {
    let overrides = ModifierOverrides::default();
    let env = timeline.build_frame_env(ms, SceneDimensions::default(), &overrides);
    match env.get("phase") {
        Some(Value::Num(value)) => value,
        other => panic!("phase at {ms}ms: expected a number, got {other:?}"),
    }
}

fn override_number(overrides: &ModifierOverrides, label: &str, property: &str) -> f64 {
    match overrides.get(label).and_then(|properties| properties.get(property)) {
        Some(Value::Num(value)) => *value,
        other => panic!("override {label}.{property}: expected a number, got {other:?}"),
    }
}

/// A schema whose `name` addresses a `Space3D.view` sub-field. The spatial read
/// path resolves the value before any track field is consulted.
fn space_view_schema(name: &'static str) -> PropertySchema {
    PropertySchema {
        name,
        value_type: ValueType::F32,
        flags: PropertyFlags::empty(),
        field: ActorField::Opacity,
        applicable: Applicable::Everything,
        default_value: animatix::timeline::property_registry::DefaultValue::F32(0.0),
        read_source: ReadSource::None_,
    }
}

fn azimuth_at(timeline: &Timeline, label: &str, ms: u64) -> f64 {
    let id = timeline.world().get_id(label).unwrap_or_else(|| panic!("no actor '{label}'"));
    match timeline.world().read_property_value_or_default(
        id,
        &space_view_schema("view.azimuth_deg"),
        ms,
    ) {
        PropertyValue::F32(value) => f64::from(value),
        other => panic!("{label}.view.azimuth_deg at {ms}ms: expected F32, got {other:?}"),
    }
}

#[test]
fn m1_variable_track_compound_tween_interpolates_and_advances_cursor() {
    let timeline = build_scene(
        r#"
let phase = 0
#0s
  bar: Rect((20, 20)), at: (100, 100), opacity: 1
  probe: Rect((10, 10)), at: (200, 100), opacity: 1
  always { bar.opacity = phase / (2 * pi) }
#0.5s
  phase += pi [6s, in_out]
#>0s
  phase += pi [4s, linear]
#>
  probe.opacity = 0 [1s, linear]
"#,
    );

    assert_close(phase_at(&timeline, 3_500), std::f64::consts::FRAC_PI_2, "phase at 3.5s");
    assert_close(phase_at(&timeline, 6_500), std::f64::consts::PI, "phase at 6.5s");
    assert_close(phase_at(&timeline, 8_500), 1.5 * std::f64::consts::PI, "phase at 8.5s");
    assert_close(phase_at(&timeline, 10_500), 2.0 * std::f64::consts::PI, "phase at 10.5s");

    // The `always` block reads the interpolated variable from the frame env.
    for (ms, expected) in [(3_500, 0.25), (6_500, 0.5), (8_500, 0.75), (10_500, 1.0)] {
        let overrides = modifier_overrides(&timeline, ms);
        assert_close(
            override_number(&overrides, "bar", "opacity"),
            expected,
            &format!("bar.opacity at {ms}ms"),
        );
    }

    // The second compound assignment advanced `#>` to the first tween's end
    // (6.5s), and the final `#>` to the second's end (10.5s).
    let probe = timeline.world().get_id("probe").expect("probe actor");
    let probe_keyframes = timeline.world().list_keyframes(probe, "opacity");
    assert!(
        probe_keyframes.contains(&10_500) && probe_keyframes.contains(&11_500),
        "`#>` must resume at phase's 10.5s endpoint, got {probe_keyframes:?}"
    );
    assert_close(opacity_at(&timeline, "probe", 10_500), 1.0, "probe.opacity start");
    assert_close(opacity_at(&timeline, "probe", 11_000), 0.5, "probe.opacity midpoint");
    assert_close(opacity_at(&timeline, "probe", 11_500), 0.0, "probe.opacity end");
}

#[test]
fn m1_actor_position_scale_and_space3d_view_compound_assignments() {
    let timeline = build_scene(
        r#"
#0s
  dot: Rect((20, 20)), at: (100, 100)
  card: Rect((20, 20)), at: (200, 100), scale: 1
  coil: Space3D, at: (300, 200), view: ortho(0, 0)
  dot.at += (80, 0) [0.6s, linear]
  card.scale *= 1.15 [0.3s, linear]
  coil.view.azimuth_deg += 90 [1.2s, linear]
"#,
    );

    let dot = timeline.world().get_id("dot").expect("dot actor");
    let position = timeline.world().geometry(dot).position.as_ref().expect("dot position");
    assert_eq!(position.evaluate(0), [100.0, 100.0]);
    assert_eq!(position.evaluate(300), [140.0, 100.0]);
    assert_eq!(position.evaluate(600), [180.0, 100.0]);

    let card = timeline.world().get_id("card").expect("card actor");
    let scale_schema = lookup_property("scale").expect("scale schema");
    for (ms, expected) in [(0, 1.0), (150, 1.075), (300, 1.15)] {
        let value = timeline.world().read_property_value_or_default(card, scale_schema, ms);
        match value {
            PropertyValue::F32(actual) => {
                assert_close(f64::from(actual), expected, &format!("card.scale at {ms}ms"))
            },
            other => panic!("card.scale at {ms}ms: expected F32, got {other:?}"),
        }
    }

    assert_close(azimuth_at(&timeline, "coil", 0), 0.0, "coil azimuth start");
    assert_close(azimuth_at(&timeline, "coil", 600), 45.0, "coil azimuth midpoint");
    assert_close(azimuth_at(&timeline, "coil", 1_200), 90.0, "coil azimuth end");
}

#[test]
fn m1_always_compound_assignment_and_color_compound_are_rejected() {
    let always = build_report(
        r#"
let phase = 0
#0s
  box: Rect((10, 10)), at: (0, 0)
  always { phase += 1 }
"#,
    );
    assert!(
        always
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::InvalidCompoundAssignment),
        "always compound assignment must be rejected, got: {:?}",
        always.diagnostics
    );

    let color = build_report(
        r#"
#0s
  box: Rect((10, 10)), at: (0, 0), color: #FFFFFF
  box.color += #112233 [0.5s]
"#,
    );
    assert!(
        color
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::InvalidCompoundAssignment),
        "color compound assignment must be rejected, got: {:?}",
        color.diagnostics
    );
}

// ---------------------------------------------------------------------------
// M3: `yoyo` round trips and `hold:` peak plateaus.
// ---------------------------------------------------------------------------

fn scale_at(timeline: &Timeline, label: &str, ms: u64) -> f64 {
    let id = timeline.world().get_id(label).unwrap_or_else(|| panic!("no actor '{label}'"));
    let schema = lookup_property("scale").expect("scale schema");
    match timeline.world().read_property_value_or_default(id, schema, ms) {
        PropertyValue::F32(value) => f64::from(value),
        other => panic!("{label}.scale at {ms}ms: expected F32, got {other:?}"),
    }
}

#[test]
fn m3_yoyo_without_hold_samples_peak_mirror_easing_and_cursor() {
    let timeline = build_scene(
        r#"
#0s
  box: Rect((20, 20)), at: (100, 100), scale: 1
  probe: Rect((10, 10)), at: (200, 100), opacity: 1
  box.scale = 1.12 [0.4s, out, yoyo]
#>
  probe.opacity = 0 [1s, linear]
"#,
    );

    // Out leg (0-200ms) and return leg (200-400ms) mirror each other exactly.
    assert_close(scale_at(&timeline, "box", 0), 1.0, "box.scale start");
    assert_close(scale_at(&timeline, "box", 100), scale_at(&timeline, "box", 300), "mirror");
    assert_close(scale_at(&timeline, "box", 200), 1.12, "box.scale peak");
    assert_close(scale_at(&timeline, "box", 400), 1.0, "box.scale end");

    // `dur` is the full round trip: `#>` resumes at 400ms, not 800ms.
    let probe = timeline.world().get_id("probe").expect("probe actor");
    let probe_keyframes = timeline.world().list_keyframes(probe, "opacity");
    assert!(
        probe_keyframes.contains(&400) && !probe_keyframes.contains(&800),
        "`#>` must resume at the yoyo's 400ms endpoint, got {probe_keyframes:?}"
    );
    assert_close(opacity_at(&timeline, "probe", 400), 1.0, "probe.opacity start");
    assert_close(opacity_at(&timeline, "probe", 1_400), 0.0, "probe.opacity end");
}

#[test]
fn m3_yoyo_with_hold_preserves_peak_plateau_and_total_duration() {
    let timeline = build_scene(
        r#"
#0s
  box: Rect((20, 20)), at: (100, 100), scale: 1
  probe: Rect((10, 10)), at: (200, 100), opacity: 1
  box.scale = 1.12 [0.5s, out, hold: 0.1s, yoyo]
#>
  probe.opacity = 0 [1s, linear]
"#,
    );

    for ms in [200, 250, 300] {
        assert_close(scale_at(&timeline, "box", ms), 1.12, &format!("plateau at {ms}ms"));
    }
    assert_close(scale_at(&timeline, "box", 500), 1.0, "box.scale end");

    let probe = timeline.world().get_id("probe").expect("probe actor");
    let probe_keyframes = timeline.world().list_keyframes(probe, "opacity");
    assert!(
        probe_keyframes.contains(&500) && !probe_keyframes.contains(&1_000),
        "`#>` must resume at the full 500ms round trip, got {probe_keyframes:?}"
    );
}

#[test]
fn m3_yoyo_rejects_invalid_hold_and_non_interpolatable_targets() {
    let hold_too_long = build_report(
        r#"
#0s
  box: Rect((20, 20)), at: (100, 100), scale: 1
  box.scale = 1.12 [0.4s, yoyo, hold: 0.5s]
"#,
    );
    assert!(
        hold_too_long.diagnostics.iter().any(|diagnostic| diagnostic.is_error()),
        "hold >= dur must be rejected, got: {:?}",
        hold_too_long.diagnostics
    );

    let text_yoyo = build_report(
        r#"
#0s
  label: Text("hi"), at: (100, 100)
  label.text = "bye" [0.4s, yoyo]
"#,
    );
    assert!(
        text_yoyo.diagnostics.iter().any(|diagnostic| diagnostic.is_error()),
        "yoyo over a string property must be rejected, got: {:?}",
        text_yoyo.diagnostics
    );

    let action_yoyo = build_report(
        r#"
#0s
  a: Rect((40, 40)), at: (100, 100)
  fade_in(a) [0.4s, yoyo]
"#,
    );
    assert!(
        action_yoyo.diagnostics.iter().any(|diagnostic| diagnostic.is_error()),
        "yoyo on an action must be rejected, got: {:?}",
        action_yoyo.diagnostics
    );
}

#[test]
fn m3_yoyo_works_on_variable_track() {
    let timeline = build_scene(
        r#"
let phase = 0
#0s
  bar: Rect((20, 20)), at: (100, 100), opacity: 1
  phase = pi [0.4s, out, yoyo]
"#,
    );

    assert_close(phase_at(&timeline, 0), 0.0, "phase start");
    assert_close(phase_at(&timeline, 200), std::f64::consts::PI, "phase peak");
    assert_close(phase_at(&timeline, 400), 0.0, "phase returns to base");
}

#[test]
fn m3_block_yoyo_inherits_onto_assignments_only() {
    let timeline = build_scene(
        r#"
#0s [0.4s, out, yoyo]
  box: Rect((20, 20)), at: (100, 100), scale: 1
  probe: Rect((10, 10)), at: (200, 100), opacity: 0
  box.scale = 1.12
  fade_in(probe)
"#,
    );

    // The assignment inherits the header's yoyo and duration.
    assert_close(scale_at(&timeline, "box", 200), 1.12, "inherited peak");
    assert_close(scale_at(&timeline, "box", 400), 1.0, "inherited return");

    // The action inherits the duration but never the yoyo: it stays revealed.
    assert_opacity(&timeline, "probe", 400, 1.0);
    assert_opacity(&timeline, "probe", 600, 1.0);
}

// ---------------------------------------------------------------------------
// M3: array actor broadcast (`arr[*]`, `arr[start..=end]`).
// ---------------------------------------------------------------------------

#[test]
fn m3_array_wildcard_broadcast_animates_all_declared_elements() {
    let timeline = build_scene(
        r#"
#0s
  for i in {0, 1, 2, 3} {
    sorted[i]: Rect((10, 10)), at: (i * 40, 100), opacity: 0
  }
  sorted[*].opacity = 1 [0.4s, linear]
"#,
    );

    for index in 0..4 {
        let label = format!("sorted__{index}");
        assert_opacity(&timeline, &label, 0, 0.0);
        assert_close(opacity_at(&timeline, &label, 200), 0.5, &format!("{label} midpoint"));
        assert_opacity(&timeline, &label, 400, 1.0);
    }
}

#[test]
fn m3_array_broadcast_reaches_nested_container_elements() {
    let timeline = build_scene(
        r#"
#0s
  row: Row, at: (0, 100), gap: 8 {
    for i in {0, 1, 2} {
      dot[i]: Ellipse, size: (10, 10), opacity: 0
    }
  }
  row.dot[*].opacity = 1 [0.3s, linear]
"#,
    );

    for index in 0..3 {
        let label = format!("dot__{index}");
        assert_opacity(&timeline, &label, 0, 0.0);
        assert_close(opacity_at(&timeline, &label, 150), 0.5, &format!("{label} midpoint"));
        assert_opacity(&timeline, &label, 300, 1.0);
    }
}

#[test]
fn m3_array_slice_broadcast_animates_inclusive_range_including_variables() {
    let timeline = build_scene(
        r#"
let mid = 2
#0s
  for i in {0, 1, 2, 3} {
    box[i]: Rect((10, 10)), at: (i * 40, 100), opacity: 1, scale: 1
  }
  box[0..=3].opacity = 0.25 [0.35s, linear]
  box[0..=mid].scale = 0.95 [0.3s, linear]
"#,
    );

    // The literal range covers every declared element, inclusive of both ends.
    for index in 0..4 {
        let label = format!("box__{index}");
        assert_close(opacity_at(&timeline, &label, 350), 0.25, &format!("{label} opacity"));
    }
    // The variable-bounded range stops at `mid`, leaving `box__3` untouched.
    for index in 0..3 {
        let label = format!("box__{index}");
        assert_close(scale_at(&timeline, &label, 300), 0.95, &format!("{label} scale"));
    }
    assert_close(scale_at(&timeline, "box__3", 300), 1.0, "box__3 keeps its scale");
}

#[test]
fn m3_array_slice_out_of_bounds_and_inverted_range_emit_diagnostics() {
    let out_of_bounds = build_report(
        r#"
#0s
  for i in {0, 1} {
    box[i]: Rect((10, 10)), at: (i * 40, 100)
  }
  box[0..=3].opacity = 0.5 [0.1s]
"#,
    );
    assert!(
        out_of_bounds
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.is_error() && diagnostic.message.contains("undeclared")),
        "a slice past the declared elements must be rejected, got: {:?}",
        out_of_bounds.diagnostics
    );

    let inverted = build_report(
        r#"
#0s
  for i in {0, 1, 2} {
    box[i]: Rect((10, 10)), at: (i * 40, 100)
  }
  box[2..=1].opacity = 0.5 [0.1s]
"#,
    );
    assert!(
        inverted
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.is_error() && diagnostic.message.contains("inverted")),
        "an inverted slice range must be rejected, got: {:?}",
        inverted.diagnostics
    );

    let undeclared_array = build_report(
        r#"
#0s
  box: Rect((10, 10))
  nothing[*].opacity = 1
"#,
    );
    assert!(
        undeclared_array.diagnostics.iter().any(|diagnostic| {
            diagnostic.is_error() && diagnostic.message.contains("no declared elements")
        }),
        "a wildcard over an undeclared array must be rejected, got: {:?}",
        undeclared_array.diagnostics
    );

    let always = build_report(
        r#"
#0s
  for i in {0, 1} {
    box[i]: Rect((10, 10)), at: (i * 40, 100)
  }
always {
  box[*].opacity = 1
}
"#,
    );
    assert!(
        always
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.is_error() && diagnostic.message.contains("always")),
        "`always` broadcasts must be rejected at build time, got: {:?}",
        always.diagnostics
    );
}

#[test]
fn m3_array_slice_python_and_half_open_syntax_emit_fixit_diagnostic() {
    for slice in ["box[0:4]", "box[0..4]"] {
        let source = format!("#0s\n  box: Rect((10, 10))\n  {slice}.opacity = 1\n");
        let (_, errors) = animatix_syntax::parser::parse_source(&source);
        assert!(
            errors.iter().any(|error| matches!(
                &error.presentation,
                Some(animatix_syntax::diagnostics::ParsePresentation::Rule { id, .. })
                    if id == "diagnostic-parse-array-slice"
            )),
            "`{slice}` must report the array-slice fix-it, got: {errors:?}"
        );
        assert!(
            errors.iter().any(|error| error.message.contains("..=")),
            "`{slice}` must suggest the inclusive range operator: {errors:?}"
        );
    }
}
