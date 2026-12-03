//! Authored values for Space3D camera tracks.
use super::{Value, finite_f32};

pub(super) const ISO: [f32; 2] = [45., 35.26439];
fn preset(s: &str) -> Option<[f32; 2]> {
    Some(match s {
        "iso" => ISO,
        "front" => [0., 0.],
        "right" => [90., 0.],
        "back" => [180., 0.],
        "left" => [-90., 0.],
        "top" => [0., 90.],
        "bottom" => [0., -90.],
        _ => return None,
    })
}
pub(super) fn inverse_distance(distance: f64) -> Option<f32> {
    let inverse = distance.recip() as f32;
    (distance > 0. && inverse > 0. && inverse.is_finite() && (distance as f32).is_finite())
        .then_some(inverse)
}

pub(super) fn view_value(value: &Value) -> Result<([f32; 2], f32), &'static str> {
    match value {
        Value::Str(name) => Ok((preset(name).ok_or("unknown view preset")?, 0.)),
        Value::Vec2([a, p]) | Value::Vec3([a, p, _]) if finite_f32(*a) && p.abs() <= 90. => {
            let inverse = if let Value::Vec3([_, _, distance]) = value {
                inverse_distance(*distance)
                    .ok_or("perspective distance must be positive and finite")?
            } else {
                0.
            };
            Ok(([*a as f32, *p as f32], inverse))
        },
        _ => {
            Err("view expects a preset, ortho(...), or perspective(...) with finite camera angles")
        },
    }
}
