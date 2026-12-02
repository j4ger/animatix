//! Read compiled camera constraints and sample their geometry for offline review.
use super::{SceneDimensions, ShotSubject, Timeline};
use kurbo::Point;

/// A scene-local constraint and its resolved authoring parameters.
#[derive(Clone, Debug)]
pub struct CameraShotInfo {
    /// Inclusive start on the scene clock.
    pub start_ms: u64,
    /// Exclusive end on the scene clock.
    pub end_ms: u64,
    /// Fraction of the shot spent entering or exiting, at each end.
    pub ramp: f64,
    /// Tracking smoothing window in milliseconds.
    pub smooth_ms: u64,
    /// Easing in source notation.
    pub easing: String,
    /// Resolved target and framing constraints.
    pub subject: CameraShotSubject,
}

/// A named actor point, or actors fitted into one viewport.
#[derive(Clone, Debug)]
pub enum CameraShotSubject {
    /// Track one named actor point.
    Follow {
        /// Qualified actor label and point name.
        target: String,
    },
    /// Fit several actors into one viewport.
    Frame {
        /// Resolved actor labels.
        targets: Vec<String>,
        /// Inset in viewport pixels.
        padding: f64,
        /// Maximum full-strength zoom.
        max_zoom: f64,
    },
}

/// The base anchor and the projected actor point, both in viewport pixels.
#[derive(Clone, Copy, Debug)]
pub struct CameraFollowPoints {
    /// Interpolated base anchor before directional lead.
    pub anchor: [f64; 2],
    /// Projected location of the named actor point.
    pub actual: [f64; 2],
}

impl Timeline {
    /// Constraints in timeline order, after resolving timing, variables and actor names.
    pub fn camera_shots(&self) -> Vec<CameraShotInfo> {
        self.camera
            .follows
            .0
            .iter()
            .map(|(&start, shot)| {
                let subject = match &shot.subject {
                    ShotSubject::Point { actor, point, .. } => CameraShotSubject::Follow {
                        target: format!(
                            "{}.{}",
                            self.world.label(*actor).unwrap_or_default(),
                            point.as_str()
                        ),
                    },
                    ShotSubject::Group(group) => CameraShotSubject::Frame {
                        targets: group
                            .targets
                            .iter()
                            .filter_map(|id| self.world.label(*id).map(str::to_owned))
                            .collect(),
                        padding: group.padding,
                        max_zoom: group.max_zoom,
                    },
                };
                CameraShotInfo {
                    start_ms: start,
                    end_ms: shot.end,
                    ramp: shot.ramp,
                    smooth_ms: shot.smooth_ms,
                    easing: crate::easing::easing_source_form(shot.easing),
                    subject,
                }
            })
            .collect()
    }

    /// Inspect a point-follow in a source-driven frame. Keep additional geometry
    /// queries in the review path so playback and export pay no inspection cost.
    pub fn camera_follow_points(
        &self,
        time: u64,
        dims: SceneDimensions,
    ) -> Option<CameraFollowPoints> {
        let (&start, shot) = self.camera.follows.0.range(..=time).next_back()?;
        let ShotSubject::Point {
            actor,
            point,
            anchor,
            anchor_to,
            ..
        } = &shot.subject
        else {
            return None;
        };
        if time >= shot.end {
            return None;
        }
        let mut overrides = Default::default();
        let mut env = self.build_frame_env_internal(time, dims, &overrides);
        for program in &self.modifier_programs {
            self.apply_modifier_program(program, time, dims, &mut env, &mut overrides)
                .ok()?;
        }
        let mut frame = Self::point_query_frame(time, dims, &overrides);
        frame.frame_env = Some(&env);
        let target = self.actor_point(*actor, *point, &frame, false)?;
        self.apply_camera_follow(time, dims, &mut overrides, Some(&env))?;
        let camera =
            self.camera
                .sample(time, dims, overrides.get(crate::timeline::camera::CAMERA_TARGET));
        let actual = camera.for_layer(self.camera_weight(*actor)) * target;
        let anchor = if let Some(to) = anchor_to {
            let progress = (time - start) as f64 / (shot.end - start) as f64;
            let mix =
                f64::from(crate::easing::apply_easing(progress as f32, shot.easing)).clamp(0., 1.);
            Point::new(anchor[0], anchor[1]).lerp(Point::new(to[0], to[1]), mix)
        } else {
            Point::new(anchor[0], anchor[1])
        };
        Some(CameraFollowPoints {
            anchor: [
                anchor.x * f64::from(dims.width),
                anchor.y * f64::from(dims.height),
            ],
            actual: [actual.x, actual.y],
        })
    }
}
