#[cfg(feature = "theme-json")]
use std::path::PathBuf;

use crate::app::design_tokens::typography::TextRole;
use crate::app::i18n::Language;
use crate::app::keyboard::{ShortcutRegistry, saved_shortcut_from_key};
use crate::app::{Command, GuiShell};
use egui::RichText;
use eparts::{Button, Switch};

mod page;
mod shortcuts;
use crate::app::i18n::text;
use page::row;

fn number(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    step: f32,
    suffix: &str,
) {
    eparts::NumberField::new(value).range(range).speed(step).suffix(suffix).show(ui);
}

fn language_radio(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    let theme = eparts::theme(ui);
    let font_id = TextRole::Body.font_id();
    let label_color = if selected {
        theme.palette.text.primary
    } else {
        theme.palette.text.secondary
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font_id, label_color);
    let diameter = 15.0;
    let gap = 6.0;
    let height = galley.size().y.max(diameter + 4.0);
    let size = egui::vec2(diameter + gap + galley.size().x, height);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, label));

    if ui.is_rect_visible(rect) {
        let center = egui::pos2(rect.left() + diameter * 0.5, rect.center().y);
        let radius = diameter * 0.5;
        let stroke_color = if selected {
            theme.palette.accent.primary
        } else if response.hovered() {
            theme.palette.border.strong
        } else {
            theme.palette.border.default
        };
        ui.painter().circle(
            center,
            radius,
            theme.palette.surface.base,
            egui::Stroke::new(1.5, stroke_color),
        );
        if selected {
            ui.painter().circle_filled(center, 3.75, theme.palette.accent.primary);
        }
        let text_pos =
            egui::pos2(rect.left() + diameter + gap, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(text_pos, galley, label_color);
    }

    response
}

impl GuiShell {
    pub(crate) fn open_settings_page(&mut self) {
        if self.is_playing() {
            let effects = self.handle_action(Command::TogglePlayback.into());
            self.apply_effects(effects);
        }
        self.close_transient_modals();
        self.ui_store.view.settings_open = true;
        self.ui_store.view.settings_clear_focus = true;
    }

    fn settings_appearance_section(&mut self, ui: &mut egui::Ui) {
        let prev_appearance = (
            self.ui_store.view.language,
            self.ui_store.view.app_theme,
            self.ui_store.view.reduce_motion,
            self.ui_store.view.density,
        );
        let current = self.ui_store.view.language;
        let mut next = current;
        row(ui, "interface-language", "gui-settings-interface-language", true, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                for (language, name) in Language::ALL.into_iter().zip(Language::NAMES) {
                    ui.push_id(language.key(), |ui| {
                        if language_radio(ui, next == language, name).clicked() {
                            next = language;
                        }
                    });
                }
            });
        });
        if current != next {
            self.ui_store.view.language = next;
            crate::app::i18n::set_language(ui.ctx(), next);
            ui.ctx().request_repaint();
        }

        let mut theme = Some(match self.ui_store.view.app_theme {
            eparts::AppThemeChoice::Auto => 0,
            eparts::AppThemeChoice::Light => 1,
            eparts::AppThemeChoice::Dark => 2,
        });
        let themes = [
            text(ui, "gui-settings-theme-auto"),
            text(ui, "gui-settings-theme-light"),
            text(ui, "gui-settings-theme-dark"),
        ];
        row(ui, "theme", "gui-settings-theme", true, |ui| {
            ui.add(eparts::widget::Select::new("app_theme_select", &mut theme, &themes));
        });
        self.ui_store.view.app_theme = match theme {
            Some(1) => eparts::AppThemeChoice::Light,
            Some(2) => eparts::AppThemeChoice::Dark,
            _ => eparts::AppThemeChoice::Auto,
        };
        #[cfg(feature = "theme-json")]
        self.settings_json_theme_section(ui);

        row(ui, "reduce-motion", "gui-settings-reduce-motion", true, |ui| {
            ui.add(
                Switch::new(&mut self.ui_store.view.reduce_motion).label_side(eparts::Side::Left),
            );
        });
        let mut density = Some(usize::from(self.ui_store.view.density == eparts::Density::Compact));
        let densities = [
            text(ui, "gui-settings-density-default"),
            text(ui, "gui-settings-density-compact"),
        ];
        row(ui, "density", "gui-settings-density", true, |ui| {
            ui.add(eparts::widget::Select::new("density_select", &mut density, &densities));
        });
        self.ui_store.view.density = if density == Some(1) {
            eparts::Density::Compact
        } else {
            eparts::Density::Default
        };
        if (
            self.ui_store.view.language,
            self.ui_store.view.app_theme,
            self.ui_store.view.reduce_motion,
            self.ui_store.view.density,
        ) != prev_appearance
        {
            self.save_persistence();
        }
    }

    #[cfg(feature = "theme-json")]
    fn settings_json_theme_section(&mut self, ui: &mut egui::Ui) {
        let mut path = self
            .ui_store
            .view
            .theme_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let mut changed = false;
        row(ui, "theme-directory", "gui-settings-theme-directory", true, |ui| {
            let browse_w = 30.0;
            let field_w = (ui.available_width() - browse_w - 6.0).max(80.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                changed = eparts::TextField::new(&mut path)
                    .placeholder(&text(ui, "gui-settings-theme-directory-placeholder"))
                    .cleanable(true)
                    .desired_width(field_w)
                    .show(ui)
                    .changed;
                if ui
                    .add(
                        eparts::Button::icon(egui_phosphor::regular::FOLDER_OPEN)
                            .with_tooltip(text(ui, "gui-settings-theme-directory-browse")),
                    )
                    .clicked()
                    && let Some(picked) = {
                        let _modal = self.mcp_bridge_modal_guard();
                        rfd::FileDialog::new().pick_folder()
                    }
                {
                    path = picked.display().to_string();
                    changed = true;
                }
            });
        });
        if changed {
            let path = path.trim();
            self.ui_store.view.theme_dir = (!path.is_empty()).then(|| PathBuf::from(path));
            if path.is_empty() {
                self.ui_store.view.theme_name = None;
            }
            self.save_persistence();
        }
        let names = self.ui_store.view.theme_names.clone();
        if !names.is_empty() {
            let mut selected = names
                .iter()
                .position(|name| self.ui_store.view.theme_name.as_deref() == Some(name))
                .or(Some(0));
            row(ui, "custom-theme", "gui-settings-custom-theme", false, |ui| {
                ui.add(eparts::widget::Select::new("json_theme_select", &mut selected, &names));
            });
            if let Some(index) = selected {
                self.ui_store.view.theme_name = Some(names[index].clone());
            }
        } else if self.ui_store.view.theme_dir.is_some() && self.ui_store.view.theme_error.is_none()
        {
            ui.label(
                egui::RichText::new(text(ui, "gui-settings-theme-directory-empty"))
                    .size(crate::app::design_tokens::typography::TextRole::BodyS.size())
                    .color(eparts::theme(ui).palette.text.muted),
            );
        }
        if let Some(error) = &self.ui_store.view.theme_error {
            ui.colored_label(eparts::theme(ui).palette.status.error, error);
        }
    }

    fn settings_preview_section(&mut self, ui: &mut egui::Ui) {
        let mut grid = f64::from(self.preview_store.preview.overlay.grid_size);
        let mut step = self.ui_store.scrub_step_s;
        let mut fps = f64::from(self.ui_store.snap_fps);
        row(ui, "grid-size", "gui-settings-grid-size", true, |ui| {
            number(ui, &mut grid, 1.0..=200.0, 1.0, " px");
        });
        row(ui, "scrub-step", "gui-settings-scrub-step", true, |ui| {
            number(ui, &mut step, 0.01..=1.0, 0.01, " s");
        });
        row(ui, "snap-fps", "gui-settings-snap-fps", false, |ui| {
            number(ui, &mut fps, 1.0..=240.0, 1.0, " fps");
        });
        let prev_preview = (
            self.preview_store.preview.overlay.grid_size,
            self.ui_store.scrub_step_s,
            self.ui_store.snap_fps,
        );
        self.preview_store.preview.overlay.grid_size = grid as f32;
        self.ui_store.scrub_step_s = step;
        self.ui_store.snap_fps = fps as f32;
        if (
            self.preview_store.preview.overlay.grid_size,
            self.ui_store.scrub_step_s,
            self.ui_store.snap_fps,
        ) != prev_preview
        {
            self.save_persistence();
        }
    }

    fn settings_autosave_section(&mut self, ui: &mut egui::Ui) {
        use crate::app::stores::ui_store::{MAX_AUTOSAVE_INTERVAL_S, MIN_AUTOSAVE_INTERVAL_S};
        let autosave = &mut self.ui_store.view.autosave;
        let mut enabled = autosave.enabled;
        let mut interval = autosave.interval.as_secs_f64();
        let previous = (enabled, interval);
        row(ui, "autosave", "gui-settings-autosave", true, |ui| {
            ui.add(Switch::new(&mut enabled).label_side(eparts::Side::Left));
        });
        row(ui, "autosave-interval", "gui-settings-autosave-interval", false, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                number(
                    ui,
                    &mut interval,
                    MIN_AUTOSAVE_INTERVAL_S..=MAX_AUTOSAVE_INTERVAL_S,
                    1.0,
                    " s",
                );
            });
        });
        autosave.enabled = enabled;
        autosave.interval = std::time::Duration::from_secs_f64(
            interval.clamp(MIN_AUTOSAVE_INTERVAL_S, MAX_AUTOSAVE_INTERVAL_S),
        );
        if (enabled, autosave.interval.as_secs_f64()) != previous {
            self.persist_autosave_prefs();
        }
    }

    fn settings_editor_section(&mut self, ui: &mut egui::Ui) {
        let mut debounce = self.ui_store.rebuild_debounce_ms as f64;
        let mut undo = self.document_store.history.undo_limit as f64;
        row(ui, "rebuild-delay", "gui-settings-rebuild-delay", true, |ui| {
            number(ui, &mut debounce, 0.0..=1000.0, 10.0, " ms");
        });
        row(ui, "undo-limit", "gui-settings-undo-limit", true, |ui| {
            number(ui, &mut undo, 10.0..=1000.0, 10.0, "");
        });
        let mut mcp_enabled = self.ui_store.view.mcp_bridge_enabled;
        row(ui, "mcp-bridge", "gui-settings-mcp-bridge", false, |ui| {
            ui.add(Switch::new(&mut mcp_enabled).label_side(eparts::Side::Left));
        });
        let prev_editor = (
            self.ui_store.rebuild_debounce_ms,
            self.document_store.history.undo_limit,
            self.ui_store.view.mcp_bridge_enabled,
        );
        self.ui_store.rebuild_debounce_ms = debounce as u64;
        self.document_store.history.undo_limit = undo as usize;
        self.ui_store.view.mcp_bridge_enabled = mcp_enabled;
        if (
            self.ui_store.rebuild_debounce_ms,
            self.document_store.history.undo_limit,
            self.ui_store.view.mcp_bridge_enabled,
        ) != prev_editor
        {
            self.save_persistence();
        }
    }
}
