use super::PreviewContext;
use crate::app::design_tokens::spatial::STROKE_WIDTH;

impl PreviewContext<'_> {
    /// Bounds are inspection affordances, not resize handles.
    pub(crate) fn render_review_selection_overlay(
        &self,
        ui: &mut egui::Ui,
        preview_rect: egui::Rect,
    ) {
        let theme = eparts::theme(ui);
        let tx = self.preview_transform(preview_rect);
        let painter = ui.painter().with_clip_rect(tx.display_rect());
        for (scene, label, bounds) in self.hit_regions.actor_boxes() {
            if self.selected_actors.contains(scene, label) {
                let rect = egui::Rect::from_two_pos(
                    tx.scene_to_screen(kurbo::Point::new(bounds.x0, bounds.y0)),
                    tx.scene_to_screen(kurbo::Point::new(bounds.x1, bounds.y1)),
                );
                painter.rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(1.0, theme.palette.accent.primary),
                    egui::StrokeKind::Outside,
                );
                if let Some((source_text, _)) = self.source {
                    let _handles = crate::editor::viewport_gizmo::gizmo_handles_for_actor(
                        source_text,
                        scene.filter(|s| !s.is_empty()),
                        label,
                    );
                    let _binding =
                        crate::editor::viewport_gizmo::resolve_actor_gizmo_binding_in_scene(
                            source_text,
                            scene.filter(|s| !s.is_empty()),
                            label,
                            "pos",
                        );
                }
            }
        }
        self.render_marquee(&ui.painter().with_clip_rect(preview_rect), theme);
    }

    /// Rubber-band rectangle for an in-progress marquee selection.
    fn render_marquee(&self, painter: &egui::Painter, theme: eparts::Theme) {
        let (Some(start), Some(current)) =
            (self.selection.marquee_start, self.selection.marquee_current)
        else {
            return;
        };
        let marquee_rect = egui::Rect::from_two_pos(start, current);
        painter.rect_filled(marquee_rect, 0.0, theme.palette.accent.faint);
        painter.rect_stroke(
            marquee_rect,
            0.0,
            egui::Stroke::new(STROKE_WIDTH, theme.palette.accent.subtle),
            egui::StrokeKind::Outside,
        );
    }
}
