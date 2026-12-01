use std::sync::atomic::Ordering;

use eparts::tokens::motion::{DECELERATE, Transition};
use eparts::widget::anim::animate_toward_eased;

use super::*;

const ADVANCE: Transition = Transition {
    duration: 0.14,
    easing: DECELERATE,
};

impl GuiShell {
    fn shows_frame_progress(&self) -> bool {
        matches!(self.export_store.export_status, ExportStatus::Running)
            && !matches!(
                self.export_store.export_state.format,
                ExportFormat::Image | ExportFormat::WebP
            )
            && !self.export_store.export_cancelled.load(Ordering::Relaxed)
    }

    pub(super) fn export_job_height(&self, ui: &egui::Ui) -> f32 {
        let sp = eparts::spatial(ui);
        let has_detail = self.shows_frame_progress()
            || matches!(self.export_store.export_status, ExportStatus::Failed(_));
        sp.space_4 * 2.0 + sp.row_m + if has_detail { sp.row_s } else { 0.0 }
    }

    pub(super) fn render_export_job(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let theme = eparts::theme(ui);
        let sp = eparts::spatial(ui);
        let area = rect.shrink(sp.space_4);
        let status = &self.export_store.export_status;
        let running = matches!(status, ExportStatus::Running);
        let cancelling = running && self.export_store.export_cancelled.load(Ordering::Relaxed);
        let still = matches!(
            self.export_store.export_state.format,
            ExportFormat::Image | ExportFormat::WebP
        );
        let total = self.export_store.export_total_frames.max(1);
        let done = self.export_store.export_progress.load(Ordering::Relaxed).min(total);
        let finishing = running && !still && done == total;

        let (title, icon, color) = match status {
            ExportStatus::Complete { .. } => (
                "gui-export-job-complete",
                egui_phosphor::regular::CHECK_CIRCLE,
                theme.palette.status.success,
            ),
            ExportStatus::Failed(_) => (
                "gui-export-job-failed",
                egui_phosphor::regular::WARNING_CIRCLE,
                theme.palette.status.error,
            ),
            ExportStatus::Cancelled => (
                "gui-export-cancelled",
                egui_phosphor::regular::X_CIRCLE,
                theme.palette.text.muted,
            ),
            _ if cancelling => ("gui-export-job-cancelling", "", theme.palette.accent.primary),
            _ if finishing => ("gui-export-job-finishing", "", theme.palette.accent.primary),
            _ => (
                "gui-export-in-progress",
                egui_phosphor::regular::DOWNLOAD_SIMPLE,
                theme.palette.accent.primary,
            ),
        };
        if running {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }

        let row = egui::Rect::from_min_size(area.min, egui::vec2(area.width(), sp.row_m));
        let mut cancel = false;
        let mut back = false;
        let title_right = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                |ui| {
                    if running {
                        if !cancelling {
                            cancel =
                                ui.add(Button::secondary(text(ui, "gui-action-cancel"))).clicked();
                        }
                    } else {
                        back = ui.add(Button::secondary(text(ui, "gui-export-job-back"))).clicked();
                        if let ExportStatus::Complete { path } = status {
                            let full_path = path.display().to_string();
                            let tip =
                                format!("{}\n{full_path}", text(ui, "gui-export-job-copy-path"));
                            if ui
                                .add(Button::icon(egui_phosphor::regular::COPY).with_tooltip(tip))
                                .clicked()
                            {
                                ui.ctx().copy_text(full_path);
                            }
                        }
                    }
                    if !self.export_store.export_warnings.is_empty() {
                        ui.add(
                            Button::icon(egui_phosphor::regular::WARNING).with_tooltip(
                                self.export_store
                                    .export_warnings
                                    .iter()
                                    .map(|w| w.display(self.ui_store.view.language))
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            ),
                        );
                    }
                    ui.available_rect_before_wrap().right()
                },
            )
            .inner;
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(row.left() + 9.0, row.center().y),
            Vec2::splat(18.0),
        );
        if running && (still || cancelling || finishing || done == 0) {
            ui.put(icon_rect, eparts::Spinner::new().set_size(16.0));
        } else {
            ui.painter().text(
                icon_rect.center(),
                egui::Align2::CENTER_CENTER,
                icon,
                egui::FontId::proportional(18.0),
                color,
            );
        }
        let title_left = row.left() + 25.0;
        let title_box = egui::Rect::from_min_max(
            egui::pos2(title_left, row.top()),
            egui::pos2(title_right.max(title_left), row.bottom()),
        );
        ui.painter_at(title_box).text(
            title_box.left_center(),
            egui::Align2::LEFT_CENTER,
            text(ui, title),
            TextRole::Title.font_id(),
            theme.palette.text.primary,
        );

        let detail_row = egui::Rect::from_min_max(row.left_bottom(), area.right_bottom());
        if self.shows_frame_progress() {
            let fraction = done as f32 / total as f32;
            let shown = animate_toward_eased(
                ui.ctx(),
                ui.scope_id().with(("export-fill", self.export_store.export_start_time)),
                fraction,
                ADVANCE,
            );
            let meter = egui::Rect::from_min_max(
                egui::pos2(detail_row.left(), detail_row.center().y - 3.5),
                egui::pos2((detail_row.right() - 48.0).max(detail_row.left()), detail_row.bottom()),
            );
            let counts = render(
                ui,
                "gui-export-job-frames",
                &[("done", done.to_string()), ("total", total.to_string())],
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(meter), |ui| {
                ui.add(ProgressBar::new(shown).height(7.0)).on_hover_text(counts);
            });
            ui.painter().text(
                detail_row.right_center(),
                egui::Align2::RIGHT_CENTER,
                format!("{}%", u64::from(done) * 100 / u64::from(total)),
                TextRole::BodyS.font_id(),
                theme.palette.text.secondary,
            );
        } else if let ExportStatus::Failed(error) = status {
            let detail = error.display(self.ui_store.view.language);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(detail_row)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(detail.as_ref())
                                .font(TextRole::BodyS.font_id())
                                .color(theme.palette.text.secondary),
                        )
                        .truncate(),
                    )
                    .on_hover_text(detail.as_ref())
                },
            );
        }
        if cancel {
            self.export_store.export_cancelled.store(true, Ordering::Relaxed);
        }
        if back {
            self.export_store.export_start_time = None;
            self.export_store.export_status = ExportStatus::Idle;
            ui.ctx().request_repaint();
        }
    }
}
