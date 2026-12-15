//! The scene camera: one keyframable transform applied to every root node.
//!
//! `camera` is a reserved assignment target rather than an actor: it owns no
//! track, draws nothing and takes part in no hit region. Writing it is how a
//! scene pans, zooms and turns:
//!
//! ```amx
//! #0.5s
//! camera.zoom = 1.6 [800ms, ease: expo-out]
//! camera.at = (60, -20) [800ms]
//! always { camera.at = (noise(t * 1.7) * 6.0, noise(t * 2.3, 9.0) * 6.0) }
//! ```
//!
//! `zoom` and `rotation` act about the scene center; `at` is a pan in screen
//! pixels. The transform composes *outside* every node, so it carries
//! scene-anchored actors too — a camera move is the whole plate moving, which
//! is what a real camera does. The background fill stays un-camerad, and the
//! static-subtree cache can reuse fixed HUDs and held camera poses.
//!
//! The per-axis tracks are optional, so a scene that never addresses `camera`
//! samples three empty tracks and an identity affine once per frame.

pub(crate) mod follow;
pub(crate) mod group;
pub(crate) mod smoothing;

use kurbo::{Affine, Point, Rect, Vec2};

use crate::timeline::property_engine::{PropertyValue, write_f32, write_vec2};
use crate::timeline::{Easing, PropertyTrack, SceneDimensions, TrackAccessor, Value};

/// The reserved assignment target that addresses the camera.
///
/// Declared in `animatix-core` because the parser's label check runs above the
/// engine and has to agree with this one.
pub(crate) const CAMERA_TARGET: &str = animatix_core::property::CAMERA_TARGET;

/// The camera's three axes, as keyframe tracks like any actor property.
#[derive(Clone, Debug, Default)]
pub struct Camera {
    pub(super) follows: follow::FollowShots,
    pending: Vec<CameraCue>,
    pan: Option<PropertyTrack<[f32; 2]>>,
    zoom: Option<PropertyTrack<f32>>,
    spin: Option<PropertyTrack<f32>>,
}

/// From the first focus onward, preserve author order until live geometry is available.
#[derive(Clone, Debug)]
struct CameraCue {
    start: u64,
    end: u64,
    easing: Easing,
    action: CameraAction,
}

#[derive(Clone, Debug)]
enum CameraAction {
    Focus(super::EntityId, f64),
    Axis(String, Value),
}

/// Names that address each axis, so `camera.at`, `camera.position` and
/// `camera.pan` are the same write.
const PAN_KEYS: [&str; 3] = ["at", "position", "pan"];
const ZOOM_KEYS: [&str; 2] = ["zoom", "scale"];
const SPIN_KEYS: [&str; 2] = ["rotation", "spin"];

const FOCUS_KEYS: [&str; 2] = ["focus", "focus_on"];

pub(crate) fn is_pan(property: &str) -> bool {
    PAN_KEYS.contains(&property)
}

pub(crate) fn is_zoom(property: &str) -> bool {
    ZOOM_KEYS.contains(&property)
}

pub(crate) fn is_spin(property: &str) -> bool {
    SPIN_KEYS.contains(&property)
}

pub(crate) fn is_focus(property: &str) -> bool {
    FOCUS_KEYS.contains(&property)
}

/// True for the properties a camera accepts.
pub(crate) fn is_camera_property(property: &str) -> bool {
    is_pan(property) || is_zoom(property) || is_spin(property) || is_focus(property)
}

/// The names of the properties a camera accepts, for diagnostics.
pub(crate) const CAMERA_PROPERTIES: &str =
    "at / position / pan, zoom / scale, rotation / spin, focus / focus_on, follow, frame";

/// Resolve focus and group padding against the actual scene, once at build time.
pub(super) fn framing_padding(
    modifiers: &[crate::ast::Modifier],
    env: &super::Environment,
    dims: SceneDimensions,
) -> Result<f64, &'static str> {
    let short_side = f64::from(dims.width.min(dims.height));
    let Some(modifier) = modifiers.iter().rfind(|m| m.name.as_deref() == Some("padding")) else {
        return Ok(40_f64.min((short_side - 1.).max(0.) / 2.));
    };
    match super::evaluate_expr(&modifier.value, env) {
        Ok(Value::Num(v)) if v >= 0. && 2. * v < short_side => Ok(v),
        _ => Err("padding must be nonnegative and leave a positive viewport"),
    }
}

fn override_vec2(
    overrides: Option<crate::timeline::modifier_runtime::ir::NodeOverrides<'_>>,
    keys: &[&str],
) -> Option<[f32; 2]> {
    let ov = overrides?;
    let value = keys.iter().find_map(|key| ov.get(key))?;
    if let Some(v) = value.to_f32_vec2() {
        Some(v)
    } else {
        tracing::debug!("camera: override is not a (x, y) pair: {value:?}");
        None
    }
}

fn override_num(
    overrides: Option<crate::timeline::modifier_runtime::ir::NodeOverrides<'_>>,
    keys: &[&str],
) -> Option<f32> {
    let ov = overrides?;
    let value = keys.iter().find_map(|key| ov.get(key))?;
    match value {
        Value::Num(n) => Some(*n as f32),
        other => {
            tracing::debug!("camera: override is not a number: {other:?}");
            None
        },
    }
}

/// Sample once, retaining the authored angle (including multiple turns) for depth layers.
#[derive(Clone, Copy)]
pub(crate) struct CameraFrame {
    center: Point,
    pan: Vec2,
    zoom: f64,
    spin: f64,
    pub(crate) full: Affine,
}

fn centered_affine(center: Point, pan: Vec2, zoom: f64, spin: f64) -> Affine {
    Affine::translate(center.to_vec2() + pan)
        * Affine::rotate(spin)
        * Affine::scale(zoom)
        * Affine::translate(-center.to_vec2())
}

impl CameraFrame {
    pub(super) fn tracking_pan(
        self,
        target: Point,
        anchor: Point,
        weight: f64,
        strength: f64,
    ) -> Vec2 {
        let delta = framing_pan(
            self.center,
            target,
            anchor,
            1.0 + weight * (self.zoom - 1.0),
            weight * self.spin,
        );
        self.pan + delta * (strength / weight)
    }

    pub(super) fn authored_offset(self, weight: f64) -> Vec2 {
        self.pan * weight
    }

    pub(super) fn rotation(self) -> Affine {
        Affine::rotate(self.spin)
    }

    /// Bounds are in rotated scene coordinates, before zoom and translation.
    pub(super) fn fit_group(
        self,
        bounds: Rect,
        dims: SceneDimensions,
        padding: f64,
        max_zoom: f64,
        strength: f64,
    ) -> (Vec2, f64) {
        let fit = |span: f64, available: u32| {
            if span <= f64::EPSILON {
                max_zoom
            } else {
                (f64::from(available) - 2.0 * padding).max(1.0) / span
            }
        };
        let goal = max_zoom
            .min(fit(bounds.width(), dims.width))
            .min(fit(bounds.height(), dims.height));
        let zoom = self.zoom + (goal - self.zoom) * strength;
        let center = self.rotation().inverse() * bounds.center();
        let locked = framing_pan(self.center, center, self.center, zoom, self.spin);
        (self.pan + (locked - self.pan) * strength, zoom)
    }

    pub(crate) fn for_layer(self, weight: f64) -> Affine {
        if weight == 0.0 {
            Affine::IDENTITY
        } else if weight == 1.0 {
            self.full
        } else {
            centered_affine(
                self.center,
                weight * self.pan,
                1.0 + weight * (self.zoom - 1.0),
                weight * self.spin,
            )
        }
    }
}

fn viewport_center(dimensions: SceneDimensions) -> Point {
    Point::new(f64::from(dimensions.width) / 2.0, f64::from(dimensions.height) / 2.0)
}

/// The screen-space translation that places a scene point at the chosen anchor.
fn framing_pan(center: Point, target: Point, anchor: Point, zoom: f64, spin: f64) -> Vec2 {
    anchor - (centered_affine(center, Vec2::ZERO, zoom, spin) * target)
}

impl Camera {
    /// True once any axis has been written by a keyframe assignment.
    ///
    /// `always`-block writes do not appear here — they never touch these tracks
    /// — so the frame-path gate additionally consults the modifier statements
    /// (see `Timeline::refresh_camera_used`).
    pub(crate) fn is_authored(&self) -> bool {
        self.pan.is_some()
            || self.zoom.is_some()
            || self.spin.is_some()
            || self.follows.end().is_some()
    }

    pub(super) fn queue_focus(
        &mut self,
        id: super::EntityId,
        padding: f64,
        start: u64,
        end: u64,
        easing: Easing,
    ) {
        self.pending.push(CameraCue {
            start,
            end,
            easing,
            action: CameraAction::Focus(id, padding),
        });
    }

    /// Apply a `camera.<property> = value` write to its axis.
    ///
    /// `false` means the property is not a camera axis, or the value is not the
    /// shape that axis takes; the caller reports both.
    pub(crate) fn assign(
        &mut self,
        property: &str,
        value: &Value,
        t_start_ms: u64,
        t_end_ms: u64,
        easing: Easing,
    ) -> bool {
        if !self.pending.is_empty() {
            let valid = (is_pan(property) && matches!(value, Value::Vec2(_)))
                || ((is_zoom(property) || is_spin(property)) && matches!(value, Value::Num(_)));
            if valid {
                self.pending.push(CameraCue {
                    start: t_start_ms,
                    end: t_end_ms,
                    easing,
                    action: CameraAction::Axis(property.into(), value.clone()),
                });
            }
            return valid;
        }
        let has_duration = t_end_ms > t_start_ms;
        let has_delay = t_start_ms > 0 && !has_duration;
        if is_pan(property) {
            let Value::Vec2([x, y]) = value else {
                return false;
            };
            write_vec2(
                &mut self.pan,
                PropertyValue::Vec2([*x as f32, *y as f32]),
                t_start_ms,
                t_end_ms,
                easing,
                [0.0, 0.0],
                has_duration,
                has_delay,
            );
            true
        } else if is_zoom(property) {
            let Value::Num(zoom) = value else {
                return false;
            };
            // A delayed first write preserves the value in effect before its
            // stamp, and for a track that does not exist yet the write helpers
            // fall back to `T::default()` — `0.0` for zoom, which collapsed the
            // whole scene to its center point until the stamp arrived. Camera
            // axes have no declaration to seed their tracks, so the identity is
            // stated here. `pan` and `spin` need no such seeding: their
            // identity is `0.0`, which is what the fallback already yields.
            self.zoom.ensure(1.0);
            write_f32(
                &mut self.zoom,
                PropertyValue::F32(*zoom as f32),
                t_start_ms,
                t_end_ms,
                easing,
                1.0,
                has_duration,
                has_delay,
            );
            true
        } else if is_spin(property) {
            let Value::Num(spin) = value else {
                return false;
            };
            write_f32(
                &mut self.spin,
                PropertyValue::F32(*spin as f32),
                t_start_ms,
                t_end_ms,
                easing,
                0.0,
                has_duration,
                has_delay,
            );
            true
        } else {
            false
        }
    }

    /// Access the pan track if authored.
    #[cfg(test)]
    pub fn pan(&self) -> Option<&PropertyTrack<[f32; 2]>> {
        self.pan.as_ref()
    }

    /// Access the zoom track if authored.
    #[cfg(test)]
    pub fn zoom(&self) -> Option<&PropertyTrack<f32>> {
        self.zoom.as_ref()
    }

    /// The value each axis holds at `time_ms`, identity where unwritten.
    ///
    /// This is what a scene hands to its successor by `persist camera`; an
    /// `always`-driven axis is deliberately not included, because its value is
    /// per-frame state that no track holds (see `Timeline::refresh_camera_used`
    /// for the same distinction).
    pub fn values_at(&self, time_ms: u64) -> ([f32; 2], f32, f32) {
        // `TrackAccessor` is implemented on the `Option`, so an axis that was
        // never written answers with its identity.
        (
            self.pan.get(time_ms, [0.0, 0.0]),
            self.zoom.get(time_ms, 1.0),
            self.spin.get(time_ms, 0.0),
        )
    }

    /// Start this camera from a value another scene ended on.
    ///
    /// Written as the `time_ms` stamp rather than t=0 so the receiving scene's
    /// own authored writes still win from their own stamps onward; identity
    /// axes are skipped, which keeps a scene that only ever inherited an
    /// identity camera out of the frame path entirely.
    pub(crate) fn seed_from(&mut self, pan: [f32; 2], zoom: f32, spin: f32, time_ms: u64) {
        if pan != [0.0, 0.0] {
            self.pan.ensure([0.0, 0.0]).add_keyframe(time_ms, pan, Easing::Linear);
        }
        if zoom != 1.0 {
            self.zoom.ensure(1.0).add_keyframe(time_ms, zoom, Easing::Linear);
        }
        if spin != 0.0 {
            self.spin.ensure(0.0).add_keyframe(time_ms, spin, Easing::Linear);
        }
    }

    /// The last stamp any axis carries, in ms.
    ///
    /// `Timeline::duration_seconds()` walks keyframe times to find the content
    /// end, and the camera lives outside `tracks` — so without this a scene whose
    /// only motion is a camera move measures zero length and stops at frame 0.
    pub(crate) fn max_keyframe_time_ms(&self) -> u64 {
        self.pan
            .last_time()
            .into_iter()
            .chain(self.zoom.last_time())
            .chain(self.spin.last_time())
            .chain(self.follows.end())
            .chain(self.pending.iter().map(|cue| cue.end))
            .max()
            .unwrap_or(0)
    }

    /// The three axes sampled at two times, for the loop-seam check.
    ///
    /// Camera axes live outside `Timeline::tracks`, so the `seamless_loop` lint
    /// cannot see them by walking actors — and a scene that ends pushed in and
    /// restarts unzoomed jumps at every seam like any other un-wrapped value.
    /// Identity values match [`Camera::sample`]'s fallbacks, so an axis that was
    /// never written wraps trivially.
    pub(crate) fn seam_pairs(
        &self,
        first_ms: u64,
        last_ms: u64,
    ) -> [(&'static str, PropertyValue, PropertyValue); 3] {
        [
            (
                "camera.at",
                PropertyValue::Vec2(self.pan.get(first_ms, [0.0, 0.0])),
                PropertyValue::Vec2(self.pan.get(last_ms, [0.0, 0.0])),
            ),
            (
                "camera.zoom",
                PropertyValue::F32(self.zoom.get(first_ms, 1.0)),
                PropertyValue::F32(self.zoom.get(last_ms, 1.0)),
            ),
            (
                "camera.rotation",
                PropertyValue::F32(self.spin.get(first_ms, 0.0)),
                PropertyValue::F32(self.spin.get(last_ms, 0.0)),
            ),
        ]
    }

    /// The frame's camera transform, in screen space.
    pub(crate) fn sample(
        &self,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: Option<crate::timeline::modifier_runtime::ir::NodeOverrides<'_>>,
    ) -> CameraFrame {
        let pan = override_vec2(overrides, &PAN_KEYS)
            .unwrap_or_else(|| self.pan.get(time_ms, [0.0, 0.0]));
        let zoom =
            override_num(overrides, &ZOOM_KEYS).unwrap_or_else(|| self.zoom.get(time_ms, 1.0));
        let spin =
            override_num(overrides, &SPIN_KEYS).unwrap_or_else(|| self.spin.get(time_ms, 0.0));
        let center = viewport_center(scene_dimensions);
        let pan = Vec2::new(f64::from(pan[0]), f64::from(pan[1]));
        let zoom = f64::from(zoom);
        let spin = f64::from(spin);
        CameraFrame {
            center,
            pan,
            zoom,
            spin,
            full: centered_affine(center, pan, zoom, spin),
        }
    }

    #[cfg(test)]
    pub(crate) fn affine(
        &self,
        time_ms: u64,
        dims: SceneDimensions,
        overrides: Option<crate::timeline::modifier_runtime::ir::NodeOverrides<'_>>,
    ) -> Affine {
        self.sample(time_ms, dims, overrides).full
    }

    pub(crate) fn fit_bounds(
        &self,
        bounds: Rect,
        dims: SceneDimensions,
        padding: f64,
        end_ms: u64,
        weight: f64,
    ) -> (Vec2, f64) {
        let spin = weight * f64::from(self.spin.get(end_ms, 0.0));
        let turned = Affine::rotate(spin).transform_rect_bbox(bounds);
        let fit = ((f64::from(dims.width) - 2.0 * padding) / turned.width().max(1.0))
            .min((f64::from(dims.height) - 2.0 * padding) / turned.height().max(1.0));
        let zoom = (1.0 + (fit - 1.0) / weight).clamp(0.1, 10.0);
        let center = viewport_center(dims);
        let pan = framing_pan(center, bounds.center(), center, 1.0 + weight * (zoom - 1.0), spin);
        (pan / weight, zoom)
    }
}

impl super::Timeline {
    pub(super) fn resolve_focus_cues(
        &mut self,
        diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
    ) {
        let dims = self.canvas_dimensions();
        for cue in std::mem::take(&mut self.camera.pending) {
            match cue.action {
                CameraAction::Axis(property, value) => {
                    self.camera.assign(&property, &value, cue.start, cue.end, cue.easing);
                },
                CameraAction::Focus(id, padding) => match self.focus_bounds(id, cue.start, dims) {
                    Ok(bounds) => {
                        let (pan, zoom) = self.camera.fit_bounds(
                            bounds,
                            dims,
                            padding,
                            cue.end,
                            self.camera_weight(id),
                        );
                        self.camera.assign(
                            "pan",
                            &Value::Vec2([pan.x, pan.y]),
                            cue.start,
                            cue.end,
                            cue.easing,
                        );
                        self.camera.assign(
                            "zoom",
                            &Value::Num(zoom),
                            cue.start,
                            cue.end,
                            cue.easing,
                        );
                    },
                    Err(reason) => {
                        use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
                        let label = self.world.label(id).unwrap_or_default();
                        diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::InvalidPropertyValue,
                                DiagnosticPhase::Build,
                                format!("Cannot focus '{label}' at {} ms: {reason}", cue.start),
                            )
                            .with_subject("camera.focus"),
                        );
                    },
                },
            }
        }
    }

    fn focus_bounds(
        &self,
        id: super::EntityId,
        time: u64,
        dims: SceneDimensions,
    ) -> Result<Rect, String> {
        let mut overrides = super::modifier_runtime::ir::FrameOverrides::default();
        let mut env = self
            .needs_frame_env()
            .then(|| self.build_frame_env_internal(time, dims, &Default::default()));
        if let Some(env) = &mut env {
            for program in &self.modifier_programs {
                self.apply_modifier_program_into(program, time, dims, env, &mut overrides)
                    .map_err(|e| e.to_string())?;
            }
        }
        let mut frame = Self::point_query_frame(
            time,
            dims,
            super::modifier_runtime::ir::FrameOverridesRef::from(&overrides),
        );
        frame.frame_env = env.as_ref();
        self.actor_point_geometry(id, &frame, false)
            .map(|(bounds, _)| bounds)
            .ok_or_else(|| "target has no layout bounds".into())
    }
}
