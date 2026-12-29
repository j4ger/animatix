//! Timeline review controls mutate only playback/workbench state.
use super::{
    TimelineCoords,
    markers::{self, TimingMarker},
};
use crate::app::PreviewPaneState;
use crate::app::commands::{ActionQueue, Command};
use crate::app::design_tokens::typography::TextRole;
use crate::app::i18n::{render, text};
use animatix::composition::Composition;
use egui::{Align2, Pos2, Rect, Sense, Stroke};
use eparts::Button;

pub(crate) fn toolbar(
    ui: &mut egui::Ui,
    preview: &mut PreviewPaneState,
    markers: &[TimingMarker],
    commands: &mut ActionQueue,
    size: eparts::Size,
    source_current: bool,
    tracks_expanded: &mut bool,
) {
    ui.horizontal(|ui| {
        markers::marker_menu(ui, markers, commands, size, source_current);
        let current = preview.playback.current_time_s();
        for (icon, label, forward) in [
            (egui_phosphor::regular::CARET_LEFT, "gui-timeline-marker-previous", false),
            (egui_phosphor::regular::CARET_RIGHT, "gui-timeline-marker-next", true),
        ] {
            let target = adjacent_marker(markers, current, forward);
            if ui
                .add_enabled(
                    target.is_some(),
                    Button::icon(icon).with_size(size).with_tooltip(text(ui, label)),
                )
                .clicked()
                && let Some(marker) = target
            {
                markers::navigate(marker, commands);
            }
        }
        let has_loop =
            preview.playback.loop_start_s.is_some() || preview.playback.loop_end_s.is_some();
        if ui
            .add(
                Button::icon(egui_phosphor::regular::BRACKETS_SQUARE)
                    .with_size(size)
                    .with_tooltip(text(ui, "gui-timeline-loop-visible"))
                    .active(has_loop),
            )
            .clicked()
        {
            let duration = if preview.playback.duration_s.is_finite() {
                preview.playback.duration_s.max(0.0)
            } else {
                0.0
            };
            let start = if preview.timeline_scroll_offset.is_finite() {
                preview.timeline_scroll_offset.clamp(0.0, duration)
            } else {
                0.0
            };
            let end = (start + duration / preview.timeline_zoom.max(0.25) as f64).min(duration);
            if end > start {
                preview.playback.loop_start_s = Some(start);
                preview.playback.loop_end_s = Some(end);
            }
        }
        if ui
            .add_enabled(
                has_loop,
                Button::icon(egui_phosphor::regular::X)
                    .with_size(size)
                    .with_tooltip(text(ui, "gui-timeline-loop-clear")),
            )
            .clicked()
        {
            preview.playback.loop_start_s = None;
            preview.playback.loop_end_s = None;
        }
        let tracks_tip = if *tracks_expanded {
            text(ui, "gui-timeline-hide-tracks")
        } else {
            text(ui, "gui-timeline-show-tracks")
        };
        if ui
            .add(
                Button::ghost(text(ui, "gui-timeline-tracks"))
                    .with_icon(egui_phosphor::regular::SLIDERS_HORIZONTAL)
                    .with_size(size)
                    .with_tooltip(tracks_tip)
                    .active(*tracks_expanded),
            )
            .clicked()
        {
            *tracks_expanded = !*tracks_expanded;
        }
    });
}

fn adjacent_marker(markers: &[TimingMarker], time: f64, forward: bool) -> Option<&TimingMarker> {
    markers
        .iter()
        .filter(|m| !m.named_cue)
        .filter(|m| {
            m.time_s.is_some_and(|t| {
                if forward {
                    t > time + 0.0001
                } else {
                    t < time - 0.0001
                }
            })
        })
        .min_by(|a, b| {
            let order = a.time_s.unwrap_or(0.0).total_cmp(&b.time_s.unwrap_or(0.0));
            if forward { order } else { order.reverse() }
        })
}

pub(crate) fn scene_track(
    ui: &mut egui::Ui,
    composition: &Composition,
    rect: Rect,
    top: f32,
    bottom: f32,
    coords: &TimelineCoords,
    commands: &mut ActionQueue,
) {
    let theme = eparts::theme(ui);
    let painter = ui.painter().clone();
    painter.text(
        Pos2::new(rect.left() + 8.0, (top + bottom) * 0.5),
        Align2::LEFT_CENTER,
        "Scenes",
        TextRole::BodyS.font_id(),
        theme.palette.text.secondary,
    );
    let bar =
        Rect::from_min_max(Pos2::new(coords.bar_origin_x, top), Pos2::new(rect.right(), bottom));
    let painter = painter.with_clip_rect(bar.intersect(ui.clip_rect()));
    for name in &composition.declaration_order {
        let Some(scene) = composition.scenes.get(name) else {
            continue;
        };
        let Some(start) = composition.scene_start_times.get(name).copied() else {
            continue;
        };
        let end = animatix::time::add_seconds(start, scene.duration_s);
        if end < coords.scroll_s || start > coords.scroll_s + coords.visible_s {
            continue;
        }
        let block = Rect::from_min_max(
            Pos2::new(coords.time_to_x(start), top + 2.0),
            Pos2::new(coords.time_to_x(end), bottom - 2.0),
        );
        painter.rect_filled(block, 3.0, theme.palette.surface.widget);
        painter.rect_stroke(
            block,
            3.0,
            Stroke::new(1.0, theme.palette.border.default),
            egui::StrokeKind::Inside,
        );
        let visible = block.intersect(bar);
        if visible.width() > 35.0 {
            painter.text(
                visible.center(),
                Align2::CENTER_CENTER,
                name,
                TextRole::BodyS.font_id(),
                theme.palette.text.primary,
            );
        }
        let response =
            ui.interact(visible, ui.scope_id().with(("review_scene", name)), Sense::click());
        if response.clicked() {
            commands.push_back(Command::SelectScene(name.clone()).into());
            commands.push_back(Command::ScrubTo(start).into());
        }
        response.on_hover_text(render(
            ui,
            "gui-timeline-review-scene",
            &[
                ("scene", name.clone()),
                ("start", format!("{start:.3}")),
                ("end", format!("{end:.3}")),
            ],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_orders_by_time_not_source_order() {
        let markers = [4.0, 1.0, 3.0, 2.5].map(|time| TimingMarker {
            expression: String::new(),
            line: None,
            scene: None,
            time_s: Some(time),
            action_count: 0,
            named_cue: time == 2.5,
        });
        assert_eq!(adjacent_marker(&markers, 2.0, true).unwrap().time_s, Some(3.0));
        assert_eq!(adjacent_marker(&markers, 2.0, false).unwrap().time_s, Some(1.0));
        assert!(adjacent_marker(&markers, 4.0, true).is_none());
    }
}
