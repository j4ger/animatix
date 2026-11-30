//! Canvas click, context-menu, and selection handling.

use crate::app::commands::{Command, ShellAction, ViewAction};
use crate::app::preview::{self, selection};

use super::PreviewContext;

impl PreviewContext<'_> {
    pub(crate) fn handle_preview_selection(
        &mut self,
        ui: &mut egui::Ui,
        preview_rect: egui::Rect,
        response: &egui::Response,
    ) {
        if ui.input(|i| i.pointer.middle_down()) {
            return;
        }

        let is_dragging = self.selection.marquee_start.is_some();

        let hit_regions = self.hit_regions;

        if response.secondary_clicked()
            && !is_dragging
            && let Some(click_pos) = response.interact_pointer_pos()
        {
            self.handle_preview_right_click(preview_rect, click_pos, hit_regions);
        }

        let menu_item_clicked = self.handle_preview_context_menu(ui);

        let mut suppress_click = false;
        if self.selection.context_menu_open
            && !menu_item_clicked
            && ui.input(|i| i.pointer.primary_clicked())
        {
            self.selection.context_menu_open = false;
            suppress_click = true;
        }

        // ── End of context-menu / click handling ──
        if response.clicked_by(egui::PointerButton::Primary)
            && !is_dragging
            && !self.selection.context_menu_open
            && !suppress_click
            && let Some(click_pos) = response.interact_pointer_pos()
        {
            self.handle_preview_click(ui, preview_rect, click_pos, hit_regions);
        }

        if response.double_clicked_by(egui::PointerButton::Primary) && !is_dragging {
            self.handle_preview_double_click();
        }
    }

    /// Right-click opens the context menu on the actors under the cursor.
    fn handle_preview_right_click(
        &mut self,
        preview_rect: egui::Rect,
        click_pos: egui::Pos2,
        hit_regions: &animatix_render::transition::PreviewHitRegions,
    ) {
        let scene_dimensions = self.scene_dimensions;
        let zoom = self.preview.viewport.preview_zoom;
        let pan = self.preview.viewport.preview_pan;
        selection::handle_right_click(self.selection, hit_regions, click_pos, move |screen| {
            let tx = preview::PreviewTransform::new(scene_dimensions, preview_rect, zoom, pan);
            tx.screen_to_scene(screen)
        });
    }

    /// Draw the open context menu and apply the actor or action it selects.
    ///
    /// Returns whether a menu item was clicked.
    fn handle_preview_context_menu(&mut self, ui: &mut egui::Ui) -> bool {
        let mut menu_item_clicked = false;
        if self.selection.context_menu_open {
            let (selected, close, _rect) =
                selection::draw_context_menu(ui, self.selection, self.selected_actors);
            menu_item_clicked = close;
            if let Some(actor) = selected {
                self.selected_actors.pick(actor, false);
            }
            if close {
                self.selection.context_menu_open = false;
            }
        }
        menu_item_clicked
    }

    /// Select without changing playback; Alt+Click locates the exact declaration.
    fn handle_preview_click(
        &mut self,
        ui: &mut egui::Ui,
        preview_rect: egui::Rect,
        click_pos: egui::Pos2,
        hit_regions: &animatix_render::transition::PreviewHitRegions,
    ) {
        let scene_dimensions = self.scene_dimensions;
        let zoom = self.preview.viewport.preview_zoom;
        let pan = self.preview.viewport.preview_pan;
        let modifiers = ui.ctx().input(|i| i.modifiers);
        let target = selection::handle_click(
            self.selection,
            self.selected_actors,
            hit_regions,
            click_pos,
            move |screen| {
                let tx = preview::PreviewTransform::new(scene_dimensions, preview_rect, zoom, pan);
                tx.screen_to_scene(screen)
            },
            &modifiers,
        );

        if modifiers.alt
            && let Some(target) = target
            && let Some((src, statements)) = self.source
            && let Some(timeline) = match target.scene.as_deref() {
                Some(name) => self
                    .composition
                    .and_then(|comp| comp.scenes.get(name))
                    .map(|scene| &scene.timeline),
                None => self.timeline.filter(|_| self.composition.is_none()),
            }
            && let Some(id) = timeline.get_entity_id(&target.label)
            && let Some(span) = crate::app::panels::inspector::parsed_declaration(
                src,
                statements,
                target.scene.as_deref(),
                &target.label,
                timeline.world().actor_type(id),
                timeline.world().decl_span(id),
            )
        {
            self.commands
                .push_back(Command::ScrollToLine(span.start_line - 1, span.start_col - 1).into());
        }
    }

    /// Double click inspects, never edits evaluated text.
    fn handle_preview_double_click(&mut self) {
        self.commands.push_back(ShellAction::View(ViewAction::ShowInspector));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::commands::ActionQueue;
    use crate::app::preview::{
        actor_selection::{ActorSelection, ActorTarget},
        performance::PerformanceMetrics,
        selection::SelectionState,
    };
    use animatix::timeline::HitRegion;
    use animatix_render::transition::PreviewHitRegions;

    #[test]
    fn selecting_incoming_actor_keeps_transport_and_alt_click_uses_its_scene() {
        let source = "# First\n#0s\nhero: Rect, opacity: 1\nplay Second [fade, 400ms]\n# Second\n#0s\nhero: Rect, opacity: 1\n";
        let mut doc =
            crate::app::document::DocumentSession::from_source("select.amx".into(), source.into())
                .unwrap();
        doc.rebuild().unwrap();
        let composition = doc.composition.as_ref().unwrap();
        let dimensions = animatix::timeline::SceneDimensions {
            width: 100,
            height: 100,
        };
        let mut preview = crate::app::PreviewPaneState::new(3.0, dimensions);
        preview.viewport.preview_pan = egui::vec2(50.0, 50.0);
        preview.playback.current_time_s = 0.2;
        preview.playback.is_playing = true;
        let mut commands = ActionQueue::default();
        let mut selection = SelectionState::default();
        let mut selected = ActorSelection::default();
        let regions = PreviewHitRegions::from_regions(vec![HitRegion::new(
            "hero".into(),
            kurbo::Rect::new(40.0, 40.0, 60.0, 60.0),
        )])
        .with_scenes(Some("Second".to_owned()), None);
        let mut performance = PerformanceMetrics::new();
        let mut ctx = PreviewContext {
            scene_dimensions: dimensions,
            preview: &mut preview,
            preview_texture_id: None,
            commands: &mut commands,
            selection: &mut selection,
            selected_actors: &mut selected,
            hit_regions: &regions,
            timeline: Some(&composition.scenes["First"].timeline),
            composition: Some(composition),
            active_scene: Some("First"),
            performance_metrics: &mut performance,
            debug_layout: false,
            preview_fullscreen: false,
            debug_spacing: false,
            rebuild_in_progress: false,
            has_scene: true,
            source: Some((source, doc.raw_statements.as_deref().unwrap())),
        };
        let gui = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
        let target = ActorTarget::new(Some("Second"), "hero");
        for modifiers in [egui::Modifiers::NONE, egui::Modifiers::ALT] {
            gui.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::ModifiersChanged(modifiers)],
                    ..Default::default()
                },
                |ui| {
                    ctx.handle_preview_click(ui, rect, rect.center(), &regions);
                },
            )
            .drop_without_applying_deltas();
            assert_eq!(ctx.preview.playback.current_time_s, 0.2);
            assert!(ctx.preview.playback.is_playing);
            assert_eq!(ctx.selected_actors.primary(), Some(&target));
            if modifiers.alt {
                assert!(matches!(
                    ctx.commands.pop_front(),
                    Some(ShellAction::Command(Command::ScrollToLine(6, 0)))
                ));
            }
            assert!(ctx.commands.is_empty(), "a canvas pick must not navigate the transport");
        }
        ctx.handle_preview_right_click(rect, rect.center(), &regions);
        assert_eq!(ctx.selection.context_menu_actors, [target]);
    }
}
