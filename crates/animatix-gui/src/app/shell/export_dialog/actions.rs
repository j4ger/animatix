use super::*;

impl GuiShell {
    pub(super) fn render_export_action_bar(&mut self, ui: &mut egui::Ui) {
        let theme = eparts::theme(ui);
        let format = self.export_store.export_state.format;
        let blocked = format
            .unavailable_reason()
            .or_else(|| (!self.export_build_is_ready()).then_some("gui-export-build"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let btn_text = match format {
                ExportFormat::Image => text(ui, "gui-export-submit-image"),
                ExportFormat::Video => text(ui, "gui-export-submit-video"),
                ExportFormat::Gif => text(ui, "gui-export-submit-gif"),
                ExportFormat::WebM => text(ui, "gui-export-submit-webm"),
                ExportFormat::Mov => text(ui, "gui-export-submit-mov"),
                ExportFormat::WebP => text(ui, "gui-export-submit-webp"),
            };
            if ui.add(Button::primary(btn_text).disabled(blocked.is_some())).clicked() {
                self.start_export();
            }

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if let Some(reason) = blocked {
                    ui.add(
                        egui::Label::new(
                            RichText::new(text(ui, reason))
                                .font(TextRole::BodyS.font_id())
                                .color(theme.palette.text.secondary),
                        )
                        .wrap(),
                    );
                } else {
                    self.render_last_export_status(ui);
                }
            });
        });
    }

    fn render_last_export_status(&mut self, ui: &mut egui::Ui) {
        let theme = eparts::theme(ui);
        let sp = crate::app::design_tokens::spatial::spatial(ui);
        match &self.export_store.export_status {
            ExportStatus::Idle | ExportStatus::Cancelled | ExportStatus::ConfirmDraft(_) => {},
            ExportStatus::Complete { path } => {
                let path_str = path.display().to_string();
                let label = truncate_middle(&path_str, 15, 15);
                let resp = ui.add(
                    Tag::new(format!("{} {}", egui_phosphor::regular::CHECK, label))
                        .color(theme.palette.status.success)
                        .removable(true),
                );
                if resp.clicked() {
                    self.export_store.export_status = ExportStatus::Idle;
                }
            },
            ExportStatus::Failed(err) => {
                // Keep the bar readable but never hide the reason: the full
                // message is one hover away and copied on request, since
                // encoder failures carry the actionable detail.
                let error = err.display(self.ui_store.view.language);
                let truncated = truncate_chars(&error, 37);
                let resp = ui.add(
                    Tag::new(format!("{} {}", egui_phosphor::regular::WARNING, truncated))
                        .color(theme.palette.status.error)
                        .removable(true),
                );
                let resp = resp.on_hover_ui(|ui| {
                    ui.set_max_width(420.0);
                    ui.label(RichText::new(error.as_ref()).size(TextRole::BodyS.size()));
                    ui.add_space(sp.base.space_1);
                    if ui
                        .add(
                            Button::ghost(crate::app::i18n::text(ui, "gui-action-copy"))
                                .with_icon(egui_phosphor::regular::COPY),
                        )
                        .clicked()
                    {
                        ui.ctx().copy_text(error.to_string());
                    }
                });
                if resp.clicked() {
                    self.export_store.export_status = ExportStatus::Idle;
                }
            },
            ExportStatus::Running => {},
        }
        if !matches!(self.export_store.export_status, ExportStatus::Idle)
            && !self.export_store.export_warnings.is_empty()
        {
            ui.add(
                Tag::new(format!(
                    "{} {}",
                    egui_phosphor::regular::WARNING,
                    self.export_store.export_warnings.len(),
                ))
                .color(theme.palette.status.warning),
            )
            .on_hover_text(
                self.export_store
                    .export_warnings
                    .iter()
                    .map(|warning| warning.display(self.ui_store.view.language))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
    }

    pub(super) fn suggest_export_filename(&self) -> PathBuf {
        let ext = match self.export_store.export_state.format {
            ExportFormat::Image => "png",
            ExportFormat::Video => "mp4",
            ExportFormat::Gif => "gif",
            ExportFormat::WebM => "webm",
            ExportFormat::Mov => "mov",
            ExportFormat::WebP => "webp",
        };
        let stem = self
            .document_store
            .source
            .document
            .file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("animatix");
        let workspace = self
            .document_store
            .source
            .document
            .file_path
            .parent()
            .unwrap_or(std::path::Path::new("."));
        workspace.join(format!("{}_export.{ext}", stem))
    }

    pub(crate) fn update_default_export_filename(&mut self) {
        let path = self.suggest_export_filename();
        self.export_store.export_state.output_path = path.to_string_lossy().to_string();
    }

    pub(super) fn set_export_scope(&mut self, scope: ExportScope) {
        let state = &mut self.export_store.export_state;
        if state.export_scope == scope {
            return;
        }
        let document = &self.document_store.source.document;
        if let (Some(previous), Some(next)) = (
            document.export_target(state.export_scope.clone()),
            document.export_target(scope.clone()),
        ) {
            // Keep the selected frame when changing between local and whole time.
            state.time_s = next.time_at_playhead(previous.playhead_at_time(state.time_s));
        }
        state.export_scope = scope;
    }

    pub(super) fn set_export_format(&mut self, format: ExportFormat) {
        let state = &self.export_store.export_state;
        if state.format == format {
            return;
        }
        let suggested_path = self.suggest_export_filename();
        let use_suggested_path =
            state.output_path.is_empty() || state.output_path == suggested_path.to_string_lossy();
        self.export_store.export_state.format = format;
        if use_suggested_path {
            self.update_default_export_filename();
        }
    }

    pub(in crate::app::shell) fn export_build_is_ready(&self) -> bool {
        self.document_store.source.document.last_rebuild_error.is_none()
            && !self.document_store.showing_last_good()
            && !self.document_store.snapshot_is_stale()
            && !self.preview_store.has_pending_rebuild()
    }

    fn export_source_is_ready(&mut self) -> bool {
        if self.document_store.source.document.refresh_build_sources() {
            self.schedule_external_rebuild(std::time::Instant::now());
        }
        if !self.export_build_is_ready() {
            self.export_store.export_status =
                ExportStatus::Failed(StatusText::message("gui-export-build", []));
            return false;
        }
        let document = &self.document_store.source.document;
        if let Some(diagnostic) = document.diagnostics.iter().find(|diagnostic| {
            diagnostic.code
                == animatix_syntax::diagnostics::DiagnosticCode::NarrationBindingUnresolved
        }) {
            self.export_store.export_status = ExportStatus::Failed(StatusText::message(
                "gui-export-resolve-narration",
                [("detail", diagnostic.message.clone())],
            ));
            return false;
        }
        true
    }

    pub(super) fn start_export(&mut self) {
        self.submit_export(None);
    }

    pub(super) fn submit_export(&mut self, confirmed: Option<Vec<narration::AffectedParagraph>>) {
        use crate::app::document::export_target::{ExportTargetOwned, ExportTargetRef};

        if let Some(reason) = self.export_store.export_state.format.unavailable_reason() {
            self.export_store.export_status = ExportStatus::Failed(StatusText::message(reason, []));
            return;
        }
        // Recheck at submission: source may change while the dialog is open.
        if !self.export_source_is_ready() {
            return;
        }
        // Join any finished thread first so a stale handle cannot block a new export.
        self.export_store.poll_export_status();
        if self.export_store.export_thread.is_some() {
            self.export_store.export_status = ExportStatus::Running;
            self.ui_store.toasts.push(crate::app::components::toast::Toast::warning(
                crate::app::i18n::text_for(
                    self.ui_store.view.language,
                    "gui-export-previous-finishing",
                ),
            ));
            return;
        }

        self.narration_takes.update_voiceover_history(&self.document_store.source);
        let scope = self.export_store.export_state.export_scope.clone();

        let target = match self.document_store.source.document.export_target(scope) {
            Some(t) => t,
            None => {
                self.export_store.export_status =
                    ExportStatus::Failed(StatusText::message("gui-export-no-timeline", []));
                return;
            },
        };

        let effective_duration_s = target.duration_s();
        let mut state = self.export_store.export_state.clone();
        if matches!(state.format, ExportFormat::Image | ExportFormat::WebP) {
            state.time_s = state.time_s.clamp(0.0, effective_duration_s);
        }
        let output_path = if state.output_path.is_empty() {
            self.suggest_export_filename()
        } else {
            PathBuf::from(&state.output_path)
        };

        if let Err(error) = validate_export(&state, &output_path, effective_duration_s) {
            self.export_store.export_status = ExportStatus::Failed(error);
            return;
        }

        let affected = narration::affected_paragraphs(
            &self.document_store.source,
            &self.narration_takes.voiceover_history,
            target,
            &state,
        );
        if !affected.is_empty() && confirmed.as_deref() != Some(affected.as_slice()) {
            self.export_store.export_status = ExportStatus::ConfirmDraft(affected);
            return;
        }

        let cloned_target = match target {
            ExportTargetRef::Timeline { timeline, .. } => {
                ExportTargetOwned::Timeline(Box::new(timeline.clone()))
            },
            ExportTargetRef::Composition { composition, .. } => {
                ExportTargetOwned::Composition(Box::new(composition.clone()))
            },
        };

        let debug = animatix::timeline::DebugRenderOptions {
            draw_bounds: self.ui_store.view.debug_bounds,
            draw_layout_debug: self.ui_store.view.debug_layout,
            draw_spacing: self.ui_store.view.debug_spacing,
            ..Default::default()
        };

        // Reset progress / cancel state
        self.export_store.export_progress.store(0, std::sync::atomic::Ordering::Relaxed);
        self.export_store
            .export_cancelled
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.export_store.export_start_time = Some(std::time::Instant::now());
        self.export_store.export_status = ExportStatus::Running;

        // Compute total frames for progress display
        self.export_store.export_total_frames = match state.format {
            ExportFormat::Image | ExportFormat::WebP => 1,
            ExportFormat::Video | ExportFormat::Gif | ExportFormat::WebM | ExportFormat::Mov => {
                let duration = state.motion_duration_s(effective_duration_s);
                animatix::time::frame_at_or_after(duration, f64::from(state.fps))
            },
        };

        // ── Spawn background export worker (always; format-specific
        //     paths below are individually cfg-gated) ────────────────
        let result_path = output_path.clone();
        let progress = Arc::clone(&self.export_store.export_progress);
        let cancel = Arc::clone(&self.export_store.export_cancelled);
        self.export_store.export_warnings.clear();
        #[cfg(feature = "video")]
        let warnings = {
            let (sender, receiver) = std::sync::mpsc::channel();
            self.export_store.export_warning_receiver = Some(receiver);
            sender
        };
        let handle = std::thread::spawn(move || {
            let progress_ref = Some(progress.as_ref());
            let cancel_ref = Some(cancel.as_ref());
            let result: Result<(), animatix_render::encode::ExportError> = match state.format {
                ExportFormat::Image | ExportFormat::WebP => {
                    let options = animatix_render::encode::ExportOptions {
                        progress: progress_ref,
                        cancel: cancel_ref,
                        ..Default::default()
                    };
                    match &cloned_target {
                        ExportTargetOwned::Composition(comp) => {
                            animatix_render::encode::render_image_composition_with_options_and_grayscale(
                                comp,
                                state.width,
                                state.height,
                                state.time_s,
                                &output_path,
                                options,
                                false,
                            )
                        },
                        ExportTargetOwned::Timeline(timeline) => {
                            animatix_render::encode::render_image_timeline_with_options(
                                timeline.as_ref().clone(),
                                state.width,
                                state.height,
                                state.time_s,
                                &output_path,
                                debug,
                                options,
                            )
                        },
                    }
                },
                #[cfg(feature = "video")]
                ExportFormat::Video
                | ExportFormat::WebM
                | ExportFormat::Mov
                | ExportFormat::Gif => render_motion_export(
                    state.format,
                    &cloned_target,
                    &state,
                    state.motion_duration_s(effective_duration_s),
                    &output_path,
                    debug,
                    animatix_render::encode::ExportOptions {
                        settings: export_settings_for(&state, state.format),
                        progress: progress_ref,
                        cancel: cancel_ref,
                        warnings: None,
                        warning_events: Some(&warnings),
                        skip_audio: false,
                    },
                ),
                // Unavailable formats are rejected before spawning the worker.
                #[cfg(not(feature = "video"))]
                ExportFormat::Video
                | ExportFormat::WebM
                | ExportFormat::Mov
                | ExportFormat::Gif => Err(animatix_render::encode::ExportError::Internal(
                    "This format requires the 'video' feature (FFmpeg)".into(),
                )),
            };
            (result, result_path)
        });
        self.export_store.export_thread = Some(handle);
    }
}

impl ExportDialogState {
    /// Effective export duration for motion formats: the timeline length plus
    /// the configured hold, or the manual override. Never below half a second.
    pub(super) fn motion_duration_s(&self, effective_duration_s: f64) -> f64 {
        if self.auto_duration {
            animatix::time::add_seconds(effective_duration_s, self.hold_s.max(0.0)).max(0.5)
        } else {
            self.duration_s
        }
    }
}

/// Encoder settings for a motion format: WebM is always VP9; H.264 formats
/// (MP4/MOV/GIF) carry the dialog's codec and preset selections unchanged.
#[cfg(feature = "video")]
fn export_settings_for(
    state: &ExportDialogState,
    format: ExportFormat,
) -> animatix_render::encode::ExportSettings {
    use animatix_render::encode::{ExportSettings, VideoCodec};
    match format {
        ExportFormat::WebM => ExportSettings {
            video_codec: VideoCodec::Vp9,
            ..Default::default()
        },
        _ => ExportSettings {
            video_codec: state.video_codec,
            h264_preset: state.h264_preset,
            ..Default::default()
        },
    }
}

/// Run the motion encoder for `format` against whichever export target the
/// dialog resolved. Selection is only the encode function: Video/Mov/Gif use
/// the video encoders (GIF has its own), and WebM differs solely in settings.
#[cfg(feature = "video")]
fn render_motion_export(
    format: ExportFormat,
    target: &crate::app::document::export_target::ExportTargetOwned,
    state: &ExportDialogState,
    duration: f64,
    output_path: &std::path::Path,
    debug: animatix::timeline::DebugRenderOptions,
    options: animatix_render::encode::ExportOptions<'_>,
) -> Result<(), animatix_render::encode::ExportError> {
    use crate::app::document::export_target::ExportTargetOwned;
    use animatix_render::encode;

    let (width, height, fps) = (state.width, state.height, state.fps);
    match (format, target) {
        (ExportFormat::Gif, ExportTargetOwned::Composition(comp)) => {
            encode::render_gif_composition_with_options(
                comp,
                width,
                height,
                fps,
                duration,
                output_path,
                debug,
                options,
            )
        },
        (_, ExportTargetOwned::Composition(comp)) => encode::render_video_composition_with_options(
            comp,
            width,
            height,
            fps,
            duration,
            output_path,
            debug,
            options,
        ),
        (ExportFormat::Gif, ExportTargetOwned::Timeline(tl)) => {
            encode::render_gif_timeline_with_options(
                tl.as_ref().clone(),
                width,
                height,
                fps,
                duration,
                output_path,
                debug,
                options,
            )
        },
        (_, ExportTargetOwned::Timeline(tl)) => encode::render_video_timeline_with_options(
            tl.as_ref().clone(),
            width,
            height,
            fps,
            duration,
            output_path,
            debug,
            options,
        ),
    }
}

fn validate_export(
    state: &ExportDialogState,
    output_path: &std::path::Path,
    effective_duration_s: f64,
) -> Result<(), StatusText> {
    if state.width == 0 || state.height == 0 {
        return Err(StatusText::message("gui-export-resolution-positive", []));
    }
    if state.width > 8192 || state.height > 8192 {
        return Err(StatusText::message("gui-export-resolution-limit", []));
    }
    if state.format.is_motion() {
        if state.fps == 0 {
            return Err(StatusText::message("gui-export-fps-positive", []));
        }
        if state.motion_duration_s(effective_duration_s) <= 0.0 {
            return Err(StatusText::message("gui-export-duration-positive", []));
        }
    }
    if output_path.as_os_str().is_empty() {
        return Err(StatusText::message("gui-export-output-empty", []));
    }
    if let Some(parent) = output_path.parent()
        && !parent.exists()
    {
        return Err(StatusText::message(
            "gui-export-output-directory",
            [("path", parent.display().to_string())],
        ));
    }
    Ok(())
}
