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

    /// Build Studio's overlay and combine approximate actor bounds in paint
    /// order. A source hidden by the compositor does not contribute bounds.
    /// The outgoing actor owns the floating overlay's pick bounds while it
    /// paints, including when its base scene itself is hidden.
    pub fn overlay_with_hit_regions(
        &self,
        mut outgoing: Vec<(String, kurbo::Rect)>,
        mut incoming: Vec<(String, kurbo::Rect)>,
    ) -> (Option<animatix::scene::Scene>, Vec<(String, kurbo::Rect)>) {
        let eased = animatix::easing::apply_easing(self.progress, self.easing);
        let (show_outgoing, show_incoming) =
            TransitionUniforms::new(eased, self.id, 1.0).visible_sources();
        if show_outgoing {
            outgoing.retain(|(label, _)| !self.suppressed_from().contains(label));
        } else {
            outgoing.clear();
        }
        if show_incoming {
            incoming.retain(|(label, _)| !self.suppressed_to().contains(label));
            outgoing.extend(incoming);
        }

        let p = f64::from(eased);
        let overlay = (!self.items.is_empty()).then(|| {
            encode_flip_overlay_observing(&self.items, self.progress, eased, |item| {
                if let Some((from, to)) = item.pick_bounds {
                    let mix = |a, b| (1.0 - p) * a + p * b;
                    outgoing.push((
                        item.from.label.clone(),
                        kurbo::Rect::new(
                            mix(from.x0, to.x0),
                            mix(from.y0, to.y0),
                            mix(from.x1, to.x1),
                            mix(from.y1, to.y1),
                        ),
                    ));
                }
            })
        });
        (overlay, outgoing)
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
