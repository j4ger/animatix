//! Morph tests.

use super::align::*;
use super::geometry::*;
use super::interpolate::*;
use super::text::*;
use super::*;

use crate::easing::Easing;

#[test]
fn test_list_alignment() {
    let p1 = BezPath::from_vec(vec![
        PathEl::MoveTo(Point::new(0.0, 0.0)),
        PathEl::LineTo(Point::new(10.0, 0.0)),
    ]);
    let p2 = BezPath::from_vec(vec![
        PathEl::MoveTo(Point::new(0.0, 10.0)),
        PathEl::LineTo(Point::new(10.0, 10.0)),
    ]);

    let source = vec![p1.clone(), p2.clone()];
    let target = vec![p1.clone(), p2.clone(), p1.clone(), p2.clone(), p1.clone()];

    let aligned = align_path_lists(&source, &target);
    assert_eq!(aligned.len(), 5);

    // Check that 3rd item in source is degenerate
    let (s3, _t3) = &aligned[2];
    assert_eq!(s3.elements().len(), 1);
    assert!(matches!(s3.elements()[0], PathEl::MoveTo(_)));
}

#[test]
fn test_subpath_alignment() {
    let mut source = BezPath::new();
    source.move_to(Point::new(0.0, 0.0));
    source.line_to(Point::new(10.0, 0.0));

    let mut target = BezPath::new();
    target.move_to(Point::new(0.0, 0.0));
    target.line_to(Point::new(10.0, 0.0));
    target.move_to(Point::new(20.0, 0.0));
    target.line_to(Point::new(30.0, 0.0));

    let (a_src, a_tgt) = align_subpaths(&source, &target);

    // 2 subpaths each
    let src_subs = extract_subpaths(&a_src);
    let tgt_subs = extract_subpaths(&a_tgt);
    assert_eq!(src_subs.len(), 2);
    assert_eq!(tgt_subs.len(), 2);
}

#[test]
fn test_segment_alignment() {
    // Triangle
    let mut source = BezPath::new();
    source.move_to(Point::new(0.0, 0.0));
    source.line_to(Point::new(10.0, 0.0));
    source.line_to(Point::new(5.0, 10.0));
    source.close_path();

    // Square
    let mut target = BezPath::new();
    target.move_to(Point::new(0.0, 0.0));
    target.line_to(Point::new(10.0, 0.0));
    target.line_to(Point::new(10.0, 10.0));
    target.line_to(Point::new(0.0, 10.0));
    target.close_path();

    let subs_src = extract_subpaths(&source);
    let subs_tgt = extract_subpaths(&target);

    let (a_src, a_tgt) = align_segments(&subs_src[0], &subs_tgt[0]);
    assert_eq!(a_src.len(), a_tgt.len());

    // Everything should be MoveTo, CurveTo, or ClosePath
    for el in &a_src {
        assert!(matches!(el, PathEl::MoveTo(_) | PathEl::CurveTo(_, _, _) | PathEl::ClosePath));
    }
}

#[test]
fn test_morphing() {
    let mut source = BezPath::new();
    source.move_to(Point::new(0.0, 0.0));
    source.line_to(Point::new(10.0, 0.0));

    let mut target = BezPath::new();
    target.move_to(Point::new(0.0, 10.0));
    target.line_to(Point::new(10.0, 10.0));

    let t50 = morph_paths(&source, &target, 0.5);
    let els = t50.elements();

    if let PathEl::MoveTo(p) = els[0] {
        assert_eq!(p.y, 5.0);
    } else {
        panic!("Expected MoveTo");
    }
}

#[test]
fn test_match_strategy_reorders_paths_by_centroid() {
    let left = BezPath::from_vec(vec![
        PathEl::MoveTo(Point::new(0.0, 0.0)),
        PathEl::LineTo(Point::new(10.0, 0.0)),
    ]);
    let right = BezPath::from_vec(vec![
        PathEl::MoveTo(Point::new(100.0, 0.0)),
        PathEl::LineTo(Point::new(110.0, 0.0)),
    ]);

    let auto_pairs = align_path_lists_with_strategy(
        &[left.clone(), right.clone()],
        &[right.clone(), left.clone()],
        MorphStrategy::Auto,
    );
    let match_pairs = align_path_lists_with_strategy(
        &[left.clone(), right.clone()],
        &[right.clone(), left.clone()],
        MorphStrategy::Match,
    );

    assert_ne!(get_centroid(&auto_pairs[0].0), get_centroid(&auto_pairs[0].1));
    assert_eq!(get_centroid(&match_pairs[0].0), get_centroid(&match_pairs[0].1));
}

#[test]
fn test_nearest_strategy_pairs_by_proximity() {
    let left = BezPath::from_vec(vec![
        PathEl::MoveTo(Point::new(0.0, 0.0)),
        PathEl::LineTo(Point::new(10.0, 0.0)),
    ]);
    let right = BezPath::from_vec(vec![
        PathEl::MoveTo(Point::new(100.0, 0.0)),
        PathEl::LineTo(Point::new(110.0, 0.0)),
    ]);

    // Target order is swapped: [right, left]
    let nearest_pairs = align_path_lists_with_strategy(
        &[left.clone(), right.clone()],
        &[right.clone(), left.clone()],
        MorphStrategy::Nearest,
    );

    // Nearest should pair left↔left and right↔right despite index mismatch
    assert_eq!(get_centroid(&nearest_pairs[0].0), get_centroid(&nearest_pairs[0].1));
    assert_eq!(get_centroid(&nearest_pairs[1].0), get_centroid(&nearest_pairs[1].1));
}

#[test]
fn test_nearest_strategy_with_unequal_counts() {
    let p1 = BezPath::from_vec(vec![
        PathEl::MoveTo(Point::new(0.0, 0.0)),
        PathEl::LineTo(Point::new(10.0, 0.0)),
    ]);
    let p2 = BezPath::from_vec(vec![
        PathEl::MoveTo(Point::new(100.0, 0.0)),
        PathEl::LineTo(Point::new(110.0, 0.0)),
    ]);
    let p3 = BezPath::from_vec(vec![
        PathEl::MoveTo(Point::new(200.0, 0.0)),
        PathEl::LineTo(Point::new(210.0, 0.0)),
    ]);

    // 2 sources, 3 targets
    let pairs = align_path_lists_with_strategy(
        &[p1.clone(), p2.clone()],
        &[p3.clone(), p2.clone(), p1.clone()],
        MorphStrategy::Nearest,
    );

    assert_eq!(pairs.len(), 3);
    // p1 should pair with p1 (centroids match)
    // p2 should pair with p2 (centroids match)
    // p3 should pair with degenerate source
}

#[test]
fn test_path_arc_curves_midpoint_interpolation() {
    let mut source = BezPath::new();
    source.move_to(Point::new(0.0, 0.0));
    source.line_to(Point::new(10.0, 0.0));

    let mut target = BezPath::new();
    target.move_to(Point::new(0.0, 10.0));
    target.line_to(Point::new(10.0, 10.0));

    let curved = morph_paths_with_options(
        &source,
        &target,
        0.5,
        MorphOptions {
            strategy: MorphStrategy::Auto,
            path_arc: 1.57,
            stretch: false,
        },
    );

    match curved.elements()[0] {
        PathEl::MoveTo(point) => assert_ne!(point.x, 0.0),
        _ => panic!("Expected curved move-to point"),
    }
}

#[test]
fn test_stretch_normalizes_morph_bounds() {
    let mut source = BezPath::new();
    source.move_to(Point::new(0.0, 0.0));
    source.line_to(Point::new(10.0, 0.0));
    source.line_to(Point::new(10.0, 10.0));
    source.line_to(Point::new(0.0, 10.0));
    source.close_path();

    let mut target = BezPath::new();
    target.move_to(Point::new(0.0, 0.0));
    target.line_to(Point::new(100.0, 0.0));
    target.line_to(Point::new(100.0, 10.0));
    target.line_to(Point::new(0.0, 10.0));
    target.close_path();

    let stretched = morph_paths_with_options(
        &source,
        &target,
        0.5,
        MorphOptions {
            strategy: MorphStrategy::Auto,
            path_arc: 0.0,
            stretch: true,
        },
    );
    let unstretched = morph_paths_with_options(
        &source,
        &target,
        0.5,
        MorphOptions {
            strategy: MorphStrategy::Auto,
            path_arc: 0.0,
            stretch: false,
        },
    );

    let stretched_bounds = path_bounds(&stretched);
    let unstretched_bounds = path_bounds(&unstretched);
    assert!(stretched_bounds.width() >= unstretched_bounds.width());
}

// evaluate_paths_with_options tests (moved from track.rs)

fn identity_interpolate<T: Interpolate>(
    source: &T,
    target: &T,
    t: f32,
    _options: MorphOptions,
) -> T {
    source.interpolate(target, t)
}

#[test]
fn test_evaluate_paths_with_options_empty_track() {
    let paths: PropertyTrack<f32> = PropertyTrack::new(42.0);
    let morph: PropertyTrack<MorphOptions> = PropertyTrack::new(MorphOptions::default());
    let result = evaluate_paths_with_options(&paths, &morph, 500, identity_interpolate);
    assert_eq!(result, 42.0);
}

#[test]
fn test_evaluate_paths_with_options_before_first_keyframe() {
    let mut paths = PropertyTrack::new(0.0);
    paths.add_keyframe(1000, 100.0, Easing::Linear);
    let morph = PropertyTrack::new(MorphOptions::default());
    let result = evaluate_paths_with_options(&paths, &morph, 500, identity_interpolate);
    // Before first keyframe, evaluate_paths_with_options returns the first keyframe's value
    assert_eq!(result, 100.0);
}

#[test]
fn test_evaluate_paths_with_options_after_last_keyframe() {
    type Keyframes = [(u64, f32, Easing)];
    let cases: &[(&str, &Keyframes, u64, f32)] = &[
        (
            "after_last_keyframe",
            &[(0, 10.0, Easing::Linear), (1000, 100.0, Easing::Linear)],
            2000,
            100.0,
        ),
        (
            "between_two_keyframes",
            &[(0, 0.0, Easing::Linear), (1000, 100.0, Easing::Linear)],
            500,
            50.0,
        ),
    ];

    for &(case, keyframes, time, expected) in cases {
        let mut paths = PropertyTrack::new(0.0);
        for &(t, v, e) in keyframes {
            paths.add_keyframe(t, v, e);
        }
        let morph = PropertyTrack::new(MorphOptions::default());
        let result = evaluate_paths_with_options(&paths, &morph, time, identity_interpolate);
        assert_eq!(result, expected, "{case}: evaluate_paths_with_options at {time}");
    }
}

#[test]
fn test_evaluate_paths_with_options_uses_morph_at_second_keyframe() {
    let mut paths = PropertyTrack::new(0.0);
    paths.add_keyframe(0, 0.0, Easing::Linear);
    paths.add_keyframe(1000, 100.0, Easing::Linear);
    let mut morph = PropertyTrack::new(MorphOptions::default());
    // Morph at the same time as the second keyframe
    morph.add_keyframe(
        1000,
        MorphOptions {
            strategy: MorphStrategy::Fade,
            path_arc: 0.0,
            stretch: false,
        },
        Easing::Linear,
    );
    // Should use Fade morph strategy (which just returns source+target)
    let result = evaluate_paths_with_options(&paths, &morph, 500, identity_interpolate);
    // identity_interpolate just does normal interpolation regardless of morph
    // So result should be 50.0
    assert_eq!(result, 50.0);
}

// Morph interpolation tests (moved from track.rs)

fn sample_vello_path(color: peniko::Color) -> VelloPath {
    VelloPath {
        fill: Some(color),
        ..Default::default()
    }
}

#[test]
fn fade_vello_paths_at_start_returns_only_source() {
    let cases: &[(&str, f32, usize, u8)] = &[("at_start", 0.0, 1, 255), ("at_end", 1.0, 1, 255)];

    for &(case, t, expected_len, expected_alpha) in cases {
        let source = vec![sample_vello_path(peniko::Color::from_rgba8(255, 0, 0, 255))];
        let target = vec![sample_vello_path(peniko::Color::from_rgba8(0, 255, 0, 255))];
        let result = interpolate_vello_paths(
            &source,
            &target,
            t,
            MorphOptions {
                strategy: MorphStrategy::Fade,
                path_arc: 0.0,
                stretch: false,
            },
        );
        assert_eq!(result.len(), expected_len, "{case}: expected result len");
        assert_eq!(
            result[0].fill.unwrap().to_rgba8().a,
            expected_alpha,
            "{case}: expected fill alpha"
        );
    }
}

#[test]
fn fade_vello_paths_at_midpoint_returns_both_halved() {
    let source = vec![VelloPath {
        path: std::sync::Arc::new(BezPath::new()),
        fill: Some(peniko::Color::from_rgba8(255, 0, 0, 200)),
        stroke: Some((peniko::Color::from_rgba8(255, 255, 255, 100), 2.0)),
        line_cap: 0,
        line_join: 0,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: None,
        stroke_gradient: None,
    }];
    let target = vec![VelloPath {
        path: std::sync::Arc::new(BezPath::new()),
        fill: Some(peniko::Color::from_rgba8(0, 255, 0, 128)),
        stroke: None,
        line_cap: 0,
        line_join: 0,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: None,
        stroke_gradient: None,
    }];
    let result = interpolate_vello_paths(
        &source,
        &target,
        0.5,
        MorphOptions {
            strategy: MorphStrategy::Fade,
            path_arc: 0.0,
            stretch: false,
        },
    );
    assert_eq!(result.len(), 2);
    // Source path alpha should be halved: 200 * 0.5 = 100
    assert_eq!(result[0].fill.unwrap().to_rgba8().a, 100);
    // Source stroke alpha should be halved: 100 * 0.5 = 50
    assert_eq!(result[0].stroke.unwrap().0.to_rgba8().a, 50);
    assert_eq!(result[0].stroke.unwrap().1, 2.0);
    // Target path alpha should be halved: 128 * 0.5 = 64
    assert_eq!(result[1].fill.unwrap().to_rgba8().a, 64);
    assert!(result[1].stroke.is_none());
}

#[test]
fn fade_text_paths_at_midpoint_returns_both_halved() {
    let source = vec![TextPath::new(BezPath::new(), [0, 0, 0, 255], 1.0)];
    let target = vec![TextPath::new(BezPath::new(), [255, 255, 255, 255], 0.8)];
    let result = interpolate_text_paths(
        &source,
        &target,
        0.5,
        MorphOptions {
            strategy: MorphStrategy::Fade,
            path_arc: 0.0,
            stretch: false,
        },
    );
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].opacity, 0.5);
    assert_eq!(result[1].opacity, 0.4);
}

#[test]
fn fade_vello_paths_empty_source() {
    let source: Vec<VelloPath> = vec![];
    let target = vec![sample_vello_path(peniko::Color::from_rgba8(0, 255, 0, 128))];
    let result = interpolate_vello_paths(
        &source,
        &target,
        0.25,
        MorphOptions {
            strategy: MorphStrategy::Fade,
            path_arc: 0.0,
            stretch: false,
        },
    );
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].fill.unwrap().to_rgba8().a, 32); // 128 * 0.25
}

#[test]
fn fade_vello_paths_empty_target() {
    let source = vec![sample_vello_path(peniko::Color::from_rgba8(255, 0, 0, 200))];
    let target: Vec<VelloPath> = vec![];
    let result = interpolate_vello_paths(
        &source,
        &target,
        0.75,
        MorphOptions {
            strategy: MorphStrategy::Fade,
            path_arc: 0.0,
            stretch: false,
        },
    );
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].fill.unwrap().to_rgba8().a, 50); // 200 * 0.25
}

#[test]
fn match_closed_shapes_morph_without_collapsing() {
    // A square→ellipse morph must interpolate the silhouette: at the midpoint
    // every point stays between the two outlines. The old corner-to-axis
    // pairing folded the shape to a diamond at half size; radial re-sampling
    // keeps width constant and shrinks only height toward the ellipse.
    use kurbo::Shape;
    let rect = kurbo::Rect::new(-110.0, -110.0, 110.0, 110.0).to_path(0.1);
    let ellipse = kurbo::Ellipse::new((0.0, 0.0), (110.0, 85.0), 0.0).to_path(0.1);
    let options = MorphOptions {
        strategy: MorphStrategy::Match,
        path_arc: 0.0,
        stretch: false,
    };
    let mid = morph_paths_with_options(&rect, &ellipse, 0.5, options);
    let bounds = mid.bounding_box();
    let width = bounds.x1 - bounds.x0;
    let height = bounds.y1 - bounds.y0;
    assert!(
        (width - 220.0).abs() < 1.5,
        "mid-morph width must stay at the square width, got {width}"
    );
    assert!(
        height > 175.0 && height < 215.0,
        "mid-morph height must sit between the ellipse (170) and square (220), got {height}"
    );
    // The sampled outline is a dense polyline, not the old 5-element fold.
    assert!(
        mid.elements().len() >= 60,
        "expected a dense outline, got {}",
        mid.elements().len()
    );
}

#[test]
fn cached_text_alignment_matches_uncached_sampling_after_seeks_and_endpoint_edits() {
    use kurbo::Shape as _;

    let rect = kurbo::Rect::new(1.0, 2.0, 30.0, 40.0).to_path(0.1);
    let ellipse = kurbo::Ellipse::new(Point::new(23.0, 34.0), (43.0, 16.0), 0.2).to_path(0.1);
    let source = vec![TextPath::new(rect, [15, 40, 200, 255], 1.0)];
    let mut target = vec![TextPath::new(ellipse, [70, 63, 55, 255], 1.0)];
    let cache = AlignmentCache::default();
    for strategy in [
        MorphStrategy::Auto,
        MorphStrategy::Match,
        MorphStrategy::Fade,
        MorphStrategy::Nearest,
    ] {
        let options = MorphOptions {
            strategy,
            stretch: true,
            path_arc: 0.75,
        };
        for progress in [0.25, 0.90, 0.50, 0.0, 1.0, 0.25] {
            let cached = sample_text_paths(&source, &target, progress, options, Some(&cache));
            let plain = interpolate_text_paths(&source, &target, progress, options);
            assert_eq!(cached.len(), plain.len());
            for (cached, plain) in cached.iter().zip(plain) {
                assert_eq!(cached.path, plain.path);
                assert_eq!(cached.bounds, plain.bounds);
                assert_eq!(cached.opacity, plain.opacity);
                assert_eq!(cached.color, plain.color);
            }
        }
        target[0].translate((5.0, -3.0));
    }

    let options = MorphOptions::default();
    let first = sample_text_paths(&source, &target, 0.75, options, Some(&cache));
    target[0].translate((30.0, -15.0));
    target[0].color = [1, 2, 3, 255];
    let edited = sample_text_paths(&source, &target, 0.75, options, Some(&cache));
    assert_ne!(first[0].path, edited[0].path);
    assert_eq!(edited[0].path, interpolate_text_paths(&source, &target, 0.75, options)[0].path);
    assert_eq!(edited[0].color, target[0].color);
}

#[test]
fn vector_track_alignment_resamples_after_outlining_the_same_keyframe_again() {
    use crate::timeline::animation_track::{ShapeTracks, StyleTracks};
    use kurbo::Shape as _;
    use std::sync::Arc;

    let outline = |x| VelloPath {
        path: Arc::new(kurbo::Rect::new(x, 1.0, x + 25.0, 30.0).to_path(0.1)),
        ..VelloPath::default()
    };
    let mut track = PropertyTrack::new(Vec::new());
    track.add_keyframe(0, vec![outline(0.0)], Easing::Linear);
    track.add_keyframe(1000, vec![outline(100.0)], Easing::Linear);
    let mut shape = ShapeTracks {
        vector_paths: Some(Box::new(track)),
        ..Default::default()
    };
    let style = StyleTracks::default();
    let first = shape.evaluate_vector_paths(&style, 750, 0);
    let backwards = shape.evaluate_vector_paths(&style, 250, 0);
    assert_ne!(first[0].path, backwards[0].path);

    shape
        .vector_paths
        .as_mut()
        .unwrap()
        .add_keyframe(1000, vec![outline(200.0)], Easing::Linear);
    let edited = shape.evaluate_vector_paths(&style, 750, 0);
    assert_ne!(first[0].path, edited[0].path);
    assert_eq!(edited[0].path, shape.evaluate_vector_paths_value(&style, 750)[0].path);
}
