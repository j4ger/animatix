//! Small themed display/feedback widgets: theme-driven, builder-pattern, all
//! implementing `egui::Widget` where sensible. Icons come from `egui_phosphor`.

use egui::{Align2, Color32, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, Widget};

use crate::theme;
use crate::tokens::spatial::{RADIUS_M, RADIUS_S, STROKE_WIDTH, spatial};
use crate::tokens::typography::TextRole;

/// A determinate progress bar: rounded `components.progress.track` filled to
/// `fraction` with `components.progress.fill`. An optional centered label uses
/// `label` over the track and `label_on_fill` over the fill; `show_percentage`
/// renders it as a percentage string.
#[derive(Clone, Debug, Default)]
pub struct ProgressBar {
    fraction: f32,
    bar_height: Option<f32>,
    text: Option<String>,
    show_percentage: bool,
}

impl ProgressBar {
    /// Create a new progress bar. `fraction` is clamped to `0.0..=1.0`.
    pub fn new(fraction: f32) -> Self {
        Self {
            fraction: fraction.clamp(0.0, 1.0),
            ..Self::default()
        }
    }

    /// Override the default track height for an unlabeled, compact bar.
    pub fn height(mut self, height: f32) -> Self {
        self.bar_height = Some(height.max(1.0));
        self
    }

    /// Set an optional text label displayed in the center.
    pub fn text(mut self, text: Option<String>) -> Self {
        self.text = text;
        self
    }

    /// Replace the label with a percentage string.
    pub fn show_percentage(mut self, yes: bool) -> Self {
        self.show_percentage = yes;
        self
    }
}

impl Widget for ProgressBar {
    fn ui(self, ui: &mut Ui) -> Response {
        let t = theme(ui);
        let s = spatial(ui);
        let width = ui.available_width();
        let height = self.bar_height.unwrap_or(s.component.progress_bar_height);
        let size = Vec2::new(width, height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let radius = RADIUS_M.min(height * 0.5) as u8;

        ui.painter().rect_filled(rect, radius, t.components.progress.track);

        let max_width = if rect.width().is_finite() {
            rect.width().max(0.0)
        } else {
            0.0
        };
        let fill_width = (max_width * self.fraction).clamp(0.0, max_width);
        let fill_rect =
            Rect::from_min_size(rect.min, Vec2::new(fill_width, rect.height())).intersect(rect);
        if fill_width > 0.0 {
            ui.painter().rect_filled(fill_rect, radius, t.components.progress.fill);
        }

        let label = if self.show_percentage {
            Some(format!("{:.0}%", self.fraction * 100.0))
        } else {
            self.text
        };
        if let Some(text) = label {
            let text_color = if self.fraction > 0.5 {
                t.components.progress.label_on_fill
            } else {
                t.components.progress.label
            };
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                TextRole::BodyS.font_id(),
                text_color,
            );
        }

        response
    }
}

/// A tiny status/count badge: pill-shaped `components.badge.bg` with
/// `components.badge.fg` text, or a caller-supplied `.color()` override.
#[derive(Clone, Debug, Default)]
pub struct Badge {
    text: String,
    color: Option<Color32>,
}

impl Badge {
    /// Create a new badge.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Override the badge text/icon color. Defaults to `accent.primary`.
    pub fn color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }
}

impl Widget for Badge {
    fn ui(self, ui: &mut Ui) -> Response {
        let t = theme(ui);
        let s = spatial(ui);
        let font = TextRole::Caption.font_id();
        let galley = ui.painter().layout_no_wrap(self.text.clone(), font, t.palette.text.primary);
        let pad = s.space_2;
        let size = Vec2::new(galley.size().x + pad * 2.0, galley.size().y + pad);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let radius = rect.height() / 2.0;

        ui.painter().rect_filled(rect, radius as u8, t.components.badge.bg);

        let text_color = self.color.unwrap_or(t.components.badge.fg);
        ui.painter().galley(rect.center() - galley.size() * 0.5, galley, text_color);

        response
    }
}

/// A labeled chip from `components.tag.normal` (or `.hover` while hovered),
/// optionally with a trailing `✕` remove icon; clicking reports `clicked()`.
#[derive(Clone, Debug, Default)]
pub struct Tag {
    text: String,
    removable: bool,
    color: Option<Color32>,
}

impl Tag {
    /// Create a new tag.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Show a remove icon. Returns `Response::clicked()` when the icon area is clicked.
    pub fn removable(mut self, yes: bool) -> Self {
        self.removable = yes;
        self
    }

    /// Override the chip text and border color. Defaults to `text.primary` / `border.default`.
    pub fn color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }
}

impl Widget for Tag {
    fn ui(self, ui: &mut Ui) -> Response {
        let t = theme(ui);
        let s = spatial(ui);
        let font = TextRole::BodyS.font_id();
        let suffix = if self.removable { " ✕" } else { "" };
        let text = format!("{}{}", self.text, suffix);
        let galley = ui.painter().layout_no_wrap(text, font, t.palette.text.primary);
        let pad = s.space_2;
        let size = Vec2::new(galley.size().x + pad * 2.0, galley.size().y + pad);
        let sense = if self.removable {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(size, sense);
        let radius = RADIUS_S as u8;
        // `.color()` overrides fg and border only; bg still comes from the slot.
        let slot = if response.hovered() {
            t.components.tag.hover
        } else {
            t.components.tag.normal
        };
        let text_color = self.color.unwrap_or(slot.fg);
        let border_color = self.color.unwrap_or(slot.border);

        ui.painter().rect_filled(rect, radius, slot.bg);
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(STROKE_WIDTH, border_color),
            StrokeKind::Inside,
        );
        ui.painter().galley(rect.center() - galley.size() * 0.5, galley, text_color);

        response
    }
}

/// Inline status banner level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AlertLevel {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// Minimum width so a short message doesn't collapse into a cramped pill; wider
/// content sizes to fit rather than stretching to (and overflowing) the panel.
const ALERT_MIN_WIDTH: f32 = 220.0;

impl AlertLevel {
    /// The component slot group for this level (the widget's only colour source).
    pub fn level_slots(
        self,
        t: &crate::tokens::theme::Theme,
    ) -> &crate::tokens::theme::AlertLevelSlots {
        match self {
            AlertLevel::Info => &t.components.alert.info,
            AlertLevel::Success => &t.components.alert.success,
            AlertLevel::Warning => &t.components.alert.warning,
            AlertLevel::Error => &t.components.alert.error,
        }
    }

    /// The icon glyph for this level.
    pub fn icon(self) -> &'static str {
        match self {
            AlertLevel::Info => egui_phosphor::regular::INFO,
            AlertLevel::Success => egui_phosphor::regular::CHECK,
            AlertLevel::Warning => egui_phosphor::regular::WARNING,
            AlertLevel::Error => egui_phosphor::regular::X_CIRCLE,
        }
    }
}

/// An inline status banner: rounded rect from the level's
/// `components.alert.<level>` slot (bg, fg, accent bar, icon), plus an optional
/// title line.
#[derive(Clone, Debug, Default)]
pub struct Alert {
    text: String,
    level: AlertLevel,
    title: Option<String>,
}

impl Alert {
    /// Create a new alert.
    pub fn new(text: impl Into<String>, level: AlertLevel) -> Self {
        Self {
            text: text.into(),
            level,
            ..Self::default()
        }
    }

    /// Set an optional title rendered above the body text.
    pub fn title(mut self, title: Option<String>) -> Self {
        self.title = title;
        self
    }
}

impl Widget for Alert {
    fn ui(self, ui: &mut Ui) -> Response {
        let t = theme(ui);
        let s = spatial(ui);
        // Every colour comes from the level slot; only the icon glyph is per-level.
        let level = self.level.level_slots(&t);
        let (icon, color, bg, fg, accent) =
            (self.level.icon(), level.icon, level.bg, level.fg, level.accent);

        let icon_font = TextRole::BodyS.font_id();
        let title_font = TextRole::Body.font_id();
        let body_font = TextRole::BodyS.font_id();

        let icon_galley = ui.painter().layout_no_wrap(icon.to_string(), icon_font.clone(), color);
        let title_galley = self
            .title
            .as_ref()
            .map(|s| ui.painter().layout_no_wrap(s.clone(), title_font.clone(), fg));
        let body_galley = ui.painter().layout_no_wrap(self.text.clone(), body_font.clone(), fg);

        let spacing = s.space_2;
        let pad = s.space_3;
        let bar_w = 4.0;
        let icon_w = icon_galley.size().x;
        let mut width = pad * 2.0 + bar_w + spacing + icon_w + body_galley.size().x;
        let mut height = pad * 2.0 + icon_galley.size().y;

        if let Some(ref tg) = title_galley {
            width = pad * 2.0 + bar_w + spacing + icon_w + tg.size().x;
            height = tg.size().y + spacing + body_galley.size().y;
        }

        let size = Vec2::new(width.max(ALERT_MIN_WIDTH), height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let radius = RADIUS_M as u8;

        ui.painter().rect_filled(rect, radius, bg);

        let bar_rect = Rect::from_min_size(rect.min, Vec2::new(bar_w, rect.height()));
        ui.painter().rect_filled(bar_rect, radius, accent);

        let icon_x = rect.min.x + pad + icon_w / 2.0;
        let icon_y = if let Some(tg) = title_galley.as_ref() {
            rect.min.y + pad + tg.size().y / 2.0
        } else {
            rect.center().y
        };
        ui.painter()
            .text(Pos2::new(icon_x, icon_y), Align2::CENTER_CENTER, icon, icon_font, color);

        let text_x = rect.min.x + pad + bar_w + spacing + icon_w;
        if let Some(ref tg) = title_galley {
            let title_y = rect.min.y + pad;
            ui.painter().galley(Pos2::new(text_x, title_y), tg.clone(), fg);
            let body_y = title_y + tg.size().y + spacing;
            ui.painter().galley(Pos2::new(text_x, body_y), body_galley, fg);
        } else {
            let text_y = rect.center().y - body_galley.size().y / 2.0;
            ui.painter().galley(Pos2::new(text_x, text_y), body_galley, fg);
        }

        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::test_support::{base_input, screen};

    #[test]
    fn progress_bar_defaults() {
        let p = ProgressBar::new(0.5);
        assert_eq!(p.fraction, 0.5);
        assert!(p.text.is_none());
        assert!(!p.show_percentage);
    }

    #[test]
    fn progress_bar_clamp() {
        for (name, input, expected) in [("negative", -0.5, 0.0), ("over_one", 1.5, 1.0)] {
            let p = ProgressBar::new(input);
            assert_eq!(p.fraction, expected, "case: {name}");
        }
    }

    #[test]
    fn progress_bar_builder_fields() {
        let p = ProgressBar::new(0.3).text(Some("Loading".into())).show_percentage(true);
        assert_eq!(p.text, Some("Loading".into()));
        assert!(p.show_percentage);
    }

    #[test]
    fn badge_defaults() {
        let b = Badge::new("42");
        assert_eq!(b.text, "42");
        assert!(b.color.is_none());
    }

    #[test]
    fn badge_color() {
        let c = Color32::from_rgb(255, 80, 0);
        let b = Badge::new("new").color(c);
        assert_eq!(b.color, Some(c));
    }

    #[test]
    fn tag_defaults() {
        let t = Tag::new("rust");
        assert_eq!(t.text, "rust");
        assert!(!t.removable);
        assert!(t.color.is_none());
    }

    #[test]
    fn tag_removable_and_color() {
        let t = Tag::new("rust").removable(true).color(Color32::from_rgb(100, 200, 100));
        assert!(t.removable);
        assert_eq!(t.color, Some(Color32::from_rgb(100, 200, 100)));
    }

    #[test]
    fn alert_defaults() {
        let a = Alert::new("ok", AlertLevel::Info);
        assert_eq!(a.text, "ok");
        assert_eq!(a.level, AlertLevel::Info);
        assert!(a.title.is_none());
    }

    #[test]
    fn alert_title() {
        let a = Alert::new("boom", AlertLevel::Error).title(Some("Error".into()));
        assert_eq!(a.title, Some("Error".into()));
        assert_eq!(a.level, AlertLevel::Error);
    }

    #[test]
    fn alert_levels() {
        let levels = [
            AlertLevel::Info,
            AlertLevel::Success,
            AlertLevel::Warning,
            AlertLevel::Error,
        ];
        for lvl in levels {
            let a = Alert::new("x", lvl);
            assert_eq!(a.level, lvl);
        }
    }

    fn alert_width(alert: Alert, ctx: &egui::Context) -> f32 {
        let mut width = 0.0;
        // Two frames so layout is stable.
        for _ in 0..2 {
            let _ = crate::run_ui(ctx, base_input(), |ui| {
                width = ui.add(alert.clone()).rect.width();
            });
        }
        width
    }

    #[test]
    fn alert_does_not_force_fill_available_width() {
        let ctx = egui::Context::default();
        let width = alert_width(Alert::new("Saved.", AlertLevel::Success), &ctx);

        assert!(
            (width - ALERT_MIN_WIDTH).abs() < 1.0,
            "short alert should use the min width, got {width}"
        );
        assert!(width < screen().width(), "alert must not stretch to the full panel width");
    }

    #[test]
    fn alert_grows_past_min_width_for_long_content() {
        let ctx = egui::Context::default();
        let long = "This is a considerably longer alert message that needs more room than the minimum width allows.";
        let width = alert_width(Alert::new(long, AlertLevel::Info), &ctx);
        assert!(width > ALERT_MIN_WIDTH, "long alert should size to its content, got {width}");
    }

    /// The alert resolves colours through `components.alert.<level>` in both
    /// themes, and the two modes differ where the slot differs.
    #[test]
    fn alert_resolves_colours_through_slots_for_dark_and_light() {
        use crate::tokens::theme::Theme;

        for (label, t) in [("dark", Theme::dark()), ("light", Theme::light())] {
            let success = AlertLevel::Success.level_slots(&t);
            assert_eq!(
                success.accent, t.palette.status.success,
                "{label}: success accent must come from palette.status.success"
            );
            assert_eq!(success.icon, success.accent, "{label}: icon mirrors the accent");
            assert_ne!(
                AlertLevel::Error.level_slots(&t).bg,
                AlertLevel::Success.level_slots(&t).bg,
                "{label}: error and success must not share a background"
            );
        }

        // Info tints resolve from each theme's own accent faint role.
        let dark = Theme::dark();
        let light = Theme::light();
        let dark_info = AlertLevel::Info.level_slots(&dark).bg;
        let light_info = AlertLevel::Info.level_slots(&light).bg;
        assert_eq!(dark_info, dark.palette.accent.faint);
        assert_eq!(dark_info, crate::tokens::semantic::accent::faint());
        assert_eq!(light_info, light.palette.accent.faint);
        assert_ne!(dark_info, light_info);
    }

    /// Each widget renders in both themes with its slots wired.
    #[test]
    fn component_widgets_render_in_both_themes() {
        use crate::tokens::theme::{Theme, set_theme};

        let ctx = egui::Context::default();
        crate::tokens::typography::register_font_families(&ctx);
        for t in [Theme::dark(), Theme::light()] {
            set_theme(&ctx, t);
            let _ = crate::run_ui(&ctx, base_input(), |ui| {
                ui.add(ProgressBar::new(0.6).show_percentage(true));
                ui.add(Badge::new("3"));
                ui.add(Tag::new("filter").removable(true));
                ui.add(Alert::new("Saved.", AlertLevel::Success));
                ui.add(crate::widget::kbd::Kbd::new("Ctrl+S"));
            });
        }
    }
}
