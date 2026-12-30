//! DSL built-ins and named model-face slots.
use super::{Diagnostic, Environment, Value, error};
use crate::{
    ast::{Expr, InlineItem, Property},
    timeline::EvalError,
};
use animatix_core::spatial::{SpatialRole, role_for_type};
use std::{borrow::Cow, sync::Arc};

pub(in crate::timeline) fn register(env: &mut Environment) {
    env.set(
        "face",
        Value::NativeFn(Arc::new(|args, env| {
            let [Value::ActorRef(actor), Value::Str(name)] = args else {
                return Err(EvalError::TypeMismatch(
                    "face expects a Box3D or Cylinder and face name".into(),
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
            if env.get_ref(&format!("{}.$box", actor.label())).is_none() {
                if env.get_ref(&format!("{}.$cylinder", actor.label())).is_none() {
                    return Err(EvalError::TypeMismatch(
                        "face requires a declared Box3D or Cylinder".into(),
                    ));
                }
                if !SpatialRole::Cylinder.face_slots().contains(&name.as_str()) {
                    return Err(EvalError::TypeMismatch(
                        "Cylinder has top and bottom faces".into(),
                    ));
                }
            }
            Ok(Value::ActorRef(actor.child("faces").child(name)))
        })),
    );
    env.set(
        "ortho",
        Value::NativeFn(Arc::new(|args, _| {
            let [a, p] = args else {
                return Err(EvalError::TypeMismatch(
                    "ortho expects azimuth_deg and pitch_deg".into(),
                ));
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
}

fn camera_angles(azimuth: &Value, pitch: &Value) -> Result<[f64; 2], EvalError> {
    let angle = |v: &Value| match v {
        Value::Num(n) if n.is_finite() => Ok(*n),
        Value::Null => Ok(0.),
        _ => Err(EvalError::TypeMismatch("camera angles must be finite".into())),
    };
    let pitch = angle(pitch)?;
    if pitch.abs() > 90. {
        return Err(EvalError::TypeMismatch("pitch_deg must be within -90..90".into()));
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
    let faces = role_for_type(ty).face_slots();
    if faces.is_empty() {
        return Cow::Borrowed(items);
    }
    let mut artwork = std::collections::HashMap::new();
    for item in items {
        if let InlineItem::SlotFill { slot, items } = item
            && faces.contains(&slot.as_str())
            && artwork.insert(slot.as_str(), items.as_slice()).is_none()
        {
            continue;
        }
        diag.push(error(label, format!("{ty} expects each supported face slot at most once")));
    }
    if !synthesize_empty && artwork.is_empty() {
        return Cow::Borrowed(&[]);
    }
    let children = faces
        .iter()
        .filter_map(|&slot| {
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
        })
        .collect();
    Cow::Owned(children)
}
