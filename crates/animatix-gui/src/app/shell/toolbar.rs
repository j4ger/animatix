use egui::{Align, Layout, RichText, Stroke, Vec2};
use egui_phosphor::regular as icons;
use eparts::Checkbox;
use eparts::widget::UiExt;

use crate::app::commands::{ActionQueue, Command, ShellAction, ViewAction};
use crate::app::design_tokens::spatial::{STROKE_WIDTH, spatial};
use crate::app::design_tokens::typography::TextRole;
use crate::app::i18n::{current_language, template_title, text, with_arg};
use crate::app::keyboard::{KeyboardAction, tooltip_with_shortcut};
use crate::app::{GuiShell, LayoutPreset};
use eparts::Button;
use eparts::text_tooltip;

impl GuiShell {
    pub(crate) fn toolbar_ui(&mut self, ui: &mut egui::Ui, commands: &mut ActionQueue) {
        let theme = eparts::theme(ui);
        let sp = spatial(ui);
        let response = egui::Frame::new()
            .fill(theme.palette.surface.panel)
            .inner_margin(egui::Margin::symmetric(sp.base.space_5 as i8, 0))
            .show(ui, |ui| {
                let width = ui.available_width();
                let wide =
                    !crate::app::persistence::compact_for_width(width + 2.0 * sp.base.space_5);
                let show_export_text = width >= 520.0;
                let height = sp.toolbar.height;
                let right_width = if wide {
                    190.0
                } else if show_export_text {
                    252.0
                } else {
                    150.0
                };
                let preset_width = if wide { 212.0 } else { 0.0 };
                let (row, _) =
                    ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
                let document_right = if wide {
                    row.center().x - preset_width * 0.5 - sp.base.space_4
                } else {
                    row.right() - right_width - sp.base.space_4
                };
                let document_rect = row.with_max_x(document_right.max(row.left()));
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(document_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| self.toolbar_document(ui, commands),
                );

                if wide {
                    let preset_rect = egui::Rect::from_center_size(
                        row.center(),
                        Vec2::new(preset_width, sp.base.row_m + sp.base.space_4),
                    );
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(preset_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| self.toolbar_presets(ui, commands),
                    );
                }

                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(row.with_min_x(row.right() - right_width))
                        .layout(Layout::right_to_left(Align::Center)),
                    |ui| self.toolbar_controls(ui, commands, wide, show_export_text),
                );
            });
        let rect = response.response.rect;
        ui.painter().line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(STROKE_WIDTH, theme.palette.border.default),
        );
    }

    fn toolbar_document(&mut self, ui: &mut egui::Ui, commands: &mut ActionQueue) {
        let theme = eparts::theme(ui);
        let sp = spatial(ui);
        if ui.available_width() > 120.0 {
            paint_app_icon(ui, sp.base.space_8);
        }

        let document = &self.document_store.source.document;
        let path = document.file_path.display().to_string();
        let filename = document
            .file_path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| text(ui, "gui-document-untitled"));
        let dirty = self.document_store.source.is_dirty();
        let title = if dirty {
            format!("{filename} *")
        } else {
            filename.to_owned()
        };
        let color = theme.palette.text.primary;
        let title_width = ui
            .painter()
            .layout_no_wrap(title.clone(), TextRole::Subheading.font_id(), color)
            .size()
            .x
            + ui.spacing().button_padding.x * 2.0;
        let label_width = title_width.min((ui.available_width() - 34.0).clamp(0.0, 294.0));
        let trigger = ui.add_sized(
            Vec2::new(label_width, 30.0),
            egui::Button::new(
                RichText::new(title).font(TextRole::Subheading.font_id()).color(color),
            )
            .truncate()
            .frame(false)
            .sense(egui::Sense::click()),
        );
        let trigger = trigger.on_hover_text(if dirty {
            with_arg(current_language(ui.ctx()), "gui-toolbar-unsaved", "path", path)
        } else {
            path
        });
        let caret = ui.add(
            Button::icon(icons::CARET_DOWN).with_tooltip(text(ui, "gui-toolbar-file-actions")),
        );
        let menu_trigger = trigger.union(caret);

        let tip = |label: &str, action| {
            tooltip_with_shortcut(&self.shortcut_registry, label, &action, ui.ctx())
        };
        let save = tip(&text(ui, "gui-command-save"), KeyboardAction::Save);
        let reload = tip(&text(ui, "gui-toolbar-reload"), KeyboardAction::Reload);
        let rebuild = tip(&text(ui, "gui-toolbar-rebuild"), KeyboardAction::Rebuild);
        self.toolbar_file_menu(commands, &menu_trigger, &save, &reload, &rebuild);
    }

    fn toolbar_file_menu(
        &mut self,
        commands: &mut ActionQueue,
        anchor: &egui::Response,
        save_tip: &str,
        reload_tip: &str,
        rebuild_tip: &str,
    ) {
        egui::Popup::menu(anchor).show(|ui| {
            let new_btn = ui.button(format!(
                "{}  {}",
                egui_phosphor::regular::FILE_PLUS,
                text(ui, "gui-toolbar-new-scene")
            ));
            if new_btn.clicked() {
                commands.push_back(ShellAction::View(ViewAction::NewFile));
                ui.close();
            }
            ui.menu_button(
                format!(
                    "{}  {}",
                    egui_phosphor::regular::FOLDER_PLUS,
                    text(ui, "gui-toolbar-new-project")
                ),
                |ui| {
                    for template in animatix_render::delivery::ProjectTemplate::ALL {
                        if ui.button(template_title(current_language(ui.ctx()), template)).clicked()
                        {
                            commands.push_back(ShellAction::View(ViewAction::NewProject(template)));
                            ui.close();
                        }
                    }
                },
            );
            if ui
                .button(format!(
                    "{}  {}",
                    egui_phosphor::regular::MICROPHONE,
                    text(ui, "gui-toolbar-voiceover")
                ))
                .clicked()
            {
                self.open_narration_takes(ui.ctx());
                ui.close();
            }
            let open_btn = ui.button(format!(
                "{}  {}",
                egui_phosphor::regular::FOLDER_OPEN,
                text(ui, "gui-toolbar-open")
            ));
            if open_btn.clicked() {
                commands.push_back(ShellAction::View(ViewAction::OpenFileDialog));
                ui.close();
            }

            // Recent files, newest first.
            self.toolbar_recent_files_menu(ui, commands);
            ui.separator();

            let save_btn = ui.button(format!(
                "{}  {}",
                egui_phosphor::regular::FLOPPY_DISK,
                text(ui, "gui-command-save")
            ));
            text_tooltip(ui, save_btn.id.with("save_tip"), &save_btn, save_tip);
            if save_btn.clicked() {
                commands.push_back(Command::Save.into());
                ui.close();
            }
            let save_as_btn = ui.button(format!(
                "{}  {}",
                egui_phosphor::regular::FLOPPY_DISK,
                text(ui, "gui-command-save-as")
            ));
            if save_as_btn.clicked() {
                commands.push_back(ShellAction::View(ViewAction::SaveAsDialog));
                ui.close();
            }
            ui.separator();
            let reload_btn = ui.button(format!(
                "{}  {}",
                egui_phosphor::regular::ARROW_CLOCKWISE,
                text(ui, "gui-toolbar-reload")
            ));
            text_tooltip(ui, reload_btn.id.with("reload_tip"), &reload_btn, reload_tip);
            if reload_btn.clicked() {
                commands.push_back(Command::Reload.into());
                ui.close();
            }
            let rebuild_btn = ui.button(format!(
                "{}  {}",
                egui_phosphor::regular::HARD_DRIVES,
                text(ui, "gui-toolbar-rebuild")
            ));
            text_tooltip(ui, rebuild_btn.id.with("rebuild_tip"), &rebuild_btn, rebuild_tip);
            if rebuild_btn.clicked() {
                commands.push_back(Command::Rebuild.into());
                ui.close();
            }
            ui.separator();
            let workspace_btn = ui.button(format!(
                "{}  {}",
                egui_phosphor::regular::FOLDER_NOTCH,
                text(ui, "gui-toolbar-switch-workspace")
            ));
            text_tooltip(
                ui,
                workspace_btn.id.with("workspace_tip"),
                &workspace_btn,
                &text(ui, "gui-toolbar-switch-workspace-tip"),
            );
            if workspace_btn.clicked() {
                let picked = {
                    let _modal = self.mcp_bridge_modal_guard();
                    rfd::FileDialog::new().pick_folder()
                };
                if let Some(path) = picked {
                    commands.push_back(Command::SwitchWorkspace(path).into());
                }
                ui.close();
            }
        });
    }

    fn toolbar_recent_files_menu(&mut self, ui: &mut egui::Ui, commands: &mut ActionQueue) {
        let recents = self.ui_store.recent_files.clone();
        if recents.is_empty() {
            return;
        }
        ui.menu_button(
            format!(
                "{}  {}",
                egui_phosphor::regular::CLOCK_COUNTER_CLOCKWISE,
                text(ui, "gui-toolbar-open-recent")
            ),
            |ui| {
                ui.set_min_width(220.0);
                for path in recents {
                    let exists = path.exists();
                    let label = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_owned)
                        .unwrap_or_else(|| text(ui, "gui-document-unknown"));
                    let entry = ui.add_enabled(exists, egui::Button::new(label).frame(false));
                    text_tooltip(
                        ui,
                        entry.id.with(("recent", path.display().to_string())),
                        &entry,
                        &path.display().to_string(),
                    );
                    if entry.clicked() {
                        commands.push_back(Command::OpenFile(path).into());
                        ui.close();
                    }
                }
            },
        );
    }

    fn toolbar_presets(&mut self, ui: &mut egui::Ui, commands: &mut ActionQueue) {
        let presets = LayoutPreset::ALL;
        let labels = presets.map(|preset| text(ui, preset.message_id()));
        let label_refs = labels.each_ref().map(String::as_str);
        let tips = presets.map(|preset| text(ui, preset.description_id()));
        let tip_refs = tips.each_ref().map(String::as_str);
        let mut active = presets
            .iter()
            .position(|&p| p == self.ui_store.view.layout_preset)
            .expect("the toolbar includes every layout preset");
        if eparts::TabBar::new(ui.scope_id().with("layouts"), &mut active, &label_refs)
            .with_tooltips(&tip_refs)
            .height(34.0)
            .show(ui)
            .changed()
        {
            commands.push_back(ShellAction::View(ViewAction::ApplyLayout(presets[active])));
        }
    }

    fn toolbar_controls(
        &mut self,
        ui: &mut egui::Ui,
        commands: &mut ActionQueue,
        wide: bool,
        show_export_text: bool,
    ) {
        eparts::icon_menu(ui, icons::PALETTE, &text(ui, "gui-toolbar-scene-theme-tip"), |ui| {
            self.toolbar_theme_menu(ui, commands)
        });

        let export = if show_export_text {
            Button::secondary(text(ui, "gui-toolbar-export")).with_icon(icons::EXPORT)
        } else {
            Button::icon(icons::EXPORT)
        };
        if ui.add(export.with_tooltip(text(ui, "gui-toolbar-export-tip"))).clicked() {
            commands.push_back(ShellAction::View(ViewAction::OpenExportDialog));
        }

        eparts::icon_menu(
            ui,
            icons::DOTS_THREE,
            &text(ui, "gui-toolbar-workspace-actions"),
            |ui| {
                self.toolbar_workspace_menu(ui, commands);
            },
        );

        let view = &self.ui_store.view;
        let inspector_open = view.compact_drawer == Some(crate::app::panels::CompactDrawer::Detail)
            || crate::app::persistence::detail_visible(&view.tree);
        let inspector_tip = tooltip_with_shortcut(
            &self.shortcut_registry,
            &text(ui, "gui-toolbar-inspector"),
            &KeyboardAction::ToggleInspector,
            ui.ctx(),
        );
        if ui
            .add(
                Button::icon(icons::SLIDERS_HORIZONTAL)
                    .with_tooltip(inspector_tip)
                    .active(inspector_open),
            )
            .clicked()
        {
            commands.push_back(ShellAction::View(ViewAction::ShowInspector));
        }

        if !wide {
            let preset = self.ui_store.view.layout_preset;
            let button = if show_export_text {
                Button::ghost(text(ui, preset.message_id())).with_icon(preset.icon())
            } else {
                Button::icon(preset.icon())
            };
            let tip = crate::app::i18n::render(
                ui,
                "gui-toolbar-layout-current",
                &[("layout", text(ui, preset.message_id()))],
            );
            let response = ui.add(button.with_tooltip(tip));
            egui::Popup::menu(&response).show(|ui| self.toolbar_layout_menu(ui, commands));
        }
    }

    fn toolbar_theme_menu(&self, ui: &mut egui::Ui, commands: &mut ActionQueue) {
        use animatix::timeline::{Appearance, BuiltInTheme};

        const MENU_WIDTH: f32 = 248.0;
        ui.set_min_width(MENU_WIDTH);
        ui.set_max_width(MENU_WIDTH);
        let theme = eparts::theme(ui);

        let source_text = self.document_store.source.text();
        let (configured_theme, configured_appearance) =
            animatix_render::delivery::read_config_theme_and_appearance(source_text);
        let active_theme_name =
            configured_theme.as_deref().unwrap_or("studio").to_ascii_lowercase();
        let active_appearance = configured_appearance
            .as_deref()
            .and_then(Appearance::from_name)
            .unwrap_or(Appearance::Auto);

        ui.label(
            egui::RichText::new(text(ui, "gui-toolbar-theme-title"))
                .size(TextRole::BodyS.size())
                .color(theme.palette.text.primary)
                .strong(),
        );
        ui.label(
            egui::RichText::new(text(ui, "gui-toolbar-theme-scope"))
                .size(TextRole::Micro.size())
                .color(theme.palette.text.muted),
        );
        ui.add_space(6.0);

        ui.label(egui::RichText::new(text(ui, "gui-toolbar-theme-appearance")).small().weak());
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let pill_w = (MENU_WIDTH - 8.0) / 3.0;
            for (mode, raw, label_key) in [
                (Appearance::Auto, "auto", "gui-toolbar-theme-auto"),
                (Appearance::Dark, "dark", "gui-toolbar-theme-dark"),
                (Appearance::Light, "light", "gui-toolbar-theme-light"),
            ] {
                let selected = active_appearance == mode;
                let btn = Button::ghost(text(ui, label_key)).active(selected);
                if ui.add_sized(egui::vec2(pill_w, 26.0), btn).clicked()
                    && let Some(patch) = build_theme_source_patch(
                        &self.document_store.source.editor,
                        self.document_store.source.epoch(),
                        None,
                        Some(raw),
                        "Change appearance",
                    )
                {
                    commands.push_back(Command::ApplySourcePatch(patch).into());
                }
            }
        });

        let catalog = &self.document_store.source.document.theme_catalog;
        let builtins: Vec<BuiltInTheme> = BuiltInTheme::ALL
            .iter()
            .copied()
            .filter(|b| !catalog.custom_themes().any(|c| c.name == b.name()))
            .collect();
        if !builtins.is_empty() {
            ui.separator();
            ui.label(egui::RichText::new(text(ui, "gui-toolbar-theme-builtin")).small().weak());
            for builtin in builtins {
                let name = builtin.name();
                let swatches = builtin.preview_swatches(active_appearance);
                let selected = active_theme_name == name;
                if theme_swatch_row(ui, MENU_WIDTH, name, None, swatches, selected).clicked()
                    && let Some(patch) = build_theme_source_patch(
                        &self.document_store.source.editor,
                        self.document_store.source.epoch(),
                        Some(name),
                        None,
                        "Change theme",
                    )
                {
                    commands.push_back(Command::ApplySourcePatch(patch).into());
                }
            }
        }

        if !catalog.is_empty() {
            ui.separator();
            ui.label(egui::RichText::new(text(ui, "gui-toolbar-theme-custom")).small().weak());
            for custom in catalog.custom_themes() {
                let swatches = custom.preview_swatches(active_appearance);
                let selected = active_theme_name == custom.name;
                if theme_swatch_row(
                    ui,
                    MENU_WIDTH,
                    &custom.name,
                    Some(custom.origin.label()),
                    swatches,
                    selected,
                )
                .clicked()
                    && let Some(patch) = build_theme_source_patch(
                        &self.document_store.source.editor,
                        self.document_store.source.epoch(),
                        Some(&custom.name),
                        None,
                        "Change theme",
                    )
                {
                    commands.push_back(Command::ApplySourcePatch(patch).into());
                }
            }
        }
    }

    fn toolbar_layout_menu(&self, ui: &mut egui::Ui, commands: &mut ActionQueue) {
        for preset in LayoutPreset::ALL {
            let label = text(ui, preset.message_id());
            let active = self.ui_store.view.layout_preset == preset;
            let response = ui
                .stable_selectable_label(active, format!("{}  {label}", preset.icon()))
                .on_hover_text(text(ui, preset.description_id()));
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), active, &label)
            });
            if response.clicked() {
                commands.push_back(ShellAction::View(ViewAction::ApplyLayout(preset)));
                ui.close();
            }
        }
        ui.separator();
        if ui.button(text(ui, "gui-toolbar-reset-layout")).clicked() {
            commands.push_back(ShellAction::View(ViewAction::ResetLayout));
            ui.close();
        }
    }

    fn toolbar_workspace_menu(&mut self, ui: &mut egui::Ui, commands: &mut ActionQueue) {
        if ui
            .button(format!("{}  {}", icons::GEAR, text(ui, "gui-settings-title")))
            .clicked()
        {
            commands.push_back(ShellAction::View(ViewAction::OpenSettings));
            ui.close();
        }
        if ui
            .button(format!("{}  {}", icons::COMMAND, text(ui, "gui-settings-section-shortcuts")))
            .clicked()
        {
            commands.push_back(ShellAction::View(ViewAction::OpenShortcuts));
            ui.close();
        }
        let diagnostics = &mut self.ui_store.view.diagnostics_panel_visible;
        ui.add(Checkbox::new(diagnostics).label(&format!(
            "{}  {}",
            icons::WARNING_OCTAGON,
            text(ui, "gui-toolbar-diagnostics")
        )));
        ui.menu_button(format!("{}  {}", icons::BUG, text(ui, "gui-toolbar-overlays")), |ui| {
            let view = &mut self.ui_store.view;
            ui.add(Checkbox::new(&mut view.debug_bounds).label(&text(ui, "gui-toolbar-bounds")));
            ui.add(Checkbox::new(&mut view.debug_layout).label(&text(ui, "gui-toolbar-layout")));
            ui.add(Checkbox::new(&mut view.debug_spacing).label(&text(ui, "gui-toolbar-spacing")));
            ui.add(
                Checkbox::new(&mut self.preview_store.preview.overlay.show_performance_hud)
                    .label(&text(ui, "gui-toolbar-performance")),
            );
        });
        ui.separator();
        if ui.button(text(ui, "gui-toolbar-reset-layout")).clicked() {
            commands.push_back(ShellAction::View(ViewAction::ResetLayout));
            ui.close();
        }
    }
}

/// Use the same app icon as the operating system's window chrome.
fn paint_app_icon(ui: &mut egui::Ui, size: f32) {
    let id = egui::Id::unique("animatix_toolbar_icon");
    let texture = ui.data(|data| data.get_temp::<egui::TextureHandle>(id)).or_else(|| {
        let icon =
            eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon.png")).ok()?;
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [icon.width as usize, icon.height as usize],
            &icon.rgba,
        );
        let texture =
            ui.ctx().load_texture("Animatix app icon", image, egui::TextureOptions::LINEAR);
        ui.data_mut(|data| data.insert_temp(id, texture.clone()));
        Some(texture)
    });
    if let Some(texture) = texture {
        ui.add(egui::Image::new((texture.id(), Vec2::splat(size))));
    }
}

fn rgba_to_color32(rgba: [f32; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(
        (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn theme_swatch_row(
    ui: &mut egui::Ui,
    width: f32,
    name: &str,
    badge: Option<&str>,
    swatches: ([f32; 4], [f32; 4], [f32; 4]),
    selected: bool,
) -> egui::Response {
    let theme = eparts::theme(ui);
    let desired = egui::vec2(width, 28.0);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() {
            ui.painter().rect_filled(rect, 4.0, visuals.bg_fill);
        }
        let cy = rect.center().y;
        let radius = 5.0;
        let swatch_colors = [swatches.0, swatches.1, swatches.2];
        for (i, rgba) in swatch_colors.into_iter().enumerate() {
            let cx = rect.left() + 12.0 + (i as f32) * 13.0;
            let color = rgba_to_color32(rgba);
            ui.painter().circle_filled(egui::pos2(cx, cy), radius, color);
            ui.painter().circle_stroke(
                egui::pos2(cx, cy),
                radius,
                egui::Stroke::new(
                    0.75,
                    ui.visuals().widgets.noninteractive.fg_stroke.color.linear_multiply(0.35),
                ),
            );
        }
        let right_edge = rect.right() - 8.0;
        let check_w = if selected { 18.0 } else { 0.0 };
        if selected {
            ui.painter().text(
                egui::pos2(right_edge, cy),
                egui::Align2::RIGHT_CENTER,
                icons::CHECK,
                egui::FontId::proportional(12.0),
                theme.palette.accent.primary,
            );
        }
        if let Some(badge) = badge {
            ui.painter().text(
                egui::pos2(right_edge - check_w, cy),
                egui::Align2::RIGHT_CENTER,
                badge,
                egui::FontId::proportional(10.5),
                ui.visuals().weak_text_color(),
            );
        }
        let text_x = rect.left() + 52.0;
        let label_clip = egui::Rect::from_min_max(
            egui::pos2(text_x, rect.top()),
            egui::pos2((right_edge - check_w - 6.0).max(text_x), rect.bottom()),
        );
        ui.painter().with_clip_rect(label_clip.intersect(ui.clip_rect())).text(
            egui::pos2(text_x, cy),
            egui::Align2::LEFT_CENTER,
            name,
            egui::FontId::proportional(13.0),
            visuals.text_color(),
        );
    }
    response
}

pub(crate) fn build_theme_source_patch(
    editor: &crate::editor::EditorBuffer,
    epoch: crate::app::document::version::SourceEpoch,
    theme: Option<&str>,
    appearance: Option<&str>,
    label: &'static str,
) -> Option<crate::editor::source_patch::SourcePatch> {
    let old = editor.text();
    let next = animatix_render::delivery::patch_config_theme_and_appearance(old, theme, appearance);
    if old == next {
        return None;
    }
    let old_bytes = old.as_bytes();
    let next_bytes = next.as_bytes();
    let mut prefix = 0;
    let min_len = old_bytes.len().min(next_bytes.len());
    while prefix < min_len && old_bytes[prefix] == next_bytes[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!old.is_char_boundary(prefix) || !next.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let mut suffix = 0;
    let max_suffix = min_len - prefix;
    while suffix < max_suffix
        && old_bytes[old_bytes.len() - 1 - suffix] == next_bytes[next_bytes.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let mut old_end = old_bytes.len() - suffix;
    let mut new_end = next_bytes.len() - suffix;
    while old_end < old_bytes.len()
        && (!old.is_char_boundary(old_end) || !next.is_char_boundary(new_end))
    {
        old_end += 1;
        new_end += 1;
    }
    crate::editor::source_patch::SourcePatch::new(
        editor,
        epoch,
        prefix..old_end,
        next[prefix..new_end].to_string(),
        label,
    )
}
