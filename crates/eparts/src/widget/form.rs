//! Stateless form layouts for labeled input rows.

use egui::{Align, Color32, Layout, Rect, Sense, Stroke, UiBuilder, Vec2, WidgetText};

use crate::tokens::theme::theme;
use crate::tokens::typography::TextRole;
use crate::widget::IntoWidgetId;
use crate::widget::label::Label;

/// A form layout container for labeled input rows.
///
/// Uses manual columns (fixed-width label + flexible input) per row. The label
/// column width is set by [`Self::label_width`].
///
/// ## Examples
/// ```ignore
/// # use eparts::widget::{Field, Form};
/// # use eparts::tokens::typography::TextRole;
/// Form::new("settings_form")
///     .label_width(120.0)
///     .show(ui, |f: &mut Field| {
///         f.field("Name", |ui| { /* input widget */ });
///         f.required_field("Password", |ui| { /* input widget */ });
///         f.field_opt("Email", true, |ui| { /* input widget */ });
///     });
/// ```
#[derive(Clone, Debug)]
pub struct Form {
    _id: egui::Id,
    num_columns: usize,
    label_width: f32,
}

impl Form {
    /// Create a new form with the given source id.
    pub fn new(id: impl IntoWidgetId) -> Self {
        Self {
            _id: id.into_widget_id(),
            num_columns: 2,
            label_width: 100.0,
        }
    }

    /// Set the number of columns (label + input = 2 by default).
    ///
    /// Currently only the label column width is enforced; extra columns are
    /// reserved for future `col_span` support.
    pub fn num_columns(mut self, n: usize) -> Self {
        self.num_columns = n;
        self
    }

    /// Set the fixed width of the label column in pixels.
    pub fn label_width(mut self, w: f32) -> Self {
        self.label_width = w;
        self
    }

    /// Show the form, yielding a [`Field`] builder for each row.
    pub fn show(self, ui: &mut egui::Ui, f: impl FnOnce(&mut Field)) {
        let s = crate::spatial(ui);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = s.space_3;
            let mut field = Field {
                ui,
                label_width: self.label_width,
            };
            f(&mut field);
        });
    }
}

/// Row builder for a [`Form`]. Each method renders one labeled input row.
///
/// ## Examples
/// ```ignore
/// # use eparts::widget::{Field, Form};
/// # let ui = &mut egui::Ui::dummy();
/// Form::new("f").show(ui, |f: &mut Field| {
///     f.field("Name", |ui| {});
///     f.required_field("Password", |ui| {});
///     f.field_opt("Email", false, |ui| {});
/// });
/// ```
pub struct Field<'a> {
    ui: &'a mut egui::Ui,
    label_width: f32,
}

impl<'a> Field<'a> {
    /// Render a standard labeled input row.
    pub fn field(
        &mut self,
        label: impl Into<egui::WidgetText>,
        add_contents: impl FnOnce(&mut egui::Ui),
    ) {
        self.render_row(label, false, add_contents);
    }

    /// Render a required labeled input row. The label gains a red asterisk.
    pub fn required_field(
        &mut self,
        label: impl Into<egui::WidgetText>,
        add_contents: impl FnOnce(&mut egui::Ui),
    ) {
        self.render_row(label, true, add_contents);
    }

    /// Render a labeled input row only when `visible` is `true`.
    pub fn field_opt(
        &mut self,
        label: impl Into<egui::WidgetText>,
        visible: bool,
        add_contents: impl FnOnce(&mut egui::Ui),
    ) {
        if visible {
            self.render_row(label, false, add_contents);
        }
    }

    fn render_row(
        &mut self,
        label: impl Into<egui::WidgetText>,
        required: bool,
        add_contents: impl FnOnce(&mut egui::Ui),
    ) {
        let t = theme(self.ui);
        let s = crate::spatial(self.ui);
        self.ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(self.label_width, 0.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.add(
                        Label::new(label)
                            .role(TextRole::BodyS)
                            .color(t.palette.text.secondary)
                            .required(required),
                    );
                },
            );
            ui.add_space(s.space_3);
            add_contents(ui);
        });
    }
}

/// A single row in a settings or export form.
///
/// `FormRow` keeps the label/control geometry in one place while leaving the
/// control contents in the caller.  Rows are leading-aligned by default; use
/// [`Self::trailing`] for a settings-style row whose control is aligned to the
/// right edge.
///
/// ## Examples
/// ```ignore
/// # use eparts::widget::form::FormRow;
/// FormRow::new("Theme")
///     .description("Choose the appearance used by the workbench.")
///     .trailing()
///     .separator(true)
///     .show(ui, |ui| {
///         ui.checkbox(&mut dark_mode, "Dark");
///     });
///
/// FormRow::new("Size")
///     .wrap_controls(true)
///     .show(ui, |ui| {
///         ui.button("Small");
///         ui.button("Large");
///     });
/// ```
#[derive(Clone, Debug)]
pub struct FormRow {
    label: WidgetText,
    description: Option<WidgetText>,
    id: Option<egui::Id>,
    align: FormRowAlign,
    label_width: Option<f32>,
    control_width: Option<f32>,
    gap: Option<f32>,
    wrap_controls: bool,
    separator: bool,
    min_height: Option<f32>,
    vertical_padding: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FormRowAlign {
    Leading,
    Trailing,
}

impl FormRow {
    /// Create a leading-aligned row with the given label.
    pub fn new(label: impl Into<WidgetText>) -> Self {
        Self {
            label: label.into(),
            description: None,
            id: None,
            align: FormRowAlign::Leading,
            label_width: None,
            control_width: None,
            gap: None,
            wrap_controls: false,
            separator: false,
            min_height: None,
            vertical_padding: None,
        }
    }

    /// Add a secondary description beneath the row label.
    pub fn description(mut self, description: impl Into<WidgetText>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Set the id used to scope controls rendered by this row.
    pub fn id(mut self, id: impl IntoWidgetId) -> Self {
        self.id = Some(id.into_widget_id());
        self
    }

    /// Align the controls against the trailing edge of the row.
    pub fn trailing(mut self) -> Self {
        self.align = FormRowAlign::Trailing;
        self
    }

    /// Set the width reserved for the leading label column.
    ///
    /// The row uses a proportional fallback when no width is provided.
    pub fn label_width(mut self, width: f32) -> Self {
        self.label_width = Some(width);
        self
    }

    /// Set the width reserved for trailing controls.
    pub fn control_width(mut self, width: f32) -> Self {
        self.control_width = Some(width);
        self
    }

    /// Set the horizontal gap between the label and controls.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = Some(gap);
        self
    }

    /// Allow leading controls to wrap onto additional lines.
    pub fn wrap_controls(mut self, wrap: bool) -> Self {
        self.wrap_controls = wrap;
        self
    }

    /// Draw a separator below the row when `show` is `true`.
    pub fn separator(mut self, show: bool) -> Self {
        self.separator = show;
        self
    }

    /// Set the minimum row height. Wrapped leading controls may make the row
    /// taller than this value.
    pub fn min_height(mut self, height: f32) -> Self {
        self.min_height = Some(height);
        self
    }

    /// Add vertical space around the label content when sizing a trailing row.
    /// The default comes from the eparts spacing scale; use `0.0` to disable it.
    pub fn vertical_padding(mut self, padding: f32) -> Self {
        self.vertical_padding = Some(padding.max(0.0));
        self
    }

    /// Render the row and invoke `add_contents` in its control column.
    pub fn show(self, ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
        match self.align {
            FormRowAlign::Leading => self.show_leading(ui, add_contents),
            FormRowAlign::Trailing => self.show_trailing(ui, add_contents),
        }
    }

    fn show_leading(self, ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
        let t = theme(ui);
        let s = crate::spatial(ui);
        let available = ui.available_width().max(0.0);
        let gap = self.gap.unwrap_or(s.space_4);
        let label_width = self
            .label_width
            .unwrap_or(available / 3.0)
            .max(0.0)
            .min((available - gap).max(0.0));
        let row_height = self.min_height.unwrap_or(s.row_l);
        let label = default_text(self.label, TextRole::BodyS, t.palette.text.secondary);
        let description = self.description.map(|description| {
            default_text(description, TextRole::BodyS, t.palette.text.secondary)
        });
        let id = self.id;
        let wrap_controls = self.wrap_controls;
        let separator = self.separator;

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                Vec2::new(label_width, row_height),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(label_width);
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(label).wrap().selectable(false));
                        if let Some(description) = description.as_ref().filter(|d| !d.is_empty()) {
                            ui.add_space(3.0);
                            ui.add(egui::Label::new(description.clone()).wrap().selectable(false));
                        }
                    });
                },
            );

            let controls_width = ui.available_width().max(0.0);
            ui.allocate_ui_with_layout(
                Vec2::new(controls_width, row_height),
                Layout::left_to_right(Align::Center).with_main_wrap(wrap_controls),
                |ui| {
                    ui.spacing_mut().item_spacing.x = s.space_3;
                    show_with_id(ui, id, add_contents);
                },
            );
        });

        if separator {
            draw_separator(ui);
        }
    }

    fn show_trailing(self, ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
        let t = theme(ui);
        let s = crate::spatial(ui);
        let available = ui.available_width().max(0.0);
        let gap = self.gap.unwrap_or(s.space_4);
        let control_width = self
            .control_width
            .unwrap_or(available / 3.0)
            .max(0.0)
            .min((available - gap).max(0.0));
        let text_width = (available - control_width - gap).max(1.0);
        let label = default_text(self.label, TextRole::BodyS, t.palette.text.secondary);
        let description_text = self.description.map(|description| {
            default_text(description, TextRole::BodyS, t.palette.text.secondary)
        });
        let min_height = self.min_height;
        let vertical_padding = self.vertical_padding.unwrap_or(s.space_6);
        let id = self.id;
        let separator = self.separator;
        let title = label.into_galley(
            ui,
            Some(egui::TextWrapMode::Wrap),
            text_width,
            TextRole::BodyS.font_id(),
        );
        let description = description_text.filter(|d| !d.is_empty()).map(|description| {
            description.into_galley(
                ui,
                Some(egui::TextWrapMode::Wrap),
                text_width,
                TextRole::BodyS.font_id(),
            )
        });
        let title_color = t.palette.text.secondary;
        let description_color = t.palette.text.secondary;
        let description_gap = if description.is_some() { 3.0 } else { 0.0 };
        let content_height = title.size().y
            + description_gap
            + description.as_ref().map_or(0.0, |description| description.size().y);
        let title_height = title.size().y;
        let row_height = (content_height + vertical_padding)
            .max(min_height.unwrap_or(0.0))
            .max(content_height);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(available, row_height), Sense::hover());
        let text_base = egui::pos2(rect.left(), rect.center().y - content_height / 2.0);
        ui.painter().galley(text_base, title, title_color);
        if let Some(description) = description {
            ui.painter().galley(
                egui::pos2(rect.left(), text_base.y + title_height + description_gap),
                description,
                description_color,
            );
        }

        let controls = Rect::from_min_max(
            egui::pos2(rect.right() - control_width, rect.top()),
            rect.right_bottom(),
        );
        let mut controls_ui = ui.new_child(
            UiBuilder::new().max_rect(controls).layout(Layout::right_to_left(Align::Center)),
        );
        show_with_id(&mut controls_ui, id, add_contents);

        if separator {
            let y = ui.painter().round_to_pixel_center(rect.bottom());
            ui.painter().line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                Stroke::new(1.0, t.palette.border.subtle),
            );
        }
    }
}

fn default_text(text: WidgetText, role: TextRole, color: Color32) -> WidgetText {
    match text {
        WidgetText::Text(text) => {
            egui::RichText::new(text).font(role.font_id()).color(color).into()
        },
        other => other,
    }
}

fn show_with_id(ui: &mut egui::Ui, id: Option<egui::Id>, add_contents: impl FnOnce(&mut egui::Ui)) {
    if let Some(id) = id {
        ui.push_id(id, add_contents);
    } else {
        add_contents(ui);
    }
}

fn draw_separator(ui: &mut egui::Ui) {
    let t = theme(ui);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
    let y = ui.painter().round_to_pixel_center(rect.center().y);
    ui.painter().line_segment(
        [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        Stroke::new(1.0, t.palette.border.subtle),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::test_support::base_input_with;

    #[test]
    fn builder_defaults() {
        let f = Form::new("test");
        assert_eq!(f.num_columns, 2);
        assert_eq!(f.label_width, 100.0);
    }

    #[test]
    fn builder_fields() {
        let f = Form::new("test").label_width(150.0).num_columns(3);
        assert_eq!(f.label_width, 150.0);
        assert_eq!(f.num_columns, 3);
    }

    #[test]
    fn form_row_builder_fields() {
        let row = FormRow::new("label")
            .description("description")
            .id("row")
            .trailing()
            .label_width(120.0)
            .control_width(90.0)
            .gap(18.0)
            .wrap_controls(true)
            .separator(true)
            .min_height(44.0)
            .vertical_padding(22.0);

        assert_eq!(row.label.text(), "label");
        assert_eq!(row.description.as_ref().map(WidgetText::text), Some("description"));
        assert!(row.id.is_some());
        assert_eq!(row.align, FormRowAlign::Trailing);
        assert_eq!(row.label_width, Some(120.0));
        assert_eq!(row.control_width, Some(90.0));
        assert_eq!(row.gap, Some(18.0));
        assert!(row.wrap_controls);
        assert!(row.separator);
        assert_eq!(row.min_height, Some(44.0));
        assert_eq!(row.vertical_padding, Some(22.0));
    }

    #[test]
    fn leading_controls_align_and_wrapping_leaves_room_for_the_next_row() {
        for (width, wraps) in [(360.0, true), (580.0, false)] {
            let ctx = egui::Context::default();
            let input =
                base_input_with(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 300.0)));
            crate::run_ui(&ctx, input, |ui| {
                let row =
                    |label| FormRow::new(label).label_width(90.0).gap(16.0).wrap_controls(true);
                let mut controls = Vec::new();
                row("Presets").show(ui, |ui| {
                    for _ in 0..3 {
                        controls
                            .push(ui.allocate_exact_size(Vec2::new(90.0, 24.0), Sense::hover()).0);
                    }
                });
                row("Destination").show(ui, |ui| {
                    controls.push(ui.allocate_exact_size(Vec2::new(70.0, 24.0), Sense::hover()).0);
                });
                assert!((controls[0].left() - controls[3].left()).abs() < 0.5);
                assert_eq!(controls[2].top() > controls[0].bottom(), wraps);
                assert!(controls[3].top() >= controls[2].bottom());
            });
        }
    }

    #[test]
    fn wrapped_descriptions_keep_controls_aligned_on_the_trailing_edge() {
        let ctx = egui::Context::default();
        let input = base_input_with(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(360.0, 250.0)));
        crate::run_ui(&ctx, input, |ui| {
            let row = |label| {
                FormRow::new(label).trailing().control_width(145.0).gap(18.0).separator(true)
            };
            let mut first = Rect::NOTHING;
            let mut second = Rect::NOTHING;
            row("Theme").show(ui, |ui| {
                first = ui.allocate_exact_size(Vec2::new(70.0, 20.0), Sense::hover()).0;
            });
            row("Grid size")
                .description("A description long enough to wrap within the available label column.")
                .show(ui, |ui| {
                    second = ui.allocate_exact_size(Vec2::new(34.0, 24.0), Sense::hover()).0;
                });
            assert!((first.right() - second.right()).abs() < 0.5);
            assert!(second.top() > first.bottom());
        });
    }
}
