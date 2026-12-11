//! Read compiled camera constraints and sample their geometry for offline review.
use super::{SceneDimensions, ShotSubject, Timeline};

/// A scene-local constraint and its resolved authoring parameters.
#[derive(Clone, Debug)]
pub struct CameraShotInfo {
    /// Source path and one-based declaration line, when built from a module graph.
    pub source: Option<(std::path::PathBuf, usize)>,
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
                let source = shot.span.and_then(|span| {
                    let files = &self.env.function_context.as_ref()?.source_files;
                    Some((files.get(&span.file?)?.clone(), span.start_line))
                });
                CameraShotInfo {
                    source,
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
        let (_, shot) = self.camera.follows.0.range(..=time).next_back()?;
        if time >= shot.end || !matches!(shot.subject, ShotSubject::Point { .. }) {
            return None;
        }
        let mut overrides = crate::timeline::modifier_runtime::ir::FrameOverrides::default();
        let mut env = self.build_frame_env_internal(time, dims, &Default::default());
        for program in &self.modifier_programs {
            self.apply_modifier_program_into(program, time, dims, &mut env, &mut overrides)
                .ok()?;
        }
        let mut points = None;
        self.apply_camera_follow(time, dims, &mut overrides, Some(&env), Some(&mut points))?;
        points
    }
}
