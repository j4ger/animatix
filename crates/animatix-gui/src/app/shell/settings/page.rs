//! In-app settings route. The workbench state is retained while it is hidden.

use super::*;
use egui::{Align, Frame, Margin, Rect, Sense, Ui, pos2, vec2};

const MAX_FORM_WIDTH: f32 = 760.0;
const NAV_WIDTH: f32 = 176.0;
const NAV_GAP: f32 = 36.0;
const SIDE_NAV_MIN: f32 = 760.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Section {
    #[default]
    Appearance,
    Editor,
    Timeline,
    Recovery,
    Shortcuts,
}

impl Section {
    const ALL: [Self; 5] = [
        Self::Appearance,
        Self::Editor,
        Self::Timeline,
        Self::Recovery,
        Self::Shortcuts,
    ];

    fn title(self, ui: &Ui) -> String {
        let id = match self {
            Self::Appearance => "gui-settings-section-appearance",
            Self::Editor => "gui-settings-section-editor",
            Self::Timeline => "gui-settings-section-timeline",
            Self::Recovery => "gui-settings-section-recovery",
            Self::Shortcuts => "gui-settings-section-shortcuts",
        };
        text(ui, id)
    }
}

impl GuiShell {
    pub(crate) fn settings_page_ui(&mut self, ui: &mut Ui) {
        let prev_text_edit_id = egui::Id::unique("settings_prev_text_edit_focused");
        let cleared_entry_focus = std::mem::take(&mut self.ui_store.view.settings_clear_focus);
        if cleared_entry_focus {
            ui.ctx().memory_mut(|m| {
                if let Some(focused) = m.focused() {
                    m.surrender_focus(focused);
                }
            });
            ui.ctx().data_mut(|d| d.insert_temp(prev_text_edit_id, false));
        }
        let theme = eparts::theme(ui);
        let section_id = egui::Id::unique("application_settings_section");
        let current = ui.ctx().data(|d| d.get_temp::<Section>(section_id)).unwrap_or_default();
        let mut section = current;
        let mut close = false;
        let recording = self.ui_store.recording_shortcut.is_some();
        let modal_blocking =
            self.ui_store.unsaved_changes.is_open || self.ui_store.recovery_prompt.is_open;
        let was_text_edit_focused = !cleared_entry_focus
            && ui.ctx().data(|d| d.get_temp::<bool>(prev_text_edit_id)).unwrap_or(false);
        let focus_owns_escape = modal_blocking
            || ui.ctx().text_edit_focused()
            || was_text_edit_focused
            || eparts::widget::overlay::has_open_overlay(ui.ctx());
        let escape = !focus_owns_escape
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if escape && recording {
            self.ui_store.recording_shortcut = None;
        } else {
            close = escape;
        }

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme.palette.surface.panel)
                    .inner_margin(Margin::symmetric(24, 18)),
            )
            .show(ui, |ui| {
                let back = text(ui, "gui-settings-back");
                if ui
                    .add(Button::ghost(back).with_icon(egui_phosphor::regular::ARROW_LEFT))
                    .clicked()
                {
                    close = true;
                }
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(28.0);
                let available = ui.available_width();
                let wide = available >= SIDE_NAV_MIN;
                let width = available.min(if wide {
                    NAV_WIDTH + NAV_GAP + MAX_FORM_WIDTH
                } else {
                    MAX_FORM_WIDTH
                });
                let pad = ((available - width) / 2.0).max(0.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(pad);
                    if wide {
                        ui.vertical(|ui| {
                            ui.set_width(NAV_WIDTH);
                            ui.set_max_width(NAV_WIDTH);
                            ui.label(
                                RichText::new(text(ui, "gui-settings-title"))
                                    .font(TextRole::Heading.font_id()),
                            );
                            ui.add_space(17.0);
                            for choice in Section::ALL {
                                let label = choice.title(ui);
                                let (rect, response) =
                                    ui.allocate_exact_size(vec2(NAV_WIDTH, 32.0), Sense::click());
                                response.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::ListItem,
                                        true,
                                        section == choice,
                                        &label,
                                    )
                                });
                                if section == choice || response.hovered() {
                                    let background = if section == choice {
                                        theme.components.list.selected.bg
                                    } else {
                                        theme.components.list.hover.bg
                                    };
                                    ui.painter().rect_filled(rect, 4.0, background);
                                }
                                ui.painter().text(
                                    pos2(rect.left() + 10.0, rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    label,
                                    TextRole::Body.font_id(),
                                    if section == choice {
                                        theme.palette.text.primary
                                    } else {
                                        theme.palette.text.secondary
                                    },
                                );
                                if response.clicked() {
                                    section = choice;
                                }
                            }
                        });
                        ui.add_space(NAV_GAP);
                    }
                    let form_width = if wide {
                        width - NAV_WIDTH - NAV_GAP
                    } else {
                        width
                    };
                    ui.vertical(|ui| {
                        ui.set_width(form_width);
                        ui.set_max_width(form_width);
                        if !wide {
                            let label = section.title(ui);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(text(ui, "gui-settings-title"))
                                        .font(TextRole::Heading.font_id()),
                                );
                                ui.add_space(12.0);
                                egui::ComboBox::from_id_salt("settings_sections_compact")
                                    .selected_text(label)
                                    .show_ui(ui, |ui| {
                                        for choice in Section::ALL {
                                            let label = choice.title(ui);
                                            ui.selectable_value(&mut section, choice, label);
                                        }
                                    });
                            });
                            ui.add_space(20.0);
                        }
                        if section != current {
                            self.ui_store.recording_shortcut = None;
                        }
                        let jump = (section != current).then_some(section);
                        if let Some(active) = self.settings_groups(ui, jump) {
                            section = active;
                        }
                    });
                });
            });
        if section != current {
            ui.ctx().data_mut(|d| d.insert_temp(section_id, section));
        }
        if close {
            self.ui_store.recording_shortcut = None;
            self.ui_store.view.settings_open = false;
            ui.ctx().data_mut(|d| d.insert_temp(prev_text_edit_id, false));
            ui.ctx().request_repaint();
        } else {
            let text_focused_now = ui.ctx().text_edit_focused();
            ui.ctx().data_mut(|d| d.insert_temp(prev_text_edit_id, text_focused_now));
        }
    }

    fn settings_groups(&mut self, ui: &mut Ui, jump: Option<Section>) -> Option<Section> {
        let mut active = Section::Appearance;
        settings_scroll(ui, |ui, viewport| {
            let visible_top = ui.min_rect().top() + viewport.top();
            ui.spacing_mut().item_spacing.y = 0.0;
            for choice in Section::ALL {
                if choice != Section::Appearance {
                    ui.add_space(31.0);
                }
                let heading =
                    ui.label(RichText::new(choice.title(ui)).font(TextRole::Heading.font_id()));
                if jump == Some(choice) {
                    heading.scroll_to_me(Some(Align::Min));
                }
                if heading.rect.top() <= visible_top + 24.0 {
                    active = choice;
                }
                ui.add_space(10.0);
                match choice {
                    Section::Appearance => self.settings_appearance_section(ui),
                    Section::Editor => self.settings_editor_section(ui),
                    Section::Timeline => self.settings_preview_section(ui),
                    Section::Recovery => self.settings_autosave_section(ui),
                    Section::Shortcuts => self.settings_shortcuts_section(ui),
                }
            }
            ui.add_space(18.0);
        });
        jump.or(Some(active))
    }
}

const SETTINGS_SCROLL_GAP: f32 = 8.0;
const SETTINGS_SCROLL_BAR_WIDTH: f32 = 6.0;

fn settings_scroll<R>(
    ui: &mut Ui,
    content: impl FnOnce(&mut Ui, Rect) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    let theme = eparts::theme(ui);
    ui.scope(|ui| {
        // The form aligns controls to its right edge, so its scrollbar must
        // have its own column at every width. Leave other panes' style alone.
        let scroll = &mut ui.style_mut().spacing.scroll;
        scroll.floating = false;
        scroll.foreground_color = false;
        scroll.bar_width = SETTINGS_SCROLL_BAR_WIDTH;
        scroll.bar_inner_margin = SETTINGS_SCROLL_GAP;
        let saved_inactive = ui.visuals().widgets.inactive.bg_fill;
        let saved_hovered = ui.visuals().widgets.hovered.bg_fill;
        ui.visuals_mut().widgets.inactive.bg_fill = theme.components.scrollbar.thumb;
        ui.visuals_mut().widgets.hovered.bg_fill = theme.components.scrollbar.thumb_hover;
        egui::ScrollArea::vertical()
            .id_salt("settings_page_rows")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .auto_shrink([false, false])
            .animated(false)
            .show_viewport(ui, |ui, viewport| {
                ui.visuals_mut().widgets.inactive.bg_fill = saved_inactive;
                ui.visuals_mut().widgets.hovered.bg_fill = saved_hovered;
                content(ui, viewport)
            })
    })
    .inner
}

pub(super) fn row(
    ui: &mut Ui,
    id: &str,
    key: &str,
    has_description: bool,
    control: impl FnOnce(&mut Ui),
) {
    let title = text(ui, key);
    let description = has_description.then(|| text(ui, &format!("{key}.description")));
    row_labels(ui, id, &title, description.as_deref(), control);
}

pub(super) fn row_labels(
    ui: &mut Ui,
    id: &str,
    title: &str,
    description: Option<&str>,
    control: impl FnOnce(&mut Ui),
) {
    let theme = eparts::theme(ui);
    let control_width = (ui.available_width() * 0.43).min(200.0);
    let mut row = eparts::widget::form::FormRow::new(
        RichText::new(title)
            .font(TextRole::BodyMedium.font_id())
            .color(theme.palette.text.primary),
    )
    .id(id)
    .trailing()
    .control_width(control_width)
    .gap(18.0)
    .min_height(44.0)
    .vertical_padding(22.0)
    .separator(true);
    if let Some(description) = description {
        row = row.description(
            RichText::new(description)
                .font(TextRole::BodyS.font_id())
                .color(theme.palette.text.secondary),
        );
    }
    row.show(ui, control);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_groups_keep_order_and_localize_only_the_display() {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        for (language, expected) in [
            (Language::English, "Preview & timeline"),
            (Language::SimplifiedChinese, "预览与时间轴"),
        ] {
            crate::app::i18n::set_language(&ctx, language);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                assert_eq!(Section::ALL[2], Section::Timeline);
                assert_eq!(Section::Timeline.title(ui), expected);
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn settings_scroll_reserves_a_trailing_gutter_without_restyling_other_panes() {
        for width in [360.0, 760.0] {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 250.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let outer_right = ui.available_rect_before_wrap().right();
                let original = ui.spacing().scroll;
                let result = settings_scroll(ui, |ui, _| {
                    assert!(!ui.spacing().scroll.floating);
                    let mut control = Rect::NOTHING;
                    row_labels(ui, "switch", "Reduce motion", None, |ui| {
                        control = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::hover()).0;
                    });
                    ui.add_space(500.0);
                    control
                });
                let reserved = outer_right - result.inner.right();
                assert!(
                    reserved >= SETTINGS_SCROLL_BAR_WIDTH + SETTINGS_SCROLL_GAP - 0.5,
                    "{reserved}"
                );
                assert_eq!(ui.spacing().scroll, original);
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn settings_escape_dismissal_handles_focus_recording_and_overlays() {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        eparts::HostSetup::new(
            eparts::Theme::dark(),
            true,
            eparts::Density::Default,
            eparts::MotionPreference::Full,
        )
        .apply(&ctx);

        let escape_event = || egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let input_with = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960.0, 640.0))),
            events,
            ..Default::default()
        };

        // 1. Opening Settings while a TextEdit held focus still lets the first Escape close it.
        let mut shell = GuiShell::load(std::path::PathBuf::from("settings-esc.amx"), false);
        let mut buf = String::from("actor: Rect");
        let mut text_id = egui::Id::NULL;
        for step in 0..2 {
            let mut out = ctx.run_ui(input_with(Vec::new()), |ui| {
                let resp = ui.text_edit_singleline(&mut buf);
                if step == 0 {
                    resp.request_focus();
                }
                text_id = resp.id;
            });
            out.textures_delta.clear();
        }
        assert!(ctx.memory(|m| m.has_focus(text_id)));
        assert!(ctx.text_edit_focused(), "precondition: TextEdit holds active focus");

        shell.open_settings_page();
        assert!(shell.ui_store.view.settings_open);
        let mut out = ctx.run_ui(input_with(vec![escape_event()]), |ui| {
            shell.settings_page_ui(ui);
        });
        out.textures_delta.clear();
        assert!(
            !shell.ui_store.view.settings_open,
            "first Escape after opening Settings should close it despite prior text focus"
        );

        // 2. When recording a shortcut, Escape cancels recording without closing Settings.
        shell.open_settings_page();
        shell.ui_store.recording_shortcut = Some("Play / Pause".to_owned());
        let mut out = ctx.run_ui(input_with(vec![escape_event()]), |ui| {
            shell.settings_page_ui(ui);
        });
        out.textures_delta.clear();
        assert!(shell.ui_store.view.settings_open);
        assert!(shell.ui_store.recording_shortcut.is_none());

        // 3. When a modal prompt inside Settings is open, Escape must not close Settings.
        shell.ui_store.unsaved_changes.is_open = true;
        let mut out = ctx.run_ui(input_with(vec![escape_event()]), |ui| {
            shell.settings_page_ui(ui);
        });
        out.textures_delta.clear();
        assert!(shell.ui_store.view.settings_open);
        shell.ui_store.unsaved_changes.is_open = false;

        // 4. When a focused text input owns focus inside Settings, the first Escape
        //    only blurs the input and leaves Settings open; the next closes it.
        let mut inner_buf = String::new();
        for step in 0..2 {
            let mut out = ctx.run_ui(input_with(Vec::new()), |ui| {
                let resp = ui.text_edit_singleline(&mut inner_buf);
                if step == 0 {
                    resp.request_focus();
                }
                shell.settings_page_ui(ui);
            });
            out.textures_delta.clear();
        }
        assert!(ctx.text_edit_focused());
        let mut out = ctx.run_ui(input_with(vec![escape_event()]), |ui| {
            shell.settings_page_ui(ui);
        });
        out.textures_delta.clear();
        assert!(
            shell.ui_store.view.settings_open,
            "first Escape should blur focused text edit rather than closing Settings"
        );

        // 5. Closing via Escape once focus is cleared works cleanly.
        let mut out = ctx.run_ui(input_with(vec![escape_event()]), |ui| {
            shell.settings_page_ui(ui);
        });
        out.textures_delta.clear();
        assert!(!shell.ui_store.view.settings_open);
    }
}
