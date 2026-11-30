//! Shared transition passes for Web playback, Studio, and native export.

use super::*;

use crate::frame_gpu::TransitionFrame;

/// A single sampled transition: suppress matched actors on both sides and
/// composite their interpolated artwork above the two blended scene textures.
pub struct TransitionPlan<'a> {
    shared: SharedActorPlan,
    items: Vec<FlipItem>,
    progress: f32,
    id: &'a str,
    easing: Easing,
}

impl<'a> TransitionPlan<'a> {
    pub fn new(
        from: (&Timeline, f64),
        to: (&Timeline, f64),
        dimensions: SceneDimensions,
        debug: DebugRenderOptions,
        progress: f32,
        id: &'a str,
        easing: Easing,
    ) -> Self {
        let shared = plan_shared_actors(from.0, from.1, to.0, to.1);
        let items = collect_flip_pairs(&shared, from.0, from.1, to.0, to.1, dimensions, debug);
        Self {
            shared,
            items,
            progress,
            id,
            easing,
        }
    }

    pub fn suppressed_from(&self) -> &[String] {
        &self.shared.suppressed_from
    }

    pub fn suppressed_to(&self) -> &[String] {
        &self.shared.suppressed_to
    }

    /// World-space picking regions for the floating overlay. The outgoing
    /// scene owns the selection until the composition leaves the blend.
    pub fn overlay_hit_regions(&self) -> impl Iterator<Item = (String, kurbo::Rect)> + '_ {
        let p = f64::from(animatix::easing::apply_easing(self.progress, self.easing));
        self.items.iter().filter_map(move |item| {
            let (from, to) = item.pick_bounds?;
            let mix = |a, b| (1.0 - p) * a + p * b;
            Some((
                item.from.label.clone(),
                kurbo::Rect::new(
                    mix(from.x0, to.x0),
                    mix(from.y0, to.y0),
                    mix(from.x1, to.x1),
                    mix(from.y1, to.y1),
                ),
            ))
        })
    }

    /// Build a logical overlay for the frame; audit-only omissions do not
    /// alter which actors are suppressed in the source scenes.
    pub fn overlay(&mut self, omit: (&[&str], &[&str])) -> Option<animatix::scene::Scene> {
        if !omit.0.is_empty() || !omit.1.is_empty() {
            self.items.retain(|pair| !pair.is_omitted(omit.0, omit.1));
        }
        (!self.items.is_empty())
            .then(|| encode_flip_overlay(&self.items, self.progress, self.easing))
    }

    /// Bind a sampled transition to host-owned textures for batched GPU encoding.
    pub fn frame<'frame>(
        &'frame self,
        from: &'frame wgpu::TextureView,
        to: &'frame wgpu::TextureView,
        output: &'frame wgpu::TextureView,
        overlay: Option<(&'frame animatix::scene::Scene, kurbo::Affine)>,
    ) -> TransitionFrame<'frame> {
        TransitionFrame {
            from,
            to,
            output,
            progress: self.progress,
            id: self.id,
            easing: self.easing,
            overlay,
        }
    }
}
