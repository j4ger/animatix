use super::context::PreviewContext;
use super::gesture::{Gesture, GestureHandler};
use egui::{Rect, Response, Ui};

pub struct GestureRouter;
impl GestureRouter {
    /// Review drags select a marquee, never transform runtime geometry.
    pub fn handle_review_gestures(
        ctx: &mut PreviewContext<'_>,
        ui: &mut Ui,
        preview_rect: Rect,
        response: &Response,
    ) {
        let primary = egui::PointerButton::Primary;
        let (modifiers, origin, pos, release, down) = ui.input(|input| {
            let release = input.events.iter().rev().find_map(|event| match event {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    ..
                } if *button == primary => Some(*pos),
                _ => None,
            });
            (
                input.modifiers,
                input.pointer.press_origin(),
                input.pointer.latest_pos(),
                release,
                input.pointer.primary_down(),
            )
        });
        let mut marquee = super::gestures::marquee::MarqueeGesture;
        if response.drag_started_by(primary)
            && let Some(pos) = origin.or(pos)
        {
            marquee.handle(&Gesture::Start { pos }, ctx, preview_rect);
        }
        if ctx.selection.marquee_start.is_none() {
            return;
        }

        let gesture = if response.drag_stopped_by(primary) || !down {
            release
                .or(pos)
                .or(ctx.selection.marquee_current)
                .map(|pos| Gesture::End { pos, modifiers })
        } else {
            pos.map(|pos| Gesture::Move { pos })
        };
        if let Some(gesture) = gesture {
            marquee.handle(&gesture, ctx, preview_rect);
        }
    }
}
