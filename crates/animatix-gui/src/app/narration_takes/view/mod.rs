mod settings;

use egui::{CollapsingHeader, ComboBox, Context, RichText, ScrollArea, Ui};

use crate::app::i18n::{current_language, render, text, text_for};

use super::NarrationTakes;
use super::history::TakeSummary;
use super::worker::{ImportTiming, Operation};

pub(super) use self::settings::Inputs;

pub(super) enum Action {
    Record,
    StopRecording,
    Select(String),
    Listen(String),
    StopListening,
    Start(Box<Operation>, Option<String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Advanced {
    Import,
    Synthesize,
    Settings,
}

impl NarrationTakes {
    pub(super) fn show(&mut self, ctx: &Context) -> Option<Action> {
        if !self.open {
            return None;
        }
        let mut open = self.open;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            open = false;
        }
        let mut action = None;
        let theme = eparts::tokens::theme::theme_from_ctx(ctx);
        let content_rect = ctx.content_rect();
        let default_pos = egui::pos2(
            (content_rect.right() - 472.0).max(content_rect.left() + 24.0),
            content_rect.top() + 72.0,
        );
        let frame = egui::Frame::window(&ctx.global_style())
            .fill(theme.palette.surface.panel)
            .stroke(egui::Stroke::new(1.0, theme.palette.border.default))
            .shadow(theme.elevation_overlay())
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::same(16));
        egui::Window::new(text_for(current_language(ctx), "gui-narration-voiceover-title"))
            .id(egui::Id::unique("narration_takes"))
            .open(&mut open)
            .frame(frame)
            .auto_sized()
            .default_width(430.0)
            .default_pos(default_pos)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.set_width(430.0);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                self.controls(ui, &mut action);
                self.history_ui(ui, &mut action);
                let detail =
                    self.history_error.as_deref().map(std::borrow::Cow::Borrowed).or_else(|| {
                        self.feedback
                            .as_ref()
                            .map(|message| message.display(current_language(ui.ctx())))
                    });
                if let Some(detail) = detail {
                    ui.add_space(4.0);
                    let summary = text(ui, "gui-narration-needs-attention");
                    ui.colored_label(ui.visuals().error_fg_color, &summary);
                    if !detail.trim().is_empty() && detail.as_ref() != summary {
                        ui.label(
                            RichText::new(detail.as_ref())
                                .small()
                                .color(ui.visuals().error_fg_color),
                        );
                    }
                }
            });
        if !open {
            self.close();
        }
        action
    }

    fn controls(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let Some(target) = self.target.as_ref() else {
            if self.feedback.is_none() && self.history_error.is_none() {
                ui.weak(text(ui, "gui-narration-write-paragraph"));
            }
            return;
        };
        ComboBox::from_id_salt("voiceover_paragraph")
            .width(414.0)
            .selected_text(
                target
                    .paragraphs
                    .iter()
                    .find(|paragraph| self.selected.as_deref() == Some(paragraph.id().as_str()))
                    .map_or_else(
                        || text(ui, "gui-narration-choose-paragraph"),
                        |paragraph| paragraph.text.clone(),
                    ),
            )
            .show_ui(ui, |ui| {
                for paragraph in &target.paragraphs {
                    let id = paragraph.id();
                    if ui
                        .selectable_label(self.selected.as_ref() == Some(&id), &paragraph.text)
                        .clicked()
                    {
                        *action = Some(Action::Select(id));
                    }
                }
            });
        let recording = self.capture.is_some();
        let busy = recording || self.job.is_some();
        let enabled = self.selected.is_some() && self.history_error.is_none();
        ui.horizontal(|ui| {
            if let Some((capture, _, _)) = &self.capture {
                let label = capture.elapsed().map_or_else(
                    || text(ui, "gui-narration-stop-recording"),
                    |elapsed| {
                        render(
                            ui,
                            "gui-narration-stop-timed",
                            &[("duration", format!("{:.1}", elapsed.as_secs_f32()))],
                        )
                    },
                );
                if ui.add_enabled(!capture.stopping, eparts::Button::primary(label)).clicked() {
                    *action = Some(Action::StopRecording);
                }
            } else if let Some((job, _)) = &self.job {
                ui.spinner();
                ui.label(text(ui, job.status));
            } else if ui
                .add_enabled(
                    enabled,
                    eparts::Button::primary(crate::app::i18n::text(ui, "gui-narration-record")),
                )
                .clicked()
            {
                *action = Some(Action::Record);
            }
            ui.menu_button(crate::app::i18n::text(ui, "gui-narration-more"), |ui| {
                for (item, label) in [
                    (Advanced::Import, "gui-narration-audio-import-menu"),
                    (Advanced::Synthesize, "gui-narration-generate-menu"),
                    (Advanced::Settings, "gui-narration-align-menu"),
                ] {
                    if ui.add_enabled(!busy, egui::Button::new(text(ui, label))).clicked() {
                        self.inputs.advanced = Some(item);
                        self.inputs.settings_saved = false;
                        ui.close();
                    }
                }
            });
        });
        if !busy && let Some(advanced) = self.inputs.advanced {
            ui.horizontal(|ui| {
                ui.strong(match advanced {
                    Advanced::Import => text(ui, "gui-narration-audio-import"),
                    Advanced::Synthesize => text(ui, "gui-narration-generate"),
                    Advanced::Settings => text(ui, "gui-narration-align-settings"),
                });
                if ui.small_button(text(ui, "gui-narration-close-controls")).clicked() {
                    self.inputs.advanced = None;
                }
            });
            let operation = match advanced {
                Advanced::Import => self.inputs.import_ui(ui, &target.folder),
                Advanced::Synthesize => self.inputs.synthesis_ui(ui),
                Advanced::Settings => {
                    if let Err(error) = self.inputs.settings_ui(ui) {
                        self.feedback = Some(error);
                    }
                    None
                },
            };
            match operation {
                Some(Ok(operation)) => {
                    self.inputs.advanced = None;
                    *action = Some(Action::Start(Box::new(operation), None));
                },
                Some(Err(error)) => self.feedback = Some(error),
                None => {},
            }
        }
    }

    fn history_ui(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let binding = self
            .selected
            .as_deref()
            .and_then(|selector| session.binding(self.scene.as_deref(), selector));
        let takes: Vec<_> = self
            .takes
            .iter()
            .filter(|take| binding.is_some_and(|binding| take.paragraph == binding.id))
            .collect();
        let unmatched: Vec<_> = self
            .takes
            .iter()
            .filter(|take| !session.bindings.iter().any(|binding| binding.id == take.paragraph))
            .collect();
        if takes.is_empty() && unmatched.is_empty() {
            return;
        }
        let recording = self.capture.is_some();
        let busy = recording || self.job.is_some();
        let recoverable = |take: &TakeSummary| {
            binding.is_some_and(|binding| binding.text == take.text && binding.scene == take.scene)
                && !take.aligned
                && take.status != "interrupted"
        };
        let pending = takes.iter().copied().find(|take| recoverable(take));
        let timing = self.inputs.import_timing();
        if let Some(take) = pending {
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::app::i18n::text(ui, "gui-narration-awaiting-alignment"));
                if !busy {
                    if matches!(timing, ImportTiming::Missing) {
                        if ui.small_button(text(ui, "gui-narration-align-setup")).clicked() {
                            self.inputs.advanced = Some(Advanced::Settings);
                        }
                    } else if ui.small_button(text(ui, "gui-narration-align-retry")).clicked() {
                        *action = Some(Action::Start(
                            Box::new(Operation::Import {
                                audio: None,
                                timing: self.inputs.import_timing(),
                            }),
                            Some(take.id.clone()),
                        ));
                    }
                }
            });
        }
        CollapsingHeader::new(render(
            ui,
            "gui-narration-history",
            &[("count", (takes.len() + unmatched.len()).to_string())],
        ))
        .id_salt("voiceover_history")
        .show(ui, |ui| {
            ScrollArea::vertical().max_height(270.0).show(ui, |ui| {
                if self.audition.is_some()
                    && ui.small_button(text(ui, "gui-narration-stop-playback")).clicked()
                {
                    *action = Some(Action::StopListening);
                }
                for (index, take) in takes.iter().enumerate() {
                    let matches = binding.is_some_and(|binding| binding.text == take.text);
                    let current = self.active.contains(&take.id);
                    take_row(ui, take, takes.len() - index, current, recording, action);
                    if !busy && matches && !current {
                        if take.aligned
                            && ui.small_button(text(ui, "gui-narration-use-take")).clicked()
                        {
                            *action = Some(Action::Start(
                                Box::new(Operation::Use),
                                Some(take.id.clone()),
                            ));
                        }
                        if recoverable(take)
                            && pending.is_some_and(|pending| pending.id != take.id)
                            && !matches!(timing, ImportTiming::Missing)
                            && ui.small_button(text(ui, "gui-narration-align-retry")).clicked()
                        {
                            *action = Some(Action::Start(
                                Box::new(Operation::Import {
                                    audio: None,
                                    timing: self.inputs.import_timing(),
                                }),
                                Some(take.id.clone()),
                            ));
                        }
                    }
                }
                if !unmatched.is_empty() {
                    CollapsingHeader::new(text(ui, "gui-narration-unmatched"))
                        .id_salt("voiceover_unmatched")
                        .show(ui, |ui| {
                            for (index, take) in unmatched.iter().enumerate() {
                                if let Some(scene) = &take.scene {
                                    ui.weak(scene);
                                }
                                take_row(
                                    ui,
                                    take,
                                    unmatched.len() - index,
                                    self.active.contains(&take.id),
                                    recording,
                                    action,
                                );
                            }
                        });
                }
            });
        });
    }
}

fn take_row(
    ui: &mut Ui,
    take: &TakeSummary,
    number: usize,
    current: bool,
    recording: bool,
    action: &mut Option<Action>,
) {
    ui.push_id(&take.id, |ui| {
        ui.horizontal_wrapped(|ui| {
            let label = match take.kind.as_str() {
                "imported" => text(ui, "gui-narration-take-imported"),
                "synthesized" => text(ui, "gui-narration-take-generated"),
                _ => text(ui, "gui-narration-take"),
            };
            ui.label(render(
                ui,
                "gui-narration-take-duration",
                &[
                    ("kind", label),
                    ("number", number.to_string()),
                    ("duration", format!("{:.1}", take.seconds)),
                ],
            ));
            if current {
                ui.strong(text(ui, "gui-narration-in-use"));
            }
            if take.status == "interrupted" {
                ui.label(crate::app::i18n::text(ui, "gui-narration-interrupted"));
            }
            if ui
                .add_enabled(
                    !recording,
                    egui::Button::new(text(ui, "gui-narration-play-take")).small(),
                )
                .clicked()
            {
                *action = Some(Action::Listen(take.id.clone()));
            }
        });
        ui.label(RichText::new(&take.text).weak());
        if let Some(issue) = &take.issue {
            let message = if take.status == "interrupted" {
                text(ui, "gui-narration-capture-saved")
            } else if take.aligned {
                text(ui, "gui-narration-take-scene-stale")
            } else {
                text(ui, "gui-narration-take-align-pending")
            };
            ui.label(RichText::new(message).weak()).on_hover_text(issue);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voiceover_window_renders_concrete_error_detail_visibly() {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        let mut takes = NarrationTakes {
            open: true,
            history_error: Some("No audio input device found".to_owned()),
            ..Default::default()
        };

        fn shape_contains_text(shape: &egui::Shape, needle: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => t.galley.text().contains(needle),
                egui::Shape::Vec(v) => v.iter().any(|s| shape_contains_text(s, needle)),
                _ => false,
            }
        }

        let mut out = egui::FullOutput::default();
        for _ in 0..2 {
            out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 700.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let _ = takes.show(ui.ctx());
                },
            );
            out.textures_delta.clear();
        }

        let has_detail = out
            .shapes
            .iter()
            .any(|clipped| shape_contains_text(&clipped.shape, "No audio input device found"));
        assert!(has_detail, "concrete error detail should be visibly painted without hovering");
    }
}
