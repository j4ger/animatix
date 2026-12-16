use super::super::tests::without_content_lints;
use super::support::{
    build, build_ast, build_clean, build_timeline, f32_property, parse, property_or_default,
    render_paths, vec2_property,
};
use crate::timeline::property_track::TrackAccessor;
use crate::timeline::{Timeline, Value};

#[test]
fn brace_list_with_non_numeric_element_warns() {
    // Reject the entire list and keep the previous position; don't coerce to 0.
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (480, 270) }

box: Rect, size: (80, 40), color: accent.primary, anchor: scene.center

#0.2s
fade_in(target: box, duration: 200ms)

#1s
box.at = {280, "x"} [300ms]
    "#;
    let report = build(source);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::InvalidPropertyValue),
        "non-numeric brace element must warn, got: {:?}",
        report.diagnostics
    );
}

/// Container layout readers must report unreadable property values (such as
/// string `gap`) with an InvalidPropertyValue diagnostic.
#[test]
fn container_layout_value_it_cannot_read_is_reported() {
    for (label, source) in [
        ("Row string gap", r#"row: Row, gap: "auto" { a: Rect, size: (10, 10) }"#),
        ("Col string gap", r#"col: Col, gap: "auto" { a: Rect, size: (10, 10) }"#),
        (
            "Grid string gap",
            r#"grid: Grid, cols: 2, gap: "auto" { a: Rect, size: (10, 10) }"#,
        ),
    ] {
        let report = build(source);
        assert!(
            report.diagnostics.iter().any(|d| {
                d.code == crate::diagnostics::DiagnosticCode::InvalidPropertyValue
                    && d.message.contains("gap")
            }),
            "{label} must report the gap it dropped, got: {:?}",
            report.diagnostics
        );
    }
}

/// A timed declaration must snapshot `corner_radius` at the start stamp so the
/// animation transitions smoothly from the prior value to the declared target.
#[test]
fn timed_declaration_snapshots_the_corner_radius() {
    let source = r#"
#0s
r: Rect, at: (100, 50), size: (120, 70), color: (1, 1, 1, 1), corner_radius: 30 [600ms]
"#;
    let report = build(source);
    let id = report.output.get_entity_id("r").expect("track r");
    // Sample corner_radius through the shape component, not the track alone.
    assert_eq!(
        report
            .output
            .world()
            .property_keyframe_times(id, crate::timeline::ActorField::CornerRadius),
        vec![0, 600],
        "a timed declaration needs a start snapshot and an end keyframe"
    );
    assert_eq!(
        report
            .output
            .world()
            .read_property_value(id, crate::timeline::ActorField::CornerRadius, 0),
        Some(crate::timeline::PropertyValue::F32(0.0)),
        "the animation starts from the pre-declaration value"
    );
    assert_eq!(
        report.output.world().read_property_value(
            id,
            crate::timeline::ActorField::CornerRadius,
            600
        ),
        Some(crate::timeline::PropertyValue::F32(30.0)),
        "and ends at the declared value"
    );
}

// Match composition: authored duration overrides keyframe inference
// (docs/spec.md, "Config key scopes").

const SCENE_WITH_DURATION: &str = r#"
config { colorscheme: "editorial-dark", canvas_size: (1280, 720), duration: 2.0 }
r: Rect, size: (100, 100), color: accent.primary, at: (640, 360)
#5s
fade_in(target: r, duration: 500ms)
"#;

#[test]
fn declared_duration_overrides_the_inferred_length() {
    let report = build(SCENE_WITH_DURATION);

    assert_eq!(
        report.output.duration_seconds(),
        5.5,
        "the inferred extent still reaches the last keyframe"
    );
    assert_eq!(
        report.output.declared_duration_seconds(),
        Some(2.0),
        "the declared value is what config asked for"
    );
    assert_eq!(
        report.output.playback_duration_seconds(),
        2.0,
        "playback ends at the declared duration even though keyframes run past it"
    );
}

#[test]
fn truncating_at_the_declared_duration_warns() {
    let report = build(SCENE_WITH_DURATION);

    assert!(
        report.diagnostics.iter().any(|d| {
            d.code == crate::diagnostics::DiagnosticCode::DurationShorterThanContent
                && d.location.subject.as_deref() == Some("duration")
        }),
        "content past the declared duration must not be dropped silently, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn declared_duration_longer_than_content_extends_playback_without_warning() {
    let report = build(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (1280, 720), duration: 8.0 }
r: Rect, size: (100, 100), color: accent.primary, at: (640, 360)
#1s
fade_in(target: r, duration: 500ms)
"#,
    );

    assert_eq!(report.output.playback_duration_seconds(), 8.0);
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::DurationShorterThanContent),
        "a duration longer than the content truncates nothing, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn duration_config_must_be_a_positive_number() {
    for value in ["0.0", "-3.0", "\"long\""] {
        let report = build(&format!(
            r#"
config {{ colorscheme: "editorial-dark", duration: {value} }}
r: Rect, size: (100, 100), color: accent.primary, at: (640, 360)
#1s
fade_in(target: r, duration: 500ms)
"#
        ));

        assert_eq!(
            report.output.declared_duration_seconds(),
            None,
            "`duration: {value}` is not a usable length"
        );
        assert!(
            report.diagnostics.iter().any(|d| {
                d.code == crate::diagnostics::DiagnosticCode::InvalidConfigValue
                    && d.location.subject.as_deref() == Some("duration")
            }),
            "`duration: {value}` must be reported, got: {:?}",
            report.diagnostics
        );
        assert_eq!(
            report.output.playback_duration_seconds(),
            report.output.duration_seconds(),
            "an unusable duration falls back to the inferred extent"
        );
    }
}

#[test]
fn unknown_config_key_is_reported_instead_of_dropped() {
    let report = build(
        r#"
config { colorscheme: "editorial-dark", colur_scheme: "warm" }
r: Rect, size: (100, 100), color: accent.primary, opacity: 0.25, at: (640, 360)
#1s
fade_in(target: r, duration: 500ms)
"#,
    );

    assert!(
        report.diagnostics.iter().any(|d| {
            d.code == crate::diagnostics::DiagnosticCode::UnknownConfigKey
                && d.location.subject.as_deref() == Some("colur_scheme")
        }),
        "a config key no phase reads must be reported, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn every_documented_config_key_is_recognised() {
    let report = build(
        r#"
config {
    colorscheme: "editorial-dark",
    canvas_size: (1280, 720),
    bg: #1e2430,
    ease: in_out,
    duration: 8s,
    tail: 0.5s,
    dynamic_layout: true,
    strict_types: false,
    text_fast_path: true,
    export_preset: "1080p30",
}
r: Rect, size: (100, 100), color: accent.primary, at: (640, 360)
#1s
fade_in(target: r, duration: 500ms)
"#,
    );

    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::UnknownConfigKey),
        "every documented config key must be recognised, got: {:?}",
        report.diagnostics
    );

    let canvas_alias = build(
        r#"
config { canvas: (640, 360), duration: 3s }
r: Rect, size: (100, 100), color: accent.primary, at: (320, 180)
"#,
    );
    assert!(
        !canvas_alias
            .diagnostics
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::UnknownConfigKey),
        "canvas alias must be recognised, got: {:?}",
        canvas_alias.diagnostics
    );
    assert_eq!(canvas_alias.output.declared_duration_seconds(), Some(3.0));
}

#[test]
fn rect_to_ellipse_redeclaration_keeps_rect_geometry_before_the_morph() {
    // A type-morphing re-declaration must render as the declared type until
    // the morph beat without leaking target geometry into the pre-morph span.
    let source = r#"
config { canvas_size: (640, 360), duration: 3 }
box: Rect, size: (140, 140), color: accent.primary, at: (320, 180)

#0.3s
fade_in(target: box, duration: 250ms, ease: ease_out)

#1.5s
box: Ellipse, size: (140, 140), color: accent.success [900ms, strategy: match]
"#;
    let timeline = build(source).output;
    let track = timeline.world.tracks.get_id("box").expect("box track exists");

    let shape = timeline.world.shape_or_default(track);
    let radius_pre = shape.corner_radius.get(500, 0.0);
    assert_eq!(
        radius_pre, 0.0,
        "corner_radius at t=500ms (before the #1.5s morph) must be the Rect's 0, got {radius_pre}"
    );
    let shape_pre = crate::timeline::TrackAccessor::get(
        &shape.shape_type,
        500,
        crate::timeline::ShapeType::Rect,
    );
    assert_eq!(
        shape_pre,
        crate::timeline::ShapeType::Rect,
        "shape_type at t=500ms must still be Rect"
    );

    // Sample shape_type by frame; track identity is last-write-wins.
    assert_eq!(
        shape.render_type_name(timeline.world.actor_type(track), 500, timeline.world.shape_epoch()),
        "Rect"
    );
    assert_eq!(
        shape.render_type_name(
            timeline.world.actor_type(track),
            1_400,
            timeline.world.shape_epoch()
        ),
        "Rect"
    );
    assert_eq!(
        shape.render_type_name(
            timeline.world.actor_type(track),
            2_400,
            timeline.world.shape_epoch()
        ),
        "Ellipse"
    );

    // Draw interpolated paths only inside the interval, never at its endpoints.
    assert!(!shape.cross_type_morph_at(500));
    assert!(!shape.cross_type_morph_at(1_400));
    assert!(shape.cross_type_morph_at(1_900));
    assert!(!shape.cross_type_morph_at(2_400));
}

#[test]
fn bounce_action_settles_with_decaying_hops() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (40, 40), color: accent.primary, at: (200, 150)
bounce(target: a, duration: 1s, intensity: 100)
"#,
    );
    let track = timeline.world.tracks.get_id("a").expect("rect track");
    let y = |ms: u64| timeline.world.geometry(track).motion_offset.get(ms, [0.0, 0.0])[1];

    // restitution 0.6 ⇒ six visible hops filling the 1s window, so the first
    // airtime is 1000·(1-0.6)/(1-0.6⁶) ≈ 420ms: apex at 210, contact at 420.
    assert!(y(210) < -95.0, "first apex should reach ~100px up, got {}", y(210));
    assert!(y(420).abs() < 1.5, "first contact must return to rest, got {}", y(420));
    // Hop 2 keeps 0.6² of the height and 0.6 of the airtime.
    assert!(y(545) > -40.0 && y(545) < -30.0, "second apex should be ~36px, got {}", y(545));
    assert!(y(1000).abs() < 1.5, "the actor must finish where it started, got {}", y(1000));
    // A quarter into each parabolic half: rise gains 7/16 height,
    // fall loses only 1/16.
    assert!(y(52) < -35.0, "rising should be front-loaded, got {}", y(52));
    assert!(y(262) < -85.0, "falling should be back-loaded, got {}", y(262));
}

#[test]
fn bounce_restitution_stretches_the_series_to_the_duration() {
    let timeline = build_timeline(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (40, 40), color: accent.primary, at: (200, 150)
bounce(target: a, duration: 1s, intensity: 100, restitution: 0.9)
"#,
    );
    let track = timeline.world.tracks.get_id("a").expect("rect track");
    let y = |ms: u64| timeline.world.geometry(track).motion_offset.get(ms, [0.0, 0.0])[1];
    // A springier ball is still airborne at 900ms — the hop cap must not leave
    // it parked early — and it is home at the end of the duration.
    assert!(y(900) < -1.0, "0.9 restitution should still be bouncing, got {}", y(900));
    assert!(
        y(1000).abs() < 1.5,
        "the series should end on the rest position, got {}",
        y(1000)
    );
}

/// Action modifier validation must permit parameters declared by the action's
/// signature rather than rejecting them against a fixed modifier list.
#[test]
fn action_modifiers_are_tolerated_from_the_signature_not_a_literal_list() {
    let report = build(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (40, 40), color: accent.primary, at: (200, 150)
bounce(target: a, duration: 1s, intensity: 40, restitution: 0.7)
"#,
    );
    let noisy: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.message.contains("Unsupported modifier key"))
        .map(|d| d.message.clone())
        .collect();
    assert!(noisy.is_empty(), "declared modifiers warned: {noisy:?}");
}

#[test]
fn a_misspelled_action_modifier_still_warns() {
    let report = build(
        r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }
#0s
a: Rect, size: (40, 40), color: accent.primary, at: (200, 150)
bounce(a, duration: 1s, intensy: 40)
"#,
    );
    assert!(
        report.diagnostics.iter().any(|d| d.message.contains("intensy")),
        "a typo in an action modifier produced no diagnostic"
    );
}

/// Stroke-only shapes route an authored `color:` into `stroke_color` so the
/// rendered stroke reflects the authored color.
#[test]
fn stroke_only_shapes_inherit_an_authored_color_into_their_stroke() {
    for (ty, label) in [("Arrow", "arrow"), ("Line", "line")] {
        let source = format!(
            "config {{ colorscheme: \"editorial-dark\", canvas_size: (640, 360) }}\n\
             #0s\na: {ty}, from: (100, 100), to: (300, 200), color: accent.danger, at: (0, 0)\n"
        );
        let report = build(&source);
        let track = report.output.world.tracks.get_id("a").expect("track");
        let stroke = report.output.world.style(track).stroke_color.get(0, [0.0; 4]);
        let fill = report.output.world.style(track).color.get(0, [0.0; 4]);
        // Two absent tracks would match at the transparent default.
        assert!(fill != [0.0, 0.0, 0.0, 0.0], "{label}: no color track was built at all");
        assert_eq!(
            stroke, fill,
            "{label}: authored `color:` never reached stroke_color ({stroke:?} vs {fill:?})"
        );
    }
}

/// Plot actors must preserve an authored `opacity:` on their style track
/// rather than resetting opacity to 1.0.
#[test]
fn plot_actors_honour_an_authored_opacity() {
    for ty in ["Graph", "BarChart"] {
        let source = format!(
            "config {{ colorscheme: \"editorial-dark\", canvas_size: (640, 360) }}\n\
             #0s\ng: {ty}, size: (400, 300), values: {{1, 2, 3}}, x_domain: (-1, 1), \
             y_domain: (-1, 1), opacity: 0.05, at: (320, 180)\n"
        );
        let report = build(&source);
        let track = report.output.world.tracks.get_id("g").expect("plot track");
        let opacity = report.output.world.style(track).opacity.get(0, 99.0);
        assert!(
            (opacity - 0.05).abs() < 1e-6,
            "{ty} dropped the authored opacity (got {opacity})"
        );
    }
}

/// A morph re-declaration at a shared timestamp must sample prior state as its
/// starting value rather than adopting its own target value before the beat.
#[test]
fn a_redeclaration_starts_from_what_it_replaces_not_from_its_target() {
    let prelude = "config { canvas_size: (400, 300), duration: 3 }\n\
                   a: Ellipse, size: (60, 60), color: (1.0, 0.0, 0.0, 1.0), at: (100, 100)\n";
    let cases = [
        (
            "a morph on its own",
            "#1s\na: Rect, size: (60, 60), color: (0.0, 0.0, 1.0, 1.0), at: (100, 100) [500ms]\n",
        ),
        (
            "an instant assignment first",
            "#1s\na.color = (0.0, 1.0, 0.0, 1.0)\na: Rect, size: (60, 60), color: (0.0, 0.0, 1.0, 1.0), at: (100, 100) [500ms]\n",
        ),
        (
            "a timed assignment first",
            "#1s\na.color = (0.0, 1.0, 0.0, 1.0) [500ms]\na: Rect, size: (60, 60), color: (0.0, 0.0, 1.0, 1.0), at: (100, 100) [500ms]\n",
        ),
    ];

    for (label, tail) in cases {
        let timeline = build(&(prelude.to_string() + tail)).output;
        let track = timeline.world.get_id("a").unwrap_or_else(|| panic!("{label}: no track 'a'"));

        // The pre-stamp ellipse must not pick up the target's blue.
        assert_eq!(
            timeline
                .world
                .shape_or_default(track)
                .shape_type
                .get(999, crate::timeline::ShapeType::Rect),
            crate::timeline::ShapeType::Ellipse,
            "{label}: the frame before the morph already shows the target shape"
        );
        assert!(
            timeline.world.style(track).color.get(999, [0.0; 4])[2] < 0.01,
            "{label}: the pre-morph frame started from the target colour: {:?}",
            timeline.world.style(track).color.get(999, [0.0; 4])
        );
        assert_eq!(
            timeline
                .world
                .shape_or_default(track)
                .shape_type
                .get(1500, crate::timeline::ShapeType::Ellipse),
            crate::timeline::ShapeType::Rect,
            "{label}: the morph never reached its target shape"
        );
        assert!(
            timeline.world.style(track).color.get(1500, [0.0; 4])[2] > 0.99,
            "{label}: the colour morph did not finish: {:?}",
            timeline.world.style(track).color.get(1500, [0.0; 4])
        );
    }
}

/// An undated `.text =` assignment must fence the preceding interval so the
/// prior string does not cross-fade before its timestamp.
#[test]
fn an_undated_text_swap_holds_the_old_string_until_its_own_stamp() {
    let source = "\
config { canvas_size: (400, 300), duration: 3 }
t: Text, text: \"first\", font_size: 30, at: (100, 100)
#2s
t.text = \"second\"
";
    let timeline = build(source).output;
    let text_track = timeline.world.tracks.get_id("t").expect("text track");
    let text = timeline.world.text_or_default(text_track);

    for ms in [0u64, 500, 1000, 1999] {
        assert_eq!(
            text.text_content.get(ms, String::new()),
            "first",
            "the text swap leaked into the frame before its stamp at {ms}ms"
        );
        // An open segment is safe if both strings match; only different
        // endpoints trigger the renderer's cross-fade.
        if let Some((_, prev, found, _, _)) =
            text.text_content.as_ref().and_then(|track| track.interpolation_segment(ms))
        {
            assert_eq!(
                prev, found,
                "two different strings were interpolating at {ms}ms, before the swap is due"
            );
        }
    }

    assert_eq!(
        text.text_content.get(2000, String::new()),
        "second",
        "the swap did not take effect at its own stamp"
    );
}

/// Undated numeric assignments must act as instant step changes at their
/// timestamp rather than interpolating backward across the preceding gap.
#[test]
fn an_undated_numeric_assignment_is_a_step_not_a_backwards_ramp() {
    let source = "\
config { canvas_size: (400, 300), duration: 3 }
r: Rect, size: (40, 40), color: (1.0, 0.0, 0.0, 1.0), opacity: 1.0, at: (200, 200)
#2s
r.opacity = 0.0
";
    let timeline = build(source).output;
    let rect = timeline.world.tracks.get_id("r").expect("rect track");

    for ms in [0u64, 500, 1000, 1999] {
        assert_eq!(
            timeline.world.style(rect).opacity.get(ms, 0.0),
            1.0,
            "the rect was already fading at {ms}ms, two seconds before the assignment"
        );
    }
    assert_eq!(
        timeline.world.style(rect).opacity.get(2000, 1.0),
        0.0,
        "the step did not take effect at its own stamp"
    );
}

#[test]
fn gradient_paints_are_parsed_stamped_and_interpolated() {
    // Declaration seeds both paints; a dated assignment interpolates paint
    // and carries the shared gradient_extend/gradient_space settings.
    let source = r##"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

r: Rect, size: (200, 120), at: (320, 180), color: accent.primary,
  fill_gradient: linear(135, {hex_color("ff0000"), hex_color("00ff00")}),
  gradient_extend: "reflect"
s: Path, commands: {move_to(100, 300), line_to(500, 300)},
  stroke: accent.warning, stroke_width: 6, fill_opacity: 0.0,
  stroke_gradient: sweep(45, {hex_color("ffffff"), hex_color("888888"), hex_color("000000")})

#0s
r.fill_gradient = radial((0.5, 0.5), 0.6, {(0%, hex_color("ff0000")), (100%, hex_color("0000ff"))})
#1s
r.fill_gradient = radial((0.5, 0.5), 0.2, {(0%, hex_color("ff0000")), (100%, hex_color("0000ff"))}) [1s]
    "##;
    let timeline = build_clean(source);

    let paints_at = |time: f64| -> (
        Option<crate::timeline::GradientSpec>,
        Option<crate::timeline::GradientSpec>,
    ) {
        let mut found = (None, None);
        for vp in render_paths(&timeline, time) {
            if vp.fill_gradient.is_some() {
                found.0 = vp.fill_gradient.as_deref().cloned();
            }
            if vp.stroke_gradient.is_some() {
                found.1 = vp.stroke_gradient.as_deref().cloned();
            }
        }
        found
    };

    // The `[1s]` ramp runs 1s..2s: it holds 0.6 before it starts and lands on
    // 0.4 halfway through, which is what makes a painted ramp animatable.
    let early = paints_at(0.5).0.expect("declared ramp must be stamped early");
    match early.shape {
        crate::timeline::GradientShape::Radial { radius, .. } => {
            assert!((radius - 0.6).abs() < 1e-3, "ramp holds before its duration, got {radius}");
        },
        other => panic!("expected the radial ramp, got {other:?}"),
    }
    let (fill, stroke) = paints_at(1.5);
    let fill = fill.expect("the dated ramp must be stamped on the fill");
    match fill.shape {
        crate::timeline::GradientShape::Radial { center, radius } => {
            assert!((radius - 0.4).abs() < 1e-3, "ramp radius must lerp, got {radius}");
            assert!(
                (center[0] - 0.5).abs() < 1e-3 && (center[1] - 0.5).abs() < 1e-3,
                "center must hold at (0.5, 0.5), got {center:?}"
            );
        },
        other => panic!("expected the interpolated ramp to stay radial, got {other:?}"),
    }
    assert_eq!(fill.stops.len(), 2);
    assert_eq!(
        fill.stops[0].color,
        [1.0, 0.0, 0.0, 1.0],
        "a #rrggbb stop must resolve as a color, not fall back to gray"
    );
    assert_eq!(
        fill.extend,
        crate::timeline::GradientExtend::Reflect,
        "gradient_extend: must ride the stamp"
    );
    assert_eq!(fill.space, crate::timeline::GradientSpace::Oklab);

    // A three-color sweep spreads its stops evenly at 0, 0.5, 1.
    let stroke = stroke.expect("stroke_gradient: must be stamped on the stroke");
    let offsets: Vec<f32> = stroke.stops.iter().map(|s| s.offset).collect();
    assert_eq!(stroke.stops[1].color, [0.533_333_36, 0.533_333_36, 0.533_333_36, 1.0]);
    assert_eq!(offsets, vec![0.0, 0.5, 1.0], "unspaced stops spread evenly");
    assert!(
        matches!(
            stroke.shape,
            crate::timeline::GradientShape::Sweep { angle, .. } if (angle - 45.0).abs() < 1e-3
        ),
        "sweep angle must come through authored, got {:?}",
        stroke.shape
    );

    // Position the brush in the shape bounds; Vello must receive every stop.
    let brush = stroke.to_peniko(kurbo::Rect::new(100.0, 297.0, 500.0, 303.0), 1.0);
    assert_eq!(brush.stops.len(), 3);
    assert!(matches!(brush.kind, peniko::GradientKind::Sweep(_)));
}

#[test]
fn seamless_loop_lints_values_that_do_not_wrap() {
    // `seamless_loop` warns on different endpoint values (a jump on replay).
    let broken = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360), seamless_loop: true }

box: Rect, size: (100, 100), at: (200, 180), color: accent.primary
#0s
fade_in(target: box, duration: 200ms)
box.at = (200, 180)
#2s
box.at = (440, 180)
    "#;
    // Omit the entrance so visibility also matches at the seam.
    let seamless = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360), seamless_loop: true }

box: Rect, size: (100, 100), at: (200, 180), color: accent.primary, opacity: 1.0
#0s
box.at = (200, 180)
#1s
box.at = (440, 180)
#2s
box.at = (200, 180)
    "#;

    let codes = |source: &str| -> Vec<String> {
        build(source).diagnostics.iter().map(|d| d.code.to_string()).collect()
    };

    let broken_codes = codes(broken);
    assert!(
        broken_codes.iter().any(|c| c == "loop-not-seamless"),
        "a scene whose position does not wrap must warn, got {broken_codes:?}"
    );
    // The warning must name the offending property so the author can fix it.
    let warning = report_message(broken);
    assert!(
        warning.contains("`box.position`"),
        "warning should name `box.position`, got {warning}"
    );

    let seamless_codes = codes(seamless);
    assert!(
        !seamless_codes.iter().any(|c| c == "loop-not-seamless"),
        "a scene that returns to its start must not warn, got {seamless_codes:?}"
    );
}

/// A replay jump in camera zoom must also warn. `Camera::seam_pairs` supplies
/// the endpoints because camera state is outside the actor tracks.
#[test]
fn seamless_loop_lints_camera_axes() {
    let pushed = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360), seamless_loop: true }
box: Rect, size: (100, 100), at: (320, 180), color: accent.primary, opacity: 1.0
#0s
camera.zoom = 1.0
#1s
camera.zoom = 1.8
"#;
    let wrapped = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360), seamless_loop: true }
box: Rect, size: (100, 100), at: (320, 180), color: accent.primary, opacity: 1.0
#0s
camera.zoom = 1.0
camera.at = (0, 0)
#1s
camera.zoom = 1.8
camera.at = (60, 0)
#2s
camera.zoom = 1.0
camera.at = (0, 0)
"#;

    let warning = report_message(pushed);
    assert!(
        warning.contains("`camera.zoom`"),
        "a loop that ends pushed in must name the axis, got {warning}"
    );
    let quiet = report_message(wrapped);
    assert!(
        !quiet.contains("camera."),
        "a camera that returns to its start must not warn, got {quiet}"
    );
}

/// Scene variables animate outside actor property tracks, so an unclosed timed
/// assignment must warn at the seam too.
#[test]
fn seamless_loop_lints_unclosed_variable_tracks() {
    let unclosed = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360), seamless_loop: true }
box: Rect, size: (100, 100), at: (320, 180), color: accent.primary, opacity: 1.0
let phase = 0
#0s
phase += pi [2s]
"#;
    let closed = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360), seamless_loop: true }
box: Rect, size: (100, 100), at: (320, 180), color: accent.primary, opacity: 1.0
let phase = 0
#0s
phase = pi [2s, yoyo]
"#;

    let warning = report_message(unclosed);
    assert!(
        warning.contains("`phase`"),
        "an unclosed variable track must name the variable, got {warning}"
    );
    let quiet = report_message(closed);
    assert!(
        !quiet.contains("`phase`"),
        "a `yoyo` variable returns to its start and must not warn, got {quiet}"
    );
}

/// The text of the first `loop-not-seamless` warning for `source`.
fn report_message(source: &str) -> String {
    build(source)
        .diagnostics
        .iter()
        .find(|d| d.code == crate::diagnostics::DiagnosticCode::LoopNotSeamless)
        .map(|d| d.message.clone())
        .unwrap_or_default()
}

#[test]
fn settle_in_and_pop_in_ramp_scale_onto_the_authored_scale() {
    // Entrance scale is relative to the actor's authored target, not 1.
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

card: Rect, size: (120, 80), at: (200, 180), color: accent.primary
chip: Ellipse, size: (60, 60), at: (420, 180), color: accent.warning

#0.5s
settle_in(target: card, duration: 500ms)
#1s
pop_in(target: chip, duration: 500ms)
    "#;
    let report = build(source);
    assert!(
        report.diagnostics.is_empty(),
        "expected a clean build, got {:?}",
        report.diagnostics
    );
    let timeline = report.output;
    let read = |label: &str, prop: &str, ms: u64| property_or_default(&timeline, label, prop, ms);

    // settle-in: 0.5s..1.0s, scale 0.92 -> 1.0 relative to the sampled scale,
    // opacity 0 -> 1.
    let crate::timeline::PropertyValue::F32(scale_start) = read("card", "scale", 500) else {
        panic!("expected a numeric scale");
    };
    let crate::timeline::PropertyValue::F32(scale_end) = read("card", "scale", 1000) else {
        panic!("expected a numeric scale");
    };
    assert!(
        (scale_start - 0.92).abs() < 1e-3,
        "settle_in must start 8% under its resting scale, got {scale_start}"
    );
    assert!(
        (scale_end - 1.0).abs() < 1e-3,
        "the ramp must land back on the resting scale, got {scale_end}"
    );
    let crate::timeline::PropertyValue::F32(opacity_mid) = read("card", "opacity", 750) else {
        panic!("expected a numeric opacity");
    };
    assert!(
        opacity_mid > 0.0 && opacity_mid < 1.0,
        "settle_in must be mid-fade at the halfway point, got {opacity_mid}"
    );

    // `pop-in` starts at 60%; the `back` ease overshoots the target.
    let crate::timeline::PropertyValue::F32(pop_start) = read("chip", "scale", 1000) else {
        panic!("expected a numeric scale");
    };
    assert!(
        (pop_start - 0.6).abs() < 1e-3,
        "pop_in must start at 60% scale, got {pop_start}"
    );
    let mut max_scale = 0.0_f32;
    for ms in (1000..=1500).step_by(25) {
        let crate::timeline::PropertyValue::F32(v) = read("chip", "scale", ms) else {
            continue;
        };
        max_scale = max_scale.max(v);
    }
    assert!(max_scale > 1.0, "pop_in must overshoot past its target, peaked at {max_scale}");
}

#[test]
fn anticipate_inserts_a_counter_move_before_the_travel() {
    // `[anticipate: 100ms]` moves back 12% of the travel before the stamp.
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

dot: Ellipse, size: (40, 40), at: (200, 180), color: accent.primary

#0s
fade_in(target: dot, duration: 200ms)
#1s
move(target: dot, to: (200, 0), duration: 500ms, anticipate: 100ms)
    "#;
    let report = build(source);
    assert!(
        report.diagnostics.is_empty(),
        "expected a clean build, got {:?}",
        report.diagnostics
    );
    let timeline = report.output;
    let offset_at = |ms: u64| vec2_property(&timeline, "dot", "shift", ms).expect("Vec2 shift");

    let held = offset_at(900);
    let leaned = offset_at(950);
    let [hx, hy] = held;
    let [lx, ly] = leaned;
    assert!(
        lx < hx - 1.0,
        "the actor must lean back (negative x) before travelling +200: held {held:?}, leaned {leaned:?}"
    );
    assert!(
        (ly - hy).abs() < 1e-3,
        "the lean follows the travel axis only, got {held:?} -> {leaned:?}"
    );
    let at_start = offset_at(1000);
    assert!(
        at_start[0] < 0.0,
        "the move must begin from the leaned position, got {at_start:?}"
    );
    let landed = offset_at(1500);
    assert!(
        (landed[0] - 200.0).abs() < 1.0 && landed[1].abs() < 1e-3,
        "the travel must still land on the authored offset, got {landed:?}"
    );
}

#[test]
fn cli_defines_shadow_the_authored_let_defaults() {
    // `--set NAME=VALUE` replaces top-level `let` defaults before build resolution.
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

let label = "Default"
let tint = (1.0, 0.0, 0.0, 1.0)

t: Text, text: label, at: (200, 180), color: tint
u: Text, text: label, at: (200, 240)

#0s
fade_in(target: t, duration: 200ms)
    "#;
    let ast = parse(source);
    let namespaces = std::collections::HashMap::new();

    let defines = vec![
        ("label".to_string(), "\"Overridden\"".to_string()),
        ("tint".to_string(), "(0.0, 1.0, 0.0, 1.0)".to_string()),
    ];
    let options = crate::timeline::BuildOptions::default().with_defines(&defines);
    let report = Timeline::build_with_options(&ast, &namespaces, options);
    let owned: Vec<String> = report.diagnostics.iter().map(|d| format!("{:?}", d.code)).collect();
    assert!(
        owned.iter().all(|c| c.contains("NeverRevealed")),
        "the override must not introduce diagnostics, got {owned:?}"
    );
    let timeline = report.output;

    // Inspect resolved properties: applying overrides after the build walk is too late.
    let sampled = |label: &str, prop: &str| property_or_default(&timeline, label, prop, 0);
    assert_eq!(
        sampled("t", "text"),
        crate::timeline::PropertyValue::String("Overridden".to_string()),
        "`--set label` must reach text resolved during the walk"
    );
    assert_eq!(
        sampled("u", "text"),
        crate::timeline::PropertyValue::String("Overridden".to_string())
    );
    assert_eq!(
        sampled("t", "color"),
        crate::timeline::PropertyValue::Color([0.0, 1.0, 0.0, 1.0]),
        "`--set tint` must reach the fill"
    );
}

#[test]
fn beat_stamps_resolve_against_the_declared_tempo() {
    // Retiming `bpm` shifts `#2b` without editing the stamp.
    let source = |config: &str| {
        format!(
            r#"
config {{ colorscheme: "editorial-dark", canvas_size: (640, 360), {config} }}

box: Rect, size: (100, 100), at: (200, 180), color: accent.primary, opacity: 1.0
#0s
box.shift = (0, 0)
#2b
box.shift = (240, 0)
"#
        )
    };
    let shift_at = |config: &str, ms: u64| -> [f32; 2] {
        let report = build(&source(config));
        assert!(
            report
                .diagnostics
                .iter()
                .all(|d| d.code == crate::diagnostics::DiagnosticCode::NeverRevealed
                    || d.code == crate::diagnostics::DiagnosticCode::UnknownConfigKey
                    || d.code == crate::diagnostics::DiagnosticCode::InvalidConfigValue),
            "unexpected diagnostics: {:?}",
            report.diagnostics
        );
        vec2_property(&report.output, "box", "shift", ms).expect("Vec2 shift")
    };

    // 60 bpm: two beats is exactly two seconds, so the move has not started at
    // 1999 ms and has landed by 2000 ms.
    assert_eq!(shift_at("bpm: 60", 1999), [0.0, 0.0]);
    assert_eq!(shift_at("bpm: 60", 2000), [240.0, 0.0]);
    // 120 bpm is the documented default, so the same stamp lands at one second.
    assert_eq!(shift_at("bpm: 120", 1000), [240.0, 0.0]);
    assert_eq!(shift_at("", 1000), [240.0, 0.0], "no bpm means the default tempo");
    assert_eq!(shift_at("bpm: 120", 999), [0.0, 0.0]);
}

/// `icon: "check"` must expand to exactly the `Path` geometry an equivalent
/// hand-written `commands:` list produces — the whole contract of the property.
#[test]
fn icon_property_expands_to_commands_geometry() {
    // `check`'s bundled path data is `M20 6 9 17l-5-5`, which the shared
    // SVG parser lowers to move_to(20,6) + implicit line_to(9,17) +
    // relative line_to(4,12).
    let source = r#"
        config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

        p_icon: Path, icon: "check", at: (100, 100)
        p_manual: Path,
          commands: {move_to(20, 6), line_to(9, 17), line_to(4, 12)},
          at: (300, 100)
    "#;
    let report = build(source);

    let geometry = |label: &str| -> Vec<kurbo::PathEl> {
        let track = report.output.world.get_id(label).unwrap_or_else(|| panic!("no track {label}"));
        let paths = report
            .output
            .world
            .shape_or_default(track)
            .evaluate_vector_paths_value(report.output.world.style(track), 0);
        let mut elements = Vec::new();
        for vp in paths {
            elements.extend(vp.path.elements().iter().copied());
        }
        elements
    };

    let from_icon = geometry("p_icon");
    let from_manual = geometry("p_manual");
    assert!(!from_icon.is_empty(), "`icon: \"check\"` produced no path geometry at all");
    assert_eq!(
        from_icon, from_manual,
        "`icon: \"check\"` geometry must match the hand-written commands list"
    );
}

/// An unknown icon name must warn (naming close candidates) rather than draw
/// nothing in silence.
#[test]
fn unknown_icon_warns() {
    let source = r#"
        config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

        p: Path, icon: "nope", at: (100, 100)
    "#;
    let report = build(source);

    let warned = report.diagnostics.iter().find(|d| {
        d.code == crate::diagnostics::DiagnosticCode::InvalidPropertyValue
            && d.message.contains("nope")
    });
    assert!(
        warned.is_some(),
        "unknown `icon` value must emit an InvalidPropertyValue warning; got {:?}",
        report.diagnostics
    );
}

#[test]
fn an_authored_scale_reaches_the_transform() {
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

box: Rect, size: (20, 20), at: (200, 180), color: accent.primary, scale: 4.0
half: Rect, size: (20, 20), at: (400, 180), color: accent.primary, scale: 0.5
plain: Rect, size: (20, 20), at: (500, 180), color: accent.primary

#0s
fade_in(target: box, duration: 200ms)
"#;
    let report = build(source);
    let timeline = report.output;

    let scale_of = |label: &str| f32_property(&timeline, label, "scale", 0);
    assert_eq!(scale_of("box"), Some(4.0), "authored scale must land");
    assert_eq!(scale_of("half"), Some(0.5), "a shrink must land too");
    assert_eq!(
        scale_of("plain"),
        None,
        "an actor that never authors scale gets no track, and renders at the 1.0 default"
    );
}

#[test]
fn move_along_bakes_arc_length_keyframes_onto_the_route() {
    // Route progress uses arc length; uniform Bézier parameters vary speed.
    let source = r#"
config { colorscheme: "editorial-dark", canvas_size: (640, 360) }

dot: Ellipse, size: (20, 20), at: (100, 100), color: accent.primary, opacity: 1.0

#0s
dot.at = (100, 100)
#0.5s
move(target: dot, along: {move_to(100, 100), line_to(500, 100)}, duration: 2s)
"#;
    let timeline = build_clean(source);

    let track = timeline.world.tracks.get_id("dot").unwrap();
    let at = |ms: u64| vec2_property(&timeline, "dot", "position", ms).expect("position");

    // The 2 s run starts at 0.5 s. Half the 400-unit route lands at x = 300.
    let mid = at(1500);
    assert!(
        (mid[0] - 300.0).abs() < 6.0,
        "the halfway sample must sit at the half-length point, got {mid:?}"
    );
    let end = at(2500);
    assert!(
        (end[0] - 500.0).abs() < 2.0 && (end[1] - 100.0).abs() < 2.0,
        "the route's end must be reached, got {end:?}"
    );
    // Keyframed densely enough that a curve route reads as smooth.
    assert!(
        timeline
            .world
            .geometry(track)
            .position
            .as_ref()
            .map(|t| t.keyframes.len())
            .unwrap_or(0)
            > 8,
        "the route must be baked into many samples"
    );
}

#[test]
fn draw_in_by_word_steps_through_the_words() {
    // `by: word` reveals whole words by step; the default types characters.
    let build_variant = |extra: &str| {
        let source = format!(
            r#"
config {{ colorscheme: "editorial-dark", canvas_size: (640, 360) }}

line: Text, text: "aa bb cc dd", at: (320, 180), font_size: 40
#0s
draw_in(target: line, duration: 4s{extra})
"#
        );
        build_clean(&source)
    };
    let progress_at = |timeline: &crate::timeline::Timeline, ms: u64| -> f32 {
        let track = timeline.world.tracks.get_id("line").unwrap();
        timeline.world.text_or_default(track).char_progress.get(ms, 1.0)
    };

    let words = build_variant(", by: word");
    let id = words.world.get_id("line").unwrap();
    let text = words.world.text_or_default(id);
    for (ms, count) in [(1500, 2), (1600, 2), (2500, 3), (4000, 4)] {
        let paths = text.evaluate_paths(words.world.style(id), ms);
        let indices: Vec<_> = paths.iter().map(|glyph| glyph.word_idx).collect();
        let expected: Vec<_> = (0..count).flat_map(|word| [word, word]).collect();
        assert_eq!(indices, expected, "{ms}ms");
    }

    // The typewriter inherits the entrance `expo-out`: 25% of the time
    // reveals about 82% of the characters.
    let chars = build_variant("");
    let mid = progress_at(&chars, 1000);
    assert!(
        mid > 0.7 && mid < 0.95,
        "the default reveal is a smooth ramp under expo_out, got {mid}"
    );
    assert!(
        progress_at(&chars, 200) < 0.35,
        "and it must still start sparse, got {}",
        progress_at(&chars, 200)
    );
}

#[test]
fn pre_keyframe_actor_declaration_has_decl_span_and_explicit_warning() {
    let source = "box: Rect, size: (100, 100)\n\n#1s\nbox.at = (200, 200)\n";
    let mut ast = parse(source);
    if let crate::ast::Stmt::ActorDecl { span, .. } = &mut ast[0] {
        *span = Some(animatix_syntax::ast::Span::new(1, 1, 1, 27));
    }
    let report = build_ast(&ast);

    let track = report.output.world.tracks.get_id("box").expect("box track must exist");
    let span = report
        .output
        .world
        .decl_span(track)
        .copied()
        .expect("track must preserve its declaration span");
    assert_eq!(span.start_line, 1, "declaration starts on line 1");

    let diag = report
        .diagnostics
        .iter()
        .find(|d| {
            d.code == crate::diagnostics::DiagnosticCode::NeverRevealed
                && d.location.subject.as_deref() == Some("box")
        })
        .expect("must emit NeverRevealed for pre-keyframe actor without entrance action");

    assert_eq!(diag.location.line, Some(1), "diagnostic must carry the declaration line");
    assert_eq!(diag.location.column, Some(1), "diagnostic must carry the declaration column");
    assert!(
        diag.message.contains("implicit `opacity: 0.0`"),
        "diagnostic message must explain the implicit opacity default: {}",
        diag.message
    );
    assert!(
        diag.message.contains("opacity: 1.0"),
        "diagnostic message must advise how to make it visible from the start: {}",
        diag.message
    );
}

#[test]
fn pre_keyframe_actor_with_explicit_opacity_assignment_does_not_warn_never_revealed() {
    let source = "box: Rect, size: (100, 100)\n\n#1s\nbox.opacity = 1.0\n";
    let report = build(source);

    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == crate::diagnostics::DiagnosticCode::NeverRevealed
                && d.location.subject.as_deref() == Some("box")),
        "subsequent opacity assignment must count as a reveal: {:?}",
        report.diagnostics
    );
}

#[test]
fn unary_minus_on_dotted_path_resolves_in_graph_domain() {
    let source = "let geo = Geo { y_hi: 1.75 }\ng: Graph, size: (400, 300), x_domain: (-5, 5), y_domain: (-geo.y_hi, geo.y_hi)";
    let timeline = build_clean(source);
    match timeline.env().get("g_y_domain") {
        Some(Value::Vec2([min, max])) => {
            assert_eq!([min, max], [-1.75, 1.75]);
        },
        other => panic!("expected Vec2([-1.75, 1.75]) for g_y_domain, got {other:?}"),
    }
}

#[test]
fn unary_minus_on_imported_module_path_resolves_in_graph_domain() {
    let dir = crate::test_support::temp_dir("geo-import");
    std::fs::write(dir.path().join("geo.amx"), "pub let y_hi = 1.75\n").expect("write geo");
    let scene_path = dir.path().join("scene.amx");
    std::fs::write(
        &scene_path,
        "import \"./geo.amx\" as geo\ng: Graph, opacity: 1.0, size: (400, 300), x_domain: (-5, 5), y_domain: (-geo::y_hi, geo::y_hi)\n",
    )
    .expect("write scene");
    let mut graph = animatix_syntax::module::ModuleGraph::new();
    let program = graph.load_program(&scene_path).expect("program loads");
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        without_content_lints(&report.diagnostics).next().is_none(),
        "diagnostics: {:?}",
        report.diagnostics
    );
    match report.output.env().get("g_y_domain") {
        Some(Value::Vec2([min, max])) => {
            assert_eq!([min, max], [-1.75, 1.75]);
        },
        other => panic!("expected Vec2([-1.75, 1.75]) for g_y_domain, got {other:?}"),
    }
}

#[test]
fn gradients_use_named_arguments_and_function_return_values() {
    let source = r##"
fn paint(angle: Num) { linear(stops: {hex_color("ff0000"), hex_color("0000ff")}, angle: angle) }
let fill = paint(75)
#0s
r: Rect, size: (100, 60), fill_gradient: fill
"##;
    let timeline = build_clean(source);
    let paths = render_paths(&timeline, 0.0);
    let gradient = paths
        .iter()
        .find_map(|path| path.fill_gradient.as_deref())
        .expect("gradient paint");
    assert_eq!(gradient.stops.len(), 2);
    assert!(
        matches!(gradient.shape, crate::renderer::types::GradientShape::Linear { angle } if angle == 75.0)
    );
}

#[test]
fn stroked_path_with_fill_gradient_keeps_fill_opacity() {
    let source = r##"
#0s
hull: Path,
  commands: {move_to(0, 0), line_to(100, 0), line_to(100, 40), close()},
  fill_gradient: linear(90, {#2c3e55, #131d29}),
  stroke: #47607a,
  stroke_width: 1.5
"##;
    let timeline = build_clean(source);
    let paths = render_paths(&timeline, 0.0);
    let hull = paths.first().expect("path should emit geometry");
    assert!(
        hull.fill.is_some(),
        "Path with authored fill_gradient and stroke must keep non-zero fill_opacity"
    );
    assert!(hull.fill_gradient.is_some(), "fill_gradient must be stamped on the path");
    assert!(hull.stroke.is_some(), "stroke must remain active");
}

#[test]
fn shared_timestamp_morph_holds_pre_start_geometry_and_fences_instant_redecl() {
    let delayed_morph = build_clean(
        r#"
#0s
shape: Circle, radius: 40, at: (200, 180)
#1s
shape: Rect, size: (120, 80), at: (200, 180) [500ms, delay: 500ms]
"#,
    );
    let id = delayed_morph.world().get_id("shape").expect("shape id");
    let shape = delayed_morph.world().shape(id).expect("shape tracks");

    assert_eq!(
        shape.shape_type.get(0, crate::timeline::ShapeType::Rect),
        crate::timeline::ShapeType::Ellipse
    );
    assert_eq!(
        shape.shape_type.get(1499, crate::timeline::ShapeType::Rect),
        crate::timeline::ShapeType::Ellipse
    );
    assert!(
        !shape.cross_type_morph_at(1500),
        "exact morph start boundary must render endpoint primitive"
    );
    assert!(shape.cross_type_morph_at(1750), "mid-morph must report active cross-type morph");
    assert_eq!(
        shape.shape_type.get(2000, crate::timeline::ShapeType::Ellipse),
        crate::timeline::ShapeType::Rect
    );

    let instant_redecl = build_clean(
        r#"
#0s
shape: Circle, radius: 40, at: (200, 180)
#1s
shape: Rect, size: (120, 80), at: (200, 180)
"#,
    );
    let id = instant_redecl.world().get_id("shape").expect("shape id");
    let shape = instant_redecl.world().shape(id).expect("shape tracks");

    assert_eq!(
        shape.shape_type.get(999, crate::timeline::ShapeType::Rect),
        crate::timeline::ShapeType::Ellipse
    );
    assert!(!shape.cross_type_morph_at(999));
    assert!(!shape.cross_type_morph_at(1000));
    assert_eq!(
        shape.shape_type.get(1000, crate::timeline::ShapeType::Ellipse),
        crate::timeline::ShapeType::Rect
    );
}
