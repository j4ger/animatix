//! Hold `T` for the time lens. Drag horizontally to scrub; scroll to zoom the ring.

use egui::{Pos2, Stroke};

use crate::app::design_tokens::spatial::STROKE_WIDTH;
use crate::app::design_tokens::typography::TextRole;

/// Radius of the time lens ring.
const LENS_RADIUS: f32 = 60.0;
/// Inner radius of the ring (hollow center).
const LENS_INNER_RADIUS: f32 = 40.0;

/// State for the time lens HUD.
pub struct TimeLens {
    /// Is the `T` key currently held?
    pub active: bool,
    /// Cursor position when lens activated.
    pub origin: Pos2,
    /// Playhead time captured when the current drag gesture began.
    anchor_time_s: Option<f64>,
    /// Time offset from drag start.
    pub drag_offset_s: f64,
    /// Time range visible in the ring (seconds total).
    pub visible_range_s: f64,
}

impl Default for TimeLens {
    fn default() -> Self {
        Self {
            active: false,
            origin: Pos2::ZERO,
            anchor_time_s: None,
            drag_offset_s: 0.0,
            visible_range_s: 5.0,
        }
    }
}

impl TimeLens {
    /// Process input and render the lens. Returns a new scrub time if user dragged.
    pub fn update_and_show(
        &mut self,
        ui: &mut egui::Ui,
        current_time_s: f64,
        duration_s: f64,
        keyframe_times: &[f64],
    ) -> Option<f64> {
        let wants_keyboard = ui.ctx().egui_wants_keyboard_input();
        let t_held = !wants_keyboard
            && ui.input(|i| {
                i.modifiers.is_none() && (i.key_pressed(egui::Key::T) || i.key_down(egui::Key::T))
            });

        if t_held && !self.active {
            self.active = true;
            self.origin = ui.ctx().input(|i| i.pointer.latest_pos()).unwrap_or(Pos2::ZERO);
            self.anchor_time_s = None;
            self.drag_offset_s = 0.0;
        }

        if !t_held && self.active {
            self.active = false;
            self.anchor_time_s = None;
            self.drag_offset_s = 0.0;
            return None;
        }

        if !self.active {
            return None;
        }

        if let Some(cursor) = ui.ctx().input(|i| i.pointer.latest_pos()) {
            self.origin = cursor;
        }

        let scroll = ui.input(|i| i.smooth_scroll_delta);
        if scroll.y != 0.0 {
            let factor = (f64::from(scroll.y) * 0.001).clamp(-4.0, 4.0).exp();
            self.visible_range_s = (self.visible_range_s * factor).clamp(0.5, duration_s.max(1.0));
        }

        let pointer_down = ui.input(|i| i.pointer.any_down());
        let delta_x = if pointer_down {
            ui.input(|i| i.pointer.delta().x)
        } else {
            0.0
        };
        let (center_time, scrub) =
            self.step_drag(current_time_s, duration_s, pointer_down, delta_x);

        self.render(ui, center_time, duration_s, keyframe_times);

        scrub
    }

    fn render(&self, ui: &mut egui::Ui, center_time: f64, duration_s: f64, keyframe_times: &[f64]) {
        let theme = eparts::theme(ui);
        let center = self.origin;
        let painter = ui.painter();

        // Backdrop dim
        let screen_rect = ui.ctx().viewport_rect();
        painter.rect_filled(screen_rect, 0.0, theme.palette.overlay.backdrop);

        // Outer ring background
        painter.circle_filled(center, LENS_RADIUS, theme.palette.surface.panel);
        painter.circle_stroke(center, LENS_RADIUS, Stroke::new(1.5, theme.palette.border.default));
        painter.circle_stroke(
            center,
            LENS_INNER_RADIUS,
            Stroke::new(STROKE_WIDTH, theme.palette.border.default),
        );

        // Time range on ring: center_time ± visible_range/2
        let range_start = (center_time - self.visible_range_s / 2.0).max(0.0);
        let range_end = (center_time + self.visible_range_s / 2.0).min(duration_s.max(0.1));
        let span = self.visible_range_s.max(0.1);

        let tick_step = if self.visible_range_s > 20.0 {
            5.0
        } else if self.visible_range_s <= 2.0 {
            0.25
        } else {
            1.0
        };
        let mut tick_time = (range_start / tick_step).ceil() * tick_step;
        while tick_time <= range_end {
            let angle = ring_angle(tick_time, center_time, span);
            let inner = Pos2::new(
                center.x + angle.cos() * LENS_INNER_RADIUS,
                center.y + angle.sin() * LENS_INNER_RADIUS,
            );
            let outer = Pos2::new(
                center.x + angle.cos() * (LENS_RADIUS - 2.0),
                center.y + angle.sin() * (LENS_RADIUS - 2.0),
            );
            painter
                .line_segment([inner, outer], Stroke::new(STROKE_WIDTH, theme.palette.lines.grid));
            tick_time += tick_step;
        }

        for &kf in keyframe_times {
            if kf < range_start || kf > range_end {
                continue;
            }
            let angle = ring_angle(kf, center_time, span);
            let dot_pos = Pos2::new(
                center.x + angle.cos() * ((LENS_RADIUS + LENS_INNER_RADIUS) / 2.0),
                center.y + angle.sin() * ((LENS_RADIUS + LENS_INNER_RADIUS) / 2.0),
            );
            let is_current = (kf - center_time).abs() < 0.05;
            let color = if is_current {
                theme.palette.status.warning
            } else {
                theme.palette.accent.primary
            };
            let size = if is_current { 4.5 } else { 3.0 };
            painter.circle_filled(dot_pos, size, color);
        }

        // Center timecode
        let time_text = format!("{:.2}s", center_time);
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            &time_text,
            TextRole::Title.font_id(),
            theme.palette.text.primary,
        );

        // Range indicator below center
        let range_text = format!("±{:.1}s", self.visible_range_s / 2.0);
        painter.text(
            Pos2::new(center.x, center.y + 16.0),
            egui::Align2::CENTER_CENTER,
            &range_text,
            TextRole::Micro.font_id(),
            theme.palette.text.muted,
        );

        // Current playhead indicator on ring
        let playhead_angle = 0.0f32 - std::f32::consts::FRAC_PI_2; // top of ring = center_time
        let ph_inner = Pos2::new(
            center.x + playhead_angle.cos() * (LENS_INNER_RADIUS - 2.0),
            center.y + playhead_angle.sin() * (LENS_INNER_RADIUS - 2.0),
        );
        let ph_outer = Pos2::new(
            center.x + playhead_angle.cos() * (LENS_RADIUS + 4.0),
            center.y + playhead_angle.sin() * (LENS_RADIUS + 4.0),
        );
        painter.line_segment([ph_inner, ph_outer], Stroke::new(2.0, theme.palette.status.warning));
    }
}

impl TimeLens {
    fn step_drag(
        &mut self,
        current_time_s: f64,
        duration_s: f64,
        pointer_down: bool,
        delta_x: f32,
    ) -> (f64, Option<f64>) {
        if !pointer_down {
            self.anchor_time_s = None;
            self.drag_offset_s = 0.0;
            return (current_time_s.clamp(0.0, duration_s.max(0.0)), None);
        }
        let anchor = *self.anchor_time_s.get_or_insert(current_time_s);
        // Horizontal drag scrubs time: 1px ≈ visible_range / (2 * radius * π)
        let px_to_time = self.visible_range_s / (LENS_RADIUS as f64 * 2.0 * std::f64::consts::PI);
        self.drag_offset_s += delta_x as f64 * px_to_time;
        let center_time = (anchor + self.drag_offset_s).clamp(0.0, duration_s.max(0.0));
        let scrub =
            (delta_x.abs() > 0.0 && self.drag_offset_s.abs() > 0.001).then_some(center_time);
        (center_time, scrub)
    }
}

fn ring_angle(time_s: f64, center_time_s: f64, visible_range_s: f64) -> f32 {
    ((time_s - center_time_s) / visible_range_s) as f32 * std::f32::consts::TAU
        - std::f32::consts::FRAC_PI_2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holding_pointer_stationary_does_not_run_away() {
        let mut lens = TimeLens::default();
        let (t1, scrub1) = lens.step_drag(2.0, 10.0, true, 30.0);
        assert!(scrub1.is_some());
        // Holding mouse button down with zero delta must keep the same time.
        let (t2, scrub2) = lens.step_drag(t1, 10.0, true, 0.0);
        assert!((t2 - t1).abs() < 1e-9);
        assert!(scrub2.is_none());
    }

    #[test]
    fn center_time_always_maps_to_top_of_ring_near_zero() {
        let top = -std::f32::consts::FRAC_PI_2;
        assert!((ring_angle(1.0, 1.0, 5.0) - top).abs() < 1e-6);
        assert!(ring_angle(0.0, 1.0, 5.0) < top);
    }
}
