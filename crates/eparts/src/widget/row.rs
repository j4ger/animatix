use egui::{Color32, Id, Rect, Response, Role, Sense, Vec2, WidgetInfo};

use crate::tokens::spatial::component::ICON_SLOT_WIDTH;
use crate::tokens::spatial::{ROW_M, density, spatial};
use crate::tokens::typography::TextRole;
use crate::widget::traits::finish_response;

/// Response from a `Row`.
// eparts principle 3: default arrow cursor for buttons/rows, pointer only for links.
// The Row's clickable sense would otherwise show a PointingHand on hover — overridden below.
pub struct RowResponse {
    pub row_clicked: bool,
    pub chevron_clicked: bool,
    pub drag_started: bool,
    pub hovered: bool,
    pub row_rect: Rect,
    /// The underlying egui response for the whole row.
    /// Use this to attach context menus without creating a second interactable.
    pub response: Response,
}

/// A full-width interactive row used in sidebars, property lists, and keyframe groups.
pub struct Row<'a> {
    pub height: f32,
    pub indent: f32,
    pub has_children: bool,
    pub is_expanded: bool,
    pub is_selected: bool,
    pub secondary_selected: bool,
    pub confirmed: bool,
    pub icon: Option<&'a str>,
    pub label: &'a str,
    pub label_color: Option<Color32>,
    #[allow(clippy::type_complexity)]
    pub right: Option<Box<dyn FnOnce(&mut egui::Ui) + 'a>>,
    pub sense: egui::Sense,
    /// Zebra parity for the base row fill: `Some(true)` paints
    /// `theme.components.list.even`, `Some(false)` paints `theme.components.list.odd`, and `None`
    /// (default) leaves the background transparent. Containers that own row
    /// parity (e.g. `List`) set this.
    pub zebra: Option<bool>,
}

impl<'a> Row<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            height: ROW_M,
            indent: 0.0,
            has_children: false,
            is_expanded: false,
            is_selected: false,
            secondary_selected: false,
            confirmed: false,
            icon: None,
            label,
            label_color: None,
            right: None,
            sense: egui::Sense::click(),
            zebra: None,
        }
    }

    /// Set the zebra parity of this row's base fill (`true` = even row).
    ///
    /// Colours come from `theme.components.list.even` / `theme.components.list.odd`. Default `None`
    /// leaves the background transparent for standalone rows.
    pub fn zebra(mut self, even: bool) -> Self {
        self.zebra = Some(even);
        self
    }

    pub fn sense(mut self, sense: egui::Sense) -> Self {
        self.sense = sense;
        self
    }

    pub fn height(mut self, h: f32) -> Self {
        self.height = h;
        self
    }

    pub fn indent(mut self, px: f32) -> Self {
        self.indent = px;
        self
    }

    pub fn expanded(mut self, yes: bool) -> Self {
        self.is_expanded = yes;
        self
    }

    pub fn selected(mut self, yes: bool) -> Self {
        self.is_selected = yes;
        self
    }

    pub fn secondary_selected(mut self, yes: bool) -> Self {
        self.secondary_selected = yes;
        self
    }

    pub fn confirmed(mut self, yes: bool) -> Self {
        self.confirmed = yes;
        self
    }

    pub fn icon(mut self, icon: Option<&'a str>) -> Self {
        self.icon = icon;
        self
    }

    pub fn has_children(mut self, yes: bool) -> Self {
        self.has_children = yes;
        self
    }

    pub fn label_color(mut self, c: Color32) -> Self {
        self.label_color = Some(c);
        self
    }

    pub fn right<F: FnOnce(&mut egui::Ui) + 'a>(mut self, f: F) -> Self {
        self.right = Some(Box::new(f));
        self
    }

    // ── Primary entry point (preserves existing behaviour) ──────────

    /// Standard render: allocate a full-width rect from the ui, paint, and return.
    pub fn show(self, ui: &mut egui::Ui, row_id: Id) -> RowResponse {
        let h = density(ui).scale(self.height);
        let available = ui.available_width();
        let (row_rect, row_response) = ui.allocate_exact_size(Vec2::new(available, h), self.sense);
        let painter = ui.painter_at(row_rect);
        self.show_in_rect(ui, row_rect, row_response, row_id, &painter)
    }

    // ── Rect-mode entry point (for List) ───────────────────────────

    /// Rect-mode entry point for container widgets that pre-allocate layout
    /// (e.g. `List`).
    ///
    /// `show()` allocates the full-width rect and delegates here. Call this
    /// directly when the container already owns the row rect.
    ///
    /// See AGENTS.md "Widget API contract" Tier-2 rect-mode exception.
    ///
    /// A scoped child Ui is built with `max_rect = rect` so the `right` slot
    /// and any sub-widgets are confined to the row bounds without consuming
    /// the parent layout cursor.
    pub fn show_in_rect(
        self,
        ui: &mut egui::Ui,
        rect: Rect,
        row_response: Response,
        row_id: Id,
        painter: &egui::Painter,
    ) -> RowResponse {
        let t = crate::tokens::theme::theme(ui);
        let s = spatial(ui);
        let row_clicked = row_response.clicked();
        let hovered = row_response.hovered();

        // `ListSlots` has no dedicated secondary-selection slot, so secondary
        // selection keeps the accent role and the indicator stripe stays accent-driven.
        let bg = if self.is_selected {
            t.components.list.selected.bg
        } else if self.secondary_selected {
            t.palette.accent.faint
        } else if hovered {
            t.components.list.hover.bg
        } else if let Some(even) = self.zebra {
            if even {
                t.components.list.even.bg
            } else {
                t.components.list.odd.bg
            }
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            let radius = if hovered || self.is_selected || self.secondary_selected {
                crate::tokens::spatial::RADIUS_S
            } else {
                0.0
            };
            painter.rect_filled(rect, radius, bg);
        }

        if self.is_selected {
            let accent = Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height()));
            painter.rect_filled(accent, 0.0, t.palette.accent.primary);
        } else if self.secondary_selected {
            let accent = Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height()));
            painter.rect_filled(accent, 0.0, t.palette.accent.faint);
        }

        let baseline_y = rect.center().y;
        let mut cursor_x = rect.min.x + s.space_2 + self.indent;

        let chevron_rect = Rect::from_min_size(
            egui::pos2(cursor_x, rect.min.y),
            Vec2::new(ICON_SLOT_WIDTH, rect.height()),
        );
        let chevron_resp = ui.interact(chevron_rect, row_id.with("chevron"), Sense::click());

        if self.has_children {
            let icon = if self.is_expanded {
                egui_phosphor::regular::CARET_DOWN
            } else {
                egui_phosphor::regular::CARET_RIGHT
            };
            let color = if chevron_resp.hovered() {
                t.palette.text.secondary
            } else {
                t.palette.text.muted
            };
            painter.text(
                egui::pos2(chevron_rect.center().x, baseline_y),
                egui::Align2::CENTER_CENTER,
                icon,
                TextRole::Body.font_id(),
                color,
            );
        }
        cursor_x += ICON_SLOT_WIDTH;

        if let Some(icon_str) = self.icon {
            cursor_x += s.space_2;
            let icon_rect = Rect::from_min_size(
                egui::pos2(cursor_x, rect.min.y),
                Vec2::new(ICON_SLOT_WIDTH, rect.height()),
            );
            let default_color = if self.is_selected {
                t.palette.text.primary
            } else {
                t.palette.text.muted
            };
            painter.text(
                egui::pos2(icon_rect.center().x, baseline_y),
                egui::Align2::CENTER_CENTER,
                icon_str,
                TextRole::Body.font_id(),
                self.label_color.unwrap_or(default_color),
            );
            cursor_x += ICON_SLOT_WIDTH + s.space_2;
        } else {
            cursor_x += s.space_2 * 2.0;
        }

        let label_color = self.label_color.unwrap_or({
            if self.is_selected {
                t.palette.text.primary
            } else {
                t.palette.text.secondary
            }
        });
        // Label truncation: stop at the start of the right-slot region (or row edge).
        let check_width_pre = if self.confirmed {
            ICON_SLOT_WIDTH + s.space_2
        } else {
            0.0
        };
        let right_slot_start = rect.max.x - s.space_2 - check_width_pre;
        let label_end_x = right_slot_start;
        let label_avail_width = (label_end_x - cursor_x).max(0.0);
        {
            let font_id = TextRole::BodyS.font_id();
            let mut job = egui::text::LayoutJob::single_section(
                self.label.to_owned(),
                egui::TextFormat::simple(font_id, label_color),
            );
            let mut wrapping =
                egui::text::TextWrapping::truncate_at_width(label_avail_width.max(0.0));
            wrapping.max_rows = 1;
            wrapping.break_anywhere = true;
            wrapping.overflow_character = Some('…');
            job.wrap = wrapping;
            let galley = ui.painter().layout_job(job);
            painter.galley(
                egui::pos2(cursor_x, baseline_y - galley.size().y / 2.0),
                galley,
                label_color,
            );
        }

        // right slot — render inside a scoped child confined to rect
        if let Some(right_fn) = self.right {
            let check_width = if self.confirmed {
                ICON_SLOT_WIDTH + s.space_2
            } else {
                0.0
            };
            let right_area_width =
                (rect.max.x - s.space_2 - check_width - cursor_x - s.space_4).max(20.0);
            let right_rect = Rect::from_min_size(
                egui::pos2(cursor_x + s.space_4, rect.min.y),
                Vec2::new(right_area_width, rect.height()),
            );
            let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_rect));
            child_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right_fn);
        }

        if self.confirmed {
            let check_width = ICON_SLOT_WIDTH + s.space_2;
            let check_x = rect.max.x - s.space_2 - check_width / 2.0;
            painter.text(
                egui::pos2(check_x, baseline_y),
                egui::Align2::CENTER_CENTER,
                egui_phosphor::regular::CHECK,
                TextRole::Body.font_id(),
                if self.is_selected {
                    t.palette.text.on_accent
                } else {
                    t.palette.accent.primary
                },
            );
        }

        RowResponse {
            row_clicked: row_clicked && !chevron_resp.clicked(),
            chevron_clicked: chevron_resp.clicked(),
            drag_started: row_response.drag_started(),
            hovered,
            row_rect: rect,
            // Principle 3: override egui's default PointingHand with Default arrow.
            response: {
                let response = finish_response(ui, row_response, "");
                response
                    .widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), self.label));
                response
            },
        }
    }
}

impl crate::Selectable for Row<'_> {
    fn selected(mut self, yes: bool) -> Self {
        self.is_selected = yes;
        self
    }

    fn is_selected(&self) -> bool {
        self.is_selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::traits::Selectable;

    #[test]
    fn selectable_trait_for_row() {
        let mut row = Row::new("test");
        assert!(!row.is_selected());
        row = row.selected(true);
        assert!(row.is_selected());
    }

    #[test]
    fn builder_fields() {
        // Default: no zebra fill.
        assert_eq!(Row::new("test").zebra, None, "default: zebra");

        let row = Row::new("test").secondary_selected(true).confirmed(true);
        assert!(row.secondary_selected, "secondary_selected");
        assert!(row.confirmed, "confirmed");

        assert_eq!(Row::new("test").height(48.0).height, 48.0, "height");
        assert_eq!(Row::new("test").indent(16.0).indent, 16.0, "indent");
        assert!(Row::new("test").has_children(true).has_children, "has_children");
        assert!(Row::new("test").expanded(true).is_expanded, "expanded");
        assert_eq!(Row::new("test").icon(Some("GEAR")).icon, Some("GEAR"), "icon");
        assert!(Row::new("test").icon(None).icon.is_none(), "icon_none");
        let color = egui::Color32::RED;
        assert_eq!(Row::new("test").label_color(color).label_color, Some(color), "label_color");
        assert!(Row::new("test").right(|_| {}).right.is_some(), "right");
        assert_eq!(Row::new("test").sense(egui::Sense::drag()).sense, egui::Sense::drag(), "sense");
        assert_eq!(Row::new("test").zebra(true).zebra, Some(true), "zebra true");
        assert_eq!(Row::new("test").zebra(false).zebra, Some(false), "zebra false");
    }

    /// The row fill resolution must read the `theme.components.list.*` slots rather than
    /// the previously hand-picked `surface`/`accent` roles.
    #[test]
    fn row_fill_uses_list_slots() {
        use crate::tokens::theme::Theme;
        let dark = Theme::dark();
        let light = Theme::light();

        // Dark: `list.selected` is the accent-selection alpha fill.
        assert_eq!(dark.components.list.selected.bg, crate::tokens::semantic::accent::selection());
        assert_ne!(dark.components.list.selected.bg, dark.palette.surface.widget);
        // Hover slot is the surface hover role in dark (seeded that way).
        assert_eq!(dark.components.list.hover.bg, crate::tokens::semantic::surface::HOVER);
        assert_ne!(dark.components.list.hover.bg, light.components.list.hover.bg);

        // Light: rows still get distinct even/odd fills.
        assert_ne!(light.components.list.even.bg, light.components.list.odd.bg);
    }

    #[test]
    fn long_label_truncates_to_single_line_in_narrow_row() {
        let ctx = egui::Context::default();
        let label = "very_long_nested_directory_and_sine_curve_unit_circle_example_file.amx";
        let mut row_rect = Rect::NOTHING;
        let output = crate::run_ui(&ctx, crate::widget::test_support::base_input(), |ui| {
            ui.set_width(140.0);
            let resp = Row::new(label).show(ui, Id::unique("long_row"));
            row_rect = resp.row_rect;
        });

        assert!(row_rect.width() <= 140.0, "expected <= 140px width, got {}", row_rect.width());
        assert_eq!(row_rect.height(), ROW_M);

        let galley = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => Some(&text.galley),
            _ => None,
        });
        let galley = galley.expect("painted row label galley");
        assert_eq!(galley.rows.len(), 1, "long row label must stay single-line");
        assert!(galley.elided, "long row label must elide inside 140px width");
    }
}
