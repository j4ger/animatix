//! Transcript review. Identical Audio/Captions transcripts share a row.
use super::super::narration::SpeechDetail;
use super::*;
use crate::app::i18n::{render, text as interface_text};
#[derive(Debug, PartialEq)]
struct Cue {
    text: String,
    start: f64,
    end: f64,
}
struct TranscriptRow {
    label: String,
    cues: Vec<Cue>,
    markers: Vec<(String, f64)>,
}

fn rows(timeline: Option<&Timeline>, detail: SpeechDetail) -> Vec<TranscriptRow> {
    let mut result: Vec<TranscriptRow> = Vec::new();
    if let Some(timeline) = timeline {
        for (id, transcript) in timeline.transcripts_iter() {
            let label = timeline.get_entity_label(id).unwrap_or("Transcript");
            let clip = timeline.audio_segment_for_actor(id);
            let start_s = clip.map_or(0.0, |clip| clip.start_time_s);
            let end_s = clip
                .and_then(|clip| clip.duration_s)
                .map_or(f64::INFINITY, |duration| animatix::time::add_seconds(start_s, duration));
            let cues = transcript
                .segments
                .iter()
                .flat_map(|segment| {
                    if segment.words.is_empty() || matches!(detail, SpeechDetail::Paragraphs) {
                        vec![Cue {
                            text: segment.text.clone(),
                            start: segment.start_s,
                            end: segment.end_s,
                        }]
                    } else {
                        segment
                            .words
                            .iter()
                            .map(|w| Cue {
                                text: w.word.clone(),
                                start: w.start_s,
                                end: w.end_s,
                            })
                            .collect()
                    }
                })
                .filter_map(|mut cue| {
                    cue.start += start_s;
                    cue.end = animatix::time::add_seconds(start_s, cue.end).min(end_s);
                    let visible = match detail {
                        SpeechDetail::Selected(interval) => {
                            interval.is_some_and(|(start, end)| cue.end > start && cue.start < end)
                        },
                        _ => true,
                    };
                    (visible && cue.end > cue.start).then_some(cue)
                })
                .collect::<Vec<_>>();
            let mut markers: Vec<_> = transcript
                .markers
                .iter()
                .map(|(name, time)| (name.clone(), animatix::time::add_seconds(start_s, *time)))
                .collect();
            markers.sort_by(|a, b| a.0.cmp(&b.0));
            if let Some(existing) = result
                .iter_mut()
                .find(|existing| existing.cues == cues && existing.markers == markers)
            {
                existing.label.push_str(" / ");
                existing.label.push_str(label);
            } else {
                result.push(TranscriptRow {
                    label: label.to_owned(),
                    cues,
                    markers,
                });
            }
        }
    }
    result.sort_by(|a, b| a.label.cmp(&b.label));
    result
}

pub(crate) fn speech_row_count(timeline: Option<&Timeline>, detail: SpeechDetail) -> usize {
    rows(timeline, detail).len()
}

pub(crate) fn render_speech_track(
    ui: &mut egui::Ui,
    timeline: Option<&Timeline>,
    detail: SpeechDetail,
    top: f32,
    bottom: f32,
    scroll_rect: Rect,
    coords: &TimelineCoords,
    preview: &mut PreviewPaneState,
    commands: &mut ActionQueue,
    scene_offset_s: f64,
    panel_id: egui::Id,
    theme: eparts::Theme,
    _sp: &Spatial,
) {
    let rows = rows(timeline, detail);
    let row_height = (bottom - top) / rows.len().max(1) as f32;
    for (index, row) in rows.iter().enumerate() {
        let label = &row.label;
        let y = top + index as f32 * row_height;
        let bar = Rect::from_min_max(
            Pos2::new(coords.bar_origin_x, y),
            Pos2::new(scroll_rect.right(), y + row_height),
        );
        let painter = ui.painter();
        painter.rect_filled(bar, 0.0, theme.palette.surface.widget);
        painter.text(
            Pos2::new(scroll_rect.left() + 8.0, y + row_height * 0.5),
            Align2::LEFT_CENTER,
            interface_text(ui, "gui-timeline-transcript"),
            TextRole::BodyS.font_id(),
            theme.palette.text.secondary,
        );
        let header = Rect::from_min_max(
            Pos2::new(scroll_rect.left(), y),
            Pos2::new(coords.bar_origin_x, y + row_height),
        );
        ui.interact(header, panel_id.with(("transcript_label", index)), Sense::hover())
            .on_hover_text(render(
                ui,
                "gui-timeline-transcript-help",
                &[
                    ("name", label.to_string()),
                    ("offset", format!("{scene_offset_s:.3}")),
                ],
            ));
        let draw_ctx = CueDrawCtx {
            offset: scene_offset_s,
            bar,
            coords,
            theme,
        };
        for (cue_index, item) in row.cues.iter().enumerate() {
            let span = CueSpan {
                text: &item.text,
                start: item.start,
                end: item.end,
                id: panel_id.with(("cue", index, cue_index)),
            };
            cue(ui, &span, &draw_ctx, preview, commands);
        }
        for (name, time) in &row.markers {
            let time = animatix::time::add_seconds(scene_offset_s, *time);
            if time < coords.scroll_s || time > coords.scroll_s + coords.visible_s {
                continue;
            }
            let x = coords.time_to_x(time);
            ui.painter().line_segment(
                [Pos2::new(x, y), Pos2::new(x, y + row_height)],
                Stroke::new(1.0, theme.palette.status.warning),
            );
            let response = ui.interact(
                Rect::from_min_max(Pos2::new(x - 4.0, y), Pos2::new(x + 4.0, y + 8.0)),
                panel_id.with(("speech_marker", index, name)),
                Sense::click(),
            );
            if response.clicked() {
                commands.push_back(Command::ScrubTo(time).into());
            }
            response.on_hover_text(render(
                ui,
                "gui-timeline-speech-marker",
                &[("name", name.to_string()), ("time", format!("{time:.3}"))],
            ));
        }
    }
}

struct CueDrawCtx<'a> {
    offset: f64,
    bar: Rect,
    coords: &'a TimelineCoords,
    theme: eparts::Theme,
}

struct CueSpan<'a> {
    text: &'a str,
    start: f64,
    end: f64,
    id: egui::Id,
}

fn cue(
    ui: &mut egui::Ui,
    span: &CueSpan<'_>,
    ctx: &CueDrawCtx<'_>,
    preview: &mut PreviewPaneState,
    commands: &mut ActionQueue,
) {
    let start = animatix::time::add_seconds(ctx.offset, span.start);
    let end = span.end + ctx.offset;
    if end <= ctx.coords.scroll_s
        || start >= ctx.coords.scroll_s + ctx.coords.visible_s
        || end <= start
    {
        return;
    }
    let rect = Rect::from_min_max(
        Pos2::new(ctx.coords.time_to_x(start).max(ctx.bar.left()), ctx.bar.top() + 4.0),
        Pos2::new(ctx.coords.time_to_x(end).min(ctx.bar.right()), ctx.bar.bottom() - 4.0),
    );
    let painter = ui.painter().with_clip_rect(ctx.bar.intersect(ui.clip_rect()));
    let current = preview.playback.current_time_s();
    painter.rect_filled(
        rect,
        3.0,
        if current >= start && current < end {
            ctx.theme.palette.accent.primary
        } else {
            ctx.theme.palette.surface.panel
        },
    );
    let galley = painter.layout_no_wrap(
        span.text.to_owned(),
        FontId::proportional(10.0),
        ctx.theme.palette.text.primary,
    );
    if galley.size().x + 6.0 <= rect.width() {
        painter.galley(rect.center() - galley.size() * 0.5, galley, ctx.theme.palette.text.primary);
    }
    let response = ui.interact(rect, span.id, Sense::click());
    if response.clicked() {
        commands.push_back(Command::ScrubTo(start).into());
    }
    if response.double_clicked() {
        set_loop(preview, start, end);
        commands.push_back(Command::ScrubTo(start).into());
    }
    response.context_menu(|ui| {
        if ui.button(crate::app::i18n::text(ui, "gui-timeline-loop-cue")).clicked() {
            set_loop(preview, start, end);
            commands.push_back(Command::ScrubTo(start).into());
            ui.close();
        }
    });
    response.on_hover_text(render(
        ui,
        "gui-timeline-speech-cue",
        &[
            ("transcript", span.text.to_owned()),
            ("start", format!("{start:.3}")),
            ("end", format!("{end:.3}")),
        ],
    ));
}

fn set_loop(preview: &mut PreviewPaneState, start: f64, end: f64) {
    let duration = preview.playback.duration_s;
    let start = start.clamp(0.0, duration);
    let end = end.clamp(0.0, duration);
    if end > start {
        preview.playback.loop_start_s = Some(start);
        preview.playback.loop_end_s = Some(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cue_loop_is_bounded_by_global_duration() {
        let mut preview = PreviewPaneState::new(
            8.0,
            animatix::timeline::SceneDimensions {
                width: 1920,
                height: 1080,
            },
        );
        preview.playback.duration_s = 8.0;
        set_loop(&mut preview, 6.0, 12.0);
        assert_eq!(preview.playback.loop_start_s, Some(6.0));
        assert_eq!(preview.playback.loop_end_s, Some(8.0));
        // A cue outside the composition must not replace the valid loop.
        set_loop(&mut preview, 9.0, 12.0);
        assert_eq!(preview.playback.loop_start_s, Some(6.0));
        assert_eq!(preview.playback.loop_end_s, Some(8.0));
    }
}
