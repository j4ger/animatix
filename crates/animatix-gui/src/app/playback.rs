use super::*;
use animatix::composition::presentation::{self, StepDecision};

pub(crate) fn format_timecode(time: f64, fps: f32) -> String {
    let total_seconds = time.max(0.0);
    let hours = (total_seconds / 3600.0).floor() as u32;
    let minutes = ((total_seconds % 3600.0) / 60.0).floor() as u32;
    let seconds = (total_seconds % 60.0).floor() as u32;
    let fps = f64::from(fps.max(1.0));
    let frame = animatix::time::frame_at_or_before(total_seconds, fps)
        .saturating_sub(animatix::time::frame_at_or_after(total_seconds.floor(), fps));
    format!("{:02}:{:02}:{:02}:{:02}", hours, minutes, seconds, frame)
}

/// Predicted result of one playback tick without mutating [`PlaybackController`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlaybackStep {
    pub(crate) time_s: f64,
    pub(crate) ping_pong_direction: i32,
    pub(crate) is_playing: bool,
    pub(crate) paused_at_step: bool,
}

impl PlaybackController {
    /// Read the current playback time in seconds.
    pub(crate) fn current_time_s(&self) -> f64 {
        self.current_time_s
    }

    /// Jump to an absolute time (clamped to [0, duration]).
    pub(crate) fn scrub_to(&mut self, time_s: f64) {
        let max_duration = if self.duration_s.is_finite() {
            self.duration_s.max(0.1)
        } else {
            0.1
        };
        let sanitized = if time_s.is_finite() { time_s } else { 0.0 };
        self.current_time_s = sanitized.clamp(0.0, max_duration);
        self.is_playing = false;
    }

    /// Restore playback state captured by an undo/redo snapshot.
    pub(crate) fn restore_snapshot_state(
        &mut self,
        time_s: f64,
        loop_start_s: Option<f64>,
        loop_end_s: Option<f64>,
    ) {
        self.scrub_to(time_s);
        self.loop_start_s = loop_start_s;
        self.loop_end_s = loop_end_s;
    }

    pub(super) fn clamp_time(&mut self) {
        let max_duration = if self.duration_s.is_finite() {
            self.duration_s.max(0.1)
        } else {
            0.1
        };
        let sanitized = if self.current_time_s.is_finite() {
            self.current_time_s
        } else {
            0.0
        };
        self.current_time_s = sanitized.clamp(0.0, max_duration);
    }

    /// Clear a review loop when a source edit makes its interval unreachable.
    pub(crate) fn validate_review_loop(&mut self) -> bool {
        match (self.loop_start_s, self.loop_end_s) {
            (None, None) => false,
            (Some(start), Some(end))
                if start.is_finite()
                    && end.is_finite()
                    && start >= 0.0
                    && end > start
                    && end <= self.duration_s =>
            {
                false
            },
            _ => {
                self.loop_start_s = None;
                self.loop_end_s = None;
                self.ping_pong_direction = 1;
                true
            },
        }
    }

    /// Advance by one frame at the given fps. Stops playback.
    pub(crate) fn frame_step_forward(&mut self, fps: f32) {
        let fps = f64::from(fps.max(1.0));
        let frame = animatix::time::frame_at_or_before(self.current_time_s, fps);
        self.current_time_s =
            animatix::time::frame_seconds(frame.saturating_add(1), fps).min(self.duration_s);
        self.is_playing = false;
    }

    /// Rewind by one frame at the given fps. Stops playback.
    pub(crate) fn frame_step_backward(&mut self, fps: f32) {
        let fps = f64::from(fps.max(1.0));
        let frame = animatix::time::frame_at_or_after(self.current_time_s, fps);
        self.current_time_s = animatix::time::frame_seconds(frame.saturating_sub(1), fps);
        self.is_playing = false;
    }

    /// Return the current time formatted as HH:MM:SS:FF at the stored fps.
    pub(crate) fn timecode_string(&self) -> String {
        format_timecode(self.current_time_s, self.fps)
    }

    pub(super) fn go_to_next_keyframe(&mut self, keyframes: &[f64]) {
        if keyframes.is_empty() {
            return;
        }
        let next = keyframes
            .iter()
            .find(|&&t| t > self.current_time_s)
            .copied()
            .unwrap_or(self.duration_s);
        self.current_time_s = next;
        self.clamp_time();
        self.is_playing = false;
    }

    pub(super) fn go_to_previous_keyframe(&mut self, keyframes: &[f64]) {
        if keyframes.is_empty() {
            return;
        }
        let prev = keyframes
            .iter()
            .rev()
            .find(|&&t| t < self.current_time_s)
            .copied()
            .unwrap_or(0.0);
        self.current_time_s = prev;
        self.clamp_time();
        self.is_playing = false;
    }

    pub(super) fn toggle_playback(&mut self) {
        if !self.is_playing {
            if let (Some(start), Some(end)) = (self.loop_start_s, self.loop_end_s)
                && end > start
            {
                if self.current_time_s >= end {
                    self.current_time_s = start;
                }
            } else if self.current_time_s >= self.duration_s {
                self.current_time_s = 0.0;
            }
        }
        self.is_playing = !self.is_playing;
    }

    pub(super) fn set_playing(&mut self, playing: bool) {
        if playing {
            if !self.is_playing {
                self.toggle_playback();
            }
        } else {
            self.is_playing = false;
        }
    }

    /// Pure prediction of one playback step from `(time_s, direction)` across
    /// `delta`, honoring `playback_speed`, `ping_pong`, review loop bounds, and
    /// presentation pause points. Shared by `tick()` and background lookahead.
    pub(crate) fn predict_step_from(
        &self,
        time_s: f64,
        direction: i32,
        delta: std::time::Duration,
    ) -> PlaybackStep {
        let dt = delta.as_secs_f64() * self.playback_speed as f64 * direction as f64;
        let next_time = time_s + dt;
        if !next_time.is_finite() {
            return PlaybackStep {
                time_s,
                ping_pong_direction: direction,
                is_playing: false,
                paused_at_step: self.paused_at_step,
            };
        }

        if self.presentation_mode
            && let Some(p) =
                presentation::crossed_pause(self.pause_points_s.iter().copied(), time_s, next_time)
        {
            return PlaybackStep {
                time_s: p,
                ping_pong_direction: direction,
                is_playing: false,
                paused_at_step: true,
            };
        }

        if let (Some(start), Some(end)) = (self.loop_start_s, self.loop_end_s)
            && end > start
        {
            if self.ping_pong {
                if next_time >= end && direction > 0 {
                    return PlaybackStep {
                        time_s: end,
                        ping_pong_direction: -1,
                        is_playing: true,
                        paused_at_step: self.paused_at_step,
                    };
                }
                if next_time <= start && direction < 0 {
                    return PlaybackStep {
                        time_s: start,
                        ping_pong_direction: 1,
                        is_playing: true,
                        paused_at_step: self.paused_at_step,
                    };
                }
            } else if next_time >= end {
                // Looping takes priority over end-of-timeline stop.
                return PlaybackStep {
                    time_s: start,
                    ping_pong_direction: direction,
                    is_playing: true,
                    paused_at_step: self.paused_at_step,
                };
            }
        }

        if next_time >= self.duration_s {
            if self.ping_pong {
                PlaybackStep {
                    time_s: self.duration_s,
                    ping_pong_direction: -1,
                    is_playing: true,
                    paused_at_step: self.paused_at_step,
                }
            } else {
                PlaybackStep {
                    time_s: self.duration_s,
                    ping_pong_direction: direction,
                    is_playing: false,
                    paused_at_step: self.paused_at_step,
                }
            }
        } else if next_time <= 0.0 {
            if self.ping_pong {
                PlaybackStep {
                    time_s: 0.0,
                    ping_pong_direction: 1,
                    is_playing: true,
                    paused_at_step: self.paused_at_step,
                }
            } else {
                PlaybackStep {
                    time_s: 0.0,
                    ping_pong_direction: direction,
                    is_playing: false,
                    paused_at_step: self.paused_at_step,
                }
            }
        } else {
            PlaybackStep {
                time_s: next_time,
                ping_pong_direction: direction,
                is_playing: true,
                paused_at_step: self.paused_at_step,
            }
        }
    }

    /// Predict the next playback step from the controller's current state.
    pub(crate) fn predict_step(&self, delta: std::time::Duration) -> PlaybackStep {
        if !self.is_playing {
            return PlaybackStep {
                time_s: self.current_time_s,
                ping_pong_direction: self.ping_pong_direction,
                is_playing: false,
                paused_at_step: self.paused_at_step,
            };
        }
        self.predict_step_from(self.current_time_s, self.ping_pong_direction, delta)
    }

    /// Predict the next `count` timestamps in continuous playback using `step_dt`.
    pub(crate) fn predict_upcoming_times(
        &self,
        count: usize,
        step_dt: std::time::Duration,
    ) -> Vec<f64> {
        if !self.is_playing || count == 0 || step_dt.is_zero() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(count);
        let mut t = self.current_time_s;
        let mut dir = self.ping_pong_direction;
        for _ in 0..count {
            let step = self.predict_step_from(t, dir, step_dt);
            out.push(step.time_s);
            if !step.is_playing {
                break;
            }
            t = step.time_s;
            dir = step.ping_pong_direction;
        }
        out
    }

    pub(super) fn tick(&mut self, delta: std::time::Duration) {
        if !self.is_playing {
            return;
        }
        let step = self.predict_step(delta);
        self.current_time_s = step.time_s;
        self.ping_pong_direction = step.ping_pong_direction;
        self.is_playing = step.is_playing;
        self.paused_at_step = step.paused_at_step;
    }

    pub(crate) fn presentation_step_next(&mut self) {
        let decision = presentation::step_forward(
            self.pause_points_s.iter().copied(),
            self.current_time_s,
            self.duration_s,
            self.is_playing,
        );
        self.apply_presentation_step(decision);
    }

    pub(crate) fn presentation_step_prev(&mut self) {
        let decision =
            presentation::step_back(self.pause_points_s.iter().copied(), self.current_time_s);
        self.apply_presentation_step(decision);
    }

    fn apply_presentation_step(&mut self, decision: StepDecision) {
        if let StepDecision::PauseAt(time) = decision {
            self.current_time_s = time;
        } else if matches!(decision, StepDecision::PauseAtStart | StepDecision::Restart) {
            self.current_time_s = 0.0;
        }
        self.is_playing =
            !matches!(decision, StepDecision::PauseAt(_) | StepDecision::PauseAtStart);
        self.paused_at_step = !self.is_playing;
    }

    pub(crate) fn toggle_presentation_mode(&mut self) {
        self.presentation_mode = !self.presentation_mode;
        if self.presentation_mode {
            self.is_playing = false;
            self.paused_at_step = true;
        }
    }
}

#[cfg(test)]
mod review_loop_tests {
    use crate::app::PreviewPaneState;
    use animatix::timeline::SceneDimensions;

    #[test]
    fn shared_timecode_tracks_the_frame_boundary() {
        let at = animatix::time::frame_seconds(201, 25.0);
        assert_eq!(super::format_timecode(at.next_down(), 25.0), "00:00:08:00");
        assert_eq!(super::format_timecode(at, 25.0), "00:00:08:01");
        assert_eq!(super::format_timecode(at.next_up(), 25.0), "00:00:08:01");
    }

    #[test]
    fn source_shrink_clears_unreachable_loop_but_preserves_valid_loop() {
        let mut p = PreviewPaneState::new(
            10.0,
            SceneDimensions {
                width: 640,
                height: 360,
            },
        );
        p.playback.loop_start_s = Some(2.0);
        p.playback.loop_end_s = Some(7.0);
        assert!(!p.playback.validate_review_loop());
        p.playback.duration_s = 5.0;
        assert!(p.playback.validate_review_loop());
        assert_eq!(p.playback.loop_start_s, None);
        assert_eq!(p.playback.loop_end_s, None);
    }
    #[test]
    fn malformed_review_loop_is_not_carried_into_playback() {
        let mut p = PreviewPaneState::new(
            10.0,
            SceneDimensions {
                width: 640,
                height: 360,
            },
        );
        for (a, b) in [
            (Some(f64::NAN), Some(2.0)),
            (Some(3.0), Some(2.0)),
            (None, Some(2.0)),
        ] {
            p.playback.loop_start_s = a;
            p.playback.loop_end_s = b;
            assert!(p.playback.validate_review_loop());
        }
    }

    #[test]
    fn toggle_playback_preserves_time_on_pause_and_respects_loop_on_resume() {
        let mut p = PreviewPaneState::new(
            10.0,
            SceneDimensions {
                width: 640,
                height: 360,
            },
        );
        // Pausing while at the end must not jump back to 0.
        p.playback.is_playing = true;
        p.playback.current_time_s = 10.0;
        p.playback.toggle_playback();
        assert!(!p.playback.is_playing);
        assert_eq!(p.playback.current_time_s, 10.0);

        // Resuming from the end without a loop restarts from 0.
        p.playback.toggle_playback();
        assert!(p.playback.is_playing);
        assert_eq!(p.playback.current_time_s, 0.0);

        // Resuming at or past loop_end_s with an active loop restarts from loop_start_s.
        p.playback.is_playing = false;
        p.playback.loop_start_s = Some(2.0);
        p.playback.loop_end_s = Some(6.0);
        p.playback.current_time_s = 6.5;
        p.playback.toggle_playback();
        assert!(p.playback.is_playing);
        assert_eq!(p.playback.current_time_s, 2.0);
    }
}
