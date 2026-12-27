//! Read-only Storyboard & pacing/audit review panel (`WorkspaceTab::Storyboard`).

use animatix::composition::{BuildTarget, Composition};
use animatix::storyboard::{SemanticBeat, extract_semantic_beats};
use animatix::timeline::Timeline;
use animatix_syntax::diagnostics::Diagnostic;
use egui::{Color32, RichText};

use crate::app::PreviewPaneState;
use crate::app::commands::{ActionQueue, Command};
use crate::app::i18n::{current_language, render, text, with_arg};

const STORYBOARD_BEATS_CACHE_ID: &str = "storyboard_panel_beats_cache";

#[derive(Clone)]
struct CachedBeats {
    generation: u64,
    beats: Vec<SemanticBeat>,
}

pub(crate) struct StoryboardContext<'a> {
    pub generation: u64,
    pub preview: &'a PreviewPaneState,
    pub timeline: Option<&'a Timeline>,
    pub composition: Option<&'a Composition>,
    pub active_scene: Option<&'a str>,
    pub diagnostics: &'a [Diagnostic],
    pub commands: &'a mut ActionQueue,
}

/// Render the read-only Storyboard beat table with dwell/CPS pacing badges and click-to-seek.
pub(crate) fn storyboard_panel_ui(ctx: &mut StoryboardContext<'_>, ui: &mut egui::Ui) {
    crate::app::panels::panel_frame().show(ui, |ui| {
        let beats = cached_or_extract_beats(ui, ctx.generation, ctx.timeline, ctx.composition);
        if beats.is_empty() {
            ui.label(RichText::new(text(ui, "gui-storyboard-empty")).weak());
            return;
        }

        let pacing_warnings = beats
            .iter()
            .filter(|b| b.short_dwell || b.high_cps)
            .count();
        let diag_count = ctx.diagnostics.len();

        ui.horizontal_wrapped(|ui| {
            ui.strong(render(
                ui,
                "gui-storyboard-summary",
                &[
                    ("beats", beats.len().to_string()),
                    ("warnings", pacing_warnings.to_string()),
                    ("diagnostics", diag_count.to_string()),
                ],
            ));
        });
        ui.separator();

        let playhead_s = ctx.preview.playback.current_time_s();
        let is_multi_scene = ctx.composition.is_some();
        let lang = current_language(ui.ctx());
        let warn_color = Color32::from_rgb(234, 179, 8);
        let active_bg = ui.visuals().selection.bg_fill.gamma_multiply(0.35);

        egui::ScrollArea::vertical()
            .id_salt("storyboard_beats_scroll")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                for beat in &beats {
                    let beat_end = beat.global_time_s + beat.dwell_s.max(0.02);
                    let is_active = playhead_s >= beat.global_time_s - 1e-3 && playhead_s < beat_end;
                    let frame = egui::Frame::NONE
                        .fill(if is_active {
                            active_bg
                        } else {
                            Color32::TRANSPARENT
                        })
                        .inner_margin(egui::Margin::symmetric(6, 4))
                        .corner_radius(4.0);

                    frame.show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let row_title = if is_multi_scene {
                                format!(
                                    "#{:02}  {} · @{} ({})  {:.2}s",
                                    beat.beat_id,
                                    beat.scene,
                                    beat.label,
                                    beat.kind,
                                    beat.global_time_s
                                )
                            } else {
                                format!(
                                    "#{:02}  @{} ({})  {:.2}s",
                                    beat.beat_id, beat.label, beat.kind, beat.global_time_s
                                )
                            };
                            let seek_tip = with_arg(
                                lang,
                                "gui-storyboard-seek-tooltip",
                                "time",
                                format!("{:.2}", beat.global_time_s),
                            );
                            if ui
                                .link(RichText::new(row_title).monospace())
                                .on_hover_text(seek_tip)
                                .clicked()
                            {
                                if is_multi_scene && ctx.active_scene != Some(beat.scene.as_str()) {
                                    ctx.commands
                                        .push_back(Command::SelectScene(beat.scene.clone()).into());
                                }
                                ctx.commands
                                    .push_back(Command::ScrubTo(beat.global_time_s).into());
                            }

                            ui.small(with_arg(
                                lang,
                                "gui-storyboard-dwell",
                                "dwell",
                                format!("{:.2}", beat.dwell_s),
                            ));
                            if beat.short_dwell {
                                ui.label(
                                    RichText::new(text(ui, "gui-storyboard-badge-short-dwell"))
                                        .small()
                                        .strong()
                                        .color(warn_color),
                                );
                            }
                            if beat.cps > 0.0 {
                                ui.small(with_arg(
                                    lang,
                                    "gui-storyboard-cps",
                                    "cps",
                                    format!("{:.1}", beat.cps),
                                ));
                            }
                            if beat.high_cps {
                                ui.label(
                                    RichText::new(text(ui, "gui-storyboard-badge-high-cps"))
                                        .small()
                                        .strong()
                                        .color(warn_color),
                                );
                            }
                            if let Some(caption) = &beat.caption_or_speech {
                                ui.small(caption);
                            }
                        });
                    });
                }
            });
    });
}

fn cached_or_extract_beats(
    ui: &mut egui::Ui,
    generation: u64,
    timeline: Option<&Timeline>,
    composition: Option<&Composition>,
) -> Vec<SemanticBeat> {
    let cache_id = egui::Id::unique(STORYBOARD_BEATS_CACHE_ID);
    if let Some(cached) = ui.data(|d| d.get_temp::<CachedBeats>(cache_id))
        && cached.generation == generation
    {
        return cached.beats;
    }
    let beats = if let Some(comp) = composition {
        extract_semantic_beats(&BuildTarget::MultiScene(comp.clone()), None)
    } else if let Some(tl) = timeline {
        extract_semantic_beats(&BuildTarget::SingleScene(tl.clone()), None)
    } else {
        Vec::new()
    };
    ui.data_mut(|d| {
        d.insert_temp(
            cache_id,
            CachedBeats {
                generation,
                beats: beats.clone(),
            },
        );
    });
    beats
}
