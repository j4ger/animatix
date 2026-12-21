//! Editor panel: source code editor with diagnostics and scrub-to commands.

use animatix_syntax::diagnostics::Diagnostic;
use egui::Vec2;

use crate::app::commands::{ActionQueue, Command};
use crate::app::design_tokens::spatial::{STROKE_WIDTH, spatial};
use crate::app::design_tokens::typography::TextRole;
use crate::app::document::version::SourceEpoch;
use crate::app::panels::panel_frame;
use crate::editor::EditorBuffer;
use crate::editor::narration::SourceView;

pub(crate) struct EditorContext<'a> {
    pub voiceover_history: &'a crate::app::document::narration::VoiceoverHistory,
    pub editor: &'a mut EditorBuffer,
    pub diagnostics: &'a [Diagnostic],
    pub document: &'a crate::app::document::DocumentSession,
    pub playhead_time: f64,
    pub fps: f32,
    pub source_epoch: SourceEpoch,
    pub commands: &'a mut ActionQueue,
    pub word_wrap: &'a mut Option<bool>,
}

fn source_projection_menu(ctx: &mut EditorContext<'_>, ui: &mut egui::Ui, width: f32) {
    let editor = &mut ctx.editor;
    let current = editor.source_view();
    let name = SourceView::ALL
        .iter()
        .find(|(view, _)| *view == current)
        .map(|(_, id)| crate::app::i18n::text(ui, id))
        .unwrap_or_else(|| crate::app::i18n::text(ui, "gui-source-view-full"));
    let label = crate::app::i18n::render(ui, "gui-editor-source-view", &[("view", name)]);
    let help = crate::app::i18n::text(ui, "gui-editor-source-view-help");
    let popup_id = ui.scope_id().with("source_projection_menu");
    let popup_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let mut button = eparts::Button::ghost(&label)
        .with_icon(egui_phosphor::regular::CARET_DOWN)
        .with_size(eparts::Size::Sm)
        .with_icon_fallback(width);
    if !popup_open {
        button = button.with_tooltip(format!("{label}\n{help}"));
    }
    let menu = ui.add(button);
    egui::Popup::menu(&menu).id(popup_id).show(|ui| {
        if editor.source_view() != SourceView::Script
            && let Some((range, insert)) = editor.particle_seed_edit()
            && ui.button(crate::app::i18n::text(ui, "gui-reroll-particle-seed")).clicked()
            && let Some(patch) = editor.reroll_particle_seed(ctx.source_epoch, range, insert)
        {
            ctx.commands.push_back(Command::ApplySourcePatch(patch).into());
            ui.close();
        }
        for (view, id) in SourceView::ALL {
            if ui.selectable_label(current == view, crate::app::i18n::text(ui, id)).clicked() {
                editor.set_source_view(view);
                ui.close();
            }
        }
    });
}

pub(crate) fn editor_ui(ctx: &mut EditorContext<'_>, ui: &mut egui::Ui) {
    let theme = eparts::theme(ui);
    let sp = spatial(ui);
    ctx.editor.word_wrap = *ctx.word_wrap;

    panel_frame().show(ui, |ui| {
        let editor_avail_w = ui.available_width();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(sp.base.space_4, 0.0);

            // Title
            ui.label(
                egui::RichText::new(egui_phosphor::regular::CODE)
                    .size(TextRole::Body.size())
                    .color(theme.palette.accent.primary),
            );
            ui.label(
                egui::RichText::new(crate::app::i18n::text(
                    ui,
                    if ctx.editor.source_view() == SourceView::Script {
                        "gui-narration-title"
                    } else {
                        "gui-editor-title"
                    },
                ))
                .size(TextRole::Body.size())
                .strong()
                .color(theme.palette.text.primary),
            );

            // Reserve square targets before allowing labels to take the remaining width.
            let action_width = eparts::Size::Sm.row_height_for(eparts::density(ui));
            let right_actions_reserved =
                2.0 * action_width + sp.base.space_2 + ui.spacing().item_spacing.x;
            let menu_width = ui.available_width() - right_actions_reserved;
            source_projection_menu(ctx, ui, menu_width);

            // Right-aligned actions: Format source and soft-wrap toggle.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(sp.base.space_2, 0.0);

                if ui
                    .add_enabled(
                        ctx.editor.source_view() == SourceView::Full,
                        eparts::Button::icon(egui_phosphor::regular::MAGIC_WAND)
                            .with_size(eparts::Size::Sm)
                            .with_tooltip(crate::app::i18n::text(ui, "gui-editor-format-source")),
                    )
                    .clicked()
                {
                    if let Some(patch) = ctx.editor.format_source_patch(ctx.source_epoch) {
                        ctx.commands.push_back(Command::ApplySourcePatch(patch).into());
                    }
                }

                let wrap_active = ctx.editor.effective_word_wrap(editor_avail_w);
                let wrap_tip = if wrap_active {
                    crate::app::i18n::text(ui, "gui-editor-word-wrap-off")
                } else {
                    crate::app::i18n::text(ui, "gui-editor-word-wrap-on")
                };
                if ui
                    .add_enabled(
                        ctx.editor.source_view() == SourceView::Full,
                        eparts::Button::icon(egui_phosphor::regular::ARROW_BEND_DOWN_LEFT)
                            .with_size(eparts::Size::Sm)
                            .with_tooltip(wrap_tip)
                            .active(wrap_active),
                    )
                    .clicked()
                {
                    let next = !wrap_active;
                    *ctx.word_wrap = Some(next);
                    ctx.editor.word_wrap = Some(next);
                }
            });
        });

        // Horizontal divider under toolbar
        ui.add_space(sp.base.space_2);
        let avail_w = ui.available_width();
        let (sep_rect, _) =
            ui.allocate_exact_size(Vec2::new(avail_w, STROKE_WIDTH), egui::Sense::hover());
        ui.painter().line_segment(
            [sep_rect.left_top(), sep_rect.right_top()],
            egui::Stroke::new(STROKE_WIDTH, theme.palette.border.subtle),
        );
        ui.add_space(sp.base.space_2);

        if ctx.editor.source_view() == SourceView::Full
            && let Some((scene, marker)) = ctx.editor.cursor_narration_marker()
            && ui
                .add(
                    eparts::Button::ghost(crate::app::i18n::text(ui, "gui-editor-show-phrase"))
                        .with_size(eparts::Size::Sm),
                )
                .clicked()
        {
            ctx.commands.push_back(
                Command::RevealNarration {
                    epoch: ctx.source_epoch,
                    scene,
                    marker,
                }
                .into(),
            );
        }

        ctx.editor.set_diagnostics(ctx.diagnostics);
        let changed = match ctx.editor.source_view() {
            SourceView::Full => {
                let mut playback = crate::editor::CellPlayback {
                    timing: Some(&ctx.document.source_timing),
                    line: ctx.document.find_keyframe_line_at(ctx.playhead_time),
                    seek: None,
                    fps: ctx.fps,
                };
                let changed = ctx.editor.show_cells(ui, &mut playback).changed();
                if let Some(time) = playback.seek {
                    ctx.commands.push_back(Command::ScrubTo(time).into());
                }
                changed
            },
            SourceView::Script => {
                ctx.editor.show_script(
                    ui,
                    ctx.source_epoch,
                    ctx.document,
                    ctx.voiceover_history,
                    ctx.commands,
                );
                false
            },
            SourceView::Code => {
                ctx.editor.show_code_projection(ui);
                false
            },
        };
        if changed || ctx.editor.text() != ctx.document.source_text {
            ctx.commands.push_back(Command::EditorChanged.into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix_i18n::Language;
    use animatix_syntax::diagnostics::{DiagnosticCode, DiagnosticPhase};
    use egui::{Rect, epaint::Shape};

    fn paint_header(width: f32, language: Language) -> Vec<(String, Rect)> {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        crate::app::i18n::set_language(&ctx, language);
        let mut store = crate::app::test_support::make_document_store("#0s\ncard: Rect\n");
        let epoch = store.source.epoch();
        let history = crate::app::document::narration::VoiceoverHistory::default();
        let diagnostics = [
            Diagnostic::error(DiagnosticCode::ParseError, DiagnosticPhase::Parse, "first"),
            Diagnostic::error(DiagnosticCode::ParseError, DiagnosticPhase::Parse, "second"),
        ];
        let mut commands = ActionQueue::default();
        let mut word_wrap = None;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 200.0))),
                ..Default::default()
            },
            |ui| {
                editor_ui(
                    &mut EditorContext {
                        voiceover_history: &history,
                        editor: &mut store.source.editor,
                        diagnostics: &diagnostics,
                        document: &store.source.document,
                        playhead_time: 0.0,
                        fps: 60.0,
                        source_epoch: epoch,
                        commands: &mut commands,
                        word_wrap: &mut word_wrap,
                    },
                    ui,
                );
            },
        );
        out.textures_delta.clear();
        fn collect(shape: &Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                Shape::Text(t) => out
                    .push((t.galley.job.text.clone(), Rect::from_min_size(t.pos, t.galley.size()))),
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
                _ => {},
            }
        }
        let mut labels = Vec::new();
        for shape in &out.shapes {
            collect(&shape.shape, &mut labels);
        }
        labels
    }

    #[test]
    fn editor_toolbar_keeps_format_and_wrap_actions_inside_narrow_panes() {
        for language in [Language::English, Language::SimplifiedChinese] {
            for width in [210.0, 260.0, 600.0] {
                let labels = paint_header(width, language);
                let find = |text| {
                    labels.iter().find(|(label, _)| label == text).expect("control is painted").1
                };
                let wrap = find(egui_phosphor::regular::ARROW_BEND_DOWN_LEFT);
                let format = find(egui_phosphor::regular::MAGIC_WAND);
                assert!(wrap.right() < format.left(), "{language:?}, width {width}");
                assert!(format.right() < width, "{language:?}, width {width}: {format:?}");
                let menu = find(egui_phosphor::regular::CARET_DOWN);
                assert!(menu.right() < wrap.left(), "{language:?}, width {width}");
                let count =
                    crate::app::i18n::with_arg(language, "gui-diagnostic-error-count", "count", 2);
                assert!(
                    labels.iter().all(|(s, _)| s != &count),
                    "diagnostic count belongs in the global status bar, not the editor header"
                );
            }
        }
    }
}
