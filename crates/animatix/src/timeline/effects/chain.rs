//! Renderer-facing effect-chain types and the compositing backend boundary.

use super::{EffectId, EffectParams};
use crate::timeline::SceneDimensions;
use crate::timeline::image::SceneImage;

/// A deferred backdrop-blur pass.
#[derive(Clone, PartialEq)]
pub struct PendingBackdrop {
    /// The area to read from and blur, in render-target pixels. Padded by the
    /// chain's support so the blur samples real pixels at the panel's edge.
    pub region: EffectRegion,
    /// The panel's own rect, in render-target pixels — what is composited back,
    /// clipped to `corner_radius`.
    pub clip: EffectRegion,
    /// The chain to run over the copied pixels — a `Blur` in practice.
    pub chain: EffectChain,
    /// Corner radius to clip the composited result to.
    pub corner_radius: f32,
    /// Opacity to apply during compositing.
    pub alpha: f32,
    /// Optional enclosing vector or soft/matte region masks from outer `Mask` containers.
    pub masks: Vec<crate::scene::MaskSpec>,
}

/// One resolved effect in a chain.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectInstance {
    /// Which effect to run.
    pub id: EffectId,
    /// Whether the instance is enabled this frame.
    pub enabled: bool,
    /// Resolved parameters.
    pub params: EffectParams,
}

/// An ordered list of effects to apply to a compositing scope.
#[derive(Clone, Debug, Default)]
pub struct EffectChain {
    /// Active instances, in application order.
    pub instances: Vec<EffectInstance>,
    /// Timeline time in milliseconds, supplied to shaders as `time_ms`.
    pub time_ms: f32,
    /// Scene-relative overrides, indexed by active instance and uniform parameter.
    pub point_centers: Vec<(usize, usize, super::PointSample)>,
}

impl PartialEq for EffectChain {
    fn eq(&self, other: &Self) -> bool {
        self.instances == other.instances
            && self.point_centers == other.point_centers
            && self.time_frame() == other.time_frame()
    }
}

impl EffectChain {
    /// Returns `true` if any enabled effect instance in this chain reads `time_ms`.
    pub fn uses_time_ms(&self) -> bool {
        self.instances.iter().any(|instance| {
            instance.enabled
                && animatix_core::builtins::effect(&instance.id)
                    .is_some_and(|effect| effect.uses_time_ms(&instance.params))
        })
    }

    /// Quantized 60fps grain frame (`(time_ms * 0.06).floor() as u32`) when any
    /// enabled stage reads `time_ms`, or `None` when the chain is time-independent.
    pub fn time_frame(&self) -> Option<u32> {
        self.uses_time_ms().then(|| {
            if self.time_ms.is_finite() && self.time_ms > 0.0 {
                (self.time_ms * 0.06).floor() as u32
            } else {
                0
            }
        })
    }

    pub(crate) fn transform_points(&mut self, transform: kurbo::Affine) {
        for (_, _, point) in &mut self.point_centers {
            point.transform_scene(transform);
        }
    }

    pub(crate) fn normalized_region(
        &self,
        region: Option<EffectRegion>,
        canvas: SceneDimensions,
    ) -> std::borrow::Cow<'_, Self> {
        let region = region.unwrap_or(EffectRegion {
            origin: [0.0; 2],
            size: canvas,
        });
        self.normalized_points(
            kurbo::Affine::translate((-f64::from(region.origin[0]), -f64::from(region.origin[1]))),
            [region.size.width.max(1), region.size.height.max(1)],
        )
    }
    /// Convert named actor points to texture coordinates once per effect instance.
    pub fn normalized_points(
        &self,
        shifted: kurbo::Affine,
        size: [u32; 2],
    ) -> std::borrow::Cow<'_, Self> {
        if self.point_centers.is_empty() {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut chain = self.clone();
        for (stage, parameter, center) in chain.point_centers.drain(..) {
            chain.instances[stage].params.values[parameter] =
                super::EffectParamValue::Vec2(center.texture_uv(shifted, size));
        }
        std::borrow::Cow::Owned(chain)
    }
    /// `true` when no effect will run (empty or every instance disabled).
    pub fn is_empty(&self) -> bool {
        self.instances.iter().all(|instance| !instance.enabled)
    }
}

/// A region of interest for an effect scope, in scene pixels; `None` on the
/// consuming APIs means the full `dimensions`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectRegion {
    /// Top-left corner of the region in scene pixels.
    pub origin: [f32; 2],
    /// Width and height of the region in scene pixels.
    pub size: SceneDimensions,
}

/// Backend that can render a [`crate::scene::Scene`] and apply an [`EffectChain`].
/// There is no CPU fallback: an unsupported chain errors and the timeline renders
/// the children unfiltered with a diagnostic (`docs/effects.md` §5).
pub trait FilterBackend: Send {
    /// Whether effect scopes should be recorded into the device-neutral Scene
    /// instead of executed while evaluating the timeline.
    ///
    /// New renderers use this to preserve content and backdrop filters in painter
    /// order. The legacy Vello adapter leaves this disabled.
    fn records_scene_effects(&self) -> bool {
        false
    }

    /// Declare that the frame is about to be rasterized at `scale` of the
    /// scene's own resolution, so the chain can follow it.
    /// Defaults to a no-op (`1.0`); honouring it means resizing targets *and*
    /// shrinking every [`EffectParamUnit::Pixel`] by the same factor, since a
    /// blur radius is a scene-pixel distance (halving the raster doubles it).
    ///
    /// [`EffectParamUnit::Pixel`]: animatix_core::effect::EffectParamUnit::Pixel
    fn set_raster_scale(&mut self, _scale: f32) {}

    /// Render `scene` (covering `dimensions`), apply `chain`, and read the result
    /// back as a [`SceneImage`]; with `region` both input and output cover only
    /// that region (the caller composites it at `region.origin`).
    fn render_scene_to_image_gpu_filtered(
        &mut self,
        scene: &crate::scene::Scene,
        dimensions: SceneDimensions,
        region: Option<EffectRegion>,
        chain: &EffectChain,
    ) -> Result<SceneImage, String>;

    /// Render a scene with `chain` and store the result as a pending composite
    /// that blits without CPU readback; `region` restricts its extent.
    fn render_scene_to_pending_composite(
        &mut self,
        scene: &crate::scene::Scene,
        dimensions: SceneDimensions,
        region: Option<EffectRegion>,
        chain: &EffectChain,
        alpha: f32,
    ) -> Result<(), String> {
        let _ = (scene, dimensions, region, chain, alpha);
        Err("zero-readback effect compositing is not supported by this backend".to_string())
    }

    /// Queue a backdrop pass over whatever the render target holds inside
    /// `region` when the frame is drained.
    fn enqueue_backdrop(&mut self, backdrop: &PendingBackdrop) -> Result<(), String> {
        let _ = backdrop;
        Err("backdrop compositing is not supported by this backend".to_string())
    }

    /// Render `scene` into its own texture with no effect chain and queue it as
    /// a plain blit at `origin`. The "above" half of a split frame: pinned vello
    /// always clears its target, so over-drawn content cannot render in place.
    fn enqueue_scene_composite(
        &mut self,
        scene: &crate::scene::Scene,
        dimensions: SceneDimensions,
        origin: [f32; 2],
        alpha: f32,
    ) -> Result<(), String> {
        let _ = (scene, dimensions, origin, alpha);
        Err("scene compositing is not supported by this backend".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::effects::EffectParamValue;

    fn grain_chain(time_ms: f32, amount: f32, animated: bool) -> EffectChain {
        EffectChain {
            instances: vec![EffectInstance {
                id: EffectId::new("Grain"),
                enabled: true,
                params: EffectParams {
                    values: vec![
                        EffectParamValue::F32(amount),
                        EffectParamValue::F32(0.0),
                        EffectParamValue::Bool(false),
                        EffectParamValue::Bool(animated),
                        EffectParamValue::F32(1.0),
                    ],
                },
            }],
            time_ms,
            point_centers: Vec::new(),
        }
    }

    #[test]
    fn static_effects_ignore_time_ms_in_equality() {
        let blur = |time_ms| EffectChain {
            instances: vec![EffectInstance {
                id: EffectId::new("Blur"),
                enabled: true,
                params: EffectParams {
                    values: vec![EffectParamValue::F32(4.0)],
                },
            }],
            time_ms,
            point_centers: Vec::new(),
        };
        assert!(!blur(0.0).uses_time_ms());
        assert_eq!(blur(0.0), blur(500.0));

        let bloom = |time_ms| EffectChain {
            instances: vec![EffectInstance {
                id: EffectId::new("Bloom"),
                enabled: true,
                params: EffectParams {
                    values: vec![EffectParamValue::F32(0.8)],
                },
            }],
            time_ms,
            point_centers: Vec::new(),
        };
        assert!(!bloom(0.0).uses_time_ms());
        assert_eq!(bloom(12.0), bloom(999.0));
    }

    #[test]
    fn grain_equality_tracks_animated_flag_and_quantized_frame() {
        assert!(!grain_chain(0.0, 0.2, false).uses_time_ms());
        assert_eq!(grain_chain(0.0, 0.2, false), grain_chain(250.0, 0.2, false));

        // Zero amount is identity so time_ms does not affect output.
        assert!(!grain_chain(0.0, 0.0, true).uses_time_ms());
        assert_eq!(grain_chain(0.0, 0.0, true), grain_chain(250.0, 0.0, true));

        // Animated grain compares quantized 60fps frames.
        assert!(grain_chain(0.0, 0.2, true).uses_time_ms());
        assert_eq!(grain_chain(0.0, 0.2, true), grain_chain(10.0, 0.2, true));
        assert_ne!(grain_chain(0.0, 0.2, true), grain_chain(16.667, 0.2, true));
    }
}
