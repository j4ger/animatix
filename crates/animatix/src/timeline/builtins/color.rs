use std::sync::Arc;

use super::{Environment, EvalError, Value, expect_arg_count, expect_num};

fn hsv_to_rgb(h: f64, s: f64, v: f64) -> [f64; 3] {
    if s <= 0.0 {
        return [v, v, v];
    }

    let h = h.rem_euclid(360.0) / 60.0;
    let i = h.floor() as i32;
    let f = h - i as f64;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));

    match i {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [f64; 3] {
    if s <= 0.0 {
        return [l, l, l];
    }

    let h = h.rem_euclid(360.0) / 360.0;

    fn hue_to_rgb(p: f64, q: f64, mut t: f64) -> f64 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * t;
        }
        if t < 1.0 / 2.0 {
            return q;
        }
        if t < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        }
        p
    }

    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;

    [
        hue_to_rgb(p, q, h + 1.0 / 3.0),
        hue_to_rgb(p, q, h),
        hue_to_rgb(p, q, h - 1.0 / 3.0),
    ]
}

/// sRGB → OKLab (Björn Ottosson's constants). Channels in `[0, 1]`; alpha
/// passes through untouched.
pub(crate) fn oklab_from_srgb(c: [f64; 4]) -> [f64; 4] {
    let linear = |v: f64| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (linear(c[0]), linear(c[1]), linear(c[2]));

    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();

    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
        c[3],
    ]
}

/// OKLab → sRGB — the inverse of [`oklab_from_srgb`].
pub(crate) fn srgb_from_oklab(lab: [f64; 4]) -> [f64; 4] {
    let l_ = lab[0] + 0.3963377774 * lab[1] + 0.2158037573 * lab[2];
    let m_ = lab[0] - 0.1055613458 * lab[1] - 0.0638541728 * lab[2];
    let s_ = lab[0] - 0.0894841775 * lab[1] - 1.2914855480 * lab[2];
    let (l, m, s) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);

    let delinear = |v: f64| {
        if v <= 0.0031308 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    };
    let r = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    let g = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    let b = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;
    [delinear(r), delinear(g), delinear(b), lab[3]]
}

/// Read typed color and numeric vector arguments for interpolation.
fn color_arg(name: &str, value: &Value) -> Result<[f64; 4], EvalError> {
    match value {
        Value::Color(c) => Ok(*c),
        Value::Vec4(c) => Ok(*c),
        Value::Vec3(c) => Ok([c[0], c[1], c[2], 1.0]),
        other => Err(EvalError::TypeMismatch(format!("{name} expects a color, got {other:?}"))),
    }
}

/// Composable interpolation helpers.
pub(super) fn register_interpolation_fns(env: &mut Environment) {
    env.set(
        "lerp_vec2",
        Value::NativeFn(Arc::new(|args, _env| {
            expect_arg_count("lerp_vec2", args, 3)?;
            let start = match &args[0] {
                Value::Vec2(v) => *v,
                _ => {
                    return Err(EvalError::TypeMismatch(
                        "lerp_vec2 expects start as Vec2".to_string(),
                    ));
                },
            };
            let end = match &args[1] {
                Value::Vec2(v) => *v,
                _ => {
                    return Err(EvalError::TypeMismatch(
                        "lerp_vec2 expects end as Vec2".to_string(),
                    ));
                },
            };
            let t = expect_num("lerp_vec2", &args[2])?;
            Ok(Value::Vec2([
                start[0] + (end[0] - start[0]) * t,
                start[1] + (end[1] - start[1]) * t,
            ]))
        })),
    );

    env.set(
        "lerp_color",
        Value::NativeFn(Arc::new(|args, _env| {
            expect_arg_count("lerp_color", args, 3)?;
            let start = color_arg("lerp_color", &args[0])?;
            let end = color_arg("lerp_color", &args[1])?;
            let t = expect_num("lerp_color", &args[2])?;
            Ok(Value::Color([
                start[0] + (end[0] - start[0]) * t,
                start[1] + (end[1] - start[1]) * t,
                start[2] + (end[2] - start[2]) * t,
                start[3] + (end[3] - start[3]) * t,
            ]))
        })),
    );

    // Perceptual color interpolation: raw sRGB channel lerps make midpoints
    // muddy (a red→green mix dips to dark olive); in OKLab the hue stays even
    // and lightness moves monotonically through the mix. Prefer this for
    // cross-color motion; `lerp_color` stays for backwards compatibility.
    env.set(
        "lerp_color_oklab",
        Value::NativeFn(Arc::new(|args, _env| {
            expect_arg_count("lerp_color_oklab", args, 3)?;
            let start = color_arg("lerp_color_oklab", &args[0])?;
            let end = color_arg("lerp_color_oklab", &args[1])?;
            let t = expect_num("lerp_color_oklab", &args[2])?;
            let a = oklab_from_srgb(start);
            let b = oklab_from_srgb(end);
            let mixed = [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
                a[3] + (b[3] - a[3]) * t,
            ];
            Ok(Value::Color(srgb_from_oklab(mixed).map(|v| v.clamp(0.0, 1.0))))
        })),
    );
}

/// Uppercase named-color constants (`RED`, `GREEN`, …).
pub(super) fn register_named_color_constants(env: &mut Environment) {
    for name in ["RED", "GREEN", "BLUE", "BLACK", "WHITE"] {
        if let Some(color) = animatix_syntax::typing::named_color_rgba(name) {
            env.set(name, Value::Color(color));
        }
    }
}

/// RGB and alpha use a single, normalized scale. Do not infer units from
/// values that can vary from frame to frame.
pub(super) fn register_rgb_constructors(env: &mut Environment) {
    for (name, arity) in [("rgb", 3), ("rgba", 4)] {
        env.set(
            name,
            Value::NativeFn(Arc::new(move |args, _env| {
                expect_arg_count(name, args, arity)?;
                let mut color = [1.0; 4];
                for (channel, (out, value)) in
                    ["r", "g", "b", "a"].into_iter().zip(color.iter_mut().zip(args))
                {
                    let Value::Num(value) = value else {
                        return Err(EvalError::TypeMismatch(format!(
                            "{name} expects a number for channel {channel}"
                        )));
                    };
                    if !(0.0..=1.0).contains(value) {
                        return Err(EvalError::ColorChannelOutOfRange {
                            constructor: name,
                            channel,
                            value: *value,
                        });
                    }
                    *out = *value;
                }
                Ok(Value::Color(color))
            })),
        );
    }
}

/// `with_alpha(color, alpha)` — keep a color's RGB and replace its alpha.
pub(super) fn register_with_alpha(env: &mut Environment) {
    env.set(
        "with_alpha",
        Value::NativeFn(Arc::new(|args, _env| {
            expect_arg_count("with_alpha", args, 2)?;
            let [r, g, b, _] = color_arg("with_alpha", &args[0])?;
            let alpha = expect_num("with_alpha", &args[1])?;
            Ok(Value::Color([r, g, b, alpha.clamp(0.0, 1.0)]))
        })),
    );
}

/// HSL color constructors: `hsv(h, s, v)` and `hsla(h, s, l, a)`.
pub(super) fn register_hsl_constructors(env: &mut Environment) {
    env.set(
        "hsv",
        Value::NativeFn(Arc::new(|args, _env| {
            expect_arg_count("hsv", args, 3)?;
            let h = expect_num("hsv", &args[0])?;
            let s = expect_num("hsv", &args[1])?;
            let v = expect_num("hsv", &args[2])?;
            let [r, g, b] = hsv_to_rgb(h, s, v);
            Ok(Value::Color([r, g, b, 1.0]))
        })),
    );

    env.set(
        "hsla",
        Value::NativeFn(Arc::new(|args, _env| {
            expect_arg_count("hsla", args, 4)?;
            let h = expect_num("hsla", &args[0])?;
            let s = expect_num("hsla", &args[1])?;
            let l = expect_num("hsla", &args[2])?;
            let a = expect_num("hsla", &args[3])?;
            let [r, g, b] = hsl_to_rgb(h, s, l);
            Ok(Value::Color([r, g, b, a]))
        })),
    );
}
