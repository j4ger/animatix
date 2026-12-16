//! Cross-target presentation scene recycling helpers.
//!
//! Keeps at most one presented [`Scene`] in the player for frame deduplication
//! while parking outgoing and unused buffers back into
//! [`Timeline::recycle_presentation_scene`] for two-buffer ping-pong reuse.

use animatix::composition::BuildTarget;
use animatix::scene::Scene;
use animatix::timeline::Timeline;

/// Last presented vector scene together with the composition scene name (when
/// applicable) whose timeline owns its recycling buffer.
pub struct PresentedScene {
    pub scene: Scene,
    pub scene_name: Option<String>,
}

impl PresentedScene {
    pub fn new(scene: Scene, scene_name: Option<String>) -> Self {
        Self { scene, scene_name }
    }

    pub fn matches_scene(&self, candidate: &Scene) -> bool {
        self.scene == *candidate
    }
}

fn target_timeline<'a>(
    target: Option<&'a BuildTarget>,
    scene_name: Option<&str>,
) -> Option<&'a Timeline> {
    match target? {
        BuildTarget::SingleScene(timeline) => Some(timeline),
        BuildTarget::MultiScene(composition) => {
            let name = scene_name?;
            composition.scenes.get(name).map(|scene| &scene.timeline)
        },
    }
}

/// Recycle an evaluated scene that was not installed as the new presented frame
/// (for example on a dedup hit or skipped surface) without touching the
/// currently presented scene slot.
pub fn recycle_unused(target: Option<&BuildTarget>, unused: PresentedScene) {
    if let Some(timeline) = target_timeline(target, unused.scene_name.as_deref()) {
        timeline.recycle_presentation_scene(unused.scene);
    }
}

/// Commit a presented frame to `presented`:
/// - `Some(next)`: install `next` and recycle any outgoing `presented` buffer
///   back into its timeline.
/// - `None`: clear `presented` without recycling (used for transition/video frames).
pub fn commit_presented_scene(
    target: Option<&BuildTarget>,
    presented: &mut Option<PresentedScene>,
    evaluated: Option<PresentedScene>,
) {
    match evaluated {
        Some(next) => {
            if let Some(outgoing) = presented.replace(next) {
                recycle_unused(target, outgoing);
            }
        },
        None => {
            *presented = None;
        },
    }
}

/// Clear `presented` on document reload, recycling any outgoing buffer into
/// `new_target`'s matching timeline so its first frame can reuse the allocation.
pub fn recycle_on_reload(new_target: &BuildTarget, presented: &mut Option<PresentedScene>) {
    if let Some(outgoing) = presented.take() {
        recycle_unused(Some(new_target), outgoing);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use animatix::renderer::text::FontContext;
    use animatix::timeline::{BuildQuality, RuntimeInputs, SceneDimensions};

    use super::*;
    use crate::host::build_document;

    fn build_animated_scene() -> BuildTarget {
        let source = r#"
config { duration: 2, canvas_size: (320, 180) }
#0s
box: Rect, size: (40, 40), at: (40, 90)
#1s
box.at = (280, 90)
"#;
        let built = build_document(source, Arc::new(FontContext::new()), BuildQuality::Draft);
        assert!(built.result.ok, "{:?}", built.result.diagnostics);
        built.target.expect("expected built single scene")
    }

    fn eval_single(target: &BuildTarget, time_s: f64) -> PresentedScene {
        let BuildTarget::SingleScene(timeline) = target else {
            panic!("expected single scene");
        };
        let dims = target.canvas_dimensions();
        let mut fb = None;
        let scene = timeline
            .evaluate_for_presentation_with_inputs(time_s, dims, &mut fb, &RuntimeInputs::default())
            .expect("evaluation should succeed");
        assert!(!scene.draws().is_empty(), "expected non-empty scene draws");
        PresentedScene::new(scene, None)
    }

    #[test]
    fn two_buffer_ping_pong_reuses_recycled_allocations() {
        let target = build_animated_scene();
        let mut presented: Option<PresentedScene> = None;

        // Frame 1 allocates buffer A.
        let frame1 = eval_single(&target, 0.0);
        let ptr_a = frame1.scene.draws().as_ptr();
        commit_presented_scene(Some(&target), &mut presented, Some(frame1));

        // Frame 2 allocates buffer B and recycles buffer A back into the timeline.
        let frame2 = eval_single(&target, 0.25);
        let ptr_b = frame2.scene.draws().as_ptr();
        assert_ne!(ptr_a, ptr_b, "frame 2 should use a distinct buffer while frame 1 is presented");
        commit_presented_scene(Some(&target), &mut presented, Some(frame2));

        // Frame 3 reuses recycled buffer A and recycles buffer B.
        let frame3 = eval_single(&target, 0.5);
        assert_eq!(frame3.scene.draws().as_ptr(), ptr_a, "frame 3 should reuse recycled buffer A");
        commit_presented_scene(Some(&target), &mut presented, Some(frame3));

        // Frame 4 reuses recycled buffer B.
        let frame4 = eval_single(&target, 0.75);
        assert_eq!(frame4.scene.draws().as_ptr(), ptr_b, "frame 4 should reuse recycled buffer B");
        commit_presented_scene(Some(&target), &mut presented, Some(frame4));
    }

    #[test]
    fn dedup_hit_keeps_presented_scene_intact_and_recycles_unused_evaluated_scene() {
        let target = build_animated_scene();
        let mut presented: Option<PresentedScene> = None;

        // Present frame at t = 1.5s (past final keyframe, static hold).
        let first = eval_single(&target, 1.5);
        let presented_ptr = first.scene.draws().as_ptr();
        commit_presented_scene(Some(&target), &mut presented, Some(first));

        // Next tick at t = 1.75s evaluates to identical pixels -> dedup hit.
        let duplicate = eval_single(&target, 1.75);
        let duplicate_ptr = duplicate.scene.draws().as_ptr();
        assert!(
            presented.as_ref().is_some_and(|prev| prev.matches_scene(&duplicate.scene)),
            "expected identical scene during static hold"
        );
        recycle_unused(Some(&target), duplicate);

        // Presented slot remains untouched with its original buffer.
        assert_eq!(
            presented.as_ref().unwrap().scene.draws().as_ptr(),
            presented_ptr,
            "dedup hit must leave presented_scene intact"
        );

        // Next distinct frame reuses the recycled duplicate buffer.
        let next = eval_single(&target, 0.5);
        assert_eq!(
            next.scene.draws().as_ptr(),
            duplicate_ptr,
            "unused deduped scene buffer should be recycled for the next evaluation"
        );
    }

    #[test]
    fn none_presentation_clears_without_recycling_and_reload_recycles_into_new_target() {
        let target_a = build_animated_scene();
        let mut presented: Option<PresentedScene> = None;

        let frame1 = eval_single(&target_a, 0.0);
        commit_presented_scene(Some(&target_a), &mut presented, Some(frame1));

        // Presenting `None` (transition/video) clears the slot without recycling into target_a.
        commit_presented_scene(Some(&target_a), &mut presented, None);
        assert!(presented.is_none());

        // Reloading recycles the outgoing presented buffer into the replacement timeline.
        let frame2 = eval_single(&target_a, 0.25);
        let ptr_2 = frame2.scene.draws().as_ptr();
        commit_presented_scene(Some(&target_a), &mut presented, Some(frame2));

        let target_b = build_animated_scene();
        recycle_on_reload(&target_b, &mut presented);
        assert!(presented.is_none());

        let BuildTarget::SingleScene(timeline_b) = &target_b else {
            panic!("expected single scene");
        };
        let mut fb = None;
        let reloaded = timeline_b
            .evaluate_for_presentation_with_inputs(
                0.0,
                SceneDimensions {
                    width: 320,
                    height: 180,
                },
                &mut fb,
                &RuntimeInputs::default(),
            )
            .expect("reloaded evaluation should succeed");
        assert_eq!(
            reloaded.draws().as_ptr(),
            ptr_2,
            "document reload should recycle outgoing presented_scene into the new timeline"
        );
    }
}
