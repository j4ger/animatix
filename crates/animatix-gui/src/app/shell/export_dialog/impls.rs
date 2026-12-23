use super::*;

impl Default for ExportDialogState {
    fn default() -> Self {
        Self {
            format: if ExportFormat::Video.unavailable_reason().is_none() {
                ExportFormat::Video
            } else {
                ExportFormat::Image
            },
            width: 1920,
            height: 1080,
            lock_aspect: true,
            follow_canvas: true,
            time_s: 0.0,
            fps: 30,
            auto_duration: true,
            duration_s: 5.0,
            hold_s: animatix_render::encode::DEFAULT_HOLD_SECONDS,
            output_path: String::new(),
            export_scope: ExportScope::ActiveScene,
            encoding: Default::default(),
        }
    }
}

impl ExportDialogState {
    pub(super) fn restore_encoding_defaults(&mut self, scene: animatix::timeline::SceneDimensions) {
        *self = Self {
            format: self.format,
            export_scope: self.export_scope,
            output_path: std::mem::take(&mut self.output_path),
            width: scene.width,
            height: scene.height,
            ..Self::default()
        };
    }
}

impl GuiShell {
    pub(crate) fn export_dialog_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let open = self.export_store.export_dialog_open;
        let running = matches!(self.export_store.export_status, ExportStatus::Running);
        let show_job = self.export_store.export_start_time.is_some()
            && !matches!(
                self.export_store.export_status,
                ExportStatus::Idle
                    | ExportStatus::ConfirmDraft(_)
                    | ExportStatus::ConfirmFfmpegDownload { .. }
                    | ExportStatus::DownloadingFfmpeg { .. }
            );
        let confirming = matches!(
            self.export_store.export_status,
            ExportStatus::ConfirmDraft(_)
                | ExportStatus::ConfirmFfmpegDownload { .. }
                | ExportStatus::DownloadingFfmpeg { .. }
        );
        let screen = ctx.content_rect();
        let sp = eparts::spatial(ui);
        let width = if show_job {
            356.0
        } else {
            (screen.width() * 0.48).clamp(380.0, 600.0)
        };
        let width = width.min((screen.width() - sp.space_6).max(1.0));
        let form_height = self.export_form_height(ui, width);
        let height = if show_job {
            self.export_job_height(ui)
        } else {
            form_height
        };
        let height = height.min((screen.height() - sp.space_6).max(1.0));
        let title = text(ui, "gui-export-title");
        let spec = eparts::widget::dialog::DialogSpec::new("studio_export", [width, height])
            // Export owns a fixed content rectangle; the shared modal frame
            // must not add a second inner margin around it.
            .with_max_viewport_frac([1.0, 1.0])
            .with_inner_margin(0.0)
            .with_native_modality(true)
            .with_accessible_name(title);
        let allow_dismiss = !running && !confirming;
        let modal = eparts::widget::dialog::modal_with_state(
            ui,
            &spec,
            open,
            allow_dismiss,
            |ui, _dialog| {
                if !open {
                    ui.disable();
                }
                let size = Vec2::new(width, height);
                let rect = egui::Rect::from_min_size(ui.min_rect().min, size);
                ui.set_clip_rect(ui.clip_rect().intersect(rect));
                if show_job {
                    self.render_export_job(ui, rect);
                } else {
                    self.export_form(ui, rect);
                }
                false
            },
        );
        if open && allow_dismiss && modal.close_requested {
            self.export_store.export_dialog_open = false;
        }
        if modal.visible {
            self.export_draft_confirmation(&ctx);
            self.render_ffmpeg_download_modal(&ctx);
        }
        if open != self.export_store.export_dialog_open
            || running != matches!(self.export_store.export_status, ExportStatus::Running)
        {
            ctx.request_repaint();
        }
    }

    pub(super) fn export_form_height(&self, ui: &egui::Ui, dialog_width: f32) -> f32 {
        let sp = crate::app::design_tokens::spatial::spatial(ui);
        let row = sp.base.row_l;
        let gap = sp.base.space_3;
        let state = &self.export_store.export_state;
        let chrome = sp.base.space_5 * 2.0
            + row
            + sp.base.space_4 * 2.0
            + sp.base.component.pill_tab_height
            + gap
            + 54.0;
        let shared_rows = 3;
        let format_rows = match state.format {
            ExportFormat::Image | ExportFormat::WebP => 1,
            ExportFormat::Gif | ExportFormat::WebM => 2,
            ExportFormat::Video | ExportFormat::Mov => 3,
        };
        let total_rows = shared_rows + format_rows + 1;
        let mut settings_height = (total_rows as f32) * row
            + ((total_rows - 1) as f32) * gap
            + sp.base.space_1 * 2.0
            + sp.base.space_5 * 2.0;
        if dialog_width < 460.0 {
            settings_height += row;
        }
        if state.format.is_motion() {
            settings_height += sp.base.space_1;
            if state.auto_duration {
                settings_height += ui.text_style_height(&egui::TextStyle::Small) + gap;
            }
            if matches!(state.format, ExportFormat::Video | ExportFormat::Mov) {
                settings_height += sp.base.space_1;
            }
        }
        if self.document_store.source.document.is_composition() {
            settings_height += sp.base.row_s + sp.base.space_2 + gap;
        }
        if state.output_path.is_empty() {
            settings_height += ui.text_style_height(&egui::TextStyle::Small) + gap;
        }
        (chrome + settings_height + sp.base.space_2).ceil().clamp(340.0, 580.0)
    }

    fn export_form(&mut self, ui: &mut egui::Ui, dialog_rect: egui::Rect) {
        let theme = eparts::theme(ui);
        let sp = crate::app::design_tokens::spatial::spatial(ui);
        let content_rect = dialog_rect.shrink(sp.base.space_5);
        let mut cursor_y = content_rect.top();

        ui.painter().text(
            egui::pos2(content_rect.left(), cursor_y + 14.0),
            egui::Align2::LEFT_CENTER,
            crate::app::i18n::text(ui, "gui-export-title"),
            TextRole::Heading.font_id(),
            theme.palette.text.primary,
        );

        // Close button
        let close_size = Vec2::new(sp.base.row_l, sp.base.row_l);
        let close_rect = egui::Rect::from_min_size(
            egui::pos2(content_rect.right() - close_size.x, cursor_y),
            close_size,
        );
        let close_clicked = ui
            .scope_builder(egui::UiBuilder::new().max_rect(close_rect), |ui| {
                ui.add(
                    Button::icon(egui_phosphor::regular::X)
                        .with_tooltip(crate::app::i18n::text(ui, "gui-action-close-esc")),
                )
                .clicked()
            })
            .inner;
        if close_clicked {
            self.export_store.export_dialog_open = false;
        }

        cursor_y += sp.base.row_l + sp.base.space_4;

        // Divider
        ui.painter().line_segment(
            [
                egui::pos2(content_rect.left(), cursor_y),
                egui::pos2(content_rect.right(), cursor_y),
            ],
            Stroke::new(STROKE_WIDTH, theme.palette.border.default),
        );
        cursor_y += sp.base.space_4;

        let formats = [
            ExportFormat::Image,
            ExportFormat::Video,
            ExportFormat::Gif,
            ExportFormat::WebM,
            ExportFormat::Mov,
            ExportFormat::WebP,
        ];
        let labels: Vec<String> = formats
            .iter()
            .map(|format| match format {
                ExportFormat::Image => text(ui, "gui-export-image"),
                ExportFormat::Video => text(ui, "gui-export-video"),
                ExportFormat::Gif => "GIF".to_owned(),
                ExportFormat::WebM => "WebM".to_owned(),
                ExportFormat::Mov => "MOV".to_owned(),
                ExportFormat::WebP => "WebP".to_owned(),
            })
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut selected = formats
            .iter()
            .position(|format| *format == self.export_store.export_state.format)
            .unwrap_or(0);
        let tab_rect = egui::Rect::from_min_size(
            egui::pos2(content_rect.left(), cursor_y),
            Vec2::new(content_rect.width(), sp.base.component.pill_tab_height),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(tab_rect), |ui| {
            TabBar::new("export_format_tabs", &mut selected, &labels).underlined().show(ui);
        });
        if let Some(format) = formats.get(selected).copied() {
            self.set_export_format(format);
        }
        cursor_y += sp.base.component.pill_tab_height + sp.base.space_3;

        let settings_rect = egui::Rect::from_min_size(
            egui::pos2(content_rect.left(), cursor_y),
            Vec2::new(content_rect.width(), content_rect.bottom() - cursor_y - 54.0),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(settings_rect), |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, sp.base.space_3);
            ui.set_clip_rect(settings_rect.intersect(ui.clip_rect()));
            egui::ScrollArea::vertical()
                .id_salt("export_settings")
                .max_height(settings_rect.height())
                .show(ui, |ui| self.render_export_settings(ui));
        });

        cursor_y = content_rect.bottom() - (sp.base.row_l + sp.base.space_4);
        let action_rect = egui::Rect::from_min_size(
            egui::pos2(content_rect.left(), cursor_y),
            Vec2::new(content_rect.width(), sp.base.row_l + sp.base.space_3),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(action_rect), |ui| {
            self.render_export_action_bar(ui);
        });
    }

    fn export_draft_confirmation(&mut self, ctx: &egui::Context) {
        if let ExportStatus::ConfirmDraft(affected) = &self.export_store.export_status {
            let response =
                egui::Modal::new(egui::Id::unique("confirm_narration_draft")).show(ctx, |ui| {
                    ui.set_max_width(440.0);
                    ui.heading(crate::app::i18n::text(ui, "gui-export-incomplete-narration"));
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for paragraph in affected {
                            let scene = paragraph
                                .scene
                                .clone()
                                .unwrap_or_else(|| text(ui, "gui-export-paragraph"));
                            ui.label(render(
                                ui,
                                "gui-export-paragraph-title",
                                &[
                                    ("scene", scene),
                                    ("number", paragraph.number.to_string()),
                                    ("snippet", paragraph.snippet.clone()),
                                ],
                            ));
                            ui.weak(text(ui, paragraph.effect));
                        }
                    });
                    let mut proceed = false;
                    let mut back = false;
                    ui.horizontal(|ui| {
                        back = ui.button(crate::app::i18n::text(ui, "gui-action-back")).clicked();
                        proceed =
                            ui.button(crate::app::i18n::text(ui, "gui-export-draft")).clicked();
                    });
                    (proceed, back)
                });
            if response.inner.0 {
                self.submit_export(Some(affected.clone()));
            } else if response.inner.1
                || response.should_close()
                || !self.export_store.export_dialog_open
            {
                self.export_store.export_status = ExportStatus::Idle;
            }
        }
    }
}
