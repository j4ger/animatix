use egui::{Color32, Rect, RichText, Sense, Stroke, Vec2};

use super::layout::card;
use crate::spatial;
use crate::tokens::spatial::STROKE_WIDTH;
use crate::tokens::theme::{Theme, theme};
use crate::tokens::typography::TextRole;

/// Where to place the cursor after clicking a diagnostic.
#[derive(Clone, Copy, Debug)]
pub struct DiagnosticTarget {
    /// 0-indexed source line.
    pub line: usize,
    /// 0-indexed source column.
    pub column: usize,
}

/// A cursor position together with the source file to open, when known.
#[derive(Clone, Debug)]
pub struct DiagnosticSourceTarget {
    /// Source file containing the diagnostic. An absent path refers to the open document.
    pub path: Option<std::path::PathBuf>,
    /// Zero-based position within that document.
    pub position: DiagnosticTarget,
}

/// Trait abstracting over a diagnostic entry so the widget is decoupled
/// from any concrete diagnostic type.
pub trait DiagnosticEntry {
    /// Returns true if this diagnostic represents an error (high severity).
    fn is_error(&self) -> bool;
    /// Human-readable message describing the issue.
    fn message(&self) -> &str;
    /// 1-based source line, or `None` if unknown.
    /// The widget converts this to the 0-based `DiagnosticTarget` internally.
    fn line(&self) -> Option<usize>;
    /// 1-based source column, or `None` if unknown (defaults to 0 on click).
    /// The widget converts this to the 0-based `DiagnosticTarget` internally.
    fn column(&self) -> Option<usize>;
    /// Source file to open before navigating, if supplied.
    fn path(&self) -> Option<&std::path::Path> {
        None
    }
    /// Optional related location with a display label and navigation target.
    fn related_location(&self) -> Option<(&str, DiagnosticSourceTarget)> {
        None
    }
    /// Optional human-readable phase label (e.g. "parse", "build").
    /// Defaults to `None`.
    fn phase_label(&self) -> Option<&str> {
        None
    }
    /// Optional color for the phase badge.
    /// Defaults to `None`, which renders the badge in `text::MUTED`.
    fn phase_color(&self) -> Option<egui::Color32> {
        None
    }
}

/// Renders a scrollable card of diagnostic messages.
///
/// Diagnostics has no dedicated slot group: it deliberately reuses
/// `theme.components.list.*` for row hover/normal text and `theme.palette.status.*` for the
/// error/warning accents, which already carry the right per-theme values. A
/// one-consumer group that only re-exported those shared colours would add
/// indirection without any theming benefit.
///
/// `visible` is set to `false` when the user clicks the close button.
pub fn diagnostics_list<T: DiagnosticEntry>(
    ui: &mut egui::Ui,
    diagnostics: &[T],
    visible: &mut bool,
) -> Option<DiagnosticTarget> {
    diagnostics_list_with_labels(ui, diagnostics, visible, "Diagnostics", "Close diagnostics")
}

/// Renders the diagnostics card with caller-provided headings and button labels.
pub fn diagnostics_list_with_labels<T: DiagnosticEntry>(
    ui: &mut egui::Ui,
    diagnostics: &[T],
    visible: &mut bool,
    title: &str,
    close: &str,
) -> Option<DiagnosticTarget> {
    diagnostics_list_with_sources(ui, diagnostics, visible, title, close)
        .map(|target| target.position)
}

/// Render the labeled card and return the file and cursor position for either
/// the primary diagnostic or its related location.
pub fn diagnostics_list_with_sources<T: DiagnosticEntry>(
    ui: &mut egui::Ui,
    diagnostics: &[T],
    visible: &mut bool,
    title: &str,
    close: &str,
) -> Option<DiagnosticSourceTarget> {
    if diagnostics.is_empty() {
        return None;
    }

    let mut clicked_target = None;
    let t = theme(ui);
    let s = spatial(ui);

    card(ui, |ui: &mut egui::Ui| {
        ui.horizontal(|ui: &mut egui::Ui| {
            ui.spacing_mut().item_spacing = Vec2::new(s.space_2, 0.0);

            let error_count = diagnostics.iter().filter(|d| d.is_error()).count();
            let warning_count = diagnostics.iter().filter(|d| !d.is_error()).count();

            ui.add(
                egui::Label::new(
                    RichText::new(egui_phosphor::regular::WARNING_OCTAGON)
                        .size(TextRole::BodyS.size())
                        .color(t.palette.text.muted),
                )
                .selectable(false),
            );

            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .size(TextRole::BodyS.size())
                        .color(t.palette.text.secondary),
                )
                .selectable(false),
            );

            if error_count > 0 {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} {}", egui_phosphor::regular::X, error_count))
                            .size(TextRole::Micro.size())
                            .color(t.palette.status.error),
                    )
                    .selectable(false),
                );
            }
            if warning_count > 0 {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{} {}",
                            egui_phosphor::regular::WARNING,
                            warning_count
                        ))
                        .size(TextRole::Micro.size())
                        .color(t.palette.status.warning),
                    )
                    .selectable(false),
                );
            }

            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui: &mut egui::Ui| {
                    let response = ui
                        .add(
                            egui::Button::new(
                                RichText::new(egui_phosphor::regular::X)
                                    .size(TextRole::BodyS.size())
                                    .color(t.palette.text.muted),
                            )
                            .frame(false),
                        )
                        .on_hover_text(close);
                    response
                        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, close));
                    if response.clicked() {
                        *visible = false;
                    }
                },
            );
        });

        ui.add_space(s.space_2);

        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui: &mut egui::Ui| {
            clicked_target = diagnostics_rows_with_sources(ui, diagnostics);
        });
    });

    clicked_target
}

/// Render diagnostic rows without an outer card or header bar.
///
/// Intended for host containers (such as a popover) that already supply their
/// own header, counts, close button, and scroll area.
pub fn diagnostics_rows_with_sources<T: DiagnosticEntry>(
    ui: &mut egui::Ui,
    diagnostics: &[T],
) -> Option<DiagnosticSourceTarget> {
    if diagnostics.is_empty() {
        return None;
    }
    let t = theme(ui);
    let s = spatial(ui);
    let mut clicked_target = None;
    ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
    for (i, d) in diagnostics.iter().enumerate() {
        if let Some(target) = diagnostic_row(ui, d, i == diagnostics.len() - 1, &t, s) {
            clicked_target = Some(target);
        }
        if let Some((text, target)) = d.related_location()
            && ui.link(text).clicked()
        {
            clicked_target = Some(target);
        }
    }
    clicked_target
}

fn diagnostic_row<T: DiagnosticEntry>(
    ui: &mut egui::Ui,
    diagnostic: &T,
    is_last: bool,
    t: &Theme,
    s: crate::tokens::spatial::Spatial,
) -> Option<DiagnosticSourceTarget> {
    let available = ui.available_width();
    let accent_color = if diagnostic.is_error() {
        t.palette.status.error
    } else {
        t.palette.status.warning
    };
    let icon = if diagnostic.is_error() {
        egui_phosphor::regular::X
    } else {
        egui_phosphor::regular::WARNING
    };

    let phase = diagnostic.phase_label().unwrap_or_default();
    let phase_galley = ui.painter().layout_no_wrap(
        phase.to_owned(),
        TextRole::Micro.font_id(),
        diagnostic.phase_color().unwrap_or(t.palette.text.muted),
    );
    let message_x = s.space_3 + 20.0;
    let message_width = (available - message_x - phase_galley.size().x - s.space_4).max(1.0);
    let message = ui.painter().layout(
        diagnostic.message().to_owned(),
        TextRole::Body.font_id(),
        t.palette.text.primary,
        message_width,
    );
    let height = s.row_l.max(message.size().y + s.space_2);
    let (row_rect, response) = ui.allocate_exact_size(Vec2::new(available, height), Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, diagnostic.message()));

    let bg = if response.hovered() {
        t.components.list.hover.bg
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(row_rect, 0.0, bg);
    }

    // Row text uses the list slot for the current state (hover fg when hovered,
    // otherwise the even-row fg, both of which resolve to `text.primary`).
    let row_fg = if response.hovered() {
        t.components.list.hover.fg
    } else {
        t.components.list.even.fg
    };

    let accent_rect = Rect::from_min_size(row_rect.min, Vec2::new(2.0, row_rect.height()));
    ui.painter().rect_filled(accent_rect, 0.0, accent_color);

    let baseline_y = row_rect.center().y;
    let cursor_x = row_rect.min.x + s.space_3 + 2.0;

    ui.painter().text(
        egui::pos2(cursor_x + 7.0, baseline_y),
        egui::Align2::CENTER_CENTER,
        icon,
        TextRole::BodyS.font_id(),
        accent_color,
    );
    ui.painter().galley_with_override_text_color(
        egui::pos2(row_rect.left() + message_x, baseline_y - message.size().y / 2.0),
        message,
        row_fg,
    );
    let phase_pos = egui::pos2(
        row_rect.right() - s.space_2 - phase_galley.size().x,
        baseline_y - phase_galley.size().y / 2.0,
    );
    ui.painter().galley(phase_pos, phase_galley, t.palette.text.muted);

    if !is_last {
        ui.painter().line_segment(
            [
                egui::pos2(row_rect.min.x + s.space_3, row_rect.bottom() - 0.5),
                egui::pos2(row_rect.max.x - s.space_2, row_rect.bottom() - 0.5),
            ],
            Stroke::new(STROKE_WIDTH, t.palette.border.default),
        );
    }

    if response.clicked() {
        let line = diagnostic.line()?.saturating_sub(1);
        let column = diagnostic.column().map(|c| c.saturating_sub(1)).unwrap_or(0);
        Some(DiagnosticSourceTarget {
            path: diagnostic.path().map(std::path::Path::to_owned),
            position: DiagnosticTarget { line, column },
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Entry;

    impl DiagnosticEntry for Entry {
        fn is_error(&self) -> bool {
            false
        }
        fn message(&self) -> &str {
            "warning"
        }
        fn line(&self) -> Option<usize> {
            Some(2)
        }
        fn column(&self) -> Option<usize> {
            Some(3)
        }
    }

    #[test]
    fn single_document_widgets_keep_their_copyable_cursor_target() {
        let target = DiagnosticTarget { line: 1, column: 2 };
        let copy = target;
        assert_eq!((copy.line, target.column), (1, 2));
        assert!(Entry.path().is_none() && Entry.related_location().is_none());
        let _: fn(&mut egui::Ui, &[Entry], &mut bool) -> Option<DiagnosticTarget> =
            diagnostics_list;
        let _: fn(&mut egui::Ui, &[Entry], &mut bool, &str, &str) -> Option<DiagnosticTarget> =
            diagnostics_list_with_labels;
    }
}
