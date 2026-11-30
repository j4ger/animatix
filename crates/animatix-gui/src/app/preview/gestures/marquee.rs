//! Gesture handler for marquee (rubber-band) selection on the canvas.
//!
//! Start at the pointer press, keep the drag visible, and use the release
//! position to resolve the selected actor centres.

use crate::app::preview::gesture::{Gesture, GestureHandler, GestureResult};

pub(crate) struct MarqueeGesture;

impl GestureHandler for MarqueeGesture {
    fn handle(
        &mut self,
        gesture: &Gesture,
        ctx: &mut crate::app::preview::context::PreviewContext,
        preview_rect: egui::Rect,
    ) -> GestureResult {
        match gesture {
            Gesture::Start { pos, .. } => {
                ctx.selection.marquee_start = Some(*pos);
                ctx.selection.marquee_current = Some(*pos);
                GestureResult::Claimed
            },
            Gesture::Move { pos, .. } => {
                // Only update if marquee is active
                if ctx.selection.marquee_start.is_some() {
                    ctx.selection.marquee_current = Some(*pos);
                    GestureResult::Claimed
                } else {
                    GestureResult::Ignored
                }
            },
            Gesture::End { pos, modifiers } => {
                if let Some(start) = ctx.selection.marquee_start.take() {
                    let start_scene = ctx.preview_screen_to_scene(preview_rect, start);
                    let current_scene = ctx.preview_screen_to_scene(preview_rect, *pos);

                    let marquee_rect = kurbo::Rect::from_points(start_scene, current_scene);
                    let multi = modifiers.shift || modifiers.ctrl || modifiers.command;
                    let spatial_hits = ctx.spatial_hits_at(None);
                    let regions = spatial_hits.as_ref().unwrap_or(ctx.hit_regions);
                    ctx.selected_actors.apply(
                        regions.actors_in_marquee(marquee_rect).map(|(scene, label)| {
                            crate::app::preview::actor_selection::ActorTarget::new(scene, label)
                        }),
                        multi,
                    );
                    ctx.selection.marquee_current = None;

                    // NOTE: does NOT call finish_drag() or emit DragEnded —
                    // marquee doesn't mutate document source.

                    GestureResult::Claimed
                } else {
                    GestureResult::Ignored
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::commands::ActionQueue;
    use crate::app::preview::actor_selection::{ActorSelection, ActorTarget};
    use crate::app::preview::{
        context::PreviewContext, performance::PerformanceMetrics, selection::SelectionState,
    };
    use animatix::timeline::HitRegion;

    #[test]
    fn primary_drag_uses_press_and_release_positions_and_clears_transient_state() {
        let dimensions = animatix::timeline::SceneDimensions {
            width: 100,
            height: 100,
        };
        let mut preview = crate::app::PreviewPaneState::new(1.0, dimensions);
        preview.viewport.preview_pan = egui::vec2(50.0, 50.0);
        let mut commands = ActionQueue::default();
        let mut selection = SelectionState::default();
        let mut selected = ActorSelection::default();
        selected.pick(ActorTarget::new(None, "previous"), false);
        let regions = animatix_render::transition::PreviewHitRegions::from_regions(vec![
            HitRegion::new("inside".to_owned(), kurbo::Rect::new(20.0, 20.0, 30.0, 30.0)),
            HitRegion::new("release_edge".to_owned(), kurbo::Rect::new(51., 51., 55., 55.)),
            HitRegion::new("outside".to_owned(), kurbo::Rect::new(80.0, 80.0, 90.0, 90.0)),
        ]);
        let mut performance = PerformanceMetrics::new();
        let mut ctx = PreviewContext {
            scene_dimensions: dimensions,
            preview: &mut preview,
            preview_texture_id: None,
            commands: &mut commands,
            selection: &mut selection,
            selected_actors: &mut selected,
            hit_regions: &regions,
            timeline: None,
            composition: None,
            active_scene: None,
            performance_metrics: &mut performance,
            debug_layout: false,
            preview_fullscreen: false,
            debug_spacing: false,
            rebuild_in_progress: false,
            has_scene: true,
            source: None,
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
        let egui = egui::Context::default();
        let start = egui::pos2(10., 10.);
        let after_threshold = egui::pos2(40., 40.);
        let release = egui::pos2(60., 60.);
        let event = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(start), event(start, true)],
            vec![egui::Event::PointerMoved(after_threshold)],
            vec![event(release, false)],
        ] {
            egui.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.interact(
                        rect,
                        egui::Id::unique("marquee"),
                        egui::Sense::click_and_drag(),
                    );
                    crate::app::preview::gesture_router::GestureRouter::handle_review_gestures(
                        &mut ctx, ui, rect, &response,
                    );
                },
            )
            .drop_without_applying_deltas();
        }
        assert!(
            ctx.selected_actors.contains(None, "inside"),
            "the first move must not discard the press corner"
        );
        assert!(
            ctx.selected_actors.contains(None, "release_edge"),
            "release position must replace the last move"
        );
        assert_eq!(ctx.selected_actors.len(), 2);
        assert!(ctx.selection.marquee_start.is_none());
        assert!(ctx.selection.marquee_current.is_none());
        assert!(ctx.commands.is_empty());
        ctx.preview.viewport.preview_zoom = 2.0;
        let output = egui.run_ui(
            egui::RawInput {
                screen_rect: Some(rect.expand(200.)),
                ..Default::default()
            },
            |ui| ctx.render_review_selection_overlay(ui, rect),
        );
        let selection_clip = output.shapes.iter().find_map(|shape| {
            let egui::Shape::Rect(outline) = &shape.shape else {
                return None;
            };
            // The "inside" actor's projected bounds cross the left/top canvas edges.
            (outline.rect.min.x < 0. && outline.rect.max.x == 10. && outline.stroke.width == 1.)
                .then_some(shape.clip_rect)
        });
        assert_eq!(selection_clip, Some(rect), "clip the stroke, not its geometry");
        assert_eq!(
            MarqueeGesture.handle(
                &Gesture::End {
                    pos: release,
                    modifiers: egui::Modifiers::NONE
                },
                &mut ctx,
                rect
            ),
            GestureResult::Ignored
        );
    }
}
