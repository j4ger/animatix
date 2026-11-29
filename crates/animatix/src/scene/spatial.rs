//! Device-independent projected geometry for the opaque depth pass.
use super::{Draw, Scene};
use kurbo::{Affine, Rect};

/// One camera-facing box face or analytic sphere impostor. Corners are in
/// canvas coordinates with increasing Z towards the viewer, in TL, TR, BL, BR order.
#[derive(Clone, PartialEq)]
pub struct SpatialPatch {
    /// Projected vertices in triangle strip order.
    pub corners: [[f64; 3]; 4],
    /// Opaque surface paint, already shaded for flat faces.
    pub color: [f32; 4],
    /// Positive for a sphere. UV spans its projected diameter in camera space.
    pub radius: f32,
    /// Camera-space direction of illumination. None requests flat shading.
    pub light: Option<[f32; 3]>,
    /// Mounted paint composited over the face color.
    pub artwork: Option<FaceArtwork>,
}

/// Face-local artwork in its own pixel grid. Camera motion reuses the texture.
#[derive(Clone, PartialEq)]
pub struct FaceArtwork {
    /// Vector paints expressed in face-local coordinates.
    pub scene: Scene,
    /// Logical rectangle covered by the texture.
    pub bounds: Rect,
    /// Requested pixel dimensions before geometry supersampling.
    pub size: [u32; 2],
}

/// Cropped, depth-tested space at the requested sampling density.
#[derive(Clone, PartialEq)]
pub struct SpatialLayer {
    /// Logical rectangle covered by the texture.
    pub bounds: Rect,
    /// Requested pixel dimensions before geometry supersampling.
    pub size: [u32; 2],
    /// Primitives in author order for equal depth.
    pub patches: Vec<SpatialPatch>,
}

impl Scene {
    pub(crate) fn face_local_ink(&self, inverse: Affine) -> Option<Self> {
        let mut scene = Scene::new();
        scene.append(self, Some(inverse));
        // Strip round-off in inverse(camera) * camera. Keep changes many
        // orders of magnitude smaller than one texel outside the cache key.
        for draw in &mut scene.draws {
            let transform = match draw {
                Draw::Fill { transform, .. }
                | Draw::Stroke { transform, .. }
                | Draw::Push { transform, .. }
                | Draw::Glyphs { transform, .. }
                | Draw::BlurredRect { transform, .. } => transform,
                Draw::Pop => continue,
                _ => return None,
            };
            *transform = Affine::new(transform.as_coeffs().map(|v| (v * 1e9).round() / 1e9));
        }
        Some(scene)
    }
}
