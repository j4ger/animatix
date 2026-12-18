//! Build and frame-time tests for `format()` and string-interpolation specifiers.

use super::support::{build, text_at};
use crate::diagnostics::DiagnosticCode;

#[test]
fn fixed_point_and_rich_specifiers_render_in_build_and_interpolation() {
    let report = build(
        r#"
config { canvas: (320, 180) }
let rate = 184.5
let sec = 5
let delta = 1.25
let ratio = 0.75
let pop = 1234567
let byte = 255
#0s
t1: Text, text: "{rate:.1f}k msg/s", at: (160, 40)
t2: Text, text: "{sec:02d}s {delta:+.2f} {ratio:.0%}", at: (160, 80)
t3: Text, text: "{pop:,d} 0x{byte:02X}", at: (160, 120)
"#,
    );
    assert_eq!(text_at(&report.output, "t1", 0), "184.5k msg/s");
    assert_eq!(text_at(&report.output, "t2", 0), "05s +1.25 75%");
    assert_eq!(text_at(&report.output, "t3", 0), "1,234,567 0xFF");
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.code != DiagnosticCode::UnsupportedFormatSpecifier),
        "supported specifiers must not diagnose: {:?}",
        report.diagnostics
    );
}

#[test]
fn precision_zero_and_rust_shorthands_render_cleanly() {
    let report = build(
        r#"
config { canvas: (320, 180) }
#0s
t1: Text, text: format("{:.0}", 2.6), at: (160, 70)
t2: Text, text: format("{:02}", 7), at: (160, 110)
"#,
    );
    assert_eq!(text_at(&report.output, "t1", 0), "3");
    assert_eq!(text_at(&report.output, "t2", 0), "07");
}

#[test]
fn rich_specifiers_work_in_frame_time_always_vm() {
    let report = build(
        r#"
config { canvas: (320, 180), duration: 2s }
lbl: Text, text: "", at: (160, 90)
always {
  lbl.text = "{t:+.1f}s ({t / 2:.0%}) #{t * 1000:04d}"
}
"#,
    );
    assert!(
        report.diagnostics.iter().all(|d| !d.is_error()),
        "unexpected errors: {:?}",
        report.diagnostics
    );
    let timeline = &report.output;
    let dims = crate::timeline::SceneDimensions::default();
    let mut overrides = crate::timeline::FrameOverrides::new();
    let mut env = timeline.build_frame_env(500, dims, &overrides);
    for program in &timeline.modifier_programs {
        timeline
            .apply_modifier_program(program, 500, dims, &mut env, &mut overrides)
            .expect("always VM evaluation");
    }
    assert_eq!(
        overrides.get_value(timeline, "lbl", "text"),
        Some(&crate::timeline::Value::Str("+0.5s (25%) #0500".to_string()))
    );
}

#[test]
fn unsupported_specifier_errors_with_the_actor_and_specifier() {
    let report = build(
        r#"
config { canvas: (320, 180) }
#0s
t: Text, text: format("{:q}", 7), at: (160, 90)
"#,
    );
    let err = report
        .diagnostics
        .iter()
        .find(|d| d.code == DiagnosticCode::UnsupportedFormatSpecifier)
        .expect("an unsupported specifier must emit a diagnostic");
    assert!(err.is_error(), "unsupported specifier should be an error");
    assert!(err.message.contains("`t`"), "diagnostic should name the actor: {}", err.message);
    assert!(
        err.message.contains("{:q}"),
        "diagnostic should name the specifier: {}",
        err.message
    );
}

#[test]
fn unsupported_specifier_in_an_always_block_errors_with_the_actor() {
    let report = build(
        r#"
config { canvas: (320, 180) }
t: Text, text: "0", at: (160, 90)
always {
  t.text = format("{:z}", 1000)
}
"#,
    );
    let err = report
        .diagnostics
        .iter()
        .find(|d| d.code == DiagnosticCode::UnsupportedFormatSpecifier)
        .expect("a frame-time format() template must be checked at build time too");
    assert!(err.is_error(), "unsupported specifier should be an error");
    assert!(
        err.message.contains("`t`") && err.message.contains("{:z}"),
        "diagnostic should name the actor and specifier: {}",
        err.message
    );
}
