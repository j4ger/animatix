//! Declaration-opacity lifecycle: first declaration, re-declaration and an
//! explicit `opacity` for both the generic actor path and the plot path.
//!
//! The rule is one rule for both paths: a first declaration with no explicit
//! opacity starts at `default_opacity` (0 before any keyframe); a later
//! declaration with no explicit opacity keeps the last authored value; an
//! explicit opacity always wins.

use super::support::build_clean;

fn opacity_at(timeline: &crate::timeline::Timeline, label: &str, time_ms: u64) -> f32 {
    let id = timeline.world.tracks.get_id(label).expect("track should exist");
    timeline
        .world
        .style(id)
        .opacity
        .as_ref()
        .expect("opacity track")
        .evaluate(time_ms)
}

#[test]
fn generic_first_declaration_without_opacity_is_hidden_by_default() {
    let timeline =
        build_clean(r#"box: Rect, size: (100, 100), color: theme.color.accent, at: (200, 150)"#);
    assert_eq!(opacity_at(&timeline, "box", 0), 0.0);
}

#[test]
fn generic_redeclaration_without_opacity_keeps_the_last_value() {
    let timeline = build_clean(
        r#"
        box: Rect, size: (100, 100), opacity: 0.4, at: (200, 150)
        #1s
        box: Rect, size: (100, 100), at: (200, 150)
        "#,
    );
    assert_eq!(
        opacity_at(&timeline, "box", 0),
        0.4,
        "the re-declaration must not reset an authored opacity"
    );
    assert_eq!(opacity_at(&timeline, "box", 1000), 0.4);
}

#[test]
fn generic_redeclaration_with_explicit_opacity_uses_the_authored_value() {
    let timeline = build_clean(
        r#"
        box: Rect, size: (100, 100), opacity: 0.4, at: (200, 150)
        #1s
        box: Rect, size: (100, 100), opacity: 0.8, at: (200, 150)
        "#,
    );
    assert_eq!(opacity_at(&timeline, "box", 0), 0.4);
    assert_eq!(opacity_at(&timeline, "box", 1000), 0.8);
}

#[test]
fn plot_first_declaration_without_opacity_is_hidden_by_default() {
    let timeline = build_clean(
        r#"g: Graph, x_domain: (-4, 4), y_domain: (-2, 18), size: (380, 280), at: (280, 200)"#,
    );
    assert_eq!(opacity_at(&timeline, "g", 0), 0.0);
}

#[test]
fn plot_redeclaration_without_opacity_keeps_the_last_value() {
    let timeline = build_clean(
        r#"
        g: Graph, x_domain: (-4, 4), y_domain: (-2, 18), size: (380, 280), opacity: 0.35, at: (280, 200)
        #1s
        g: Graph, x_domain: (-4, 4), y_domain: (-2, 18), size: (380, 280), at: (280, 200)
        "#,
    );
    assert_eq!(
        opacity_at(&timeline, "g", 0),
        0.35,
        "the plot re-declaration must not snap opacity back to 1.0"
    );
    assert_eq!(opacity_at(&timeline, "g", 1000), 0.35);
}

#[test]
fn plot_redeclaration_with_explicit_opacity_uses_the_authored_value() {
    let timeline = build_clean(
        r#"
        g: Graph, x_domain: (-4, 4), y_domain: (-2, 18), size: (380, 280), opacity: 0.35, at: (280, 200)
        #1s
        g: Graph, x_domain: (-4, 4), y_domain: (-2, 18), size: (380, 280), opacity: 0.6, at: (280, 200)
        "#,
    );
    assert_eq!(opacity_at(&timeline, "g", 0), 0.35);
    assert_eq!(opacity_at(&timeline, "g", 1000), 0.6);
}

#[test]
fn instant_redeclaration_fences_prior_opacity_at_t_start_minus_one() {
    let timeline = build_clean(
        r#"
        #0s
        box: Rect, size: (100, 100), opacity: 0.4, at: (200, 150)
        #1s
        box: Rect, size: (100, 100), opacity: 0.8, at: (200, 150)
        "#,
    );
    assert_eq!(opacity_at(&timeline, "box", 0), 0.4);
    assert_eq!(
        opacity_at(&timeline, "box", 500),
        0.4,
        "instant re-declaration must not interpolate opacity across the preceding hold"
    );
    assert_eq!(opacity_at(&timeline, "box", 999), 0.4);
    assert_eq!(opacity_at(&timeline, "box", 1000), 0.8);
}

#[test]
fn redeclaration_samples_opacity_at_t_start_not_future_last_keyframe() {
    let timeline = build_clean(
        r#"
        #0s
        box: Rect, size: (100, 100), opacity: 0.2, at: (200, 150)
        box.opacity = 0.8 [2s, ease: linear]
        #1s
        box: Rect, size: (120, 100), at: (200, 150) [500ms]
        "#,
    );
    assert!(
        (opacity_at(&timeline, "box", 1000) - 0.5).abs() < 1e-3,
        "re-declaration at 1s must sample the live value (0.5) at t_start, not future 0.8: got {}",
        opacity_at(&timeline, "box", 1000)
    );
    assert!(
        (opacity_at(&timeline, "box", 1500) - 0.5).abs() < 1e-3,
        "re-declaration without explicit opacity must preserve sampled 0.5 and prune future 0.8: got {}",
        opacity_at(&timeline, "box", 1500)
    );
    assert!(
        (opacity_at(&timeline, "box", 2000) - 0.5).abs() < 1e-3,
        "superseded future keyframe at 2s must be pruned: got {}",
        opacity_at(&timeline, "box", 2000)
    );
}

#[test]
fn redeclaration_fences_sparse_tracks_and_resets_local_bounds() {
    let timeline = build_clean(
        r#"
#0s
box: Rect, size: (80, 40), at: (200, 150), stroke: (1, 1, 1, 1), stroke_width: 2
#1s
box: Rect, size: (200, 100), at: (200, 150), corner_radius: 20, dash_pattern: {8, 4}, dash_offset: 12, stroke_progress: 0.5, fill_opacity: 0.3
"#,
    );
    let id = timeline.world().get_id("box").expect("box id");
    let shape = timeline.world().shape(id).expect("shape tracks");
    let style = timeline.world().style(id);

    assert_eq!(
        crate::timeline::property_track::TrackAccessor::get(&shape.corner_radius, 999, 0.0),
        0.0
    );
    assert_eq!(
        crate::timeline::property_track::TrackAccessor::get(&shape.corner_radius, 1000, 0.0),
        20.0
    );
    assert_eq!(
        crate::timeline::property_track::TrackAccessor::get(&style.stroke_progress, 999, 1.0),
        1.0
    );
    assert_eq!(
        crate::timeline::property_track::TrackAccessor::get(&style.stroke_progress, 1000, 1.0),
        0.5
    );
    assert_eq!(
        crate::timeline::property_track::TrackAccessor::get(&style.fill_opacity, 999, 1.0),
        1.0
    );
    assert_eq!(
        crate::timeline::property_track::TrackAccessor::get(&style.fill_opacity, 1000, 1.0),
        0.3
    );
    let extras = style.extras().expect("style extras");
    assert!(
        crate::timeline::property_track::TrackAccessor::get(&extras.dash_pattern, 999, Vec::new())
            .is_empty()
    );
    assert_eq!(
        crate::timeline::property_track::TrackAccessor::get(&extras.dash_pattern, 1000, Vec::new()),
        vec![8.0, 4.0]
    );
    assert_eq!(
        crate::timeline::property_track::TrackAccessor::get(&extras.dash_offset, 999, 0.0),
        0.0
    );
    assert_eq!(
        crate::timeline::property_track::TrackAccessor::get(&extras.dash_offset, 1000, 0.0),
        12.0
    );
}

#[test]
fn chained_morphs_preserve_incoming_easing_and_prune_superseded_future_keyframes() {
    let timeline = build_clean(
        r#"
#0s
box: Rect, size: (80, 80), at: (200, 150)
#1s
box: Rect, size: (160, 80), at: (200, 150) [1s, ease: in_out]
#2s
box: Rect, size: (240, 80), at: (200, 150) [1s, ease: out]
"#,
    );
    let id = timeline.world().get_id("box").expect("box id");
    let size_track = timeline.world().geometry(id).size.as_ref().expect("size track");
    let (_, easing_at_2s) = size_track.keyframes.get(&2000).expect("keyframe at 2000ms");
    assert_eq!(
        *easing_at_2s,
        crate::easing::Easing::EaseInOut,
        "chained morph at 2s must preserve incoming EaseInOut easing at 2000ms"
    );

    let pruned = build_clean(
        r#"
#0s
box: Rect, size: (80, 80), at: (200, 150)
box.size = (200, 80) [2s, ease: linear]
#1s
box: Rect, size: (120, 80), at: (200, 150) [500ms]
"#,
    );
    let id = pruned.world().get_id("box").expect("box id");
    let size_track = pruned.world().geometry(id).size.as_ref().expect("size track");
    assert!(
        !size_track.keyframes.contains_key(&2000),
        "superseded future keyframe at 2000ms must be pruned: {:?}",
        size_track.keyframes.keys().collect::<Vec<_>>()
    );
}
