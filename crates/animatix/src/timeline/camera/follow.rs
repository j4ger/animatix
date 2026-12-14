//! Bounded follow shots. Bind an actor point at build time and sample it after
//! frame-local modifiers, before the shared render/hit/filter camera is read.

pub(crate) mod review;

use std::collections::BTreeMap;

use super::super::actor_points::ActorPoint;
use super::super::{Easing, EntityId, Environment, SceneDimensions, Timeline, Value};
use crate::ast::{Expr, Modifier};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use kurbo::Point;

#[derive(Clone, Debug, Default)]
pub(super) struct FollowShots(BTreeMap<u64, FollowShot>);

#[derive(Clone, Debug)]
struct FollowShot {
    span: Option<crate::ast::Span>,
    end: u64,
    subject: ShotSubject,
    ramp: f64,
    smooth_ms: u64,
    easing: Easing,
}

#[derive(Clone, Debug)]
enum ShotSubject {
    Group(super::group::GroupFraming),
    Point {
        actor: EntityId,
        point: ActorPoint,
        anchor: [f64; 2],
        lead: [f64; 2],
        anchor_to: Option<[f64; 2]>,
        lead_to: Option<[f64; 2]>,
    },
}

impl FollowShots {
    pub(super) fn end(&self) -> Option<u64> {
        self.0.last_key_value().map(|(_, shot)| shot.end)
    }
}

impl Timeline {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn bind_camera_shot(
        &mut self,
        property: &str,
        value: &Expr,
        modifiers: &[Modifier],
        env: &Environment,
        start: u64,
        end: u64,
        easing: Easing,
        span: Option<crate::ast::Span>,
    ) -> Result<(), Box<Diagnostic>> {
        let invalid = |message: &str| {
            Box::new(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    message.to_owned(),
                )
                .with_subject(format!("camera.{property}")),
            )
        };
        if end <= start {
            return Err(invalid("camera shot requires a positive duration"));
        }
        let shots = &self.camera.follows.0;
        if shots.range(..end).next_back().is_some_and(|(_, shot)| shot.end > start) {
            return Err(invalid(
                "camera shot intervals overlap; end one shot before starting another",
            ));
        }
        let mut anchor = [0.5, 0.5];
        let mut ramp = 0.0;
        let mut smooth_ms = 0;
        let mut anchor_to = None;
        let mut lead_to = None;
        let mut lead = [0.0, 0.0];
        for modifier in modifiers {
            match modifier.name.as_deref() {
                Some(name @ ("anchor" | "anchor_to")) => {
                    match super::super::evaluate_expr(&modifier.value, env) {
                        Ok(Value::Vec2(pair)) if pair.iter().all(|v| (0.0..=1.0).contains(v)) => {
                            if name == "anchor" {
                                anchor = pair;
                            } else {
                                anchor_to = Some(pair);
                            }
                        },
                        _ => {
                            return Err(invalid(&format!(
                                "camera.follow {name} expects a normalized (x, y) pair in [0, 1]"
                            )));
                        },
                    }
                },
                Some(name @ ("lead" | "lead_to")) => {
                    match super::super::evaluate_expr(&modifier.value, env) {
                        Ok(Value::Vec2(pair))
                            if pair.iter().all(|v| v.is_finite() && *v >= 0.0) =>
                        {
                            if name == "lead" {
                                lead = pair;
                            } else {
                                lead_to = Some(pair);
                            }
                        },
                        _ => {
                            return Err(invalid(&format!(
                                "camera.follow {name} expects nonnegative pixel limits (x, y)"
                            )));
                        },
                    }
                },
                Some("smooth") => match super::super::evaluate_expr(&modifier.value, env) {
                    Ok(Value::Duration(seconds)) if seconds.is_finite() && seconds >= 0.0 => {
                        smooth_ms = (seconds * 1000.).round() as u64;
                    },
                    _ => {
                        return Err(invalid(
                            "camera smooth expects a nonnegative duration such as 900ms",
                        ));
                    },
                },
                Some("ramp") => match super::super::evaluate_expr(&modifier.value, env) {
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
        let subject = if property == "frame" {
            ShotSubject::Group(
                super::group::GroupFraming::bind(self, value, modifiers, env)
                    .map_err(|message| invalid(&message))?,
            )
        } else {
            let (label, point) =
                super::super::lookup::actor_point_reference(value, env).ok_or_else(|| {
                    invalid("camera.follow expects an actor point such as marker.center")
                })?;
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
                && point != ActorPoint::Bounds(super::super::SceneAnchor::Center)
            {
                return Err(invalid("camera.follow expects .center on an Anchor"));
            }
            ShotSubject::Point {
                anchor_to,
                lead_to,
                actor: id,
                point,
                anchor,
                lead,
            }
        };
        self.camera.follows.0.insert(
            start,
            FollowShot {
                span,
                end,
                subject,
                ramp,
                smooth_ms,
                easing,
            },
        );
        Ok(())
    }

    pub(crate) fn apply_camera_follow(
        &self,
        time: u64,
        dims: SceneDimensions,
        overrides: &mut super::super::modifier_runtime::ir::FrameOverrides,
        env: Option<&Environment>,
        inspect: Option<&mut Option<review::CameraFollowPoints>>,
    ) -> Option<[f64; 2]> {
        let (&start, shot) = self.camera.follows.0.range(..=time).next_back()?;
        if time >= shot.end {
            return None;
        }
        let mut frame = Self::point_query_frame(
            time,
            dims,
            super::super::modifier_runtime::ir::FrameOverridesRef::from(&*overrides),
        );
        frame.frame_env = env;
        let camera = self.camera.sample(
            time,
            dims,
            overrides.get(&self.world, super::CAMERA_TARGET),
        );
        let strength = if shot.ramp > 0.0 {
            let edge = (time - start).min(shot.end - time) as f64;
            let progress = (edge / ((shot.end - start) as f64 * shot.ramp)).min(1.0);
            f64::from(crate::easing::apply_easing(progress as f32, shot.easing))
        } else {
            1.0
        };
        let window = super::smoothing::Window::new(start, shot.end, time, shot.smooth_ms);
        let (actor, point, anchor, lead) = match &shot.subject {
            ShotSubject::Group(group) => {
                if let Some((pan, zoom)) =
                    group.fit(self, &frame, camera, strength, window.as_ref())
                {
                    overrides.set_by_world_label(
                        &self.world,
                        super::CAMERA_TARGET,
                        "at",
                        Value::Vec2([pan.x, pan.y]),
                    );
                    overrides.set_by_world_label(
                        &self.world,
                        super::CAMERA_TARGET,
                        "zoom",
                        Value::Num(zoom),
                    );
                }
                return None;
            },
            ShotSubject::Point {
                actor,
                point,
                anchor,
                lead,
                anchor_to,
                lead_to,
            } => {
                if anchor_to.is_none() && lead_to.is_none() {
                    (*actor, *point, *anchor, *lead)
                } else {
                    let progress = (time - start) as f64 / (shot.end - start) as f64;
                    let mix = f64::from(crate::easing::apply_easing(progress as f32, shot.easing))
                        .clamp(0., 1.);
                    let interpolate = |from: [f64; 2], to: Option<[f64; 2]>| {
                        let goal = to.unwrap_or(from);
                        std::array::from_fn(|i| from[i] + (goal[i] - from[i]) * mix)
                    };
                    (*actor, *point, interpolate(*anchor, *anchor_to), interpolate(*lead, *lead_to))
                }
            },
        };
        let target = self.actor_point(actor, point, &frame, false)?;
        let anchor =
            Point::new(anchor[0] * f64::from(dims.width), anchor[1] * f64::from(dims.height));
        let weight = self.camera_weight(actor);
        if weight == 0.0 {
            return None;
        }
        let resolver = super::super::callout_geometry::FrameTargetResolver {
            timeline: self,
            frame: &frame,
        };
        let transform = camera.for_layer(weight);
        let sample = |ms| resolver.scene_point_at(actor, point, ms);
        let (tracked, offset) = if let Some(window) = window {
            window.follow(sample, transform, lead).unwrap_or((target, kurbo::Vec2::ZERO))
        } else {
            let offset = if lead != [0., 0.] {
                sample(time.saturating_sub(200).max(start))
                    .zip(sample(time.saturating_add(200).min(shot.end)))
                    .map_or(kurbo::Vec2::ZERO, |(a, b)| {
                        super::smoothing::lead_offset(transform * b - transform * a, lead)
                    })
            } else {
                kurbo::Vec2::ZERO
            };
            (target, offset)
        };
        let aim = anchor - offset;
        let pan = camera.tracking_pan(tracked, aim, weight, strength);
        overrides.set_by_world_label(
            &self.world,
            super::CAMERA_TARGET,
            "at",
            Value::Vec2([pan.x, pan.y]),
        );
        if let Some(points) = inspect {
            // Project the actual actor through the same (possibly ramped) pose used to draw it.
            let pose = self.camera.sample(
                time,
                dims,
                overrides.get(&self.world, super::CAMERA_TARGET),
            );
            let actual = pose.for_layer(weight) * target;
            *points = Some(review::CameraFollowPoints {
                anchor: [anchor.x, anchor.y],
                actual: [actual.x, actual.y],
            });
        }
        let expected = camera.authored_offset(weight)
            + aim.to_vec2()
            + (transform * target - transform * tracked);
        Some([expected.x, expected.y])
    }
}
