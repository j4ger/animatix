use std::sync::Arc;

use super::{Environment, EvalError, Value, expect_arg_count, expect_num};
use crate::easing::{Easing, apply_easing};

pub(crate) type Num1Fn = fn(f64) -> f64;
pub(crate) type Num2Fn = fn(f64, f64) -> f64;
pub(crate) type Num3Fn = fn(f64, f64, f64) -> f64;

/// Pure scalar builtin function pointer dispatched by arity.
#[derive(Clone, Copy)]
pub(crate) enum ScalarBuiltin {
    Unary(Num1Fn),
    Binary(Num2Fn),
    Ternary(Num3Fn),
}

fn make_num1(name: &'static str, function: Num1Fn) -> Value {
    Value::NativeFn(Arc::new(move |args, _env| {
        expect_arg_count(name, args, 1)?;
        Ok(Value::Num(function(expect_num(name, &args[0])?)))
    }))
}

fn make_num2(name: &'static str, function: Num2Fn) -> Value {
    Value::NativeFn(Arc::new(move |args, _env| {
        expect_arg_count(name, args, 2)?;
        let a = expect_num(name, &args[0])?;
        let b = expect_num(name, &args[1])?;
        Ok(Value::Num(function(a, b)))
    }))
}

fn make_num3(name: &'static str, function: Num3Fn) -> Value {
    Value::NativeFn(Arc::new(move |args, _env| {
        expect_arg_count(name, args, 3)?;
        let a = expect_num(name, &args[0])?;
        let b = expect_num(name, &args[1])?;
        let c = expect_num(name, &args[2])?;
        Ok(Value::Num(function(a, b, c)))
    }))
}

/// Deterministic splitmix64 hash — the base for every seeded stochastic
/// builtin (`seeded_rand`, the noise family), so `always` blocks stay pure
/// functions of `t` and the expression cache stays valid.
#[inline]
pub(crate) fn splitmix64(x: u64) -> u64 {
    let z = x.wrapping_add(0x9e3779b97f4a7c15);
    let z = z ^ (z >> 30);
    let z = z.wrapping_mul(0xbf58476d1ce4e5b9);
    let z = z ^ (z >> 27);
    let z = z.wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

/// Hash one integer lattice point into `[0, 1)`.
fn noise_lattice(seed: u64, x: i64, y: i64) -> f64 {
    let mixed = (x as u64).wrapping_mul(0x9e3779b97f4a7c15) ^ (y as u64).rotate_left(21);
    let h = splitmix64(seed ^ splitmix64(mixed));
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Smooth 2-D value noise in `[0, 1]`: hashed lattice corners blended with
/// smoothstep. 1-D noise is the `y = 0` slice.
fn value_noise(seed: u64, x: f64, y: f64) -> f64 {
    let (ix, iy) = (x.floor(), y.floor());
    let (tx, ty) = (x - ix, y - iy);
    let tx = tx * tx * (3.0 - 2.0 * tx);
    let ty = ty * ty * (3.0 - 2.0 * ty);
    let (ix, iy) = (ix as i64, iy as i64);
    let n00 = noise_lattice(seed, ix, iy);
    let n10 = noise_lattice(seed, ix + 1, iy);
    let n01 = noise_lattice(seed, ix, iy + 1);
    let n11 = noise_lattice(seed, ix + 1, iy + 1);
    let top = n00 + (n10 - n00) * tx;
    let bottom = n01 + (n11 - n01) * tx;
    top + (bottom - top) * ty
}

/// Fractal Brownian motion over the value noise: up to 8 layers at doubling
/// frequency and half amplitude, normalized back to `[0, 1]`.
fn fbm(seed: u64, x: f64, y: f64, octaves: f64) -> f64 {
    let octaves = octaves.clamp(1.0, 8.0).floor() as u32;
    let (mut amp, mut freq, mut sum, mut norm) = (1.0, 1.0, 0.0, 0.0);
    for o in 0..octaves {
        sum += amp * value_noise(seed.wrapping_add(u64::from(o) * 0x9e37_79b9), x * freq, y * freq);
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / norm
}

/// Elementary and numeric-combinator functions (`sin`, `min`, `clamp`, `lerp`, …).
pub(super) fn register_numeric_fns(env: &mut Environment) {
    for &(name, function) in NUM1_FUNCTIONS {
        env.set(name, make_num1(name, function));
    }
    for &(name, function) in NUM2_FUNCTIONS {
        env.set(name, make_num2(name, function));
    }
    for &(name, function) in NUM3_FUNCTIONS {
        env.set(name, make_num3(name, function));
    }
    for name in ["lerp", "dot", "cross", "length", "normalize", "distance"] {
        env.set(
            name,
            Value::NativeFn(Arc::new(move |args, _env| {
                crate::timeline::eval_shared::eval_builtin_fn(name, args)
            })),
        );
    }
    env.set("linear_progress", Value::NativeFn(Arc::new(|args, _env| linear_progress(args))));
}

macro_rules! define_scalar_builtins {
    (
        unary: [ $( $u_name:literal => $u_fn:path ),* $(,)? ],
        unary_aliases: [ $( $ua_name:literal => $ua_fn:path ),* $(,)? ],
        binary: [ $( $b_name:literal => $b_fn:path ),* $(,)? ],
        ternary: [ $( $t_name:literal => $t_fn:path ),* $(,)? ],
    ) => {
        const NUM1_FUNCTIONS: &[(&str, Num1Fn)] = &[$(($u_name, $u_fn)),*];
        const NUM2_FUNCTIONS: &[(&str, Num2Fn)] = &[$(($b_name, $b_fn)),*];
        const NUM3_FUNCTIONS: &[(&str, Num3Fn)] = &[$(($t_name, $t_fn)),*];

        /// Look up a pure scalar builtin by name for direct evaluation.
        #[inline]
        pub(crate) fn lookup_scalar_builtin(name: &str) -> Option<ScalarBuiltin> {
            match name {
                $( $u_name => Some(ScalarBuiltin::Unary($u_fn)), )*
                $( $ua_name => Some(ScalarBuiltin::Unary($ua_fn)), )*
                $( $b_name => Some(ScalarBuiltin::Binary($b_fn)), )*
                $( $t_name => Some(ScalarBuiltin::Ternary($t_fn)), )*
                _ => None,
            }
        }
    };
}

define_scalar_builtins! {
    unary: [
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "asin" => f64::asin,
        "acos" => f64::acos,
        "atan" => f64::atan,
        "abs" => f64::abs,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "round" => f64::round,
        "sqrt" => f64::sqrt,
        "exp" => f64::exp,
        "ln" => f64::ln,
        "log10" => f64::log10,
        "signum" => f64::signum,
        "fract" => f64::fract,
        "deg_to_rad" => deg_to_rad,
        "rad_to_deg" => rad_to_deg,
        "deg" => deg_to_rad,
        "rad" => rad_to_deg,
        "ease_linear" => ease_linear,
        "ease_in" => ease_in,
        "ease_out" => ease_out,
        "ease_in_out" => ease_in_out,
        "bounce_in" => bounce_in,
        "elastic" => elastic,
        "back" => back,
        "expo" => expo,
        "expo_out" => expo_out,
        "expo_in_out" => expo_in_out,
        "spring_curve" => spring_curve,
        "noise" => noise,
        "seeded_rand" => seeded_rand,
    ],
    unary_aliases: [
        "log" => f64::ln,
    ],
    binary: [
        "min" => f64::min,
        "max" => f64::max,
        "pow" => f64::powf,
        "atan2" => f64::atan2,
        "hypot" => f64::hypot,
        "rem" => rem,
        "step" => step,
        "noise2" => noise2,
        "seeded_noise" => seeded_noise,
        "fbm" => fbm1,
    ],
    ternary: [
        "clamp" => clamp,
        "smoothstep" => smoothstep,
        "seeded_noise2" => seeded_noise2,
        "seeded_fbm" => seeded_fbm,
    ],
}

#[inline]
fn deg_to_rad(value: f64) -> f64 {
    value * std::f64::consts::PI / 180.0
}

#[inline]
fn rad_to_deg(value: f64) -> f64 {
    value * 180.0 / std::f64::consts::PI
}

#[inline]
fn rem(a: f64, b: f64) -> f64 {
    a % b
}

#[inline]
fn step(edge: f64, x: f64) -> f64 {
    if x < edge { 0.0 } else { 1.0 }
}

#[inline]
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.clamp(min, max)
}

#[inline]
fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ease_linear(t: f64) -> f64 {
    apply_easing(t as f32, Easing::Linear) as f64
}

fn ease_in(t: f64) -> f64 {
    apply_easing(t as f32, Easing::EaseIn) as f64
}

fn ease_out(t: f64) -> f64 {
    apply_easing(t as f32, Easing::EaseOut) as f64
}

fn ease_in_out(t: f64) -> f64 {
    apply_easing(t as f32, Easing::EaseInOut) as f64
}

fn bounce_in(t: f64) -> f64 {
    apply_easing(t as f32, Easing::Bounce) as f64
}

fn elastic(t: f64) -> f64 {
    apply_easing(t as f32, Easing::Elastic) as f64
}

fn back(t: f64) -> f64 {
    apply_easing(t as f32, Easing::Back) as f64
}

fn expo(t: f64) -> f64 {
    apply_easing(t as f32, Easing::Expo) as f64
}

fn expo_out(t: f64) -> f64 {
    apply_easing(t as f32, Easing::ExpoOut) as f64
}

fn expo_in_out(t: f64) -> f64 {
    apply_easing(t as f32, Easing::ExpoInOut) as f64
}

fn spring_curve(t: f64) -> f64 {
    apply_easing(
        t as f32,
        Easing::Spring {
            damping: animatix_syntax::easing::DEFAULT_SPRING[0],
            frequency: animatix_syntax::easing::DEFAULT_SPRING[1],
        },
    ) as f64
}

const DEFAULT_NOISE_SEED: u64 = 0x006e_6f69_7365;

fn noise(x: f64) -> f64 {
    value_noise(DEFAULT_NOISE_SEED, x, 0.0)
}

fn noise2(x: f64, y: f64) -> f64 {
    value_noise(DEFAULT_NOISE_SEED, x, y)
}

fn seeded_noise(seed: f64, x: f64) -> f64 {
    value_noise(seed.to_bits(), x, 0.0)
}

fn seeded_noise2(seed: f64, x: f64, y: f64) -> f64 {
    value_noise(seed.to_bits(), x, y)
}

fn fbm1(x: f64, octaves: f64) -> f64 {
    fbm(DEFAULT_NOISE_SEED, x, 0.0, octaves)
}

fn seeded_fbm(seed: f64, x: f64, octaves: f64) -> f64 {
    fbm(seed.to_bits(), x, 0.0, octaves)
}

/// Deterministic pseudo-random using splitmix64 hash.
/// Same seed always produces the same value in `[0, 1)`.
#[inline]
fn seeded_rand(seed: f64) -> f64 {
    splitmix64(seed.to_bits()) as f64 / u64::MAX as f64
}

fn linear_progress(args: &[Value]) -> Result<Value, EvalError> {
    expect_arg_count("linear_progress", args, 3)?;
    let value = expect_num("linear_progress", &args[0])?;
    let from = expect_num("linear_progress", &args[1])?;
    let to = expect_num("linear_progress", &args[2])?;
    if !value.is_finite() || !from.is_finite() || !to.is_finite() || from == to {
        return Err(EvalError::TypeMismatch(
            "linear_progress requires finite values and distinct bounds".into(),
        ));
    }
    let width = to - from;
    let ratio = if width.is_infinite() {
        // Halve each value before subtracting opposite-sign extreme bounds.
        (value * 0.5 - from * 0.5) / (to * 0.5 - from * 0.5)
    } else {
        (value - from) / width
    };
    Ok(Value::Num(ratio.clamp(0.0, 1.0)))
}
