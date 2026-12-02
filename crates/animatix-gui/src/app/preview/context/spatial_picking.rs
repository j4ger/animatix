//! On-demand spatial coverage against the frame actually painted by Studio.
use animatix::timeline::{DebugRenderOptions, SpatialHitMode, effects::FilterBackend};
use animatix_render::{frame_gpu::SceneRecorder, transition::PreviewHitRegions};

use super::PreviewContext;

impl PreviewContext<'_> {
    pub(crate) fn spatial_hits_at(&self, point: Option<kurbo::Point>) -> Option<PreviewHitRegions> {
        let displayed_time = self.hit_regions.deferred_spatial_time()?;
        let (timeline, local_time, name) = if let Some(composition) = self.composition {
            let (name, local_time, blend) = composition.evaluate(displayed_time);
            // Transition frames already store their two projected hit sets.
            debug_assert!(blend.is_none());
            (&composition.scenes.get(&name)?.timeline, local_time, Some(name))
        } else {
            (self.timeline?, displayed_time, None)
        };

        let spatial_hits = if let Some(point) = point {
            if !(point.x >= 0.
                && point.y >= 0.
                && point.x < f64::from(self.scene_dimensions.width)
                && point.y < f64::from(self.scene_dimensions.height))
            {
                return Some(PreviewHitRegions::default());
            }
            SpatialHitMode::Pixel([point.x as u32, point.y as u32])
        } else {
            SpatialHitMode::Coverage
        };
        let mut recorder = SceneRecorder;
        let mut backend: Option<&mut dyn FilterBackend> = Some(&mut recorder);
        timeline.evaluate_with_debug(
            local_time,
            self.scene_dimensions,
            DebugRenderOptions {
                compute_hit_regions: true,
                spatial_hits,
                ..Default::default()
            },
            &mut backend,
        );
        Some(
            PreviewHitRegions::from_regions(timeline.painted_hit_regions()).with_scenes(name, None),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        PreviewPaneState,
        commands::ActionQueue,
        document::DocumentSession,
        preview::{
            actor_selection::ActorSelection,
            gesture::{Gesture, GestureHandler},
            gestures::marquee::MarqueeGesture,
            performance::PerformanceMetrics,
            selection::SelectionState,
        },
    };
    use animatix::timeline::SceneDimensions;

    #[test]
    fn picking_follows_the_frame_drawn_before_transport_moves() {
        for view in [r#""top""#, "perspective(pitch_deg:90,distance:100)"] {
            assert_picking_follows_drawn_frame(view);
        }
    }

    fn assert_picking_follows_drawn_frame(view: &str) {
        let source = r#"
#0s
model: Space3D, at:(60,60), view:VIEW, section_normal:(1,0,0), section_offset:-40 {
    shell: Box3D, size:(50,50,12), xyz:(0,0,12)
    core: Sphere, radius:14, xyz:(0,0,-5)
}
#1s
model.shell.xyz = (40,0,12)
#2s
model.section_offset = 40
"#
        .replace("VIEW", view);
        let mut doc = DocumentSession::from_source("spatial-pick.amx".into(), source).unwrap();
        doc.rebuild().unwrap();
        let timeline = doc.active_timeline().unwrap();
        let dimensions = SceneDimensions {
            width: 120,
            height: 120,
        };
        let mut preview = PreviewPaneState::new(3.0, dimensions);
        preview.playback.current_time_s = 2.;
        let mut commands = ActionQueue::default();
        let mut selection = SelectionState::default();
        let mut selected = ActorSelection::default();
        let mut performance = PerformanceMetrics::new();
        let shown = PreviewHitRegions::default().defer_spatial_hits_at(1.);
        let mut context = PreviewContext {
            scene_dimensions: dimensions,
            preview: &mut preview,
            preview_texture_id: None,
            commands: &mut commands,
            selection: &mut selection,
            selected_actors: &mut selected,
            hit_regions: &shown,
            timeline: Some(timeline),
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
        let point = kurbo::Point::new(60.5, 60.5);
        let first = context.spatial_hits_at(Some(point)).unwrap();
        assert_eq!(first.actors_at(point).next().map(|(_, name)| name), Some("core"));

        let drawn_before_scrub = PreviewHitRegions::default().defer_spatial_hits_at(0.);
        context.hit_regions = &drawn_before_scrub;
        let rewind = context.spatial_hits_at(Some(point)).unwrap();
        assert_eq!(rewind.actors_at(point).next().map(|(_, name)| name), Some("shell"));
        let full = context.spatial_hits_at(None).unwrap();
        assert!(full.actors_at(point).any(|(_, name)| name == "shell"));
        assert!(!full.actors_at(point).any(|(_, name)| name == "core"));

        context.preview.viewport.preview_pan = egui::vec2(60., 60.);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120., 120.));
        let mut marquee = MarqueeGesture;
        for gesture in [
            Gesture::Start {
                pos: egui::pos2(20., 20.),
            },
            Gesture::Move {
                pos: egui::pos2(40., 40.),
            },
            Gesture::End {
                pos: egui::pos2(80., 80.),
                modifiers: egui::Modifiers::NONE,
            },
        ] {
            marquee.handle(&gesture, &mut context, rect);
        }
        assert!(context.selected_actors.contains(None, "shell"));
        assert!(!context.selected_actors.contains(None, "core"));
    }
}
