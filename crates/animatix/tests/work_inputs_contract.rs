//! Contract tests for typed work-level `config { inputs: { ... } }` across
//! single-scene `Timeline` and multi-scene `Composition`, plus bounded numeric
//! `config { runtime_inputs: { ... } }`.

use std::collections::{BTreeMap, HashMap};

use animatix::composition::BuildTarget;
use animatix::timeline::{
    BuildOptions, DebugRenderOptions, OutOfBoundsPolicy, RuntimeInputError, SceneDimensions,
    Timeline, Value, WorkInputType,
};
use animatix_syntax::diagnostics::{BuildReport, DiagnosticCode};
use animatix_syntax::parser::parse_source_complete;

fn build_target_with_opts(
    source: &str,
    defines: &[(String, String)],
    input_values: Option<&BTreeMap<String, Value>>,
) -> BuildReport<BuildTarget> {
    let parsed = parse_source_complete(source).ast.expect("fixture must parse");
    let mut opts = BuildOptions::default().with_defines(defines);
    if let Some(vals) = input_values {
        opts = opts.with_input_values(vals);
    }
    BuildTarget::build_with_options(&parsed, &HashMap::new(), None, opts)
}

#[test]
fn work_inputs_cover_all_ten_types_defaults_bounds_enums_and_multi_scene() {
    let source = r##"
config {
  canvas: (640, 360),
  inputs: {
    title(type: str, default: "Quarterly Overview", description: "Main title"),
    quarter(type: enum, options: {"Q1", "Q2", "Q3", "Q4"}, default: "Q3"),
    growth(type: num, default: 12.5, min: -50.0, max: 200.0),
    bars(type: int, default: 3, min: 1, max: 8),
    show_badge(type: bool, default: true),
    brand(type: color, default: "#38bdf8"),
    badge_offset(type: vec2, default: (10, -20)),
    cam_pos(type: vec3, default: (0, 2, 8)),
    series(type: list, default: {10, 20, 30}),
    meta(type: object, default: Object { region: "APAC" })
  }
}

# Intro
#0s
h1: Text, text: format("{} ({}) - {}", title, quarter, meta.region), color: brand, at: (320, 120) + badge_offset
if show_badge {
  for i in range(0, bars) {
    b[i]: Rect, size: (20 + growth, 16), at: (80 + i * 40, 240)
  }
}

# Summary
#0s
h2: Text, text: format("Cam Z={} Items={}", cam_pos.z, len(series)), at: (320, 180)
"##;

    let report = build_target_with_opts(source, &[], None);
    assert!(
        !report.diagnostics.iter().any(|d| d.is_error()),
        "unexpected build diagnostics: {:?}",
        report.diagnostics
    );

    let schema = report.output.work_input_schema();
    assert_eq!(schema.len(), 10);
    assert_eq!(schema.get("title").unwrap().ty, WorkInputType::Str);
    assert_eq!(schema.get("quarter").unwrap().ty, WorkInputType::Enum);
    assert_eq!(schema.get("growth").unwrap().ty, WorkInputType::Num);
    assert_eq!(schema.get("bars").unwrap().ty, WorkInputType::Int);
    assert_eq!(schema.get("show_badge").unwrap().ty, WorkInputType::Bool);
    assert_eq!(schema.get("brand").unwrap().ty, WorkInputType::Color);
    assert_eq!(schema.get("badge_offset").unwrap().ty, WorkInputType::Vec2);
    assert_eq!(schema.get("cam_pos").unwrap().ty, WorkInputType::Vec3);
    assert_eq!(schema.get("series").unwrap().ty, WorkInputType::List);
    assert_eq!(schema.get("meta").unwrap().ty, WorkInputType::Object);

    let BuildTarget::MultiScene(comp) = &report.output else {
        panic!("expected multi-scene composition");
    };
    assert_eq!(comp.scenes.len(), 2);
    assert!(comp.scenes["Intro"].timeline.get_entity_id("b__2").is_some());
    assert!(comp.scenes["Intro"].timeline.get_entity_id("b__3").is_none());

    // Validate JSON overrides (including backslash/newline strings, nested object, vec2/vec3 arrays)
    let json_raw: serde_json::Value = serde_json::json!({
        "title": "Line 1\\Line 2\n\"Quoted\"",
        "quarter": "Q4",
        "growth": 40.0,
        "bars": 5,
        "show_badge": true,
        "brand": "#ff5500",
        "badge_offset": [24, -12],
        "cam_pos": [1, 3, 12],
        "series": [5, 10, 15, 20],
        "meta": { "region": "EMEA" }
    });
    let validated = schema
        .validate_json_map(json_raw.as_object().unwrap(), OutOfBoundsPolicy::Reject, true)
        .expect("JSON overrides must validate");

    let overridden = build_target_with_opts(source, &[], Some(&validated.overrides));
    assert!(
        !overridden.diagnostics.iter().any(|d| d.is_error()),
        "overridden build diagnostics: {:?}",
        overridden.diagnostics
    );
    let BuildTarget::MultiScene(comp2) = &overridden.output else {
        panic!("expected multi-scene composition");
    };
    assert!(comp2.scenes["Intro"].timeline.get_entity_id("b__4").is_some());
    assert_eq!(comp2.effective_work_inputs().get("quarter"), Some(&Value::Str("Q4".into())));
}

#[test]
fn work_inputs_enforce_required_bounds_enums_and_unknown_keys() {
    let source = r#"
config {
  inputs: {
    headline(type: str),
    count(type: int, default: 2, min: 1, max: 5),
    mode(type: enum, options: {"fast", "accurate"}, default: "fast")
  }
}
#0s
box_a: Rect, size: (40, 40), at: (100, 100)
"#;

    // 1. Missing required `headline` emits InvalidConfigValue.
    let missing = build_target_with_opts(source, &[], None);
    assert!(
        missing.diagnostics.iter().any(|d| {
            d.code == DiagnosticCode::InvalidConfigValue && d.message.contains("headline")
        }),
        "expected missing required input error, got {:?}",
        missing.diagnostics
    );

    // 2. Out-of-bounds `--set count=9` and invalid enum `--set mode=turbo` emit InvalidConfigValue.
    let bad_set = build_target_with_opts(
        source,
        &[
            ("headline".into(), "\"OK\"".into()),
            ("count".into(), "9".into()),
            ("mode".into(), "turbo".into()),
        ],
        None,
    );
    assert!(
        bad_set
            .diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidConfigValue && d.message.contains("count")),
        "expected out-of-bounds diagnostic: {:?}",
        bad_set.diagnostics
    );
    assert!(
        bad_set
            .diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidConfigValue && d.message.contains("mode")),
        "expected invalid-enum diagnostic: {:?}",
        bad_set.diagnostics
    );

    // 3. Clamp policy clamps interactive slider bounds while Reject policy rejects.
    let schema = missing.output.work_input_schema();
    let clamped = schema
        .validate_json_map(
            serde_json::json!({ "headline": "OK", "count": 99 }).as_object().unwrap(),
            OutOfBoundsPolicy::Clamp,
            true,
        )
        .expect("clamp policy clamps out-of-bounds count");
    assert_eq!(clamped.effective.get("count"), Some(&Value::Num(5.0)));

    let unknown = schema.validate_json_map(
        serde_json::json!({ "headline": "OK", "bogus": 1 }).as_object().unwrap(),
        OutOfBoundsPolicy::Reject,
        true,
    );
    assert!(unknown.is_err(), "unknown key must be rejected");
}

#[test]
fn bounded_numeric_runtime_inputs_enforce_min_max_and_preserve_hot_eval() {
    let source = r#"
config {
  duration: 2s,
  runtime_inputs: {
    gain(default: 1.5, min: 0.0, max: 3.0, description: "Amplitude multiplier")
  }
}
#0s
dot: Circle, radius: 12, at: (100, 100)
always {
  dot.x = 100 + gain * 50
}
"#;
    let parsed = parse_source_complete(source).ast.expect("fixture must parse");
    let report = Timeline::build_with_options(&parsed, &HashMap::new(), BuildOptions::default());
    assert!(
        !report.diagnostics.iter().any(|d| d.is_error()),
        "diagnostics: {:?}",
        report.diagnostics
    );
    let timeline = report.output;
    assert_eq!(timeline.runtime_input_names(), &["gain".to_string()]);
    assert_eq!(timeline.runtime_input_specs()["gain"].min, Some(0.0));
    assert_eq!(timeline.runtime_input_specs()["gain"].max, Some(3.0));

    let err = timeline
        .validate_runtime_inputs(&BTreeMap::from([("gain".to_string(), 4.5)]))
        .expect_err("out-of-bounds runtime input must be rejected");
    assert!(matches!(err, RuntimeInputError::OutOfBounds { .. }));

    let clamped = timeline
        .validate_runtime_inputs_with_policy(
            &BTreeMap::from([("gain".to_string(), 4.5)]),
            OutOfBoundsPolicy::Clamp,
        )
        .expect("clamp policy succeeds");
    let mut fb = None;
    let prog = timeline
        .evaluate_program_with_inputs(
            0.5,
            SceneDimensions {
                width: 640,
                height: 360,
            },
            DebugRenderOptions::default(),
            &mut fb,
            &clamped,
        )
        .expect("clamped snapshot evaluates");
    assert!(!prog.items.is_empty());
}

#[test]
fn work_inputs_reject_multibyte_hex_colors_and_unsafe_large_json_integers() {
    let source = r##"
config {
  inputs: {
    tint(type: color, default: "#38bdf8"),
    big_id(type: int, default: 1)
  }
}
#0s
r: Rect, size: (40, 40), fill: tint
"##;
    let report = build_target_with_opts(source, &[], None);
    let schema = report.output.work_input_schema();

    // Multi-byte UTF-8 after '#' with 3/4/6/8 byte length must never panic on char boundary.
    for bad_hex in ["#éa", "#中b", "#ééé", "#中中ab"] {
        let raw = serde_json::json!({ "tint": bad_hex });
        let err = schema
            .validate_json_map(raw.as_object().unwrap(), OutOfBoundsPolicy::Reject, true)
            .expect_err("non-ASCII hex color must fail cleanly without panicking");
        assert!(!err.is_empty());
    }

    // 2^53 + 1 (9007199254740993) rounds in IEEE-754 f64 and must be rejected as non-exact int.
    let unsafe_int: serde_json::Value =
        serde_json::from_str(r#"{"big_id": 9007199254740993}"#).unwrap();
    let err = schema
        .validate_json_map(unsafe_int.as_object().unwrap(), OutOfBoundsPolicy::Reject, true)
        .expect_err("integer exceeding 2^53 must be rejected");
    assert!(err[0].to_string().contains("big_id"), "got: {:?}", err);
}
