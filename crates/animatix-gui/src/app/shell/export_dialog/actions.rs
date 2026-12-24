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
                ui.ctx().request_repaint();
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
            ExportStatus::Idle
            | ExportStatus::Cancelled
            | ExportStatus::ConfirmDraft(_)
            | ExportStatus::ConfirmFfmpegDownload { .. }
            | ExportStatus::DownloadingFfmpeg { .. } => {},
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
        suggest_export_filename_for(
            &self.document_store.source.document.file_path,
            self.export_store.export_state.format,
        )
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
        if let (Some(previous), Some(next)) =
            (document.export_target(state.export_scope), document.export_target(scope))
        {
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
        let now = std::time::Instant::now();
        let entry_changed = self.workspace_store.hot_reloader.is_some()
            && !self.document_store.source.is_dirty()
            && self.reload_changed_entry(now);
        if self.document_store.source.document.refresh_build_sources() {
            self.schedule_external_rebuild(now);
        }
        if entry_changed || !self.export_build_is_ready() {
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
        if !self.export_source_is_ready() {
            return;
        }
        // Join any finished thread first so a stale handle cannot block a new export.
        self.export_store.poll_export_status();
        if self.export_store.export_thread.is_some() {
            self.export_store.export_status = ExportStatus::Running;
            self.ui_store.toasts.push(eparts::widget::toast::Toast::warning(
                crate::app::i18n::text_for(
                    self.ui_store.view.language,
                    "gui-export-previous-finishing",
                ),
            ));
            return;
        }

        self.narration_takes.update_voiceover_history(&self.document_store.source);
        let scope = self.export_store.export_state.export_scope;

        let target = match self.document_store.source.document.export_target(scope) {
            Some(t) => t,
            None => {
                self.export_store.export_status =
                    ExportStatus::Failed(StatusText::message("gui-export-no-timeline", []));
                return;
            },
        };

        let effective_duration_s = target.duration_s();
        let safe_max_s = if effective_duration_s.is_finite() {
            effective_duration_s.max(0.0)
        } else {
            0.0
        };
        let mut state = self.export_store.export_state.clone();
        if !state.format.is_motion() {
            state.time_s = if state.time_s.is_finite() {
                state.time_s.clamp(0.0, safe_max_s)
            } else {
                0.0
            };
        }
        let trimmed_output = state.output_path.trim();
        let output_path = if trimmed_output.is_empty() {
            self.suggest_export_filename()
        } else {
            PathBuf::from(trimmed_output)
        };

        let motion_duration = state.motion_duration_s(Some(effective_duration_s));
        if let Err(error) = validate_export(&state, &output_path, motion_duration) {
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

        if state.format.needs_ffmpeg()
            && animatix_render::encode::ffmpeg_sidecar::resolve_ffmpeg().is_err()
        {
            if let (Ok(spec), Some(dest)) = (
                animatix_render::encode::ffmpeg_download::current_platform_spec(),
                animatix_render::encode::ffmpeg_sidecar::managed_cache_path_default(),
            ) {
                self.export_store.export_status = ExportStatus::ConfirmFfmpegDownload {
                    spec,
                    dest,
                    confirmed_narration: confirmed,
                };
            } else {
                self.export_store.export_status =
                    ExportStatus::Failed(StatusText::message(
                        "gui-export-video-encode",
                        [(
                            "detail",
                            animatix_render::encode::ffmpeg_sidecar::missing_ffmpeg_message(),
                        )],
                    ));
            }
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

        self.export_store.export_progress.store(0, std::sync::atomic::Ordering::Relaxed);
        self.export_store
            .export_cancelled
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.export_store.export_start_time = Some(std::time::Instant::now());
        self.export_store.export_status = ExportStatus::Running;

        self.export_store.export_total_frames = if state.format.is_motion() {
            animatix::time::frame_at_or_after(motion_duration, f64::from(state.fps))
        } else {
            1
        };

        let result_path = output_path.clone();
        let progress = Arc::clone(&self.export_store.export_progress);
        let cancel = Arc::clone(&self.export_store.export_cancelled);
        self.export_store.export_warnings.clear();
        let warnings = {
            let (sender, receiver) = std::sync::mpsc::channel();
            self.export_store.export_warning_receiver = Some(receiver);
            sender
        };
        let handle = std::thread::spawn(move || {
            let options = animatix_render::encode::ExportOptions {
                settings: effective_export_settings(&state),
                progress: Some(progress.as_ref()),
                cancel: Some(cancel.as_ref()),
                ..Default::default()
            };
            let result: Result<(), animatix_render::encode::ExportError> = match state.format {
                ExportFormat::Image | ExportFormat::WebP => match cloned_target {
                    ExportTargetOwned::Composition(comp) => {
                        animatix_render::encode::render_image_composition_with_options_and_grayscale(
                            &comp,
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
                            *timeline,
                            state.width,
                            state.height,
                            state.time_s,
                            &output_path,
                            debug,
                            options,
                        )
                    },
                },
                ExportFormat::Video
                | ExportFormat::WebM
                | ExportFormat::Mov
                | ExportFormat::Gif => render_motion_export(
                    cloned_target,
                    &state,
                    motion_duration,
                    &output_path,
                    debug,
                    animatix_render::encode::ExportOptions {
                        warning_events: Some(&warnings),
                        ..options
                    },
                ),
            };
            (result, result_path)
        });
        self.export_store.export_thread = Some(handle);
    }
}

impl ExportDialogState {
    pub(super) fn motion_duration_s(&self, timeline: Option<f64>) -> f64 {
        match (self.auto_duration, timeline) {
            (false, _) => self.duration_s,
            (true, None) => self.duration_s.max(0.5),
            (true, Some(duration)) => {
                animatix_render::encode::export_duration_s(duration, self.hold_s, None)
            },
        }
    }
}

fn render_motion_export(
    target: crate::app::document::export_target::ExportTargetOwned,
    state: &ExportDialogState,
    duration: f64,
    output_path: &std::path::Path,
    debug: animatix::timeline::DebugRenderOptions,
    mut options: animatix_render::encode::ExportOptions<'_>,
) -> Result<(), animatix_render::encode::ExportError> {
    use crate::app::document::export_target::ExportTargetOwned;
    use animatix_render::encode;

    let (width, height, fps) = (state.width, state.height, state.fps);
    options.settings = effective_export_settings(state);
    match target {
        ExportTargetOwned::Composition(comp) => {
            let render = if state.format == ExportFormat::Gif {
                encode::render_gif_composition_with_options
            } else {
                encode::render_video_composition_with_options
            };
            render(&comp, width, height, fps, duration, output_path, debug, options)
        },
        ExportTargetOwned::Timeline(timeline) => {
            let render = if state.format == ExportFormat::Gif {
                encode::render_gif_timeline_with_options
            } else {
                encode::render_video_timeline_with_options
            };
            render(*timeline, width, height, fps, duration, output_path, debug, options)
        },
    }
}

pub(super) fn effective_export_settings(
    state: &ExportDialogState,
) -> animatix_render::encode::ExportSettings {
    match state.format {
        ExportFormat::WebM => animatix_render::encode::ExportSettings {
            video_codec: animatix_render::encode::VideoCodec::Vp9,
            ..state.encoding
        },
        ExportFormat::Video => animatix_render::encode::ExportSettings {
            video_codec: if state.encoding.video_codec
                == animatix_render::encode::VideoCodec::ProRes4444
            {
                animatix_render::encode::VideoCodec::Auto
            } else {
                state.encoding.video_codec
            },
            transparent: false,
            ..state.encoding
        },
        _ => state.encoding,
    }
}

pub(super) fn validate_export(
    state: &ExportDialogState,
    output_path: &std::path::Path,
    motion_duration: f64,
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
        if !motion_duration.is_finite() || motion_duration <= 0.0 {
            return Err(StatusText::message("gui-export-duration-positive", []));
        }
    }
    if output_path.as_os_str().is_empty() || output_path.is_dir() {
        return Err(StatusText::message("gui-export-output-empty", []));
    }
    if let Some(parent) = output_path.parent().filter(|p| !p.as_os_str().is_empty())
        && !parent.exists()
    {
        return Err(StatusText::message(
            "gui-export-output-directory",
            [("path", parent.display().to_string())],
        ));
    }
    Ok(())
}

pub(crate) fn suggest_export_filename_for(
    file_path: &std::path::Path,
    format: ExportFormat,
) -> PathBuf {
    let ext = format.extension();
    let stem = file_path.file_stem().and_then(|s| s.to_str()).unwrap_or("animatix");
    let workspace = file_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    workspace.join(format!("{stem}_export.{ext}"))
}
