//! Instant keyframe snapshots shared by the actor declaration paths.
//!
//! End values and declaration timing live with `insert_actor_keyframes` in
//! `actor/helpers.rs`, the only consumer of the end-keyframe writer; this
//! module keeps the start and delayed snapshots both paths reuse.

use super::actor::ActorKeyframeValues;
use super::*;
use crate::timeline::animation_track::{GeometryTracks, ShapeTracks, StyleTracks};

fn seed_start_track<T: Interpolate, A: TrackAccessor<T> + ?Sized>(
    track: &mut A,
    t_start_ms: u64,
    default: T,
) {
    let start_val = track.get(t_start_ms, default.clone());
    let inner = track.ensure(default);
    let incoming_easing = inner
        .keyframes
        .get(&t_start_ms)
        .map(|(_, easing)| *easing)
        .unwrap_or(Easing::Linear);
    inner.split_off_after(t_start_ms);
    inner.add_keyframe(t_start_ms, start_val, incoming_easing);
}

fn seed_sparse_start_track<T: Interpolate, A: TrackAccessor<T> + ?Sized>(
    track: &mut A,
    t_start_ms: u64,
    default: T,
    will_write_end: bool,
) {
    if track.get_or_default(0).is_some() || will_write_end {
        seed_start_track(track, t_start_ms, default);
    }
}

fn fence_instant_track<T: Interpolate, A: TrackAccessor<T> + ?Sized>(
    track: &mut A,
    t_start_ms: u64,
    default: T,
) {
    let inner = track.ensure(default);
    if t_start_ms > 0 {
        let prev_time = t_start_ms - 1;
        if !inner.keyframes.contains_key(&prev_time) {
            let prev_val = inner.evaluate(prev_time);
            inner.add_keyframe(prev_time, prev_val, Easing::Linear);
        }
    }
    inner.split_off_after(t_start_ms);
}

fn fence_sparse_instant_track<T: Interpolate, A: TrackAccessor<T> + ?Sized>(
    track: &mut A,
    t_start_ms: u64,
    default: T,
    will_write_end: bool,
) {
    if track.get_or_default(0).is_some() || will_write_end {
        fence_instant_track(track, t_start_ms, default);
    }
}

/// Capture current track values and insert start keyframes at `t_start_ms`,
/// preserving incoming segment easing and pruning superseded future keyframes.
/// Used when an actor declaration has a non-zero duration animation.
pub(in crate::timeline::build) fn insert_start_keyframes(
    style: &mut StyleTracks,
    geometry: &mut GeometryTracks,
    shape: Option<&mut ShapeTracks>,
    caps: ActorCaps,
    t_start_ms: u64,
    values: &ActorKeyframeValues,
) {
    let default_size = DEFAULT_LAYOUT_HALF_SIZE;
    let default_arc = [0.0, std::f32::consts::PI];

    if let Some(shape) = shape {
        if caps.vector_paths
            || shape.vector_paths.get_or_default(0).is_some()
            || !values.vello_paths.is_empty()
        {
            let start_vector_paths = shape.evaluate_vector_paths_value(style, t_start_ms);
            let incoming_easing = shape
                .vector_paths
                .as_deref()
                .and_then(|t| t.keyframes.get(&t_start_ms).map(|(_, e)| *e))
                .unwrap_or(Easing::Linear);
            if let Some(track) = shape.vector_paths.as_deref_mut() {
                track.split_off_after(t_start_ms);
            }
            shape.vector_paths.ensure(Vec::new()).add_keyframe(
                t_start_ms,
                start_vector_paths,
                incoming_easing,
            );
        }
        if caps.is_shape || shape.line_from.get_or_default(0).is_some() {
            seed_start_track(&mut shape.line_from, t_start_ms, [-50.0, 0.0]);
        }
        if caps.is_shape || shape.line_to.get_or_default(0).is_some() {
            seed_start_track(&mut shape.line_to, t_start_ms, [50.0, 0.0]);
        }
        if caps.is_shape || shape.arc_angles.get_or_default(0).is_some() {
            seed_start_track(&mut shape.arc_angles, t_start_ms, default_arc);
        }
        seed_sparse_start_track(
            &mut shape.corner_radius,
            t_start_ms,
            0.0,
            values.corner_radius != 0.0,
        );
        seed_sparse_start_track(&mut shape.points, t_start_ms, Vec::new(), false);
        if caps.is_shape || caps.vector_paths || shape.shape_type.get_or_default(0).is_some() {
            seed_start_track(&mut shape.shape_type, t_start_ms, ShapeType::Rect);
        }
    }

    seed_start_track(&mut geometry.position, t_start_ms, [0.0, 0.0]);
    let start_size = geometry.size.get(t_start_ms, default_size);
    seed_start_track(&mut geometry.size, t_start_ms, default_size);
    if caps.participates_in_layout() || geometry.layout_size.get_or_default(0).is_some() {
        if geometry.layout_size.get_or_default(0).is_some() {
            seed_start_track(&mut geometry.layout_size, t_start_ms, default_size);
        } else {
            geometry.ensure_layout_size(default_size).add_keyframe(
                t_start_ms,
                start_size,
                Easing::Linear,
            );
        }
    }

    seed_start_track(&mut style.color, t_start_ms, DEFAULT_WHITE);
    seed_start_track(&mut style.opacity, t_start_ms, 1.0);
    seed_start_track(&mut style.stroke_width, t_start_ms, caps.default_stroke_width());
    seed_start_track(&mut style.stroke_color, t_start_ms, DEFAULT_WHITE);
    seed_sparse_start_track(
        &mut style.stroke_progress,
        t_start_ms,
        1.0,
        values.stroke_progress != 1.0,
    );
    seed_sparse_start_track(&mut style.fill_opacity, t_start_ms, 1.0, values.fill_opacity != 1.0);
    let has_dash_pattern = style.extras().is_some_and(|e| e.dash_pattern.is_some());
    if has_dash_pattern || !values.dash_pattern.is_empty() {
        seed_start_track(&mut style.extras_mut().dash_pattern, t_start_ms, Vec::new());
    }
    let has_dash_offset = style.extras().is_some_and(|e| e.dash_offset.is_some());
    if has_dash_offset || values.dash_offset != 0.0 {
        seed_start_track(&mut style.extras_mut().dash_offset, t_start_ms, 0.0);
    }
    if style.extras().is_some_and(|e| e.morph_options.is_some())
        && let Some(track) = style.extras_mut().morph_options.as_deref_mut()
    {
        track.split_off_after(t_start_ms);
    }
}

/// Fence prior track values at `t_start_ms - 1` with each track's true semantic
/// default and prune superseded future keyframes for instant re-declarations.
pub(in crate::timeline::build) fn preserve_delayed_values(
    style: &mut StyleTracks,
    geometry: &mut GeometryTracks,
    shape: Option<&mut ShapeTracks>,
    caps: ActorCaps,
    t_start_ms: u64,
    values: &ActorKeyframeValues,
) {
    let default_size = DEFAULT_LAYOUT_HALF_SIZE;
    let default_arc = [0.0, std::f32::consts::PI];

    if let Some(shape) = shape {
        if caps.vector_paths
            || shape.vector_paths.get_or_default(0).is_some()
            || !values.vello_paths.is_empty()
        {
            if t_start_ms > 0 {
                let prev_time = t_start_ms - 1;
                if !shape.vector_paths.has_keyframe_at(prev_time) {
                    let prev_paths = shape.evaluate_vector_paths_value(style, prev_time);
                    shape.vector_paths.ensure(Vec::new()).add_keyframe(
                        prev_time,
                        prev_paths,
                        Easing::Linear,
                    );
                }
            }
            if let Some(track) = shape.vector_paths.as_deref_mut() {
                track.split_off_after(t_start_ms);
            }
        }
        if caps.is_shape || shape.line_from.get_or_default(0).is_some() {
            fence_instant_track(&mut shape.line_from, t_start_ms, [-50.0, 0.0]);
        }
        if caps.is_shape || shape.line_to.get_or_default(0).is_some() {
            fence_instant_track(&mut shape.line_to, t_start_ms, [50.0, 0.0]);
        }
        if caps.is_shape || shape.arc_angles.get_or_default(0).is_some() {
            fence_instant_track(&mut shape.arc_angles, t_start_ms, default_arc);
        }
        fence_sparse_instant_track(
            &mut shape.corner_radius,
            t_start_ms,
            0.0,
            values.corner_radius != 0.0,
        );
        fence_sparse_instant_track(&mut shape.points, t_start_ms, Vec::new(), false);
        if caps.is_shape || caps.vector_paths || shape.shape_type.get_or_default(0).is_some() {
            fence_instant_track(&mut shape.shape_type, t_start_ms, ShapeType::Rect);
        }
    }

    fence_instant_track(&mut geometry.position, t_start_ms, [0.0, 0.0]);
    let prev_size = if t_start_ms > 0 {
        geometry.size.get(t_start_ms - 1, default_size)
    } else {
        default_size
    };
    fence_instant_track(&mut geometry.size, t_start_ms, default_size);
    if caps.participates_in_layout() || geometry.layout_size.get_or_default(0).is_some() {
        if geometry.layout_size.get_or_default(0).is_some() {
            fence_instant_track(&mut geometry.layout_size, t_start_ms, default_size);
        } else if t_start_ms > 0 {
            geometry.ensure_layout_size(default_size).add_keyframe(
                t_start_ms - 1,
                prev_size,
                Easing::Linear,
            );
        }
    }

    fence_instant_track(&mut style.color, t_start_ms, DEFAULT_WHITE);
    fence_instant_track(&mut style.opacity, t_start_ms, 1.0);
    fence_instant_track(&mut style.stroke_width, t_start_ms, caps.default_stroke_width());
    fence_instant_track(&mut style.stroke_color, t_start_ms, DEFAULT_WHITE);
    fence_sparse_instant_track(
        &mut style.stroke_progress,
        t_start_ms,
        1.0,
        values.stroke_progress != 1.0,
    );
    fence_sparse_instant_track(
        &mut style.fill_opacity,
        t_start_ms,
        1.0,
        values.fill_opacity != 1.0,
    );
    let has_dash_pattern = style.extras().is_some_and(|e| e.dash_pattern.is_some());
    if has_dash_pattern || !values.dash_pattern.is_empty() {
        fence_instant_track(&mut style.extras_mut().dash_pattern, t_start_ms, Vec::new());
    }
    let has_dash_offset = style.extras().is_some_and(|e| e.dash_offset.is_some());
    if has_dash_offset || values.dash_offset != 0.0 {
        fence_instant_track(&mut style.extras_mut().dash_offset, t_start_ms, 0.0);
    }
    if style.extras().is_some_and(|e| e.morph_options.is_some())
        && let Some(track) = style.extras_mut().morph_options.as_deref_mut()
    {
        track.split_off_after(t_start_ms);
    }
}
