//! Observable scene program produced by timeline evaluation.
//!
//! Timeline evaluation returns owned, ordered scene operations. Primitive
//! actors are also exposed as SceneItems for inspection and transition
//! overlays, while the authoritative Scene is translated by the render backend.

use std::collections::HashMap;

use crate::diagnostics::Diagnostic;
use crate::primitives::RenderCommand;
pub use crate::timeline::DebugRenderOptions;
use crate::timeline::SceneDimensions;

/// A structured frame produced by timeline evaluation.
#[derive(Clone, Default)]
pub struct SceneProgram {
    /// Full-strength follow aim in viewport pixels, including lead and authored layer pan.
    pub camera_follow_aim: Option<[f64; 2]>,
    /// Base anchor and measured actor projection for observable point-follow frames.
    pub camera_follow_points: Option<crate::timeline::CameraFollowPoints>,
    /// Output canvas dimensions used to render the background fill.
    pub dimensions: SceneDimensions,
    /// Scene background color as RGBA in 0..1.
    pub background: [f32; 4],
    /// Authoritative ordered draw operations for this frame.
    ///
    /// The render backend translates this owned scene into its device-specific
    /// representation. The structured `items` field remains observable for
    /// tooling and transition overlays.
    pub scene: crate::scene::Scene,
    /// Primitive draw items observed during evaluation.
    pub items: Vec<SceneItem>,
    /// Suppressed primitive items during scene transitions (FLIP overlays).
    pub suppressed_items: Vec<SceneItem>,
    /// Precise world-space actor bounds discovered during evaluation.
    pub precise_bounds: HashMap<String, kurbo::Rect>,
    /// Runtime diagnostics produced while evaluating this frame.
    pub diagnostics: Vec<Diagnostic>,
}

/// A single primitive actor item with its local transform and inherited opacity.
#[derive(Clone, Debug)]
pub struct SceneItem {
    /// Actor label.
    pub label: String,
    /// Local-to-world transform for the actor.
    pub transform: kurbo::Affine,
    /// Inherited opacity multiplier.
    pub opacity: f32,
    /// The actor contributes geometry to a shared spatial composite.
    pub composited: bool,
    /// Draw commands emitted by the primitive.
    pub commands: Vec<RenderCommand>,
}

impl SceneItem {
    /// Primitive draws in the frame, including a contribution to a shared composite.
    pub fn draw_count(&self) -> usize {
        self.commands.len() + usize::from(self.composited)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::{SceneDimensions, VelloPath};

    #[test]
    fn program_holds_scene_and_items() {
        let program = SceneProgram {
            camera_follow_aim: None,
            camera_follow_points: None,
            dimensions: SceneDimensions {
                width: 10,
                height: 10,
            },
            background: [0.0, 0.0, 0.0, 1.0],
            scene: crate::scene::Scene::new(),
            items: vec![SceneItem {
                label: "test".to_string(),
                transform: kurbo::Affine::IDENTITY,
                opacity: 1.0,
                composited: false,
                commands: vec![RenderCommand::Paths {
                    paths: vec![VelloPath::default()],
                }],
            }],
            suppressed_items: Vec::new(),
            precise_bounds: HashMap::new(),
            diagnostics: Vec::new(),
        };
        assert_eq!(program.items.len(), 1);
        assert_eq!(program.items[0].transform, kurbo::Affine::IDENTITY);
    }

    #[test]
    fn timeline_program_collects_primitive_items() {
        let mut timeline = crate::timeline::Timeline::new();
        let shape = crate::timeline::animation_track::ShapeTracks {
            shape_type: Some({
                let mut t = crate::timeline::PropertyTrack::new(crate::timeline::ShapeType::Rect);
                t.add_keyframe(
                    0,
                    crate::timeline::ShapeType::Rect,
                    crate::timeline::Easing::Linear,
                );
                t
            }),
            ..Default::default()
        };
        let id = std::sync::Arc::make_mut(&mut timeline.world).spawn("box", "Rect");
        std::sync::Arc::make_mut(&mut timeline.world).style_mut(id).color = Some({
            let mut t = crate::timeline::PropertyTrack::new([1.0, 0.0, 0.0, 1.0]);
            t.add_keyframe(0, [1.0, 0.0, 0.0, 1.0], crate::timeline::Easing::Linear);
            t
        });
        std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(id).size = Some({
            let mut t = crate::timeline::PropertyTrack::new([50.0, 50.0]);
            t.add_keyframe(0, [50.0, 50.0], crate::timeline::Easing::Linear);
            t
        });
        *std::sync::Arc::make_mut(&mut timeline.world).ensure_shape(id) = shape;
        std::sync::Arc::make_mut(&mut timeline.world).meta_mut(id).first_seen_ms = 0;

        let mut fb = None;
        let program = timeline.evaluate_program_with_debug(
            0.0,
            SceneDimensions {
                width: 100,
                height: 100,
            },
            crate::timeline::DebugRenderOptions::default(),
            &mut fb,
        );
        assert!(!program.items.is_empty(), "primitive evaluation should be observable");
        assert!(!program.scene.draws().is_empty());
    }
}
