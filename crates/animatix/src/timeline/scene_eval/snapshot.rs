//! Sample original scene tracks and modifiers on the shutter clock, before drawing the live frame.
use super::frame::FrameEvaluation;
use super::*;
use crate::primitives::{RenderFrame, RenderOutputs};
use crate::scene::{Scene, VectorArtwork};
use crate::timeline::snapshot::{Exposure, ExposureSampler, Snapshot};
use crate::timeline::{RuntimeInputs, layout::empty_layout_positions};
use kurbo::Affine;
use std::collections::BTreeMap;
use std::sync::Arc;

impl Timeline {
    pub(super) fn prepare_snapshots(
        &self,
        seconds: f64,
        dims: SceneDimensions,
        inputs: Option<&RuntimeInputs>,
    ) {
        if self.snapshot_ids.is_empty() {
            return;
        }
        let now = crate::time::sample_tick_millis(seconds);
        let context = (self.content_epoch(), dims, inputs.map_or(0, RuntimeInputs::cache_key));
        let mut missing = BTreeMap::<u64, Vec<&Snapshot>>::new();
        for &id in &self.snapshot_ids {
            let Some(photo) = self.world.snapshots.get(id) else {
                continue;
            };
            let Some(ms) = photo.exposure_at(now) else {
                continue;
            };
            let mut cache = photo.cache.lock();
            if cache.context != Some(context) {
                cache.images.clear();
                cache.context = Some(context);
            }
            if !cache.images.contains_key(&ms) {
                missing.entry(ms).or_default().push(photo);
            }
        }
        // A historical evaluation owns its own bounds, hit-test, and expression scratch.
        // Share that evaluator until the scene is edited, and run modifiers once per shutter.
        if missing.is_empty() {
            return;
        }
        let mut sampler = self.eval_caches.exposure_sampler.borrow_mut();
        let sample_context = (dims, context.2);
        if sampler.as_ref().is_some_and(|s| s.context != sample_context) {
            sampler.take();
        }
        let historical = &sampler
            .get_or_insert_with(|| {
                let timeline = Box::new(self.clone());
                timeline.eval_caches.capturing_subtree.set(true);
                ExposureSampler {
                    context: sample_context,
                    timeline,
                }
            })
            .timeline;
        let overrides = Default::default();
        for (ms, photos) in missing {
            let mut state = historical.prepare_frame(
                ms as f64 / 1000.,
                dims,
                DebugRenderOptions::default(),
                &mut None,
                false,
                &[],
                &[],
                &overrides,
                true,
                inputs,
            );
            historical.run_frame_modifiers(&mut state);
            for photo in photos {
                let result = historical.sample_exposure(&state, photo);
                photo.cache.lock().images.insert(ms, result);
            }
        }
    }

    fn sample_exposure(&self, state: &FrameEvaluation<'_>, photo: &Snapshot) -> Exposure {
        let frame = RenderFrame {
            time_ms: state.time_ms,
            scene_dimensions: state.scene_dimensions,
            debug_options: state.debug_options,
            overrides: crate::timeline::modifiers::FrameOverridesRef::from(
                &state.frame_overrides.0,
            ),
            frame_env: state.frame_env.as_ref(),
            paint_omissions: &[],
        };
        let parent = self.world.hierarchy(photo.source).parent;
        let parent_pose = parent.map(|id| self.actor_point_pose(id, &frame, false).0);
        let (parent_space, alpha) = parent_pose
            .map_or((Affine::IDENTITY, 1.0), |pose| (pose.local_transform, pose.opacity));
        let reference = photo
            .relative_to
            .map_or(parent_space, |id| self.actor_point_transform(id, &frame, false).0);
        if reference.determinant() == 0. || alpha <= 0. {
            return Ok(None);
        }
        let positions = parent
            .filter(|&id| self.is_dynamic_layout_container(id))
            .map(|id| {
                self.compute_animated_layout_with_overrides(
                    id,
                    state.time_ms,
                    crate::timeline::modifiers::FrameOverridesRef::from(&state.frame_overrides.0),
                )
            })
            .unwrap_or_else(empty_layout_positions);
        let root = self.evaluate_node_transform(
            photo.source,
            state.time_ms,
            alpha,
            parent_space,
            state.scene_dimensions,
            positions.get_by_id(photo.source).copied(),
            crate::timeline::modifiers::FrameOverridesRef::from(&state.frame_overrides.0),
        );
        let mut scene = Scene::new();
        let mut out = RenderOutputs {
            scene: &mut scene,
            hit_regions: &mut Vec::new(),
            program_items: &mut None,
            filter_backend: &mut None,
        };
        self.evaluate_node_by_id(
            photo.source,
            parent_space,
            alpha,
            &positions,
            false,
            &frame,
            &mut out,
        );
        if let Some(err) = self.runtime_diagnostics().into_iter().find(|d| d.is_error()) {
            return Err(err.message);
        }
        // Keep the source's rotation and scale around its own pivot. Authored placement,
        // camera movement, and the current destination never get baked into a photograph.
        let to_reference = reference.inverse();
        let pivot = to_reference * (root.local_transform * kurbo::Point::ORIGIN);
        let to_photo = Affine::translate(-pivot.to_vec2()) * to_reference;
        VectorArtwork::from_draws(
            scene.into_draws().into_iter().map(|draw| draw.transformed(to_photo)),
        )
        .map(|ink| ink.map(Arc::new))
    }
}
