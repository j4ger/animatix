//! GUI modal flow for user-consented managed FFmpeg sidecar download.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use animatix_render::encode::ffmpeg_download::{
    DownloadError, DownloadPhase, DownloadProgress, FfmpegDownloadSpec, install_managed_ffmpeg,
};
use eparts::{Button, ProgressBar};

use super::{ExportStatus, GuiShell, narration, render, text};
use crate::app::i18n::StatusText;

impl GuiShell {
    /// Render the FFmpeg consent or live download progress modal when active.
    pub(super) fn render_ffmpeg_download_modal(&mut self, ctx: &egui::Context) {
        match self.export_store.export_status.clone() {
            ExportStatus::ConfirmFfmpegDownload {
                spec,
                dest,
                confirmed_narration,
            } => {
                self.show_ffmpeg_consent_modal(ctx, &spec, &dest, confirmed_narration);
            },
            ExportStatus::DownloadingFfmpeg {
                spec,
                dest,
                confirmed_narration,
            } => {
                self.poll_ffmpeg_download(ctx, &spec, &dest, confirmed_narration);
            },
            _ => {},
        }
    }

    fn show_ffmpeg_consent_modal(
        &mut self,
        ctx: &egui::Context,
        spec: &FfmpegDownloadSpec,
        dest: &Path,
        confirmed_narration: Option<Vec<narration::AffectedParagraph>>,
    ) {
        let response =
            egui::Modal::new(egui::Id::unique("confirm_ffmpeg_download")).show(ctx, |ui| {
                ui.set_max_width(440.0);
                ui.heading(text(ui, "gui-export-ffmpeg-title"));
                ui.add_space(6.0);
                ui.label(text(ui, "gui-export-ffmpeg-body"));
                ui.add_space(8.0);

                egui::Grid::new("ffmpeg_download_meta")
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        ui.weak(text(ui, "gui-export-ffmpeg-version-label"));
                        ui.label(format!("FFmpeg {} ({})", spec.version, spec.license));
                        ui.end_row();

                        ui.weak(text(ui, "gui-export-ffmpeg-source-label"));
                        ui.label(spec.provider);
                        ui.end_row();

                        ui.weak(text(ui, "gui-export-ffmpeg-size-label"));
                        ui.label(format_mib(spec.size_bytes));
                        ui.end_row();

                        ui.weak(text(ui, "gui-export-ffmpeg-path-label"));
                        ui.label(dest.display().to_string());
                        ui.end_row();
                    });

                ui.add_space(12.0);
                let mut confirm = false;
                let mut cancel = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    confirm =
                        ui.add(Button::primary(text(ui, "gui-export-ffmpeg-confirm"))).clicked();
                    cancel = ui.add(Button::ghost(text(ui, "gui-action-cancel"))).clicked();
                });
                (confirm, cancel)
            });

        if response.inner.0 {
            self.start_ffmpeg_download(spec.clone(), dest.to_path_buf(), confirmed_narration);
            ctx.request_repaint();
        } else if response.inner.1
            || response.should_close()
            || !self.export_store.export_dialog_open
        {
            self.export_store.export_status = ExportStatus::Idle;
        }
    }

    fn start_ffmpeg_download(
        &mut self,
        spec: FfmpegDownloadSpec,
        dest: PathBuf,
        confirmed_narration: Option<Vec<narration::AffectedParagraph>>,
    ) {
        self.export_store.ffmpeg_download_cancelled.store(false, Ordering::Relaxed);
        if let Ok(mut guard) = self.export_store.ffmpeg_download_progress.lock() {
            *guard = Some(DownloadProgress {
                phase: DownloadPhase::Downloading,
                downloaded_bytes: 0,
                total_bytes: Some(spec.size_bytes),
            });
        }

        let cancel = Arc::clone(&self.export_store.ffmpeg_download_cancelled);
        let progress_slot = Arc::clone(&self.export_store.ffmpeg_download_progress);
        let spec_for_thread = spec.clone();
        let dest_for_thread = dest.clone();

        let handle = std::thread::spawn(move || {
            install_managed_ffmpeg(&spec_for_thread, &dest_for_thread, Some(cancel.as_ref()), |p| {
                if let Ok(mut guard) = progress_slot.lock() {
                    *guard = Some(p);
                }
            })
        });

        self.export_store.ffmpeg_download_thread = Some(handle);
        self.export_store.export_status = ExportStatus::DownloadingFfmpeg {
            spec,
            dest,
            confirmed_narration,
        };
    }

    fn poll_ffmpeg_download(
        &mut self,
        ctx: &egui::Context,
        spec: &FfmpegDownloadSpec,
        _dest: &Path,
        confirmed_narration: Option<Vec<narration::AffectedParagraph>>,
    ) {
        let finished = self
            .export_store
            .ffmpeg_download_thread
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished);

        if finished && let Some(handle) = self.export_store.ffmpeg_download_thread.take() {
            match handle.join() {
                Ok(Ok(_path)) => {
                    self.export_store.export_status = ExportStatus::Idle;
                    self.submit_export(confirmed_narration);
                    ctx.request_repaint();
                    return;
                },
                Ok(Err(DownloadError::Cancelled)) => {
                    self.export_store.export_status = ExportStatus::Idle;
                    ctx.request_repaint();
                    return;
                },
                Ok(Err(err)) => {
                    self.export_store.export_status = ExportStatus::Failed(StatusText::message(
                        "gui-export-video-encode",
                        [("detail", err.to_string())],
                    ));
                    ctx.request_repaint();
                    return;
                },
                Err(_) => {
                    self.export_store.export_status =
                        ExportStatus::Failed(StatusText::message("gui-export-thread", []));
                    ctx.request_repaint();
                    return;
                },
            }
        }

        let snapshot = self.export_store.ffmpeg_download_progress.lock().ok().and_then(|g| *g);

        let is_cancelling = self.export_store.ffmpeg_download_cancelled.load(Ordering::Relaxed);
        let mut cancel_clicked = false;
        let response =
            egui::Modal::new(egui::Id::unique("downloading_ffmpeg_modal")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.heading(render(
                    ui,
                    "gui-export-ffmpeg-downloading-title",
                    &[("version", spec.version.to_owned())],
                ));
                ui.add_space(8.0);

                let (fraction, detail) = progress_display(ui, spec, snapshot);
                ui.add(ProgressBar::new(fraction));
                ui.add_space(6.0);
                ui.weak(detail);

                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    cancel_clicked = ui
                        .add_enabled(!is_cancelling, Button::ghost(text(ui, "gui-action-cancel")))
                        .clicked();
                });
            });

        if cancel_clicked || response.should_close() {
            self.export_store.ffmpeg_download_cancelled.store(true, Ordering::Relaxed);
        }
        ctx.request_repaint();
    }
}

fn progress_display(
    ui: &egui::Ui,
    spec: &FfmpegDownloadSpec,
    progress: Option<DownloadProgress>,
) -> (f32, String) {
    let Some(p) = progress else {
        return (0.0, text(ui, "gui-export-ffmpeg-phase-downloading"));
    };
    match p.phase {
        DownloadPhase::Downloading => {
            let total = p.total_bytes.unwrap_or(spec.size_bytes).max(1);
            let frac = (p.downloaded_bytes as f32 / total as f32).clamp(0.0, 1.0);
            let pct = (frac * 100.0).round() as u32;
            (
                frac * 0.85,
                format!(
                    "{} ({} / {}, {pct}%)",
                    text(ui, "gui-export-ffmpeg-phase-downloading"),
                    format_mib(p.downloaded_bytes),
                    format_mib(total),
                ),
            )
        },
        DownloadPhase::Verifying => (0.90, text(ui, "gui-export-ffmpeg-phase-verifying")),
        DownloadPhase::Extracting => (0.95, text(ui, "gui-export-ffmpeg-phase-extracting")),
        DownloadPhase::Installing => (0.99, text(ui, "gui-export-ffmpeg-phase-installing")),
    }
}

fn format_mib(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}
