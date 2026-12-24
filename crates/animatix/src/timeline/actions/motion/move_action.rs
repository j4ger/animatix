use super::helpers::*;
use super::*;

/// Move the target to an absolute position (optionally along a path).
pub struct Move;

impl BuiltinAction for Move {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Move.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        // `move target along: {…} [2s]` traces a route instead of translating:
        // the path is sampled by arc length and baked into position (and, with
        // `orient: true`, rotation) keyframes, so the motion is exact under
        // scrubbing and needs no frame-time state.
        if let Some(along) = action.modifiers.iter().find(|m| m.name.as_deref() == Some("along")) {
            run_move_along(action, along, time_ms, timeline, diagnostics);
            return;
        }
        let Some(target_offset) = parse_vec2_modifier(
            &action.modifiers,
            timeline,
            "to",
            "Move action requires a 'to' vec2 modifier such as [to: (140, -40)], \
             or an 'along' path such as [along: {move_to(100, 100), line_to(500, 300)}].",
            diagnostics,
        ) else {
            return;
        };

        let timing =
            super::super::ActionTiming::parse_excluding(action, &["to"], time_ms, diagnostics);

        apply_motion_offset(action, timing, MotionOffset::To(target_offset), timeline, diagnostics);
    }
}

/// Expand `move … [along: {…}]` into arc-length-sampled keyframes.
fn run_move_along(
    action: &BuiltinInvocation,
    along: &crate::ast::Modifier,
    time_ms: f64,
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let timing = super::super::ActionTiming::parse_excluding(
        action,
        &["along", "orient"],
        time_ms,
        diagnostics,
    );
    if timing.duration_ms <= 0.0 {
        diagnostics.push(Diagnostic::warning(
            DiagnosticCode::InvalidModifierValue,
            DiagnosticPhase::Build,
            "`move … [along: …]` needs a duration, e.g. [along: {…}, 2s].".to_string(),
        ));
        return;
    }
    let orient = action
        .modifiers
        .iter()
        .find(|m| m.name.as_deref() == Some("orient"))
        .is_some_and(|m| matches!(m.value, crate::ast::Expr::Bool(true)));

    let t_start_ms = timing.t_start_ms;
    let t_end_ms = timing.t_end_ms;
    let span = t_end_ms.saturating_sub(t_start_ms);
    let samples = (span / 40).clamp(8, 48) as usize;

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

        // Resolve and sample the route before touching any track: the path
        // expression reads the build environment, and the keyframe writes below
        // need `timeline` mutably.
        let points = {
            let env = &timeline.env;
            match crate::timeline::path_commands::evaluate(&along.value, env) {
                Ok(path) => match sample_path_along(&path, samples) {
                    Some(pts) => pts,
                    None => {
                        diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::InvalidModifierValue,
                                DiagnosticPhase::Build,
                                format!(
                                    "`{target}`: 'along' path has no drawable length to sample"
                                ),
                            )
                            .with_subject(target),
                        );
                        continue;
                    },
                },
                Err(error) => {
                    diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::InvalidModifierValue,
                            DiagnosticPhase::Build,
                            format!(
                                "`{target}`: 'along' expects a list of path commands, e.g. \
                                 {{move_to(100, 100), line_to(500, 300)}}; {error}"
                            ),
                        )
                        .with_subject(target),
                    );
                    Vec::new()
                },
            }
        };
        if points.is_empty() {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidModifierValue,
                    DiagnosticPhase::Build,
                    format!("`{target}`: the 'along' path has no length to travel"),
                )
                .with_subject(target),
            );
            continue;
        }

        let track_id = match timeline.world.get_id(target) {
            Some(id) => id,
            None => continue,
        };
        let geometry = std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(track_id);
        // Positions are absolute scene coordinates: the route is drawn where the
        // actor should go, so the authored `at` only matters before it starts.
        // Intermediate samples are linear (equal arc-length spacing *is* the
        // constant speed); the authored ease applies to the final segment.
        for (i, (point, angle)) in points.iter().enumerate() {
            let at = t_start_ms + (span as f64 * (i as f64 / samples as f64)) as u64;
            let easing = if i == samples {
                timing.easing
            } else {
                Easing::Linear
            };
            geometry.position.ensure([0.0, 0.0]).add_keyframe(
                at.min(t_end_ms),
                [point.x as f32, point.y as f32],
                easing,
            );
            if orient {
                geometry
                    .rotation
                    .ensure(0.0)
                    .add_keyframe(at.min(t_end_ms), *angle as f32, easing);
            }
        }
    }
}
