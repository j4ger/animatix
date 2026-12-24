use super::*;

#[derive(Clone, Copy)]
pub(super) enum MotionOffset {
    To([f32; 2]),
    By([f32; 2]),
}

#[derive(Clone, Copy)]
pub(super) enum ScalarMotion {
    RotateBy(f32),
    ScaleBy(f32),
}

/// Apply a relative scalar transform while preserving its sampled start and
/// delayed-action guard keyframe.
pub(super) fn apply_scalar_motion(
    action: &BuiltinInvocation,
    timing: super::super::ActionTiming,
    motion: ScalarMotion,
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for target in &action.targets {
        if !crate::timeline::actions::ensure_target_exists(
            timeline,
            target,
            &action.verb,
            diagnostics,
            None,
        ) {
            continue;
        }

        let Some(id) = timeline.world.get_id(target) else {
            continue;
        };
        let geometry = std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(id);
        let (track, default_value) = match motion {
            ScalarMotion::RotateBy(_) => (&mut geometry.rotation, 0.0),
            ScalarMotion::ScaleBy(_) => (&mut geometry.scale, 1.0),
        };
        let start_value = track.get(timing.t_start_ms, default_value);
        let end_value = match motion {
            ScalarMotion::RotateBy(angle) => start_value + angle,
            ScalarMotion::ScaleBy(factor) => start_value * factor,
        };

        if timing.duration_ms > 0.0 {
            track
                .ensure(default_value)
                .seed_sampled_keyframe(timing.t_start_ms, start_value);
        } else if timing.delay_ms > 0.0 && timing.t_start_ms > 0 {
            let guard_time = timing.t_start_ms.saturating_sub(1);
            super::super::ensure_guard_keyframe(track, guard_time, default_value);
        }

        track
            .ensure(default_value)
            .add_keyframe(timing.t_end_ms, end_value, timing.easing);
    }
}

pub(super) fn apply_motion_offset(
    action: &BuiltinInvocation,
    timing: super::super::ActionTiming,
    offset: MotionOffset,
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for target in &action.targets {
        if !crate::timeline::actions::ensure_target_exists(
            timeline,
            target,
            &action.verb,
            diagnostics,
            None,
        ) {
            continue;
        }

        let Some(track_id) = timeline.world.get_id(target) else {
            continue;
        };
        let geometry = std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(track_id);
        let prior_v = geometry
            .motion_offset
            .as_ref()
            .map(|motion| motion.velocity_at(timing.t_start_ms))
            .unwrap_or([0.0, 0.0]);
        let start_offset = geometry.motion_offset.get(timing.t_start_ms, [0.0, 0.0]);
        let (end_offset, travel) = match offset {
            MotionOffset::To(target) => {
                (target, [target[0] - start_offset[0], target[1] - start_offset[1]])
            },
            MotionOffset::By(delta) => {
                ([start_offset[0] + delta[0], start_offset[1] + delta[1]], delta)
            },
        };
        let dist_sq = travel[0] * travel[0] + travel[1] * travel[1];
        let effective_easing = match timing.easing {
            Easing::Spring { damping, frequency }
                if dist_sq > 1e-4
                    && (prior_v[0] != 0.0 || prior_v[1] != 0.0)
                    && timing.duration_ms > 0.0 =>
            {
                let dot = prior_v[0] * travel[0] + prior_v[1] * travel[1];
                // Convert prior units/ms velocity to normalized curve velocity.
                let v0_norm = (dot / dist_sq) * (timing.duration_ms as f32);
                Easing::SpringV0 {
                    damping,
                    frequency,
                    v0: v0_norm,
                }
            },
            easing => easing,
        };
        let anticipation = anticipation_start(
            geometry,
            timing.anticipate_ms,
            timing.t_start_ms,
            start_offset,
            travel,
        );

        if let Some(motion) = geometry.motion_offset.as_mut() {
            motion.split_off_after(timing.t_start_ms);
        }

        if timing.duration_ms > 0.0 {
            let track = geometry.motion_offset.ensure([0.0, 0.0]);
            if let Some(leaned) = anticipation {
                track.add_keyframe(timing.t_start_ms, leaned, Easing::Linear);
            } else {
                track.seed_sampled_keyframe(timing.t_start_ms, start_offset);
            }
        } else if timing.delay_ms > 0.0 && timing.t_start_ms > 0 {
            let guard_time = timing.t_start_ms.saturating_sub(1);
            super::super::ensure_guard_keyframe(
                &mut geometry.motion_offset,
                guard_time,
                [0.0, 0.0],
            );
        }

        geometry.motion_offset.ensure([0.0, 0.0]).add_keyframe(
            timing.t_end_ms,
            end_offset,
            effective_easing,
        );
    }
}

pub(super) fn sample_path_along(
    path: &kurbo::BezPath,
    count: usize,
) -> Option<Vec<(kurbo::Point, f64)>> {
    // A zero-length trim yields an empty path with no current position, so the
    // route's start is taken from the path itself rather than from sample 0.
    let start = path.iter().find_map(|el| match el {
        kurbo::PathEl::MoveTo(p) => Some(p),
        _ => None,
    })?;
    let table = crate::timeline::path_progress::PathArclenTable::from_path(path);
    let points: Vec<kurbo::Point> = (0..=count)
        .map(|i| table.endpoint_at_progress(i as f64 / count as f64).unwrap_or(start))
        .collect();
    if points.len() < 2 {
        return None;
    }

    let mut out = Vec::with_capacity(points.len());
    for (i, point) in points.iter().enumerate() {
        // The heading at a sample is the chord that reaches it; the first
        // sample has no chord behind it, so it borrows the one ahead.
        let (a, b) = if i == 0 {
            (points[0], points[1])
        } else {
            (points[i - 1], *point)
        };
        let heading = (b.y - a.y).atan2(b.x - a.x);
        out.push((*point, heading));
    }
    Some(out)
}

/// Fraction of the travel an `[anticipate: …]` counter-move leans back by.
const ANTICIPATION_LEAN: f32 = 0.12;

/// Insert the counter-move that precedes a translation: the actor leans *back*
/// by a fraction of its travel across the anticipation window, then starts the
/// real move from that leaned position. This is the anticipation beat the motion
/// craft tables put at 60–120 ms — without it a translation reads as a value
/// being dialled rather than an object deciding to go.
///
/// Returns the value the `t_start` keyframe should hold, or `None` when there is
/// nothing to anticipate from (no window, or the action starts at t=0).
pub(super) fn anticipation_start(
    geometry: &mut crate::timeline::animation_track::GeometryTracks,
    anticipate_ms: f64,
    t_start_ms: u64,
    start_offset: [f32; 2],
    travel: [f32; 2],
) -> Option<[f32; 2]> {
    if anticipate_ms <= 0.0 || t_start_ms == 0 {
        return None;
    }
    let t_anti = t_start_ms.saturating_sub(anticipate_ms as u64);
    if t_anti >= t_start_ms {
        return None;
    }
    let leaned = [
        start_offset[0] - travel[0] * ANTICIPATION_LEAN,
        start_offset[1] - travel[1] * ANTICIPATION_LEAN,
    ];
    geometry
        .motion_offset
        .ensure([0.0, 0.0])
        .add_keyframe(t_anti, start_offset, Easing::EaseInOut);
    Some(leaned)
}
