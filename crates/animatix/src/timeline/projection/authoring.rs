//! DSL built-ins and named model-face slots.
use super::{Diagnostic, Environment, Value, error};
use crate::{
    ast::{Expr, InlineItem, Property},
    timeline::EvalError,
};
use animatix_core::spatial::role_for_type;
use std::{borrow::Cow, sync::Arc};

pub(in crate::timeline) fn register(env: &mut Environment) {
    env.set(
        "face",
        Value::NativeFn(Arc::new(|args, env| {
            let [Value::ActorRef(actor), Value::Str(name)] = args else {
                return Err(EvalError::TypeMismatch(
                    "face expects a solid with face slots and a face name".into(),
                ));
            };
            if env.is_frame_phase() {
                return actor
                    .child_resolved("faces")
                    .filter(|namespace| namespace.entity_id().is_none())
                    .and_then(|faces| faces.child_resolved(name))
                    .map(Value::ActorRef)
                    .ok_or_else(|| EvalError::TypeMismatch("unknown face for this solid".into()));
            }
            if !animatix_core::spatial::FACES.contains(&name.as_str()) {
                return Err(EvalError::TypeMismatch("unknown face".into()));
            }
            let Some(role) = env
                .spatial_face_solids
                .as_deref()
                .and_then(|solids| solids.get(actor.label()).copied())
            else {
                return Err(EvalError::TypeMismatch(
                    "face requires a declared solid with face slots".into(),
                ));
            };
            if !role.face_slots().contains(&name.as_str()) {
                return Err(EvalError::TypeMismatch(format!(
                    "unknown face '{name}' for this solid; valid faces: {}",
                    role.face_slots().join(", ")
                )));
            }
            Ok(Value::ActorRef(actor.child("faces").child(name)))
        })),
    );
    env.set(
        "ortho",
        Value::NativeFn(Arc::new(|args, _| {
            let [a, p] = args else {
                return Err(EvalError::TypeMismatch("ortho expects azimuth and pitch".into()));
            };
            Ok(Value::Vec2(camera_angles(a, p)?))
        })),
    );
    env.set(
        "perspective",
        Value::NativeFn(Arc::new(|args, _| {
            let [a, p, Value::Num(distance)] = args else {
                return Err(EvalError::TypeMismatch(
                    "perspective expects a positive distance".into(),
                ));
            };
            let [azimuth, pitch] = camera_angles(a, p)?;
            if super::view::inverse_distance(*distance).is_none() {
                return Err(EvalError::TypeMismatch(
                    "perspective distance must be positive and finite".into(),
                ));
            }
            Ok(Value::Vec3([azimuth, pitch, *distance]))
        })),
    );
    env.set(
        "axis",
        Value::NativeFn(Arc::new(|args, _| {
            let [Value::Vec3([ax, ay, az]), Value::Num(angle)] = args else {
                return Err(EvalError::TypeMismatch(
                    "axis expects a Vec3 direction and an angle in radians".into(),
                ));
            };
            let len = (ax * ax + ay * ay + az * az).sqrt();
            if !len.is_finite() || len <= 1e-12 {
                return Err(EvalError::TypeMismatch(
                    "axis direction must be finite and non-zero".into(),
                ));
            }
            if !angle.is_finite() {
                return Err(EvalError::TypeMismatch("axis angle must be finite".into()));
            }
            Ok(Value::Vec3(axis_angle_to_euler([ax / len, ay / len, az / len], *angle)))
        })),
    );
}

/// Convert unit axis `k` and angle `theta` (radians) to Euler XYZ `[rx, ry, rz]`
/// matching `Pose::rigid`'s `R = Rz(rz) * Ry(ry) * Rx(rx)` convention.
fn axis_angle_to_euler([kx, ky, kz]: [f64; 3], theta: f64) -> [f64; 3] {
    let (s, c) = theta.sin_cos();
    let t = 1.0 - c;
    let u = [t * kx * kx + c, t * kx * ky + s * kz, t * kx * kz - s * ky];
    let v = [t * kx * ky - s * kz, t * ky * ky + c, t * ky * kz + s * kx];
    let n_z = t * kz * kz + c;
    let sy = (-u[2]).clamp(-1.0, 1.0);
    let ry = sy.asin();
    if ry.cos().abs() > 1e-6 {
        let rx = v[2].atan2(n_z);
        let rz = u[1].atan2(u[0]);
        [rx, ry, rz]
    } else {
        let rz = (-v[0]).atan2(v[1]);
        [0.0, ry, rz]
    }
}

fn camera_angles(azimuth: &Value, pitch: &Value) -> Result<[f64; 2], EvalError> {
    let angle = |v: &Value| match v {
        Value::Num(n) if n.is_finite() => Ok(*n),
        Value::Null => Ok(0.),
        _ => Err(EvalError::TypeMismatch("camera angles must be finite".into())),
    };
    let pitch = angle(pitch)?;
    if pitch.abs() > std::f64::consts::FRAC_PI_2 + 1e-6 {
        return Err(EvalError::TypeMismatch(
            "pitch must be within -90deg..90deg (-pi/2..pi/2)".into(),
        ));
    }
    Ok([angle(azimuth)?, pitch])
}

/// Width and height of a drawing surface, measured along its own axes.
pub(in crate::timeline) fn face_size(face: &str, [width, depth, height]: [f64; 3]) -> [f64; 2] {
    match face {
        "front" | "back" => [width, height],
        "right" | "left" => [depth, height],
        _ => [width, depth],
    }
}
pub(in crate::timeline) fn face_slots<'a>(
    ty: &str,
    label: &str,
    items: &'a [InlineItem],
    dimensions: Option<[f64; 3]>,
    synthesize_empty: bool,
    diag: &mut Vec<Diagnostic>,
) -> Cow<'a, [InlineItem]> {
    let role = role_for_type(ty);
    let faces = role.face_slots();
    if faces.is_empty() {
        return Cow::Borrowed(items);
    }
    let allow_default = role.allows_default_children_with_face_slots();
    let mut artwork = std::collections::HashMap::new();
    let mut defaults = Vec::new();
    for item in items {
        if let InlineItem::SlotFill { slot, items, .. } = item {
            if faces.contains(&slot.as_str())
                && artwork.insert(slot.as_str(), items.as_slice()).is_none()
            {
                continue;
            }
            diag.push(error(label, format!("{ty} expects each supported face slot at most once")));
        } else if allow_default {
            defaults.push(item.clone());
        } else {
            diag.push(error(label, format!("{ty} expects each supported face slot at most once")));
        }
    }
    if !synthesize_empty && artwork.is_empty() {
        return if allow_default {
            Cow::Owned(defaults)
        } else {
            Cow::Borrowed(&[])
        };
    }
    let mut children = defaults;
    children.extend(faces.iter().filter_map(|&slot| {
        let slot_children = artwork.remove(slot);
        if !synthesize_empty && slot_children.is_none() {
            return None;
        }
        let [width, height] = face_size(slot, dimensions.unwrap_or([1.; 3]));
        Some(InlineItem::Labeled {
            span: None,
            label: format!("{label}.faces.{slot}"),
            array_index: None,
            ty: "Plane".into(),
            positional_args: vec![],
            props: vec![
                Property::new("mount", Expr::Str(slot.into())),
                Property::new("size", Expr::Tuple(vec![Expr::Num(width), Expr::Num(height)])),
                Property::new("double_sided", Expr::Bool(false)),
            ],
            modifiers: vec![],
            children: slot_children.unwrap_or_default().to_vec(),
        })
    }));
    Cow::Owned(children)
}
