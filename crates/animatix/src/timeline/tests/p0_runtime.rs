//! Integration tests for P0 Engine Runtime semantics:
//! - R1.1: Relative-end keyframes (`#>`, `#>Ns`, `#>-Ns`) in host timeline,
//!   reusable plans, and multi-scene composition `play` resolution.
//! - R1.2: Auto-derived `duration` + `config { tail }` + `config { duration: Ns }`.
//! - R1.3 & R2.2: Bare easing, `config { ease, bg, canvas }`, and block-level
//!   `[dur, ease]` timing defaults.
//! - R2.3 runtime: string interpolation and `{{` / `}}` literal brace unescaping.

use std::collections::HashMap;

use super::support::{build, build_clean, build_ignoring_warnings, parse, text_at};
use super::*;
use crate::composition::Composition;
use crate::diagnostics::DiagnosticCode;

#[test]
fn relative_end_keyframe_prd_example_a_exact_timestamps() {
    let source = r#"
config { canvas: (640, 360) }

#0s
coil: Rect, size: (80, 80), at: (100, 180), color: accent.primary

#>0.7s
coil.at = (240, 180) [0.85s, in_out]

#>0.6s
coil.at = (420, 180) [0.95s, in_out]

#>
coil.opacity = 0.4 [0.3s, out]
"#;
    let timeline = build_clean(source);
    let coil = timeline.world.tracks.get_id("coil").expect("coil track");

    // `#0s` decl -> `prev_block_max_end = 0ms`
    // `#>0.7s` -> 700ms, `[0.85s]` -> ends at 1550ms
    // `#>0.6s` -> 2150ms, `[0.95s]` -> ends at 3100ms
    // `#>` -> 3100ms, `[0.3s]` -> ends at 3400ms
    let pos_times: Vec<u64> = timeline
        .world
        .geometry(coil)
        .position
        .as_ref()
        .expect("position track")
        .keyframes
        .keys()
        .copied()
        .collect();
    assert!(pos_times.contains(&700), "expected start keyframe at 700ms, got: {pos_times:?}");
    assert!(pos_times.contains(&1550), "expected end keyframe at 1550ms, got: {pos_times:?}");
    assert!(
        pos_times.contains(&2150),
        "expected start keyframe at 2150ms, got: {pos_times:?}"
    );
    assert!(pos_times.contains(&3100), "expected end keyframe at 3100ms, got: {pos_times:?}");

    let opacity_times: Vec<u64> = timeline
        .world
        .style(coil)
        .opacity
        .as_ref()
        .expect("opacity track")
        .keyframes
        .keys()
        .copied()
        .collect();
    assert!(
        opacity_times.contains(&3100) && opacity_times.contains(&3400),
        "expected opacity animation 3100..3400ms, got: {opacity_times:?}"
    );
    assert!(
        (timeline.playback_duration_seconds() - 3.4).abs() < 1e-6,
        "expected auto playback duration 3.4s, got {}",
        timeline.playback_duration_seconds()
    );
}

#[test]
fn relative_end_keyframe_negative_overlap_and_zero_clamp() {
    let overlap_source = r#"
config { canvas: (640, 360) }

#0s
a: Rect, size: (60, 60), at: (100, 180), color: accent.primary
b: Rect, size: (60, 60), at: (100, 260), color: accent.secondary
a.at = (250, 180) [1s]

#>-0.2s
b.at = (250, 260) [0.5s]
"#;
    let timeline = build_clean(overlap_source);
    let b = timeline.world.tracks.get_id("b").expect("b track");
    let pos_times: Vec<u64> = timeline
        .world
        .geometry(b)
        .position
        .as_ref()
        .expect("b position")
        .keyframes
        .keys()
        .copied()
        .collect();
    assert!(
        pos_times.contains(&800) && pos_times.contains(&1300),
        "expected overlapped animation 800..1300ms, got: {pos_times:?}"
    );

    // Negative offset past 0s warns and clamps to 0s.
    let clamp_source = r#"
config { canvas: (640, 360) }

#0s
a: Rect, size: (60, 60), at: (100, 180), color: accent.primary
a.at = (200, 180) [0.5s]

#>-2s
a.opacity = 0.5 [0.4s]
"#;
    let (clamped, diagnostics) = build_ignoring_warnings(clamp_source);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidModifierValue && d.message.contains("0s")),
        "expected negative-clamp warning mentioning 0s, got: {diagnostics:?}"
    );
    let a = clamped.world.tracks.get_id("a").expect("a track");
    let opacity_times: Vec<u64> = clamped
        .world
        .style(a)
        .opacity
        .as_ref()
        .expect("a opacity")
        .keyframes
        .keys()
        .copied()
        .collect();
    assert!(
        opacity_times.contains(&0) && opacity_times.contains(&400),
        "expected clamped animation 0..400ms, got: {opacity_times:?}"
    );
}

#[test]
fn relative_end_keyframe_tracks_previous_block_not_global_max() {
    let source = r#"
config { canvas: (640, 360) }

#0s
ambient: Rect, size: (40, 40), at: (40, 40), color: accent.primary
actor: Rect, size: (60, 60), at: (100, 180), color: accent.secondary
ambient.at = (600, 40) [10s]

#1s
actor.at = (250, 180) [0.5s]

#>0.2s
actor.opacity = 0.3 [0.4s]
"#;
    let timeline = build_clean(source);
    let actor = timeline.world.tracks.get_id("actor").expect("actor track");
    let opacity_times: Vec<u64> = timeline
        .world
        .style(actor)
        .opacity
        .as_ref()
        .expect("actor opacity")
        .keyframes
        .keys()
        .copied()
        .collect();
    // `#1s` ended at 1500ms, so `#>0.2s` starts at 1700ms (NOT 10200ms).
    assert!(
        opacity_times.contains(&1700) && opacity_times.contains(&2100),
        "expected `#>0.2s` to start at 1700ms (after `#1s` block), got: {opacity_times:?}"
    );
}

#[test]
fn relative_end_keyframe_and_block_defaults_work_inside_reusable_plans_and_retime() {
    let source = r#"
config { canvas: (640, 360) }

#0s
dot: Rect, size: (40, 40), at: (100, 180), color: accent.primary

let beat = #{
    #0s [0.5s, in_out]
    dot.at = (260, 180)

    #>0.25s [0.5s, out]
    dot.opacity = 0.25
}

#1s
stretch(beat, 2)
"#;
    let timeline = build_clean(source);
    let dot = timeline.world.tracks.get_id("dot").expect("dot track");

    // Local plan: 0..500ms position (`in_out`), then 750..1250ms opacity (`out`).
    // Retimed x2 at `#1s`:
    //   position: 1000..2000ms with `EaseInOut`
    //   opacity:  2500..3500ms with `EaseOut`
    let pos_times: Vec<u64> = timeline
        .world
        .geometry(dot)
        .position
        .as_ref()
        .expect("dot position")
        .keyframes
        .keys()
        .copied()
        .collect();
    assert!(
        pos_times.contains(&1000) && pos_times.contains(&2000),
        "expected retimed position 1000..2000ms, got: {pos_times:?}"
    );
    assert_eq!(
        timeline.world.property_keyframe_easing(dot, ActorField::Position, 2000),
        Some(Easing::EaseInOut)
    );

    let opacity_times: Vec<u64> = timeline
        .world
        .style(dot)
        .opacity
        .as_ref()
        .expect("dot opacity")
        .keyframes
        .keys()
        .copied()
        .collect();
    assert!(
        opacity_times.contains(&2500) && opacity_times.contains(&3500),
        "expected retimed `#>` opacity 2500..3500ms, got: {opacity_times:?}"
    );
    assert_eq!(
        timeline.world.property_keyframe_easing(dot, ActorField::Opacity, 3500),
        Some(Easing::EaseOut)
    );
}

#[test]
fn relative_end_keyframe_in_composition_play_and_tail_duration() {
    let source = r#"
config { canvas: (640, 360) }

# Intro
config { tail: 0.5s }
#0s
hero: Rect, size: (100, 100), at: (120, 180), color: accent.primary
hero.at = (320, 180) [1s]
#>0.2s
play Finale [fade, 0.5s]

# Finale
config { duration: 2s }
#0s
outro: Rect, size: (100, 100), at: (320, 180), color: accent.secondary
"#;
    let ast = parse(source);
    let report = Composition::build_with_options(&ast, &HashMap::new(), BuildOptions::default());
    assert!(
        report.diagnostics.iter().all(|d| !d.is_error()),
        "unexpected composition build errors: {:?}",
        report.diagnostics
    );
    let comp = report.output;
    assert_eq!(comp.playback_order(), &["Intro", "Finale"]);

    // Intro has hero.at [1s] (1.0s), then `#>0.2s` at 1.2s (max_authored_marker_ms = 1200ms)
    // plus `tail: 0.5s` => 1.7s playback duration (and Finale explicitly 2.0s via `duration: 2s`).
    let intro = comp.scenes.get("Intro").expect("Intro scene");
    let finale = comp.scenes.get("Finale").expect("Finale scene");
    assert!(
        (intro.duration_s - 1.7).abs() < 1e-6,
        "expected Intro duration 1.7s (1.2s marker + 0.5s tail), got {}",
        intro.duration_s
    );
    assert_eq!(finale.explicit_duration_s, Some(2.0));
    assert!((finale.duration_s - 2.0).abs() < 1e-6);
}

#[test]
fn config_auto_duration_tail_and_duration_literal() {
    // 1. Auto-derived duration without explicit duration or tail.
    let auto_tl = build_clean(
        r#"
config { canvas: (640, 360) }
#0s
r: Rect, size: (80, 80), at: (100, 180), color: accent.primary
r.at = (400, 180) [1.2s]
"#,
    );
    assert_eq!(auto_tl.declared_duration_seconds(), None);
    assert_eq!(auto_tl.tail_seconds(), None);
    assert!((auto_tl.playback_duration_seconds() - 1.2).abs() < 1e-6);

    // 2. `tail: 0.5s` extends auto-derived playback duration without affecting `duration_seconds()`.
    let tail_tl = build_clean(
        r#"
config { canvas: (640, 360), tail: 0.5s }
#0s
r: Rect, size: (80, 80), at: (100, 180), color: accent.primary
r.at = (400, 180) [1.2s]
"#,
    );
    assert_eq!(tail_tl.declared_duration_seconds(), None);
    assert_eq!(tail_tl.tail_seconds(), Some(0.5));
    assert!((tail_tl.duration_seconds() - 1.2).abs() < 1e-6);
    assert!((tail_tl.playback_duration_seconds() - 1.7).abs() < 1e-6);

    // 3. Explicit `duration: 3s` accepts duration literal and overrides `tail`.
    let explicit_tl = build_clean(
        r#"
config { canvas: (640, 360), duration: 3s, tail: 0.5s }
#0s
r: Rect, size: (80, 80), at: (100, 180), color: accent.primary
r.at = (400, 180) [1.2s]
"#,
    );
    assert_eq!(explicit_tl.declared_duration_seconds(), Some(3.0));
    assert!((explicit_tl.playback_duration_seconds() - 3.0).abs() < 1e-6);

    // 4. Negative `tail` emits `InvalidConfigValue`.
    let (_, diags) = build_ignoring_warnings(
        r#"
config { canvas: (640, 360), tail: -1s }
#0s
r: Rect, size: (80, 80), at: (100, 180), color: accent.primary
"#,
    );
    assert!(
        diags.iter().any(|d| d.code == DiagnosticCode::InvalidConfigValue
            && d.location.subject.as_deref() == Some("tail")),
        "expected InvalidConfigValue for negative tail, got: {diags:?}"
    );
}

#[test]
fn config_bg_canvas_and_ease_semantics() {
    // `bg` wins over `colorscheme` regardless of order in the config block.
    let bg_first = build_clean(
        r#"
config { bg: #202c39, colorscheme: "editorial-dark", canvas: (640, 360) }
#0s
r: Rect, size: (40, 40), at: (100, 100), color: accent.primary
"#,
    );
    let bg_second = build_clean(
        r#"
config { colorscheme: "editorial-dark", bg: #202c39, canvas: (640, 360) }
#0s
r: Rect, size: (40, 40), at: (100, 100), color: accent.primary
"#,
    );
    let expected = [
        0x20 as f32 / 255.0,
        0x2c as f32 / 255.0,
        0x39 as f32 / 255.0,
        1.0,
    ];
    for (label, tl) in [("bg first", &bg_first), ("bg second", &bg_second)] {
        assert_eq!(tl.canvas_size, Some((640, 360)), "{label}: canvas alias");
        let actual = tl.background_color.evaluate(0);
        for ch in 0..4 {
            assert!(
                (actual[ch] - expected[ch]).abs() < 1e-4,
                "{label}: bg channel {ch} mismatch: actual={actual:?}, expected={expected:?}"
            );
        }
    }

    // `bg` accepts colorscheme palette tokens too.
    let token_bg = build_clean(
        r#"
config { colorscheme: "editorial-dark", bg: surface.primary, canvas: (640, 360) }
#0s
r: Rect, size: (40, 40), at: (100, 100), color: accent.primary
"#,
    );
    assert_eq!(
        token_bg.background_color.evaluate(0),
        token_bg.colorscheme.color("surface.primary").expect("surface.primary token")
    );

    // Invalid `bg` emits `InvalidConfigValue`.
    let (_, bg_diags) = build_ignoring_warnings(
        r#"
config { bg: 42, canvas: (640, 360) }
#0s
r: Rect, size: (40, 40), at: (100, 100), color: accent.primary
"#,
    );
    assert!(
        bg_diags.iter().any(|d| d.code == DiagnosticCode::InvalidConfigValue
            && d.location.subject.as_deref() == Some("bg")),
        "expected InvalidConfigValue for invalid bg, got: {bg_diags:?}"
    );

    // `config { ease: in_out }` becomes the scene default for timed assignments
    // while explicit `[1s, linear]` still overrides it.
    let ease_tl = build_clean(
        r#"
config { canvas: (640, 360), ease: in_out }
#0s
a: Rect, size: (60, 60), at: (100, 180), color: accent.primary
b: Rect, size: (60, 60), at: (100, 260), color: accent.secondary
#0.5s
a.at = (300, 180) [1s]
b.at = (300, 260) [1s, linear]
"#,
    );
    let a = ease_tl.world.tracks.get_id("a").expect("a track");
    let b = ease_tl.world.tracks.get_id("b").expect("b track");
    assert_eq!(
        ease_tl.world.property_keyframe_easing(a, ActorField::Position, 1500),
        Some(Easing::EaseInOut)
    );
    assert_eq!(
        ease_tl.world.property_keyframe_easing(b, ActorField::Position, 1500),
        Some(Easing::Linear)
    );
}

#[test]
fn block_timing_defaults_inheritance_overrides_and_non_timed_exclusions() {
    let source = r#"
config { canvas: (640, 360), ease: linear }

#0s
a: Rect, size: (60, 60), at: (100, 100), color: accent.primary
b: Rect, size: (60, 60), at: (100, 180), color: accent.secondary
c: Rect, size: (60, 60), at: (100, 260), color: accent.warning, opacity: 0.0
caption: Text, text: "Before", at: (320, 40)
snap_caption: Text, text: "Before", at: (320, 70)

#0.25s [1.75s, in_out]
// First-time actor declaration in a timed block does NOT inherit block duration.
fresh: Rect, size: (40, 40), at: (500, 100), color: accent.success
// Untimed assignment inherits `[1.75s, in_out]`.
a.at = (320, 100)
// `[0s]` forces instant snap.
b.at = (320, 180) [0s]
// `[out]` overrides easing while inheriting `1.75s`.
b.opacity = 0.5 [out]
// Action inherits block duration + easing.
fade_in(target: c)
// Text assignment inside a timed block inherits cleanly without errors,
// and `[0s]` snaps immediately.
caption.text = "After"
snap_caption.text = "Instant" [0s]
// `persist` must NOT inherit block duration (zero PersistIgnoresDuration warning).
persist(target: a)
"#;
    let report = build(source);
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.code != DiagnosticCode::PersistIgnoresDuration && !d.is_error()),
        "block defaults must not trigger errors or PersistIgnoresDuration, got: {:?}",
        report.diagnostics
    );
    let tl = report.output;
    let a = tl.world.tracks.get_id("a").expect("a");
    let b = tl.world.tracks.get_id("b").expect("b");
    let c = tl.world.tracks.get_id("c").expect("c");

    // `a.at` animated 250..2000ms with EaseInOut.
    assert_eq!(
        tl.world.property_keyframe_easing(a, ActorField::Position, 2000),
        Some(Easing::EaseInOut)
    );
    // `b.at` snapped at 250ms (`[0s]`).
    let b_pos_times: Vec<u64> = tl
        .world
        .geometry(b)
        .position
        .as_ref()
        .expect("b position")
        .keyframes
        .keys()
        .copied()
        .collect();
    assert!(!b_pos_times.contains(&2000), "`[0s]` must prevent block duration inheritance");
    assert!(b_pos_times.contains(&250));
    // `b.opacity` inherited 1750ms duration with overridden `EaseOut`.
    assert_eq!(
        tl.world.property_keyframe_easing(b, ActorField::Opacity, 2000),
        Some(Easing::EaseOut)
    );
    // `fade_in(target: c)` inherited 1750ms duration and `EaseInOut`.
    assert_eq!(
        tl.world.property_keyframe_easing(c, ActorField::Opacity, 2000),
        Some(Easing::EaseInOut)
    );
    assert_eq!(text_at(&tl, "caption", 2000), "After");
    assert_eq!(text_at(&tl, "snap_caption", 250), "Instant");
}

#[test]
fn bare_easing_lands_exact_curves_on_tracks() {
    let source = r#"
config { canvas: (640, 360) }
#0s
a: Rect, size: (40, 40), at: (100, 80), color: accent.primary
b: Rect, size: (40, 40), at: (100, 150), color: accent.primary
c: Rect, size: (40, 40), at: (100, 220), color: accent.primary
d: Rect, size: (40, 40), at: (100, 290), color: accent.primary

#0.5s
a.at = (300, 80) [1.5s, in_out]
b.at = (300, 150) [1s, out]
c.at = (300, 220) [0.8s, in]
d.at = (300, 290) [1s, linear]
"#;
    let tl = build_clean(source);
    for (name, end_ms, expected) in [
        ("a", 2000, Easing::EaseInOut),
        ("b", 1500, Easing::EaseOut),
        ("c", 1300, Easing::EaseIn),
        ("d", 1500, Easing::Linear),
    ] {
        let id = tl.world.tracks.get_id(name).expect(name);
        assert_eq!(
            tl.world.property_keyframe_easing(id, ActorField::Position, end_ms),
            Some(expected),
            "actor `{name}` expected {expected:?} at {end_ms}ms"
        );
    }
}

#[test]
fn string_interpolation_and_double_brace_unescape_end_to_end() {
    let source = r#"
config { canvas: (640, 360) }

#0s
let pitch = 45
let val = 3.14159
let c = 3
t1: Text, text: "View elevation {pitch}°", at: (320, 80)
t2: Text, text: "val = {val:.1}", at: (320, 140)
t3: Text, text: "a = {{b}} + {c}", at: (320, 200)
t4: Text, text: "just {{braces}}", at: (320, 260)
"#;
    let report = build(source);
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.code != DiagnosticCode::UnsupportedFormatSpecifier && !d.is_error()),
        "expected clean interpolation and brace unescaping, got: {:?}",
        report.diagnostics
    );
    let tl = report.output;
    assert_eq!(text_at(&tl, "t1", 0), "View elevation 45°");
    assert_eq!(text_at(&tl, "t2", 0), "val = 3.1");
    assert_eq!(text_at(&tl, "t3", 0), "a = {b} + 3");
    assert_eq!(text_at(&tl, "t4", 0), "just {braces}");
}
