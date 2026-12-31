//! Declarative local point/spot lights and Space3D atmospheric fog tracks and evaluation.
use super::math::Pose;
use super::{PropertyTrack, track};
use crate::scene::{SpatialDof, SpatialFog, SpatialPointLight};

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct FogTracks {
    pub color: PropertyTrack<[f32; 4]>,
    pub density: PropertyTrack<f32>,
    pub near: PropertyTrack<f32>,
    pub far: PropertyTrack<f32>,
}

impl FogTracks {
    pub(super) fn new() -> Self {
        Self {
            color: track([0.0; 4]),
            density: track(0.0),
            near: track(0.0),
            far: track(0.0),
        }
    }

    pub(super) fn freeze(&mut self, t: u64) {
        let c = self.color.evaluate(t);
        let d = self.density.evaluate(t);
        let n = self.near.evaluate(t);
        let f = self.far.evaluate(t);
        self.color = track(c);
        self.density = track(d);
        self.near = track(n);
        self.far = track(f);
    }

    pub(super) fn evaluate(&self, t: u64) -> SpatialFog {
        SpatialFog {
            color: self.color.evaluate(t),
            density: self.density.evaluate(t).max(0.0),
            near: self.near.evaluate(t),
            far: self.far.evaluate(t),
        }
    }

    pub(super) fn has_keyframes(&self) -> bool {
        self.color.keyframes.len() > 1
            || self.density.keyframes.len() > 1
            || self.near.keyframes.len() > 1
            || self.far.keyframes.len() > 1
    }

    pub(super) fn latest(&self) -> Option<u64> {
        [
            self.color.last_keyframe_time(),
            self.density.last_keyframe_time(),
            self.near.last_keyframe_time(),
            self.far.last_keyframe_time(),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct DofTracks {
    pub blur: PropertyTrack<f32>,
    pub focus: PropertyTrack<f32>,
    pub range: PropertyTrack<f32>,
}

impl DofTracks {
    pub(super) fn new() -> Self {
        Self {
            blur: track(0.0),
            focus: track(0.0),
            range: track(0.0),
        }
    }

    pub(super) fn freeze(&mut self, t: u64) {
        let b = self.blur.evaluate(t);
        let f = self.focus.evaluate(t);
        let r = self.range.evaluate(t);
        self.blur = track(b);
        self.focus = track(f);
        self.range = track(r);
    }

    pub(super) fn evaluate(&self, t: u64) -> SpatialDof {
        SpatialDof {
            blur: self.blur.evaluate(t).clamp(0.0, 32.0),
            focus: self.focus.evaluate(t),
            range: self.range.evaluate(t).max(0.0),
        }
    }

    pub(super) fn has_keyframes(&self) -> bool {
        self.blur.keyframes.len() > 1
            || self.focus.keyframes.len() > 1
            || self.range.keyframes.len() > 1
    }

    pub(super) fn latest(&self) -> Option<u64> {
        [
            self.blur.last_keyframe_time(),
            self.focus.last_keyframe_time(),
            self.range.last_keyframe_time(),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct NprTracks {
    pub stroke: PropertyTrack<[f32; 4]>,
    pub width: PropertyTrack<f32>,
    pub crease: PropertyTrack<f32>,
}

impl NprTracks {
    pub(super) fn new() -> Self {
        Self {
            stroke: track([0.0; 4]),
            width: track(0.0),
            crease: track(35.0_f32.to_radians()),
        }
    }

    pub(super) fn freeze(&mut self, t: u64) {
        let s = self.stroke.evaluate(t);
        let w = self.width.evaluate(t);
        let c = self.crease.evaluate(t);
        self.stroke = track(s);
        self.width = track(w);
        self.crease = track(c);
    }

    pub(super) fn evaluate(&self, t: u64) -> crate::scene::SpatialNpr {
        crate::scene::SpatialNpr {
            stroke: self.stroke.evaluate(t),
            width: self.width.evaluate(t).max(0.0),
            crease: self.crease.evaluate(t).clamp(0.0, std::f32::consts::PI),
        }
    }

    pub(super) fn has_keyframes(&self) -> bool {
        self.stroke.keyframes.len() > 1
            || self.width.keyframes.len() > 1
            || self.crease.keyframes.len() > 1
    }

    pub(super) fn latest(&self) -> Option<u64> {
        [
            self.stroke.last_keyframe_time(),
            self.width.last_keyframe_time(),
            self.crease.last_keyframe_time(),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct LocalLightTracks {
    pub direction: PropertyTrack<[f32; 3]>,
    pub cone: PropertyTrack<f32>,
    pub penumbra: PropertyTrack<f32>,
    pub intensity: PropertyTrack<f32>,
}

impl LocalLightTracks {
    pub(super) fn new() -> Self {
        Self {
            direction: track([0.0, 0.0, -1.0]),
            cone: track(0.0),
            penumbra: track(0.3),
            intensity: track(1.0),
        }
    }

    pub(super) fn freeze(&mut self, t: u64) {
        let dir = self.direction.evaluate(t);
        let cone = self.cone.evaluate(t);
        let pen = self.penumbra.evaluate(t);
        let int = self.intensity.evaluate(t);
        self.direction = track(dir);
        self.cone = track(cone);
        self.penumbra = track(pen);
        self.intensity = track(int);
    }

    pub(super) fn has_keyframes(&self) -> bool {
        self.direction.keyframes.len() > 1
            || self.cone.keyframes.len() > 1
            || self.penumbra.keyframes.len() > 1
            || self.intensity.keyframes.len() > 1
    }

    pub(super) fn latest(&self) -> Option<u64> {
        [
            self.direction.last_keyframe_time(),
            self.cone.last_keyframe_time(),
            self.penumbra.last_keyframe_time(),
            self.intensity.last_keyframe_time(),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

/// Transform a local-space direction vector by `pose` rotation basis and normalize.
pub(super) fn world_direction(pose: Pose, local_dir: [f32; 3]) -> [f32; 3] {
    let dx = f64::from(local_dir[0]);
    let dy = f64::from(local_dir[1]);
    let dz = f64::from(local_dir[2]);
    let wx = pose.u[0] * dx + pose.v[0] * dy + pose.n[0] * dz;
    let wy = pose.u[1] * dx + pose.v[1] * dy + pose.n[1] * dz;
    let wz = pose.u[2] * dx + pose.v[2] * dy + pose.n[2] * dz;
    let len = (wx * wx + wy * wy + wz * wz).sqrt();
    if len.is_finite() && len > 1e-6 {
        [(wx / len) as f32, (wy / len) as f32, (wz / len) as f32]
    } else {
        [0.0, 0.0, -1.0]
    }
}

/// Convert cone outer half-angle (radians) and penumbra (`0..=1`) into `(cos_outer, cos_inner)`.
pub(super) fn spot_cone_cosines(cone: f32, penumbra: f32) -> (f32, f32) {
    const MAX_CONE: f32 = 179.9 * std::f32::consts::PI / 180.0;
    const MIN_CONE: f32 = 0.1 * std::f32::consts::PI / 180.0;
    const CLAMP_MAX: f32 = 179.0 * std::f32::consts::PI / 180.0;
    if !cone.is_finite() || cone <= 0.0 || cone >= MAX_CONE {
        return (-2.0, -2.0);
    }
    let outer = cone.clamp(MIN_CONE, CLAMP_MAX);
    let pen = penumbra.clamp(0.0, 1.0);
    let inner = outer * (1.0 - pen);
    (outer.cos(), inner.cos())
}

/// Build a world-space [`SpatialPointLight`] from a declarative light node's posed sample.
pub(super) fn build_local_light(
    pose: Pose,
    radius: f32,
    color_srgb: [f32; 3],
    intensity: f32,
    local_dir: [f32; 3],
    cone: f32,
    penumbra: f32,
    opacity: f32,
) -> SpatialPointLight {
    let (cos_outer, cos_inner) = spot_cone_cosines(cone, penumbra);
    SpatialPointLight {
        position: pose.o.map(|v| v as f32),
        radius: radius.max(0.0),
        color: color_srgb,
        intensity: (intensity * opacity).max(0.0),
        direction: world_direction(pose, local_dir),
        cos_outer,
        cos_inner,
    }
}

/// Append `light` into the first free slot up to 4 total lights.
pub(super) fn push_local_light(slots: &mut [SpatialPointLight; 4], light: SpatialPointLight) {
    if !light.is_active() {
        return;
    }
    if let Some(slot) = slots.iter_mut().find(|s| !s.is_active()) {
        *slot = light;
    }
}
