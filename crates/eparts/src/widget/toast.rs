use std::time::{Duration, Instant};

const FADE_IN: Duration = Duration::from_millis(150);
const FADE_OUT: Duration = Duration::from_millis(300);

use egui::{Color32, Pos2, Rect, Vec2};

use crate::tokens::spatial::component::TOAST_WIDTH;
use crate::tokens::spatial::{RADIUS_M, RADIUS_S, STROKE_WIDTH, spatial};
use crate::tokens::theme::{Theme, theme};
use crate::tokens::typography::TextRole;
use crate::tokens::util::with_alpha;

/// Toast severity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// A single toast notification.
#[derive(Debug, Clone)]
pub struct Toast {
    pub message: String,
    pub level: ToastLevel,
    pub created_at: Instant,
    pub duration: std::time::Duration,
    pub count: u32,
}

impl Toast {
    pub fn new(message: impl Into<String>, level: ToastLevel) -> Self {
        Self {
            message: message.into(),
            level,
            created_at: Instant::now(),
            duration: std::time::Duration::from_secs(3),
            count: 1,
        }
    }

    pub fn info(message: impl Into<String>) -> Self {
        Self::new(message, ToastLevel::Info)
    }

    pub fn success(message: impl Into<String>) -> Self {
        Self::new(message, ToastLevel::Success)
    }

    pub fn warning(message: impl Into<String>) -> Self {
        Self::new(message, ToastLevel::Warning)
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self::new(message, ToastLevel::Error)
    }

    /// Returns the fade alpha (0.0 to 1.0) based on elapsed time.
    pub fn alpha(&self, now: Instant) -> f32 {
        let elapsed = now.duration_since(self.created_at).as_secs_f32();
        let total = self.duration.as_secs_f32();
        if elapsed < FADE_IN.as_secs_f32() {
            elapsed / FADE_IN.as_secs_f32()
        } else if elapsed > total - FADE_OUT.as_secs_f32() {
            ((total - elapsed) / FADE_OUT.as_secs_f32()).max(0.0)
        } else {
            1.0
        }
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        now.duration_since(self.created_at) >= self.duration
    }

    pub fn icon(&self) -> &'static str {
        match self.level {
            ToastLevel::Info => egui_phosphor::regular::INFO,
            ToastLevel::Success => egui_phosphor::regular::CHECK_CIRCLE,
            ToastLevel::Warning => egui_phosphor::regular::WARNING,
            ToastLevel::Error => egui_phosphor::regular::X_CIRCLE,
        }
    }

    /// The level's accent colour (bar + icon), from `theme.components.toast.<level>`.
    pub fn color(&self, t: &Theme) -> Color32 {
        self.level.level_slots(t).accent
    }
}

impl ToastLevel {
    /// The component slot group for this level.
    pub fn level_slots(self, t: &Theme) -> &crate::tokens::theme::ToastLevelSlots {
        match self {
            ToastLevel::Info => &t.components.toast.info,
            ToastLevel::Success => &t.components.toast.success,
            ToastLevel::Warning => &t.components.toast.warning,
            ToastLevel::Error => &t.components.toast.error,
        }
    }
}

/// Screen corner where toasts are anchored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastPlacement {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
    BottomCenter,
    TopCenter,
}

/// Queue of pending toasts.
#[derive(Debug)]
pub struct ToastQueue {
    toasts: Vec<Toast>,
    placement: ToastPlacement,
    bottom_inset: f32,
}

impl Default for ToastQueue {
    fn default() -> Self {
        Self {
            toasts: Vec::new(),
            placement: ToastPlacement::BottomRight,
            bottom_inset: 0.0,
        }
    }
}

impl ToastQueue {
    pub fn push(&mut self, toast: Toast) {
        // Dedup: collapse non-expired toasts with the same level and message.
        if let Some(existing) = self.toasts.iter_mut().find(|t| {
            t.level == toast.level && t.message == toast.message && !t.is_expired(Instant::now())
        }) {
            existing.count += 1;
            existing.created_at = Instant::now();
            return;
        }
        self.toasts.push(toast);
    }

    /// Return whether no toasts are currently queued.
    pub fn is_empty(&self) -> bool {
        self.toasts.is_empty()
    }

    /// Set the toast anchor corner.
    pub fn with_placement(mut self, placement: ToastPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Reserve extra bottom clearance (e.g., for a host status bar) on bottom placements.
    pub fn with_bottom_inset(mut self, inset: f32) -> Self {
        self.bottom_inset = inset.max(0.0);
        self
    }

    /// Update the bottom clearance reserved for bottom-anchored toasts.
    pub fn set_bottom_inset(&mut self, inset: f32) {
        self.bottom_inset = inset.max(0.0);
    }

    /// Remove expired toasts and render the rest.
    pub fn show(&mut self, ui: &mut egui::Ui, now: Instant) {
        self.toasts.retain(|t| !t.is_expired(now));

        if self.toasts.is_empty() {
            return;
        }

        let theme = theme(ui);
        let s = spatial(ui);
        let viewport = ui.max_rect();
        let toast_w = TOAST_WIDTH;
        let min_toast_h = s.component.toast_height;
        let spacing = s.component.toast_spacing;
        let margin = s.component.toast_margin;
        let text_max_w = (toast_w - s.space_6 * 3.0).max(40.0);

        let bottom_y = viewport.max.y - margin - self.bottom_inset;
        let (start_x, mut cursor_y, stack_up) = match self.placement {
            ToastPlacement::BottomRight => (viewport.max.x - margin - toast_w, bottom_y, true),
            ToastPlacement::BottomLeft => (margin, bottom_y, true),
            ToastPlacement::TopRight => (viewport.max.x - margin - toast_w, margin, false),
            ToastPlacement::TopLeft => (margin, margin, false),
            ToastPlacement::BottomCenter => (viewport.center().x - toast_w / 2.0, bottom_y, true),
            ToastPlacement::TopCenter => (viewport.center().x - toast_w / 2.0, margin, false),
        };

        let reduced = crate::motion_preference(ui) == crate::MotionPreference::Reduced;
        let mut i = 0;
        while i < self.toasts.len() {
            let toast = &self.toasts[i];
            let age = now.saturating_duration_since(toast.created_at);
            let fade_start = toast.duration.saturating_sub(FADE_OUT);
            if reduced {
                ui.ctx().request_repaint_after(toast.duration.saturating_sub(age));
            } else if age < FADE_IN || age >= fade_start {
                ui.ctx().request_repaint();
            } else {
                ui.ctx().request_repaint_after(fade_start - age);
            }
            let alpha = if reduced { 1.0 } else { toast.alpha(now) };
            if alpha <= 0.01 {
                i += 1;
                continue;
            }

            let level = toast.level.level_slots(&theme);
            let text_color = with_alpha(level.fg, alpha);
            let display_message = if toast.count > 1 {
                format!("{} (x{})", toast.message, toast.count)
            } else {
                toast.message.clone()
            };
            // Measure wrapped message first so multi-line toasts expand cleanly inside the card.
            let galley = ui.painter().layout(
                display_message,
                TextRole::BodyS.font_id(),
                text_color,
                text_max_w,
            );
            let card_h = min_toast_h.max((galley.size().y + s.space_4 * 2.0).ceil());
            let y = if stack_up {
                cursor_y - card_h
            } else {
                cursor_y
            };
            let rect = Rect::from_min_size(Pos2::new(start_x, y), Vec2::new(toast_w, card_h));

            let response =
                ui.interact(rect, ui.scope_id().with("toast").with(i), egui::Sense::click());
            if response.clicked() {
                self.toasts.remove(i);
                continue;
            }
            cursor_y = if stack_up {
                y - spacing
            } else {
                y + card_h + spacing
            };

            // Elevated shadow behind the toast (faded with alpha)
            let mut shadow = theme.elevation.raised;
            shadow.color = with_alpha(shadow.color, alpha);
            ui.painter().add(shadow.as_shape(rect, RADIUS_M));

            // Background with alpha
            let bg = with_alpha(level.bg, alpha);
            ui.painter().rect_filled(rect, RADIUS_M as u8, bg);
            ui.painter().rect_stroke(
                rect,
                RADIUS_M as u8,
                egui::Stroke::new(STROKE_WIDTH, with_alpha(level.border, alpha)),
                egui::StrokeKind::Outside,
            );

            // Left accent bar
            let accent_rect = Rect::from_min_size(rect.min, Vec2::new(s.space_2, card_h));
            let accent_color = with_alpha(level.accent, alpha);
            ui.painter().rect_filled(accent_rect, RADIUS_S, accent_color);

            // Icon
            let icon_x = rect.min.x + s.space_6;
            let icon_color = with_alpha(level.accent, alpha);
            ui.painter().text(
                Pos2::new(icon_x, rect.center().y),
                egui::Align2::CENTER_CENTER,
                toast.icon(),
                TextRole::Body.font_id(),
                icon_color,
            );

            let text_x = icon_x + s.space_6;
            let text_pos = Pos2::new(text_x, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(text_pos, galley, text_color);
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_push_same_message_and_level() {
        let mut queue = ToastQueue::default();
        queue.push(Toast::info("hello"));
        queue.push(Toast::info("hello"));
        assert_eq!(queue.toasts.len(), 1);
        assert_eq!(queue.toasts[0].count, 2);
    }

    #[test]
    fn push_different_messages() {
        let mut queue = ToastQueue::default();
        queue.push(Toast::info("hello"));
        queue.push(Toast::info("world"));
        assert_eq!(queue.toasts.len(), 2);
    }

    #[test]
    fn with_placement_sets_field() {
        let mut queue = ToastQueue::default();
        queue = queue.with_placement(ToastPlacement::TopLeft);
        assert_eq!(queue.placement, ToastPlacement::TopLeft);
    }

    /// Representative slot-resolution test: each toast level maps onto its
    /// `theme.components.toast.<level>` group and matches each theme's status/accent role.
    #[test]
    fn toast_level_resolves_through_slots_in_both_themes() {
        for t in [Theme::dark(), Theme::light()] {
            assert_eq!(Toast::info("x").color(&t), t.palette.accent.primary);
            assert_eq!(Toast::success("x").color(&t), t.palette.status.success);
            assert_eq!(Toast::warning("x").color(&t), t.palette.status.warning);
            assert_eq!(Toast::error("x").color(&t), t.palette.status.error);

            // The level's fg/border/bg resolve through the same slot group.
            let error = ToastLevel::Error.level_slots(&t);
            assert_eq!(Toast::error("x").color(&t), error.accent);
            assert_eq!(error.border, t.palette.border.default);
        }

        let dark = Theme::dark();
        assert_eq!(Toast::info("x").color(&dark), crate::tokens::semantic::accent::PRIMARY);
        assert_eq!(Toast::success("x").color(&dark), crate::tokens::semantic::status::SUCCESS);
        assert_eq!(Toast::warning("x").color(&dark), crate::tokens::semantic::status::WARNING);
        assert_eq!(Toast::error("x").color(&dark), crate::tokens::semantic::status::ERROR);
    }

    #[test]
    fn multiline_toast_expands_card_height_to_enclose_wrapped_text() {
        let ctx = egui::Context::default();
        crate::tokens::theme::set_theme(&ctx, Theme::dark());
        let mut queue = ToastQueue::default();
        let mut long_toast = Toast::error(
            "Could not open \"/very/long/nested/workspace/path/to/a/missing/scene_file_name.amx\": No such file or directory (os error 2)",
        );
        // Bypass fade-in so alpha is 1.0 on first render.
        long_toast.created_at = Instant::now() - Duration::from_millis(500);
        queue.push(long_toast);

        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0))),
            ..Default::default()
        };
        let output = crate::run_ui(&ctx, raw_input, |ui| {
            queue.show(ui, Instant::now());
        });

        let text_shape = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.contains("missing") => Some(t),
                _ => None,
            })
            .expect("long toast text should be painted");
        assert!(text_shape.galley.rows.len() > 1, "expected wrapped multi-line toast");
        let text_top = text_shape.pos.y;
        let text_bottom = text_shape.pos.y + text_shape.galley.size().y;

        let card_rect = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if (r.rect.width() - TOAST_WIDTH).abs() < 0.5 => Some(r.rect),
                _ => None,
            })
            .expect("toast background card should be painted");

        assert!(
            card_rect.height() > crate::tokens::spatial::component::TOAST_HEIGHT,
            "multi-line card should grow beyond default single-line height: {}",
            card_rect.height()
        );
        assert!(
            text_top >= card_rect.min.y && text_bottom <= card_rect.max.y,
            "wrapped text ({text_top}..{text_bottom}) must fit inside card ({}..{})",
            card_rect.min.y,
            card_rect.max.y
        );
    }

    #[test]
    fn bottom_inset_clears_status_bar_for_bottom_right_toasts() {
        let ctx = egui::Context::default();
        crate::tokens::theme::set_theme(&ctx, Theme::dark());
        let mut queue = ToastQueue::default().with_bottom_inset(32.0);
        let mut toast = Toast::info("Exported");
        toast.created_at = Instant::now() - Duration::from_millis(500);
        queue.push(toast);

        let viewport_h = 600.0;
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, viewport_h))),
            ..Default::default()
        };
        let output = crate::run_ui(&ctx, raw_input, |ui| {
            queue.show(ui, Instant::now());
        });

        let card_rect = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if (r.rect.width() - TOAST_WIDTH).abs() < 0.5 => Some(r.rect),
                _ => None,
            })
            .expect("toast background card should be painted");
        assert!(
            card_rect.max.y <= viewport_h - 32.0,
            "toast bottom ({}) should stay above 32px status bar ({})",
            card_rect.max.y,
            viewport_h - 32.0
        );
    }
}
