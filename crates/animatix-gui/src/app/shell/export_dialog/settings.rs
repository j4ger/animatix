use super::*;

impl GuiShell {
    pub(super) fn render_export_settings(&mut self, ui: &mut egui::Ui) {
        let theme = eparts::theme(ui);
        let sp = crate::app::design_tokens::spatial::spatial(ui);

        let format = self.export_store.export_state.format;
        let scene_dims = self.document_store.source.document.scene_dimensions;
        let scope = self.export_store.export_state.export_scope;
        let target = self.document_store.source.document.export_target(scope);
        let timeline_duration = target.map(|target| target.duration_s());
        let playhead = self.preview_store.preview.playback.current_time_s();
        let current_time = target.map_or(0.0, |target| target.time_at_playhead(playhead));
        let suggested_path = self.suggest_export_filename();

        let state = &mut self.export_store.export_state;
        Self::export_shared_settings_rows(ui, &theme, sp, scene_dims, state);
        ui.add_space(sp.base.space_5);
        Self::export_format_settings_rows(
            ui,
            &theme,
            sp,
            format,
            timeline_duration,
            current_time,
            state,
        );
        ui.add_space(sp.base.space_5);
        Self::export_output_row(ui, state, &suggested_path);

        if self.document_store.source.document.is_composition() {
            ui.horizontal(|ui| {
                ui.label(crate::app::i18n::text(ui, "gui-export-scope"));
                let mut scope = self.export_store.export_state.export_scope;
                let mut changed = false;
                changed |= ui
                    .selectable_value(
                        &mut scope,
                        ExportScope::ActiveScene,
                        text(ui, "gui-export-active-scene"),
                    )
                    .clicked();
                changed |= ui
                    .selectable_value(
                        &mut scope,
                        ExportScope::WholeComposition,
                        text(ui, "gui-export-whole-composition"),
                    )
                    .clicked();
                if changed {
                    self.set_export_scope(scope);
                }
            });
            ui.add_space(sp.base.space_2);
        }

        if self.export_store.export_state.output_path.is_empty() {
            let default = self.suggest_export_filename();
            ui.label(
                RichText::new(render(
                    ui,
                    "gui-export-default",
                    &[("path", default.display().to_string())],
                ))
                .size(TextRole::Micro.size())
                .color(theme.palette.text.muted),
            );
        }
    }

    fn export_shared_settings_rows(
        ui: &mut egui::Ui,
        theme: &eparts::Theme,
        sp: crate::app::design_tokens::spatial::Spatial,
        scene_dims: animatix::timeline::SceneDimensions,
        state: &mut ExportDialogState,
    ) {
        Self::settings_row(ui, "gui-export-resolution", |ui| {
            let mut w_f64 = state.width as f64;
            NumberField::new(&mut w_f64)
                .speed(10.0)
                .range(1.0..=8192.0)
                .desired_width(78.0)
                .show(ui);
            ui.weak("×");

            let mut h_f64 = state.height as f64;
            NumberField::new(&mut h_f64)
                .speed(10.0)
                .range(1.0..=8192.0)
                .desired_width(78.0)
                .show(ui);
            let (width, height) = (w_f64 as u32, h_f64 as u32);
            let width_changed = width != state.width;
            let height_changed = height != state.height;
            if width_changed || height_changed {
                state.follow_canvas = false;
                let (width, height) = if state.lock_aspect {
                    let (w, h) = if width_changed {
                        (Some(width), None)
                    } else {
                        (None, Some(height))
                    };
                    animatix_render::encode::output_dimensions(scene_dims, w, h, (width, height))
                } else {
                    (width, height)
                };
                state.width = width;
                state.height = height;
            }

            ui.add_space(sp.base.space_2);

            if scene_dims.width > 0 && scene_dims.height > 0 {
                let resp = ui.add(
                    egui::Label::new(
                        RichText::new(render(
                            ui,
                            "gui-export-scene-size",
                            &[("icon", egui_phosphor::regular::ARROWS_IN.to_owned())],
                        ))
                        .size(TextRole::BodyS.size())
                        .color(theme.palette.accent.primary),
                    )
                    .selectable(false),
                );
                if resp.interact(egui::Sense::click()).clicked() {
                    state.width = scene_dims.width;
                    state.height = scene_dims.height;
                    state.follow_canvas = true;
                }
            }
        });

        ui.add_space(sp.base.space_1);

        Self::settings_row(ui, "gui-export-aspect-ratio", |ui| {
            ui.add(
                Checkbox::new(&mut state.lock_aspect).label(&text(ui, "gui-export-lock-canvas")),
            );
        });
        ui.add_space(sp.base.space_1);

        Self::settings_row(ui, "gui-export-presets", |ui| {
            let format = state.format;
            for (index, label) in preset_labels_for_format(format).into_iter().enumerate() {
                if ui.add(Button::secondary(label).with_size(eparts::Size::Sm)).clicked() {
                    apply_preset_by_index(state, format, index);
                }
            }

            ui.add_space(sp.base.space_2);

            let reset = ui.add(
                Button::icon(egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE)
                    .with_size(eparts::Size::Sm)
                    .with_tooltip(crate::app::i18n::text(ui, "gui-export-restore-encoding")),
            );
            if reset.clicked() {
                state.restore_encoding_defaults(scene_dims);
            }
        });
    }

    /// Format-specific timing, duration and encoder rows.
    fn export_format_settings_rows(
        ui: &mut egui::Ui,
        theme: &eparts::Theme,
        sp: crate::app::design_tokens::spatial::Spatial,
        format: ExportFormat,
        timeline_duration: Option<f64>,
        current_time: f64,
        state: &mut ExportDialogState,
    ) {
        match format {
            ExportFormat::Image | ExportFormat::WebP => {
                Self::settings_row(ui, "gui-export-time", |ui| {
                    let raw_max = timeline_duration.unwrap_or(0.0);
                    let max_time = if raw_max.is_finite() {
                        raw_max.max(0.0)
                    } else {
                        0.0
                    };
                    let mut t = if state.time_s.is_finite() {
                        state.time_s.clamp(0.0, max_time)
                    } else {
                        0.0
                    };
                    NumberField::new(&mut t)
                        .speed(0.1)
                        .range(0.0..=max_time)
                        .suffix(" s")
                        .desired_width(100.0)
                        .show(ui);
                    state.time_s = t;

                    ui.add_space(sp.base.space_2);

                    let resp = ui.add(
                        egui::Label::new(
                            RichText::new(render(
                                ui,
                                "gui-export-current-time",
                                &[("icon", egui_phosphor::regular::CLOCK.to_owned())],
                            ))
                            .size(TextRole::BodyS.size())
                            .color(theme.palette.accent.primary),
                        )
                        .selectable(false),
                    );
                    if resp.interact(egui::Sense::click()).clicked() {
                        state.time_s = current_time;
                    }
                });
            },
            ExportFormat::Video | ExportFormat::Gif | ExportFormat::WebM | ExportFormat::Mov => {
                Self::settings_row(ui, "gui-export-fps", |ui| {
                    let mut fps_f64 = state.fps as f64;
                    NumberField::new(&mut fps_f64)
                        .speed(1.0)
                        .range(1.0..=120.0)
                        .suffix(" fps")
                        .desired_width(70.0)
                        .show(ui);
                    state.fps = fps_f64 as u32;
                });

                let auto_prev = state.auto_duration;
                let previous_duration = state.motion_duration_s(timeline_duration);
                Self::settings_row(ui, "gui-export-duration", |ui| {
                    ui.add(
                        Checkbox::new(&mut state.auto_duration)
                            .label(&crate::app::i18n::text(ui, "gui-export-auto")),
                    );

                    if state.auto_duration {
                        ui.add_space(sp.base.space_2);
                        ui.label(
                            RichText::new(crate::app::i18n::text(ui, "gui-export-hold"))
                                .size(TextRole::BodyS.size())
                                .color(theme.palette.text.secondary),
                        );

                        let mut hold = state.hold_s;
                        NumberField::new(&mut hold)
                            .speed(0.1)
                            .range(0.0..=10.0)
                            .suffix(" s")
                            .desired_width(80.0)
                            .show(ui);
                        state.hold_s = hold;
                    } else {
                        ui.add_space(sp.base.space_2);

                        let mut dur = state.duration_s;
                        NumberField::new(&mut dur)
                            .speed(0.5)
                            .range(0.1..=3600.0)
                            .suffix(" s")
                            .desired_width(80.0)
                            .show(ui);
                        state.duration_s = dur;
                    }
                });

                if auto_prev && !state.auto_duration {
                    state.duration_s = previous_duration;
                }

                if state.auto_duration {
                    let auto_dur = state.motion_duration_s(timeline_duration);
                    ui.label(
                        RichText::new(render(
                            ui,
                            "gui-export-effective-duration",
                            &[("value", format!("{auto_dur:.2}"))],
                        ))
                        .size(TextRole::Micro.size())
                        .color(theme.palette.text.muted),
                    );
                }

                // Encoder choice: MP4 and MOV honour it; WebM is pinned to
                // VP9 at the call site and GIF has a single encoder, so the
                // row is hidden there rather than shown as a no-op.
                if matches!(format, ExportFormat::Video | ExportFormat::Mov) {
                    ui.add_space(sp.base.space_1);
                    Self::settings_row(ui, "gui-export-encoder", |ui| {
                        let codecs: &[animatix_render::encode::VideoCodec] =
                            if format == ExportFormat::Video {
                                &[
                                    animatix_render::encode::VideoCodec::Auto,
                                    animatix_render::encode::VideoCodec::Libx264,
                                    animatix_render::encode::VideoCodec::H264Nvenc,
                                    animatix_render::encode::VideoCodec::H264Vaapi,
                                    animatix_render::encode::VideoCodec::Vp9,
                                ]
                            } else {
                                animatix_render::encode::VideoCodec::ALL
                            };
                        let codec_names: Vec<String> =
                            codecs.iter().map(|c| c.to_string()).collect();
                        let mut codec_idx =
                            codecs.iter().position(|c| c == &state.encoding.video_codec);
                        ui.add_sized(
                            Vec2::new(120.0, sp.base.row_s),
                            eparts::widget::Select::new(
                                "export_video_codec",
                                &mut codec_idx,
                                &codec_names,
                            )
                            .placeholder(&crate::app::i18n::text(ui, "gui-export-codec")),
                        );
                        if let Some(idx) = codec_idx {
                            state.encoding.video_codec = codecs[idx];
                        }
                        const PRESETS: &[animatix_render::encode::H264Preset] =
                            animatix_render::encode::H264Preset::ALL;
                        let preset_names: Vec<&str> = PRESETS.iter().map(|p| p.as_str()).collect();
                        let mut preset_idx =
                            PRESETS.iter().position(|p| p == &state.encoding.h264_preset);
                        ui.add_sized(
                            Vec2::new(96.0, sp.base.row_s),
                            eparts::widget::Select::new(
                                "export_h264_preset",
                                &mut preset_idx,
                                &preset_names,
                            )
                            .placeholder(&crate::app::i18n::text(ui, "gui-export-preset")),
                        );
                        if let Some(idx) = preset_idx {
                            state.encoding.h264_preset = PRESETS[idx];
                        }
                    });
                }

                if matches!(
                    format,
                    ExportFormat::WebM
                        | ExportFormat::Mov
                        | ExportFormat::Image
                        | ExportFormat::WebP
                        | ExportFormat::Gif
                ) {
                    ui.add_space(sp.base.space_1);
                    Self::settings_row(ui, "gui-export-background", |ui| {
                        ui.add(
                            eparts::widget::Checkbox::new(&mut state.encoding.transparent)
                                .label(&crate::app::i18n::text(ui, "gui-export-transparent")),
                        );
                    });
                }
            },
        }
    }

    fn export_output_row(
        ui: &mut egui::Ui,
        state: &mut ExportDialogState,
        suggested_path: &std::path::Path,
    ) {
        let sp = crate::app::design_tokens::spatial::spatial(ui);
        let theme = eparts::theme(ui);
        Self::settings_row(ui, "gui-export-output", |ui| {
            let total_w = ui.available_width();
            let row_h = (ui.text_style_height(&egui::TextStyle::Body) + sp.base.space_3 * 2.0)
                .max(sp.base.row_s);
            let edit_id = ui.make_persistent_id("export_output_editing");
            let focus_id = ui.make_persistent_id("export_output_focus_next");
            let editing = ui.data(|d| d.get_temp::<bool>(edit_id)).unwrap_or(false);
            let focus_next = ui.data(|d| d.get_temp::<bool>(focus_id)).unwrap_or(false);

            ui.allocate_ui_with_layout(
                Vec2::new(total_w, row_h),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let browse = ui.add(
                        Button::secondary(text(ui, "gui-action-browse"))
                            .with_icon(egui_phosphor::regular::FOLDER_OPEN)
                            .with_size(eparts::Size::Sm),
                    );
                    if browse.clicked() {
                        let _modal_guard = crate::app::mcp_bridge::acquire_global_modal_guard();
                        if let Some(path) = export_file_dialog(state, suggested_path).save_file() {
                            state.output_path = path.to_string_lossy().to_string();
                            ui.data_mut(|d| d.insert_temp(edit_id, false));
                        }
                    }

                    let field_w = ui.available_width().max(40.0);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if editing {
                            let resp = TextField::new(&mut state.output_path)
                                .placeholder(&text(ui, "gui-export-filename"))
                                .desired_width(field_w)
                                .show(ui);
                            if focus_next {
                                resp.response.request_focus();
                                if let Some(mut te_state) =
                                    egui::TextEdit::load_state(ui.ctx(), resp.response.id)
                                {
                                    let end =
                                        egui::text::CCursor::new(state.output_path.chars().count());
                                    te_state
                                        .cursor
                                        .set_char_range(Some(egui::text::CCursorRange::one(end)));
                                    te_state.store(ui.ctx(), resp.response.id);
                                }
                                ui.data_mut(|d| d.insert_temp(focus_id, false));
                            }
                            if !state.output_path.is_empty() {
                                resp.response.clone().on_hover_text(&state.output_path);
                            }
                            if resp.response.lost_focus() {
                                ui.data_mut(|d| d.insert_temp(edit_id, false));
                            }
                        } else {
                            let (outer_rect, resp) = ui.allocate_exact_size(
                                Vec2::new(field_w, row_h),
                                egui::Sense::click(),
                            );
                            let slot = if resp.hovered() {
                                theme.components.input.hover
                            } else {
                                theme.components.input.normal
                            };
                            let radius = egui::CornerRadius::same(
                                crate::app::design_tokens::spatial::RADIUS_M as u8,
                            );
                            ui.painter().rect(
                                outer_rect,
                                radius,
                                slot.bg,
                                Stroke::new(STROKE_WIDTH, slot.border),
                                egui::StrokeKind::Inside,
                            );
                            let inner_rect = outer_rect.shrink(sp.base.space_3);
                            let font_id = egui::TextStyle::Body.resolve(ui.style());
                            let (display, color) = if state.output_path.is_empty() {
                                (text(ui, "gui-export-filename"), theme.palette.text.muted)
                            } else {
                                (
                                    fit_path_tail(
                                        ui,
                                        &state.output_path,
                                        &font_id,
                                        inner_rect.width().max(1.0),
                                    ),
                                    slot.fg,
                                )
                            };
                            ui.painter().with_clip_rect(inner_rect).text(
                                egui::pos2(inner_rect.left(), inner_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                display,
                                font_id,
                                color,
                            );
                            let resp = if state.output_path.is_empty() {
                                resp
                            } else {
                                resp.on_hover_text(&state.output_path)
                            };
                            if resp.clicked() {
                                ui.data_mut(|d| {
                                    d.insert_temp(edit_id, true);
                                    d.insert_temp(focus_id, true);
                                });
                                ui.ctx().request_repaint();
                            }
                        }
                    });
                },
            );
        });
    }

    fn settings_row(ui: &mut egui::Ui, label: &str, add_content: impl FnOnce(&mut egui::Ui)) {
        let sp = crate::app::design_tokens::spatial::spatial(ui);
        let label_width = (ui.available_width() * 0.26).clamp(66.0, 110.0);
        eparts::widget::form::FormRow::new(text(ui, label))
            .label_width(label_width)
            .gap(sp.base.space_4)
            .min_height(sp.base.row_l)
            .wrap_controls(true)
            .show(ui, add_content);
    }
}

pub(super) const STILL_PRESETS: [(&str, u32, u32); 3] = [
    ("720p", 1280, 720),
    ("1080p", 1920, 1080),
    ("4K", 3840, 2160),
];

pub(super) fn preset_labels_for_format(format: ExportFormat) -> Vec<&'static str> {
    if format.is_motion() {
        animatix_render::encode::ExportPreset::ALL
            .iter()
            .map(|preset| preset.name)
            .collect()
    } else {
        STILL_PRESETS.iter().map(|(name, _, _)| *name).collect()
    }
}

pub(super) fn apply_preset_by_index(
    state: &mut ExportDialogState,
    format: ExportFormat,
    index: usize,
) {
    if format.is_motion() {
        if let Some(preset) = animatix_render::encode::ExportPreset::ALL.get(index) {
            state.follow_canvas = false;
            state.width = preset.width;
            state.height = preset.height;
            state.fps = preset.fps;
            state.encoding.video_codec = preset.video_codec;
            state.encoding.h264_preset = preset.h264_preset;
        }
    } else if let Some(&(_, width, height)) = STILL_PRESETS.get(index) {
        state.follow_canvas = false;
        state.width = width;
        state.height = height;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExportFileDialogSeed {
    pub directory: Option<PathBuf>,
    pub file_name: String,
    pub extension: &'static str,
}

pub(super) fn export_file_dialog_seed(
    state: &ExportDialogState,
    suggested_path: &std::path::Path,
) -> ExportFileDialogSeed {
    let ext = state.format.extension();
    let trimmed = state.output_path.trim();
    let seed_path = if trimmed.is_empty() {
        suggested_path
    } else {
        std::path::Path::new(trimmed)
    };
    let suggested_name = suggested_path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("animatix_export.{ext}"));
    if seed_path.is_dir() {
        return ExportFileDialogSeed {
            directory: Some(seed_path.to_path_buf()),
            file_name: suggested_name,
            extension: ext,
        };
    }
    let directory = seed_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .or_else(|| suggested_path.parent().filter(|parent| !parent.as_os_str().is_empty()))
        .map(std::path::Path::to_path_buf);
    let file_name = match seed_path.file_name().and_then(|name| name.to_str()) {
        Some(name) if !name.is_empty() => {
            if std::path::Path::new(name).extension().is_none() {
                format!("{name}.{ext}")
            } else {
                name.to_owned()
            }
        },
        _ => suggested_name,
    };
    ExportFileDialogSeed {
        directory,
        file_name,
        extension: ext,
    }
}

fn export_file_dialog(
    state: &ExportDialogState,
    suggested_path: &std::path::Path,
) -> rfd::FileDialog {
    let seed = export_file_dialog_seed(state, suggested_path);
    let mut dialog = rfd::FileDialog::new()
        .add_filter(seed.extension.to_uppercase(), &[seed.extension])
        .set_file_name(&seed.file_name);
    if let Some(directory) = seed.directory {
        dialog = dialog.set_directory(directory);
    }
    dialog
}

fn fit_path_tail(ui: &egui::Ui, path: &str, font_id: &egui::FontId, max_width: f32) -> String {
    let fits = |candidate: &str| {
        ui.painter()
            .layout_no_wrap(candidate.to_owned(), font_id.clone(), egui::Color32::PLACEHOLDER)
            .rect
            .width()
            <= max_width
    };
    if fits(path) {
        return path.to_owned();
    }
    let indices: Vec<usize> = path.char_indices().map(|(i, _)| i).collect();
    if indices.is_empty() {
        return String::new();
    }
    let mut lo = 0usize;
    let mut hi = indices.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let candidate = format!("…{}", &path[indices[mid]..]);
        if fits(&candidate) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    if lo < indices.len() {
        format!("…{}", &path[indices[lo]..])
    } else {
        "…".to_owned()
    }
}
