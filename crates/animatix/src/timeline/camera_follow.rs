//! Bounded follow shots. Bind an actor point at build time and sample it after
//! frame-local modifiers, before the shared render/hit/filter camera is read.

use std::collections::BTreeMap;

use super::actor_points::ActorPoint;
use super::{Easing, EntityId, Environment, SceneDimensions, Timeline, Value};
use crate::ast::{Expr, Modifier};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::modifier_runtime::ir::ModifierOverrides;
use kurbo::Point;

#[derive(Clone, Debug, Default)]
pub(super) struct FollowShots(BTreeMap<u64, FollowShot>);

#[derive(Clone, Debug)]
struct FollowShot {
    end: u64,
    actor: EntityId,
    point: ActorPoint,
    anchor: [f64; 2],
    lead: [f64; 2],
    ramp: f64,
    easing: Easing,
}

impl FollowShots {
    pub(super) fn end(&self) -> Option<u64> {
        self.0.last_key_value().map(|(_, shot)| shot.end)
    }
}

impl Timeline {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn bind_camera_follow(
        &mut self,
        value: &Expr,
        modifiers: &[Modifier],
        env: &Environment,
        start: u64,
        end: u64,
        easing: Easing,
    ) -> Result<(), Box<Diagnostic>> {
        let invalid = |message: &str| {
            Box::new(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    message.to_owned(),
                )
                .with_subject("camera.follow"),
            )
        };
        if end <= start {
            return Err(invalid("camera.follow requires a positive duration"));
        }
        let shots = &self.camera.follows.0;
        if shots.range(..end).next_back().is_some_and(|(_, shot)| shot.end > start) {
            return Err(invalid(
                "camera.follow intervals overlap; end one shot before starting another",
            ));
        }
        let (label, point) = super::lookup::actor_point_reference(value, env)
            .ok_or_else(|| invalid("camera.follow expects an actor point such as marker.center"))?;
        let id = self
            .world
            .get_id(&label)
            .or_else(|| {
                let path: Vec<_> = label.split('.').collect();
                self.world.resolve_path(&path).and_then(|label| self.world.get_id(&label))
            })
            .ok_or_else(|| invalid(&format!("camera.follow target '{label}' is unknown")))?;
        if self.camera_weight(id) == 0.0 {
            return Err(invalid("camera.follow target is fixed to the viewport"));
        }
        if self.world.actor_type(id) == "Anchor"
            && point != ActorPoint::Bounds(super::SceneAnchor::Center)
        {
            return Err(invalid("camera.follow expects .center on an Anchor"));
        }
        let mut anchor = [0.5, 0.5];
        let mut ramp = 0.0;
        let mut lead = [0.0, 0.0];
        for modifier in modifiers {
            match modifier.name.as_deref() {
                Some("anchor") => match super::evaluate_expr(&modifier.value, env) {
                    Ok(Value::Vec2(pair)) if pair.iter().all(|v| (0.0..=1.0).contains(v)) => {
                        anchor = pair
                    },
                    _ => {
                        return Err(invalid(
                            "camera.follow anchor expects a normalized (x, y) pair in [0, 1]",
                        ));
                    },
                },
                Some("lead") => match super::evaluate_expr(&modifier.value, env) {
                    Ok(Value::Vec2(pair)) if pair.iter().all(|v| v.is_finite() && *v >= 0.0) => {
                        lead = pair
                    },
                    _ => {
                        return Err(invalid(
                            "camera.follow lead expects nonnegative pixel limits (x, y)",
                        ));
                    },
                },
                Some("ramp") => match super::evaluate_expr(&modifier.value, env) {
                    Ok(Value::Num(v)) if (0.0..=0.5).contains(&v) => ramp = v,
                    _ => {
                        return Err(invalid(
                            "camera.follow ramp expects a fraction between 0 and 0.5",
                        ));
                    },
                },
                _ => {}, // Timing and easing are handled by the ordinary assignment parser.
            }
        }
        self.camera.follows.0.insert(
            start,
            FollowShot {
                end,
                actor: id,
                point,
                anchor,
                lead,
                ramp,
                easing,
            },
        );
        Ok(())
    }

    pub(super) fn apply_camera_follow(
        &self,
        time: u64,
        dims: SceneDimensions,
        overrides: &mut ModifierOverrides,
        env: Option<&Environment>,
    ) {
        let Some((&start, shot)) = self.camera.follows.0.range(..=time).next_back() else {
            return;
        };
        if time >= shot.end {
            return;
        }
        let mut frame = Self::point_query_frame(time, dims, overrides);
        frame.frame_env = env;
        let Some(target) = self.actor_point(shot.actor, shot.point, &frame, false) else {
            return;
        };
        let camera = self.camera.sample(time, dims, overrides.get(super::camera::CAMERA_TARGET));
        let anchor = Point::new(
            shot.anchor[0] * f64::from(dims.width),
            shot.anchor[1] * f64::from(dims.height),
        );
        let weight = self.camera_weight(shot.actor);
        if weight == 0.0 {
            return;
        }
        let strength = if shot.ramp > 0.0 {
            let edge = (time - start).min(shot.end - time) as f64;
            let progress = (edge / ((shot.end - start) as f64 * shot.ramp)).min(1.0);
            f64::from(crate::easing::apply_easing(progress as f32, shot.easing))
        } else {
            1.0
        };
        // A centered 400 ms window is independent of playback order and leads into
        // starts and turns. Measure motion in today's camera basis, excluding camera motion.
        let mut aim = anchor;
        if shot.lead != [0.0, 0.0] {
            let resolver = super::callout_geometry::FrameTargetResolver {
                timeline: self,
                frame: &frame,
            };
            if let (Some(before), Some(after)) = (
                resolver.scene_point_at(
                    shot.actor,
                    shot.point,
                    time.saturating_sub(200).max(start),
                ),
                resolver.scene_point_at(
                    shot.actor,
                    shot.point,
                    time.saturating_add(200).min(shot.end),
                ),
            ) {
                let transform = camera.for_layer(weight);
                let travel = transform * after - transform * before;
                let offset = |pixels: f64, limit: f64| {
                    if limit > 0.0 {
                        limit * (pixels / limit).tanh()
                    } else {
                        0.0
                    }
                };
                aim -= kurbo::Vec2::new(
                    offset(travel.x, shot.lead[0]),
                    offset(travel.y, shot.lead[1]),
                );
            }
        }
        let pan = camera.tracking_pan(target, aim, weight, strength);
        overrides
            .entry(super::camera::CAMERA_TARGET.into())
            .or_default()
            .insert("at".into(), Value::Vec2([pan.x, pan.y]));
    }
}
