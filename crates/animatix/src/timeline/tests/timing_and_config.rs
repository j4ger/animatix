//! Integration tests for timeline timing, config, modifiers, and interpolation:
//! - Relative-end keyframes (`#>`, `#>Ns`, `#>-Ns`) in host timelines,
//!   reusable plans, and multi-scene composition `play` resolution.
//! - Auto-derived `duration`, `config { tail, duration, ease, bg, canvas }`.
//! - Bare easing, block-level `[dur, ease]` timing defaults, and trailing
//!   `[...]` timing modifiers on action & UFCS method calls.
//! - Filter effect parameter `yoyo` / `hold` round-trips and string interpolation.

use std::collections::HashMap;

use super::support::{build, build_clean, build_ignoring_warnings, opacity_at, parse, text_at};
use super::*;
use crate::composition::Composition;
use crate::diagnostics::DiagnosticCode;
use crate::timeline::property_engine::PropertyValue;

#[test]
fn relative_end_keyframe_prd_example_a_exact_timestamps() {
    let source = r#"
config { canvas: (640, 360) }

#0s
coil: Rect, size: (80, 80), at: (100, 180), color: theme.color.accent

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
a: Rect, size: (60, 60), at: (100, 180), color: theme.color.accent
b: Rect, size: (60, 60), at: (100, 260), color: theme.color.accent_2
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
a: Rect, size: (60, 60), at: (100, 180), color: theme.color.accent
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
ambient: Rect, size: (40, 40), at: (40, 40), color: theme.color.accent
actor: Rect, size: (60, 60), at: (100, 180), color: theme.color.accent_2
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
dot: Rect, size: (40, 40), at: (100, 180), color: theme.color.accent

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
hero: Rect, size: (100, 100), at: (120, 180), color: theme.color.accent
hero.at = (320, 180) [1s]
#>0.2s
play Finale [fade, 0.5s]

# Finale
config { duration: 2s }
#0s
outro: Rect, size: (100, 100), at: (320, 180), color: theme.color.accent_2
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
r: Rect, size: (80, 80), at: (100, 180), color: theme.color.accent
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
r: Rect, size: (80, 80), at: (100, 180), color: theme.color.accent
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
r: Rect, size: (80, 80), at: (100, 180), color: theme.color.accent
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
r: Rect, size: (80, 80), at: (100, 180), color: theme.color.accent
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
config { bg: #202c39, theme: "studio", canvas: (640, 360) }
#0s
r: Rect, size: (40, 40), at: (100, 100), color: theme.color.accent
"#,
    );
    let bg_second = build_clean(
        r#"
config { theme: "studio", bg: #202c39, canvas: (640, 360) }
#0s
r: Rect, size: (40, 40), at: (100, 100), color: theme.color.accent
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
config { theme: "studio", bg: theme.color.surface, canvas: (640, 360) }
#0s
r: Rect, size: (40, 40), at: (100, 100), color: theme.color.accent
"#,
    );
    assert_eq!(
        token_bg.background_color.evaluate(0),
        token_bg
            .colorscheme
            .color("theme.color.surface")
            .expect("theme.color.surface token")
    );

    // Invalid `bg` emits `InvalidConfigValue`.
    let (_, bg_diags) = build_ignoring_warnings(
        r#"
config { bg: 42, canvas: (640, 360) }
#0s
r: Rect, size: (40, 40), at: (100, 100), color: theme.color.accent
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
a: Rect, size: (60, 60), at: (100, 180), color: theme.color.accent
b: Rect, size: (60, 60), at: (100, 260), color: theme.color.accent_2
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
a: Rect, size: (60, 60), at: (100, 100), color: theme.color.accent
b: Rect, size: (60, 60), at: (100, 180), color: theme.color.accent_2
c: Rect, size: (60, 60), at: (100, 260), color: theme.color.warn, opacity: 0.0
caption: Text, text: "Before", at: (320, 40)
snap_caption: Text, text: "Before", at: (320, 70)

#0.25s [1.75s, in_out]
// First-time actor declaration in a timed block does NOT inherit block duration.
fresh: Rect, size: (40, 40), at: (500, 100), color: theme.color.ok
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
a: Rect, size: (40, 40), at: (100, 80), color: theme.color.accent
b: Rect, size: (40, 40), at: (100, 150), color: theme.color.accent
c: Rect, size: (40, 40), at: (100, 220), color: theme.color.accent
d: Rect, size: (40, 40), at: (100, 290), color: theme.color.accent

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

#[test]
fn action_call_trailing_modifiers_match_legacy_and_advance_cursor() {
    let source = r#"
a: Text("A"), at: (100, 100)
b: Text("B"), at: (200, 100)
c: Text("C"), at: (300, 100)
box1: Rect((40, 40)), at: (100, 200), opacity: 1

#0s
  fade_in(a) [1s, out]
  b.fade_in() [1s, out]
  fade_in(target: c, duration: 1s, ease: ease_out)
  shift(box1, (100, 0)) [0.5s, delay: 0.2s, linear]

#>
  box1.opacity = 0.5 [0.3s, linear]
"#;
    let timeline = build_clean(source);

    // Trailing modifier, UFCS trailing modifier, and legacy named args agree at every sample.
    for ms in [0, 250, 500, 750, 1000] {
        let oa = opacity_at(&timeline, "a", ms);
        let ob = opacity_at(&timeline, "b", ms);
        let oc = opacity_at(&timeline, "c", ms);
        assert!(
            (oa - oc).abs() < 1e-5 && (ob - oc).abs() < 1e-5,
            "at {ms}ms expected identical opacity: a={oa}, b={ob}, c={oc}"
        );
    }
    // `out` easing lifts midpoint above 0.5 and settles at 1.0.
    assert!(opacity_at(&timeline, "a", 500) > 0.6);
    assert!((opacity_at(&timeline, "a", 1000) - 1.0).abs() < 1e-5);

    // `shift(box1, (100, 0)) [0.5s, delay: 0.2s, linear]` runs 200ms..700ms.
    let dims = [640.0, 360.0];
    let p_200 = timeline.resolve_actor_world_position("box1", 200, dims).unwrap();
    let p_450 = timeline.resolve_actor_world_position("box1", 450, dims).unwrap();
    let p_700 = timeline.resolve_actor_world_position("box1", 700, dims).unwrap();
    assert!((p_200[0] - 100.0).abs() < 1e-3, "got {p_200:?}");
    assert!((p_450[0] - 150.0).abs() < 1e-3, "got {p_450:?}");
    assert!((p_700[0] - 200.0).abs() < 1e-3, "got {p_700:?}");

    // `#>` advances past the 1s fade_in (1000ms), so box1.opacity runs 1000ms..1300ms.
    assert!((opacity_at(&timeline, "box1", 1000) - 1.0).abs() < 1e-5);
    assert!((opacity_at(&timeline, "box1", 1150) - 0.75).abs() < 1e-4);
    assert!((opacity_at(&timeline, "box1", 1300) - 0.5).abs() < 1e-5);
}

#[test]
fn action_call_block_defaults_stagger_and_duplicate_conflict_error() {
    let source = r#"
config { ease: out }
a: Rect((40, 40)), at: (100, 100)
b: Rect((40, 40)), at: (200, 100)
c: Rect((40, 40)), at: (300, 100)

#0s [0.8s]
  fade_in(a)
  stagger [0.2s] {
    fade_in(b) [0.4s, linear]
    fade_in(c) [0.4s, linear]
  }
"#;
    let timeline = build_clean(source);
    // `a` inherits block duration 0.8s and config ease `out`.
    assert!(opacity_at(&timeline, "a", 400) > 0.6);
    assert!((opacity_at(&timeline, "a", 800) - 1.0).abs() < 1e-5);
    // Staggered calls with trailing `[0.4s, linear]` run 0..400ms and 200..600ms.
    assert!((opacity_at(&timeline, "b", 200) - 0.5).abs() < 1e-4);
    assert!((opacity_at(&timeline, "c", 200) - 0.0).abs() < 1e-4);
    assert!((opacity_at(&timeline, "c", 400) - 0.5).abs() < 1e-4);
    assert!((opacity_at(&timeline, "c", 600) - 1.0).abs() < 1e-4);

    // Duplicate timing argument + trailing modifier must emit a build error.
    let conflict = build("a: Rect((20, 20))\n#0s\n  fade_in(a, duration: 2s) [1s]\n");
    assert!(
        conflict.diagnostics.iter().any(|d| d.is_error()),
        "expected build error on conflicting duration arg & modifier, got: {:?}",
        conflict.diagnostics
    );
}

#[test]
fn filter_effect_param_yoyo_and_hold_return_to_baseline() {
    let src = r#"
fx: Filter {
    ca: ChromaticAberration, offset: 0
    dot: Circle, radius: 40, color: #ffffff
}
#0s
fx.ca.offset = 12 [1s, yoyo, hold: 0.2s]
"#;
    let report = build(src);
    let (timeline, diags) = (report.output, report.diagnostics);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    let fx_id = timeline.world().get_id("fx").expect("fx entity");
    let stage = timeline
        .world()
        .effects(fx_id)
        .and_then(|chain| chain.stage("ca"))
        .expect("ca stage");
    let track = stage.params.get("offset").expect("offset track");

    let start = match track.sample(0) {
        Some(PropertyValue::F32(v)) => v,
        other => panic!("expected F32 at 0ms, got {other:?}"),
    };
    let peak = match track.sample(500) {
        Some(PropertyValue::F32(v)) => v,
        other => panic!("expected F32 at 500ms, got {other:?}"),
    };
    let end = match track.sample(1000) {
        Some(PropertyValue::F32(v)) => v,
        other => panic!("expected F32 at 1000ms, got {other:?}"),
    };

    assert!(start.abs() < 1e-3, "expected 0 at start, got {start}");
    assert!((peak - 12.0).abs() < 1e-3, "expected 12 at peak, got {peak}");
    assert!(end.abs() < 1e-3, "expected return to 0 at end, got {end}");
}

#[test]
fn birth_entrance_semantic_and_beat_stagger_work_end_to_end() {
    let src = r#"
#1s [0.45s, stagger: 0.15s]
box_a: Rect, at: (200, 200), size: (120, 80), color: #38bdf8
title: Text, at: (200, 100), content: "Hello", font_size: 28, color: #f8fafc
arrow: Arrow, from: (100, 300), to: (300, 300), color: #f59e0b
instant_tag: Rect, at: (400, 200), size: (40, 40), color: #ef4444 [none]
"#;
    let report = build(src);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let tl = report.output;
    let world = tl.world();

    let box_id = world.get_id("box_a").expect("box_a");
    let title_id = world.get_id("title").expect("title");
    let arrow_id = world.get_id("arrow").expect("arrow");
    let instant_id = world.get_id("instant_tag").expect("instant_tag");

    // box_a (index 0): starts at 1000ms with settle_in (hidden before 1000ms, visible at 1450ms)
    let box_before = world.style(box_id).opacity.as_ref().unwrap().evaluate(500);
    let box_after = world.style(box_id).opacity.as_ref().unwrap().evaluate(1500);
    assert!(box_before < 0.05, "box_a should be hidden before 1s, got {box_before}");
    assert!(box_after > 0.95, "box_a should be visible after 1.45s, got {box_after}");

    // title (index 1): starts at 1150ms (stagger 150ms) with reveal_in (char_progress)
    let title_before = world.style(title_id).opacity.as_ref().unwrap().evaluate(500);
    assert!(title_before < 0.05, "title should be hidden before 1.15s, got {title_before}");

    // arrow (index 2): starts at 1300ms (stagger 300ms) with draw_in (stroke_progress)
    let arrow_sp_mid = world.style(arrow_id).stroke_progress.as_ref().unwrap().evaluate(1400);
    let arrow_sp_end = world.style(arrow_id).stroke_progress.as_ref().unwrap().evaluate(1800);
    assert!(
        arrow_sp_mid > 0.05 && arrow_sp_mid < 0.95,
        "arrow should draw_in around 1.525s, got {arrow_sp_mid}"
    );
    assert!(arrow_sp_end > 0.95, "arrow should finish draw_in by 1.8s, got {arrow_sp_end}");

    // instant_tag: opted out with [none]
    assert!(
        world.explicit_no_entrance(instant_id),
        "instant_tag must record explicit_no_entrance"
    );
}

#[test]
fn slot_motion_inheritance_override_and_clear_exit_work() {
    let src = r#"
component Frame() {
    main: Group, at: (400, 300) {
        @slot [semantic, 0.4s, exit: fade_out, stagger: 0.1s]
    }
    badge: Group, at: (100, 100) {
        @slot [none]
    }
}

#0s
page: Frame() {
    @main {
        c1: Rect, at: (0, 0), size: (80, 60), color: #38bdf8
        c2: Rect, at: (120, 0), size: (80, 60), color: #f59e0b [pop_in]
    }
    @badge {
        b1: Circle, radius: 20, color: #22c55e
    }
}

#2s
clear(page.main) [stagger: 0.1s]
"#;
    let mut modules = animatix_syntax::module::ModuleGraph::new();
    let program = modules
        .load_program_with_source(std::path::Path::new("virtual:///slot_motion.amx"), Some(src))
        .expect("load component program");
    let expanded = program.expand_components().expect("expand components");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let tl = report.output;
    let world = tl.world();

    let c1_id = world.get_id("c1").expect("c1");
    let c2_id = world.get_id("c2").expect("c2");
    let b1_id = world.get_id("b1").expect("b1");

    // c1 and c2 inherited exit: fade_out (400ms) from @slot
    assert_eq!(world.default_exit(c1_id).map(|(v, _, _)| v), Some("fade_out"));
    assert_eq!(world.default_exit(c2_id).map(|(v, _, _)| v), Some("fade_out"));
    // b1 inherited [none] from @badge slot
    assert!(world.explicit_no_entrance(b1_id), "badge child should inherit [none]");

    // c1 visible at 1.0s, faded out after clear at 2.0s + 0.4s = 2.4s
    let c1_mid = world.style(c1_id).opacity.as_ref().unwrap().evaluate(1000);
    let c1_end = world.style(c1_id).opacity.as_ref().unwrap().evaluate(2500);
    let c2_end = world.style(c2_id).opacity.as_ref().unwrap().evaluate(2600);
    assert!(c1_mid > 0.95, "c1 should be visible at 1.0s, got {c1_mid}");
    assert!(c1_end < 0.05, "c1 should fade out after clear, got {c1_end}");
    assert!(c2_end < 0.05, "c2 should fade out after staggered clear, got {c2_end}");
}

#[test]
fn staggered_row_inside_scoped_beat_keeps_centered_position_and_does_not_double_animate_children() {
    let src = r#"
config { canvas: (1280, 720) }

#0.3s [settle_in, 0.4s, stagger: 0.12s, exit: fade_out]
  heading: Text("Title"), at: (50%, 18%), font_size: 42, color: #f8fafc
  subtitle: Text("Sub"), at: (50%, 27%), font_size: 22, color: #94a3b8
  cards: Row, at: (50%, 56%), gap: 28 {
    card_a: Rect((240, 140)), color: #1e293b
    card_b: Rect((240, 140)), color: #1e293b
    card_c: Rect((240, 140)), color: #1e293b
  }
"#;
    let report = build(src);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let tl = report.output;
    let world = tl.world();

    let cards_id = world.get_id("cards").expect("cards");
    match world
        .geometry(cards_id)
        .position_binding
        .get(420, crate::timeline::PositionBinding::Absolute)
    {
        crate::timeline::PositionBinding::ScenePercent { x, y, .. } => {
            assert!(
                (x - 0.5).abs() < 1e-4 && (y - 0.56).abs() < 1e-4,
                "staggered Row must stay at (50%, 56%) prior to t_eff, got ({x}, {y})"
            );
        },
        other => {
            panic!("staggered Row must keep ScenePercent binding prior to t_eff, got {other:?}")
        },
    }
    let cards_op_420 = world.style(cards_id).opacity.as_ref().unwrap().evaluate(420);
    let cards_op_950 = world.style(cards_id).opacity.as_ref().unwrap().evaluate(950);
    assert!(cards_op_420 < 0.05, "cards should stay hidden before 0.54s, got {cards_op_420}");
    assert!(cards_op_950 > 0.95, "cards should be visible after 0.94s, got {cards_op_950}");
    let card_a_id = world.get_id("card_a").expect("card_a");
    let card_a_op_420 = world.style(card_a_id).opacity.as_ref().unwrap().evaluate(420);
    assert!(
        card_a_op_420 > 0.95,
        "child card_a must not receive a duplicate birth entrance, got {card_a_op_420}"
    );
}

#[test]
fn delayed_birth_entrance_preserves_explicit_translucent_opacity() {
    let src = r#"
config { canvas: (1280, 720) }

#0.3s [settle_in, 0.4s, stagger: 0.1s]
  panel: Rect((240, 140)), at: (400, 360), color: #1e293b, opacity: 0.45
  note: Text("Translucent"), at: (800, 360), font_size: 24, color: #f8fafc, opacity: 0.6
"#;
    let report = build(src);
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let tl = report.output;
    let world = tl.world();

    let panel_id = world.get_id("panel").expect("panel");
    let note_id = world.get_id("note").expect("note");

    let panel_before = world.style(panel_id).opacity.as_ref().unwrap().evaluate(200);
    let panel_after = world.style(panel_id).opacity.as_ref().unwrap().evaluate(800);
    assert!(panel_before < 0.05, "panel should be hidden before 0.3s, got {panel_before}");
    assert!(
        (panel_after - 0.45).abs() < 0.01,
        "panel should settle at authored opacity 0.45, got {panel_after}"
    );

    let note_before = world.style(note_id).opacity.as_ref().unwrap().evaluate(350);
    let note_after = world.style(note_id).opacity.as_ref().unwrap().evaluate(900);
    assert!(note_before < 0.05, "note should be hidden before 0.4s, got {note_before}");
    assert!(
        (note_after - 0.6).abs() < 0.01,
        "note should settle at authored opacity 0.6, got {note_after}"
    );
}
