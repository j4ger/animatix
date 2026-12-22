use super::*;

#[test]
fn color_inputs_reject_strings_during_build() {
    use animatix_syntax::diagnostics::DiagnosticCode;

    for (source, subject) in [
        (
            r##"swatch: Rect, fill_gradient: linear(90, {"#f55", hex_color("5e5ce6")})"##,
            "swatch.fill_gradient",
        ),
        (r##"chart: BarChart, data: {("A", 1)}, bar_colors: "#f55""##, "chart.bar_colors"),
    ] {
        let report = support::build(source);
        assert!(
            report.diagnostics.iter().any(|d| {
                d.is_error()
                    && d.code == DiagnosticCode::TypeMismatch
                    && d.location.subject.as_deref() == Some(subject)
                    && d.message.contains("hex_color(...)")
            }),
            "{source}: {:?}",
            report.diagnostics,
        );
    }
}

#[test]
fn always_overrides_keyframes_warnings() {
    let cases = [
        (
            "box1: Rect, size: (100, 100), opacity: 0.8\n#2s\nbox1.opacity = 0.3\nalways { box1.opacity = 0.5 }",
            true,
            "Expected warning when conflict exists",
        ),
        (
            "always { box1.opacity = 0.5 }",
            false,
            "Should NOT emit warning when actor doesn't exist",
        ),
        (
            "box1: Rect, size: (100, 100)\nalways { box1.rotation = 0.5 }",
            false,
            "Should NOT emit warning when no keyframe conflict",
        ),
    ];

    for (source, expect_warning, msg) in cases {
        let report = support::build(&format!("#0s\n{}", source));
        let has_warning = report.diagnostics.iter().any(|d| {
            d.code == animatix_syntax::diagnostics::DiagnosticCode::AlwaysOverridesKeyframes
        });
        assert_eq!(has_warning, expect_warning, "{}", msg);
    }
}

#[test]
fn unsupported_frame_writes_inside_conditionals_report_the_source() {
    let source = r#"#0s
shape: Rect, size: (50, 50)
always {
  if t > 0 {
    shape.blend = "multiply"
  }
  shape.dash_offset = t
}
"#;
    let report = support::build(source);
    let diagnostics: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == DiagnosticCode::AlwaysWriteNotAnimatable)
        .collect();
    assert_eq!(diagnostics.len(), 1, "{:?}", report.diagnostics);
    assert_eq!(diagnostics[0].location.subject.as_deref(), Some("blend"));
    let location = diagnostics[0].location.span.clone().unwrap();
    assert_eq!(&source[location], "\"multiply\"");
}

#[test]
fn unsupported_frame_writes_to_array_members_report_the_indexed_target() {
    let report = support::build(
        r#"#0s
tile[0]: Rect
tile[1]: Rect
always {
  for i in {0, 1} {
    tile[i].blend = "multiply"
  }
}

"#,
    );
    let diagnostic = report
        .diagnostics
        .iter()
        .find(|item| item.code == DiagnosticCode::AlwaysWriteNotAnimatable)
        .expect("unsupported indexed write diagnostic");
    assert!(diagnostic.message.contains("tile[i]"));
}

#[test]
fn model_blend_declarations_and_always_writes_are_diagnosed_at_the_boundary() {
    let source = r#"#0s
room: Space3D, blend: "screen" {
  plate: Plane, mount: "front", blend: "multiply" {
    glow: Rect, size: (30, 20), blend: "screen"
  }
  shell: Box3D, size: (40, 30, 20), blend: "multiply"
}
#1s
room.shell.blend = "screen"
shell.blend = "multiply"
always {
  room.shell.blend = "screen"
  shell.blend = "multiply"
}
"#;
    let report = support::build(source);
    let shell = report
        .output
        .world
        .get_id("shell")
        .or_else(|| report.output.world.get_id("room.shell"))
        .expect("nested Box3D world entity");
    assert_eq!(
        report
            .output
            .world
            .style(shell)
            .extras()
            .unwrap()
            .blend
            .get(1000, crate::timeline::animation_track::BlendMode::Normal),
        crate::timeline::animation_track::BlendMode::Multiply,
        "rejected model blend assignments must not write a blend track"
    );
    let blend_warnings: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.code == crate::diagnostics::DiagnosticCode::InvalidPropertyValue
                && diagnostic.message.contains("Model-space blending")
        })
        .collect();
    assert_eq!(blend_warnings.len(), 4, "{:?}", report.diagnostics);
    assert!(
        report
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.code == crate::diagnostics::DiagnosticCode::AlwaysWriteNotAnimatable
                    && diagnostic.location.subject.as_deref() == Some("blend")
                    && diagnostic.message.contains("Model-space blending")
            })
            .count()
            == 2,
        "always writes on model actors need explicit diagnostics: {:?}",
        report.diagnostics,
    );
}

#[test]
fn model_blend_diagnostics_leave_canvas_and_plane_artwork_supported() {
    let report = support::build(
        r#"#0s
canvas: Rect, size: (30, 30), blend: "screen"
room: Space3D, blend: "multiply" {
  plate: Plane, mount: "front" {
    glow: Rect, size: (30, 20), blend: "screen"
  }
}
#1s
canvas.blend = "multiply"
room.blend = "screen"
glow.blend = "multiply"
always {
  canvas.blend = "screen"
  room.blend = "multiply"
  glow.blend = "screen"
}
"#,
    );
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.message.contains("Model-space blending") }),
        "canvas layers and planar artwork inside Plane should accept blend: {:?}",
        report.diagnostics
    );

    let quiet = support::build("#0s\nroom: Space3D { shell: Box3D, size: (40, 30, 20) }\n");
    assert!(
        !quiet
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.message.contains("Model-space blending") }),
        "a model actor without a blend write should stay quiet: {:?}",
        quiet.diagnostics
    );
}

#[test]
fn absolute_position_on_layout_managed_child_warning() {
    // A child of a Row with explicit `at` should emit a warning.
    let source = r#"
        #0s
        row1: Row, size: (400, 100) {
            child1: Rect, size: (50, 50), at: (100, 200)
        }
    "#;
    let report = support::build(source);

    let has_warning = report.diagnostics.iter().any(|d| {
        d.code == animatix_syntax::diagnostics::DiagnosticCode::AbsolutePositionOnLayoutManagedChild
    });
    assert!(
        has_warning,
        "Expected AbsolutePositionOnLayoutManagedChild warning when a Row child has 'at'"
    );
    // The message must not claim the value is ignored: the renderer applies
    // `at` as a manual local offset on top of the layout slot.
    let warning = report
        .diagnostics
        .iter()
        .find(|d| {
            d.code
                == animatix_syntax::diagnostics::DiagnosticCode::AbsolutePositionOnLayoutManagedChild
        })
        .expect("warning present");
    assert!(
        warning.message.contains("manual local offset"),
        "`at` warning should describe the honoured offset behaviour, got: {}",
        warning.message
    );
}

#[test]
fn stack_gap_warns_it_is_ignored() {
    let source = r#"
#0s
stack0: Stack, size: (200, 200), gap: 12 {
  a: Rect, size: (50, 50), color: theme.color.accent
}
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report =
        Timeline::build_with_diagnostics(&ast.expect("AST"), &std::collections::HashMap::new());
    let warning = report
        .diagnostics
        .iter()
        .find(|d| d.code == animatix_syntax::diagnostics::DiagnosticCode::IgnoredStackGap)
        .expect("Stack gap must emit IgnoredStackGap");
    assert!(
        warning.message.contains("Stack container 'stack0'"),
        "warning should name the Stack, got: {}",
        warning.message
    );
}

#[test]
fn stack_without_gap_does_not_warn() {
    let source = r#"
#0s
stack0: Stack, size: (200, 200) {
  a: Rect, size: (50, 50), color: theme.color.accent
}
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report =
        Timeline::build_with_diagnostics(&ast.expect("AST"), &std::collections::HashMap::new());
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == animatix_syntax::diagnostics::DiagnosticCode::IgnoredStackGap),
        "no gap should mean no warning"
    );
}

#[test]
fn absolute_position_on_layout_managed_child_no_warning_without_at() {
    // A child of a Row WITHOUT `at` should NOT emit the warning.
    let source = r#"
        #0s
        row1: Row, size: (400, 100) {
            child1: Rect, size: (50, 50)
        }
    "#;
    let report = support::build(source);

    let has_warning = report.diagnostics.iter().any(|d| {
        d.code == animatix_syntax::diagnostics::DiagnosticCode::AbsolutePositionOnLayoutManagedChild
    });
    assert!(
        !has_warning,
        "Should NOT emit AbsolutePositionOnLayoutManagedChild warning when child has no 'at'"
    );
}

#[test]
fn conflicting_at_and_anchor_warning() {
    let source = r#"
        box0: Rect, size: (50, 50), at: (100, 100), anchor: scene.center
    "#;
    let report = support::build(source);
    let has_warning = report.diagnostics.iter().any(|d| {
        d.code == animatix_syntax::diagnostics::DiagnosticCode::ConflictingPositionBinding
    });
    assert!(
        has_warning,
        "Expected ConflictingPositionBinding warning, got: {:?}",
        report.diagnostics
    );
}

/// A Text whose content has a character the shaping path cannot cover warns
/// `missing-glyph` at build time instead of drawing tofu in silence.
/// U+10FFFF is a Unicode noncharacter, so the fixture font does not map it.
#[test]
fn missing_glyph_warning_fires_for_unassignable_codepoints() {
    let source = format!(
        r#"
config {{ canvas_size: (320, 180) }}
t: Text, text: "a{}b", at: (160, 90)
"#,
        '\u{10ffff}'
    );
    // A supplied face keeps the diagnostic fixture independent of host font count.
    let mut font_context = crate::renderer::text::FontContext::empty();
    font_context.load_font_bytes(
        include_bytes!("../../../../animatix-text/assets/fonts/OpenSans-Regular.ttf").to_vec(),
    );
    assert!(
        crate::renderer::text::missing_text_glyphs(
            crate::renderer::text::TextKind::Text,
            "ab",
            "Open Sans",
            400.0,
            "normal",
            &font_context,
        )
        .is_empty(),
        "the fixture font must cover the surrounding Latin characters"
    );

    let report = Timeline::build_with_options(
        &support::parse(&source),
        &std::collections::HashMap::new(),
        crate::timeline::BuildOptions::default()
            .with_font_context(std::sync::Arc::new(font_context)),
    );
    assert!(
        report.diagnostics.iter().any(|d| {
            d.code == crate::diagnostics::DiagnosticCode::MissingGlyph
                && d.message.contains("U+10FFFF")
        }),
        "expected a missing-glyph warning, got: {:?}",
        report.diagnostics
    );
}

/// A declaration property no build path consumes (the classic `colour:` typo)
/// warns at build time instead of dropping in silence. Registry-named
/// properties stay silent — the corpus has none of these warnings.
#[test]
fn unknown_declaration_property_warns() {
    let source = r#"
config { canvas_size: (320, 180) }
r: Rect, size: (100, 80), colour: (1, 0, 0, 1), at: (160, 90)
"#;
    let report = support::build(source);
    let warned = report
        .diagnostics
        .iter()
        .find(|d| d.code == crate::diagnostics::DiagnosticCode::UnknownProperty)
        .expect("expected an unknown-property warning for 'colour'");
    assert!(warned.message.contains("colour"), "warning names the property: {warned:?}");
}

fn inapplicable_warnings(source: &str) -> Vec<String> {
    let report = support::build(source);
    report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::InapplicableProperty)
        .map(|d| d.message.clone())
        .collect()
}

/// The case `unknown-property` cannot see: a property name that really exists,
/// on a type that never reads it. `colour:` at least looks wrong in the source;
/// this looks entirely correct and the value disappears anyway.
#[test]
fn a_property_the_primitive_never_reads_warns() {
    let warnings = inapplicable_warnings(
        r#"
config { canvas_size: (320, 180) }
t: Text, text: "caption", font_size: 20, stroke_width: 6, at: (160, 90)
"#,
    );
    assert_eq!(
        warnings.len(),
        1,
        "`stroke_width` is not a Text property and should warn once: {warnings:?}"
    );
    assert!(
        warnings[0].contains("stroke_width") && warnings[0].contains("(Text)"),
        "the warning should name the actor type and the dropped property: {}",
        warnings[0]
    );
}

/// `text_max_width` applies to Text and Legend actors and must not emit
/// an InapplicableProperty warning on either host.
#[test]
fn a_wrap_width_on_a_text_actor_is_silent() {
    let warnings = inapplicable_warnings(
        r#"
config { canvas_size: (320, 180) }
t: Text, text: "a long caption that wraps", font_size: 20, text_max_width: 240, at: (160, 90)
l: Legend, at: (160, 150), title: "Series", text_max_width: 200
"#,
    );
    assert!(warnings.is_empty(), "text wrap width warned on both hosts: {warnings:?}");
}

/// Build `source` and report whether the always/keyframe conflict fired.
fn trips_always_override(source: &str) -> bool {
    let report = support::build(source);
    report
        .diagnostics
        .iter()
        .any(|d| d.code == animatix_syntax::diagnostics::DiagnosticCode::AlwaysOverridesKeyframes)
}

/// Properties seeded only by declaration defaults must not trigger
/// AlwaysOverridesKeyframes when an `always` block writes to them.
#[test]
fn a_seeded_dash_offset_declaration_does_not_trip_the_lint() {
    assert!(!trips_always_override(
        r#"
config { canvas_size: (320, 180), duration: 4 }
rail: Path, commands: {move_to(20, 90), line_to(300, 90)}, stroke: theme.color.accent,
  stroke_width: 2, fill_opacity: 0.0, dash_pattern: {10, 7}, opacity: 1.0
always {
  rail.dash_offset = (rail.dash_offset + t * 34.0) % 17.0
}
"#
    ));
}

/// Unanimated declared properties that remain constant across the timeline
/// must not trigger AlwaysOverridesKeyframes when rewritten in `always`.
#[test]
fn a_constant_declared_size_does_not_trip_the_lint() {
    assert!(!trips_always_override(
        r#"
config { canvas_size: (320, 180), duration: 4 }
b: Rect, size: (100, 60), at: (160, 90), color: theme.color.accent, opacity: 1.0
always {
  b.size = (100.0, 60.0)
}
"#
    ));
}

/// …and the lint still fires when the author really did keyframe the property
/// the `always` block wins every frame.
#[test]
fn a_keyframed_value_still_trips_the_lint() {
    assert!(trips_always_override(
        r#"
config { canvas_size: (320, 180), duration: 4 }
b: Rect, size: (100, 60), at: (160, 90), color: theme.color.accent, opacity: 1.0
#1s
b.size = (140, 80) [1s]
always {
  b.size = (100.0, 60.0)
}
"#,
    ));
}

/// `Math` renders math glyphs with `color`,
/// so declaring `color:` must be accepted cleanly without `inapplicable-property`.
#[test]
fn math_accepts_color_without_warning() {
    let warnings = inapplicable_warnings(
        r#"
config { canvas_size: (320, 180) }
eq: Math, text: "E", font_size: 48, color: (1.0, 0.0, 0.0, 1.0), at: (160, 90)
"#,
    );
    assert!(
        warnings.is_empty(),
        "Math consumes color at evaluate time; it must not warn as inapplicable: {warnings:?}"
    );
}

/// `Line` and `Arrow` support frame-time dynamic anchor references (`from: pen.center`),
/// which must not be rejected at build time as unknown lookup paths.
#[test]
fn line_and_arrow_accept_actor_anchors_without_unknown_lookup_path() {
    let source = r#"
config { canvas_size: (320, 180) }
pen: Ellipse, size: (18, 18), at: (100, 100)
dot: Ellipse, size: (14, 14), at: (200, 100)
link: Line, from: pen.center, to: dot.center
arrow: Arrow, from: pen.right, to: dot.left
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report =
        Timeline::build_with_diagnostics(&ast.expect("AST"), &std::collections::HashMap::new());
    let lookup_errors: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::UnknownLookupPath)
        .collect();
    assert!(
        lookup_errors.is_empty(),
        "Line and Arrow dynamic actor anchor refs must not emit unknown_lookup_path: {lookup_errors:?}"
    );
}

/// `perspective` is accepted and stored but has no consumer (the tilt is
/// orthographic), so authoring it must warn rather than silently do nothing.
#[test]
fn perspective_warns_as_unimplemented() {
    let source = r#"
config { canvas_size: (320, 180) }
card: Rect, size: (100, 60), at: (160, 90), perspective: 800.0
"#;
    let report = support::build(source);

    let warning = report
        .diagnostics
        .iter()
        .find(|d| d.code == crate::diagnostics::DiagnosticCode::UnimplementedProperty);
    let warning = warning.unwrap_or_else(|| {
        panic!("expected an unimplemented-property warning, got {:?}", report.diagnostics)
    });
    assert!(
        warning.message.contains("card.perspective"),
        "the warning should name the actor and property, got: {}",
        warning.message
    );

    // A scene that never authors it stays quiet.
    let quiet_source = r#"
config { canvas_size: (320, 180) }
card: Rect, size: (100, 60), at: (160, 90)
"#;
    let quiet = support::build(quiet_source);
    assert!(
        quiet
            .diagnostics
            .iter()
            .all(|d| d.code != crate::diagnostics::DiagnosticCode::UnimplementedProperty),
        "an unauthored `perspective` must not warn: {:?}",
        quiet.diagnostics
    );

    let always = support::build("#0s\ncard: Rect\nalways { card.perspective = 500 }\n");
    assert!(
        always.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == crate::diagnostics::DiagnosticCode::AlwaysWriteNotAnimatable
                && diagnostic.location.subject.as_deref() == Some("perspective")
        }),
        "reserved perspective must reject frame writes: {:?}",
        always.diagnostics
    );
    let perspective = crate::timeline::property_registry::lookup_property("perspective")
        .expect("reserved perspective keeps its property schema row");
    use crate::timeline::property_registry::PropertyFlags;
    assert!(!perspective.flags.contains(PropertyFlags::ANIMATED));
    assert!(!perspective.flags.contains(PropertyFlags::ASSIGNABLE));
}

/// Audio `source` cannot be animated, so an assignment to it must be reported.
#[test]
fn audio_source_assignment_warns_as_unimplemented() {
    let source = r#"
config { canvas_size: (320, 180) }
voice: Audio, source: "voice.wav"
#1s
voice.source = "voice2.wav" [1s]
"#;
    let report = support::build(source);

    let warning = report
        .diagnostics
        .iter()
        .find(|d| d.code == crate::diagnostics::DiagnosticCode::UnimplementedProperty);
    let warning = warning.unwrap_or_else(|| {
        panic!("expected an unimplemented-property warning, got {:?}", report.diagnostics)
    });
    assert!(
        warning.message.contains("voice.source"),
        "the warning should name the actor and property, got: {}",
        warning.message
    );
}

#[test]
fn audio_volume_animation_creates_envelope() {
    let source = r#"
config { canvas_size: (320, 180) }
voice: Audio, source: "voice.wav", volume: 1.0
#1s
voice.volume = 0.2 [1s]
"#;
    let timeline = support::build_timeline(source);
    let segs = timeline.audio_segments();
    assert_eq!(segs.len(), 1);
    let seg = &segs[0];
    assert!(seg.volume_envelope.is_some(), "volume envelope should be generated");
    let env = seg.volume_envelope.as_ref().unwrap();
    assert!(env.len() >= 2);
    assert!((seg.volume_at(0.0) - 1.0).abs() < 1e-3);
    assert!((seg.volume_at(2.0) - 0.2).abs() < 1e-3);
    assert!((seg.volume_at(1.5) - 0.6).abs() < 0.1);
}

/// Actor labels are scene-global in the runtime world. A child label reused
/// under a different Filter scope silently re-parents the shared entity and
/// leaves the first scope empty; the build must error instead of rendering one
/// cell as an empty hole.
#[test]
fn duplicate_label_across_filter_parents_errors() {
    let source = r#"
config { canvas_size: (320, 180) }
#0s
a: Filter, at: (80, 90) {
  fx_a: Blur, radius: 4
  art: Rect, size: (40, 40)
}
b: Filter, at: (240, 90) {
  fx_b: Blur, radius: 4
  art: Rect, size: (40, 40)
}
"#;
    let report = support::build(source);

    let errors: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::DuplicateLabel)
        .collect();
    assert_eq!(errors.len(), 1, "expected one duplicate-label error: {errors:?}");
    assert_eq!(errors[0].severity, animatix_syntax::diagnostics::DiagnosticSeverity::Error);
    assert_eq!(errors[0].location.line, Some(10));
    assert_eq!(errors[0].location.column, Some(3));
    assert!(
        errors[0].message.contains("art") && errors[0].message.contains("re-parents"),
        "error should name the label and explain the re_parenting: {}",
        errors[0].message
    );
}

#[test]
fn same_parent_redeclaration_succeeds_while_cross_parent_reuse_errors() {
    let same_parent = r#"
config { canvas_size: (320, 180) }
#0s
g: Group {
  item: Rect, size: (40, 40)
}
#1s
g: Group {
  item: Ellipse, radius: 20
}
"#;
    let ok_report = support::build(same_parent);
    assert!(
        !ok_report
            .diagnostics
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::DuplicateLabel),
        "same-parent re-declaration must remain legal: {:?}",
        ok_report.diagnostics
    );

    let root_to_child = r#"
config { canvas_size: (320, 180) }
#0s
badge: Rect, size: (40, 40)
g: Group {
  badge: Rect, size: (20, 20)
}
"#;
    let err_report = support::build(root_to_child);
    let dup = err_report
        .diagnostics
        .iter()
        .find(|d| d.code == crate::diagnostics::DiagnosticCode::DuplicateLabel)
        .expect("reusing root label inside a parent must emit DuplicateLabel");
    assert_eq!(dup.severity, animatix_syntax::diagnostics::DiagnosticSeverity::Error);
}

#[test]
fn repeated_reparents_point_to_the_previous_parent_and_preserve_the_original_declaration() {
    let report = support::build(
        "#0s\na: Group { disk: Rect }\nb: Group { disk: Rect }\nc: Group { disk: Rect }",
    );
    let sites: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::DuplicateLabel)
        .map(|d| (d.previous_declaration.as_ref().unwrap().line.unwrap(), d.location.line.unwrap()))
        .collect();
    assert_eq!(sites, [(2, 3), (3, 4)]);
    let world = report.output.world();
    assert_eq!(world.decl_span(world.get_id("disk").unwrap()).unwrap().start_line, 2);
}

/// Layout-managed children specifying an `offset` must emit an IgnoredOffset
/// warning identifying the child, container, and property.
#[test]
fn layout_managed_child_offset_warns() {
    let source = r#"
config { canvas_size: (320, 180) }
#0s
row: Row, size: (300, 60), gap: 8 {
  a: Rect, size: (40, 40), offset: (0, 10)
}
"#;
    let report = support::build(source);

    let warnings: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::IgnoredOffset)
        .collect();
    assert_eq!(warnings.len(), 1, "expected one ignored-offset warning: {warnings:?}");
    assert!(
        warnings[0].message.contains("'a'")
            && warnings[0].message.contains("offset")
            && warnings[0].message.contains("row"),
        "warning should name the child, the container and the property: {}",
        warnings[0].message
    );
}

/// `offset` combined with `at` is a different case: the child opts out of
/// layout placement, so the offset is reported by the position-binding path
/// (with `at`) rather than duplicated by the layout-managed-child check.
#[test]
fn layout_managed_child_at_plus_offset_reports_once() {
    let source = r#"
config { canvas_size: (320, 180) }
#0s
row: Row, size: (300, 60) {
  a: Rect, size: (40, 40), at: (10, 10), offset: (0, 10)
}
"#;
    let report = support::build(source);

    let offset_warnings = report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::IgnoredOffset)
        .count();
    assert_eq!(offset_warnings, 1, "offset with `at` must be reported exactly once");
}

#[test]
fn pre_keyframe_actor_revealed_at_zero_seconds_by_opacity_does_not_warn_never_revealed() {
    let source = r#"
config { canvas_size: (320, 180) }
card: Rect, size: (80, 50), at: (160, 90)
#0s
card.opacity = 1
"#;
    let report = support::build(source);
    assert!(
        !report.diagnostics.iter().any(|d| {
            d.code == crate::diagnostics::DiagnosticCode::NeverRevealed
                && d.location.subject.as_deref() == Some("card")
        }),
        "explicit `#0s` opacity > 0 must count as a reveal: {:?}",
        report.diagnostics
    );
}

#[test]
fn always_unresolved_prefixed_target_warns_with_suggestion() {
    let source = r#"
config { canvas_size: (320, 180), duration: 2 }
blade_a: Line, from: (20, 90), to: (100, 90), stroke: (1, 1, 1, 1), stroke_width: 2
always {
  frame.split.blade_a.from = (20 + t * 10, 90)
  frame.split.blade_a.to = (100 + t * 10, 90)
}
"#;
    let report = support::build(source);
    let warnings: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::UnknownTargetPath)
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "expected one deduplicated warning for frame.split.blade_a: {warnings:?}"
    );
    assert_eq!(warnings[0].severity, crate::diagnostics::DiagnosticSeverity::Warning);
    assert!(
        warnings[0].message.contains("frame.split.blade_a")
            && warnings[0].message.contains("Did you mean 'blade_a'?"),
        "expected prefix-stripping suggestion, got: {}",
        warnings[0].message
    );
}

#[test]
fn always_valid_special_and_indexed_targets_do_not_warn_unknown_target() {
    let source = r#"
config { canvas_size: (320, 180), duration: 2 }
bars[0]: Rect, size: (20, 40), at: (100, 90)
bars[1]: Rect, size: (20, 40), at: (140, 90)
always {
  camera.zoom = 1.0 + t * 0.1
  scene.background_color = (0, 0, 0, 1)
  for i in {0, 1} {
    bars[i].opacity = 0.5 + 0.5 * sin(t + i)
  }
}
"#;
    let report = support::build(source);
    let warnings: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::UnknownTargetPath)
        .collect();
    assert!(
        warnings.is_empty(),
        "valid always targets must not produce UnknownTargetPath warnings: {warnings:?}"
    );
}

#[test]
fn inapplicable_line_start_end_suggest_from_and_to() {
    let warnings = inapplicable_warnings(
        r#"
config { canvas_size: (320, 180) }
blade_a: Line, start: (20, 90), end: (200, 90), stroke: (1, 1, 1, 1), stroke_width: 2
"#,
    );
    assert_eq!(warnings.len(), 2, "expected start and end warnings: {warnings:?}");
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("'start'") && w.contains("Did you mean 'from'?")),
        "expected start -> from suggestion: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("'end'") && w.contains("Did you mean 'to'?")),
        "expected end -> to suggestion: {warnings:?}"
    );
}

#[test]
fn unknown_property_suggestions_cover_typos_and_stroke_opacity() {
    let source = r#"
config { canvas_size: (320, 180) }
r: Rect, size: (100, 80), colour: (1, 0, 0, 1), at: (160, 90)
l: Line, from: (0, 0), to: (100, 100), stroke_opacity: 0.5
"#;
    let report = support::build(source);
    let unknown: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == crate::diagnostics::DiagnosticCode::UnknownProperty)
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        unknown
            .iter()
            .any(|m| m.contains("'colour'") && m.contains("Did you mean 'color'?")),
        "expected colour -> color suggestion: {unknown:?}"
    );
    assert!(
        unknown.iter().any(|m| m.contains("'stroke_opacity'")
            && m.contains("alpha channel on 'stroke'")
            && m.contains("'opacity'")),
        "expected stroke_opacity hint: {unknown:?}"
    );
}
