use std::sync::Arc;

use super::{Environment, EvalError, Value};
use crate::easing::{Easing, apply_easing};

mod collections;
pub(super) use collections::{invoke, require_callback};

fn expect_arg_count(name: &str, args: &[Value], expected: usize) -> Result<(), EvalError> {
    if args.len() != expected {
        return Err(EvalError::TypeMismatch(format!(
            "{} expects {} argument{}",
            name,
            expected,
            if expected == 1 { "" } else { "s" }
        )));
    }
    Ok(())
}

fn expect_num(name: &str, value: &Value) -> Result<f64, EvalError> {
    match value {
        Value::Num(n) => Ok(*n),
        _ => Err(EvalError::TypeMismatch(format!("{} expects a number", name))),
    }
}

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

/// Load standard mathematical and utility functions into the environment.
/// Read typed color and numeric vector arguments for interpolation.
fn color_arg(name: &str, value: &Value) -> Result<[f64; 4], EvalError> {
    match value {
        Value::Color(c) => Ok(*c),
        Value::Vec4(c) => Ok(*c),
        Value::Vec3(c) => Ok([c[0], c[1], c[2], 1.0]),
        other => Err(EvalError::TypeMismatch(format!("{name} expects a color, got {other:?}"))),
    }
}

/// Register the built-in expression constants and functions into `env`.
pub fn load_standard_library(env: &mut Environment) {
    // A host may reinstall the library on a cloned build environment. Standard names
    // replace predeclared actor overrides in the same way as ordinary overrides.
    env.materialize_seeded_actors();
    let standard = standard_environment();
    let mut mutated = false;
    if let Some(values) = standard.base.as_ref() {
        // Keep the immutable stdlib in the shared base layer. Build-time
        // evaluation clones Environment frequently; copying these entries into
        // its override map made each clone duplicate the full stdlib.
        if let Some(base) = &env.base {
            if !Arc::ptr_eq(base, values) {
                let mut merged = (**base).clone();
                merged.extend(values.iter().map(|(name, value)| (name.clone(), value.clone())));
                env.base = Some(Arc::new(merged));
                mutated = true;
            }
        } else {
            env.base = Some(Arc::clone(values));
            mutated = true;
        }

        // Preserve the previous registration precedence: a pre-existing
        // override with a standard name was replaced by the standard binding.
        let shadowed = env
            .overrides
            .keys()
            .filter(|name| values.contains_key(*name))
            .cloned()
            .collect::<Vec<_>>();
        for name in shadowed {
            env.overrides.remove(&name);
            mutated = true;
        }
    }
    if env.callable_descriptors.is_empty() {
        env.callable_descriptors = Arc::clone(&standard.callable_descriptors);
        mutated = true;
    } else if !Arc::ptr_eq(&env.callable_descriptors, &standard.callable_descriptors)
        && standard.callable_descriptors.iter().any(|(name, descriptor)| {
            env.callable_descriptors
                .get(name)
                .is_none_or(|current| !Arc::ptr_eq(current, descriptor))
        })
    {
        Arc::make_mut(&mut env.callable_descriptors)
            .extend(standard.callable_descriptors.iter().map(|(k, v)| (k.clone(), Arc::clone(v))));
        mutated = true;
    }
    if mutated {
        env.mark_mutated();
    }
}

fn populate_standard_library(env: &mut Environment) {
    register_constants(env);
    register_numeric_fns(env);
    register_interpolation_fns(env);
    register_random_fn(env);
    collections::register(env);
    register_series_fn(env);
    register_property_query_fn(env);
    register_named_color_constants(env);
    register_rgb_constructors(env);
    register_with_alpha(env);
    register_vector_constructors(env);
    register_hsl_constructors(env);
    super::path_commands::register(env);
    super::contact_shadow::register(env);
    super::projection::register(env);
    register_standard_callable_contracts(env);
}

/// Start an isolated lexical environment with a shared standard-library base.
/// Function calls can use this without allocating closures and cloning the
/// catalog again for every sample of a plot or modifier.
pub(crate) fn standard_environment() -> Environment {
    let standard = standard_library_base();
    let mut env = Environment::with_base(Arc::clone(&standard.values));
    env.callable_descriptors = Arc::clone(&standard.contracts);
    env
}

struct StandardLibraryBase {
    values: Arc<super::env::EnvMap>,
    contracts:
        Arc<std::collections::HashMap<String, Arc<animatix_core::callable::CallableDescriptor>>>,
}

fn standard_library_base() -> &'static StandardLibraryBase {
    static STANDARD: std::sync::OnceLock<StandardLibraryBase> = std::sync::OnceLock::new();
    STANDARD.get_or_init(|| {
        let mut env = Environment::new();
        populate_standard_library(&mut env);
        StandardLibraryBase {
            values: Arc::new(env.overrides),
            contracts: env.callable_descriptors,
        }
    })
}

/// Whether this lexical name still refers to its canonical standard function.
/// The identity check borrows both maps; it does not allocate an environment
/// or a qualified-name string on the frame path.
pub(crate) fn is_standard_callable(name: &str, env: &Environment) -> bool {
    let canonical = name.strip_prefix("std::").unwrap_or(name);
    if !env.let_scopes.borrow().is_empty() {
        // Scoped bindings can shadow the standard name. `get_ref` deliberately
        // cannot borrow values held in the interior-mutability scope stack.
        return is_standard_binding(canonical, env.get(name).as_ref());
    }
    is_standard_binding(canonical, env.get_ref(name))
}

/// Whether `name` is a built-in constant or function installed by the standard library.
pub(crate) fn is_standard_callable_name(name: &str) -> bool {
    let canonical = name.strip_prefix("std::").unwrap_or(name);
    standard_library_base().values.contains_key(canonical)
}

pub(crate) fn is_standard_binding(name: &str, binding: Option<&Value>) -> bool {
    match (binding, standard_library_base().values.get(name)) {
        (Some(Value::NativeFn(actual)), Some(Value::NativeFn(expected))) => {
            Arc::ptr_eq(actual, expected)
        },
        _ => false, // An absent or shadowing binding uses normal call resolution.
    }
}

fn register_standard_callable_contracts(env: &mut Environment) {
    for descriptor in animatix_core::builtins::callable::callables() {
        if let Some(Value::NativeFn(call)) = env.get(&descriptor.name) {
            env.register_callable(descriptor.clone(), call);
        }
    }
}

/// Mathematical and time constants (`PI`, `TAU`, `E`, …).
fn register_constants(env: &mut Environment) {
    env.set("PI", Value::Num(std::f64::consts::PI));
    env.set("E", Value::Num(std::f64::consts::E));
    env.set("TAU", Value::Num(std::f64::consts::TAU));
    env.set("pi", Value::Num(std::f64::consts::PI));
    env.set("tau", Value::Num(std::f64::consts::TAU));
    env.set("two_pi", Value::Num(std::f64::consts::TAU));
    env.set("e", Value::Num(std::f64::consts::E));
}

/// Elementary and numeric-combinator functions (`sin`, `min`, `clamp`, `lerp`, …).
fn register_numeric_fns(env: &mut Environment) {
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
        "damped_spring" => damped_spring,
        "damped_osc" => damped_osc,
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

pub(crate) fn seeded_noise(seed: f64, x: f64) -> f64 {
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

/// Composable interpolation helpers.
fn register_interpolation_fns(env: &mut Environment) {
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

/// `rand()` — non-deterministic; prefer `seeded_rand`/`noise` in `always` blocks.
fn register_random_fn(env: &mut Environment) {
    env.set("rand", Value::NativeFn(Arc::new(|_args, _env| Ok(Value::Num(fastrand::f64())))));
}

/// Register integer series summation.
fn register_series_fn(env: &mut Environment) {
    // sum_range needs the caller environment to resolve the callback's captures.
    env.set(
        "sum_range",
        Value::NativeFn(Arc::new(|args, env| {
            expect_arg_count("sum_range", args, 3)?;
            let lo = expect_num("sum_range", &args[1])?;
            let hi = expect_num("sum_range", &args[2])?;
            if lo < 0.0 || lo.fract() != 0.0 || hi < 0.0 || hi.fract() != 0.0 {
                return Err(EvalError::TypeMismatch(format!(
                    "sum_range bounds must be non-negative integers, got [{}, {}]",
                    lo, hi
                )));
            }
            let (lo, hi) = (lo as u64, hi as u64);
            if hi >= lo + 100_000 {
                return Err(EvalError::TypeMismatch(
                    "sum_range exceeded 100,000 iterations".to_string(),
                ));
            }
            let Value::Closure(params, body, captures) = &args[0] else {
                return sum_range_callable(&args[0], lo, hi, env);
            };
            if params.len() != 1 {
                return Err(EvalError::TypeMismatch(format!(
                    "sum_range expects a single-parameter closure, got {} parameters",
                    params.len()
                )));
            }

            // Build the child env once: caller base + lexical captures, then
            // rebind only the loop parameter per iteration. Also propagate
            // the caller's plot-sampling bindings (e.g. the bound plot
            // argument `x`): they live in binding slots, never in
            // CapturedEnv, so a term closure referencing the outer argument
            // would otherwise not resolve. Slots colliding with the loop
            // parameter are skipped — the per-iteration `set` must win.
            let mut child_env = if let Some(base) = env.base.as_ref() {
                Environment::with_base(std::sync::Arc::clone(base))
            } else {
                Environment::new()
            };
            captures.merge_into(&mut child_env);
            let param = params[0].clone();
            for (dst, src) in child_env.bindings.iter_mut().zip(env.bindings.iter()) {
                if let Some((name, _)) = src
                    && *name == param
                {
                    continue;
                }
                *dst = src.clone();
            }

            let mut acc = 0.0_f64;
            for k in lo..=hi {
                child_env.set(&param, Value::Num(k as f64));
                acc += crate::timeline::modifier_runtime::ir::evaluate_compiled_expr(
                    body, &child_env,
                )?
                .as_num();
            }
            Ok(Value::Num(acc))
        })),
    );
}

fn sum_range_callable(
    function: &Value,
    lo: u64,
    hi: u64,
    env: &Environment,
) -> Result<Value, EvalError> {
    let parameter_count = match function {
        Value::UserFn { params, .. } => Some(params.len()),
        Value::RegisteredFn { descriptor, .. } => {
            Some(descriptor.params.iter().filter(|param| !param.variadic).count())
        },
        Value::NativeFn(_) => None,
        other => {
            return Err(EvalError::TypeMismatch(format!(
                "sum_range expects a function as its first argument, got {other:?}"
            )));
        },
    };
    if let Some(count) = parameter_count
        && count != 1
    {
        return Err(EvalError::TypeMismatch(format!(
            "sum_range expects a single-parameter function, got {count} parameters"
        )));
    }
    let mut total = 0.0;
    for value in lo..=hi {
        let result = crate::timeline::utils::evaluate_callable_value(
            function.clone(),
            vec![(None, Value::Num(value as f64))],
            "sum_range callback",
            env,
        )?;
        let Value::Num(result) = result else {
            return Err(EvalError::TypeMismatch(format!(
                "sum_range callback must return a number, got {result:?}"
            )));
        };
        total += result;
    }
    Ok(Value::Num(total))
}

/// Property-state query: is the referenced property currently between
/// keyframes? Takes a property reference (`&actor.prop`) produced by the
/// `&` operator. Reads the per-frame flag injected under the internal
/// animating_flag key (see env_keys::animating_flag).
fn register_property_query_fn(env: &mut Environment) {
    env.set(
        "is_animating",
        Value::NativeFn(Arc::new(|args, env| {
            expect_arg_count("is_animating", args, 1)?;
            let (label, prop) = match &args[0] {
                Value::PropRef { label, prop } => (label, prop),
                other => {
                    return Err(EvalError::TypeMismatch(format!(
                        "is_animating expects a property reference (&actor.prop), got {:?}",
                        other
                    )));
                },
            };
            let flag_key = crate::timeline::env_keys::animating_flag(label, prop);
            let animating = match env.get(&flag_key) {
                Some(Value::Bool(b)) => b,
                Some(Value::Num(n)) => n != 0.0,
                _ => false,
            };
            Ok(Value::Bool(animating))
        })),
    );
}

/// Uppercase named-color constants (`RED`, `GREEN`, …).
fn register_named_color_constants(env: &mut Environment) {
    for name in ["RED", "GREEN", "BLUE", "BLACK", "WHITE"] {
        if let Some(color) = animatix_syntax::typing::named_color_rgba(name) {
            env.set(name, Value::Color(color));
        }
    }
}

/// RGB and alpha use a single, normalized scale. Do not infer units from
/// values that can vary from frame to frame.
fn register_rgb_constructors(env: &mut Environment) {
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
fn register_with_alpha(env: &mut Environment) {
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

/// Vector constructors: `vec2`, `vec3`, `vec4`.
fn register_vector_constructors(env: &mut Environment) {
    env.set(
        "vec2",
        Value::NativeFn(Arc::new(|args, _env| {
            expect_arg_count("vec2", args, 2)?;
            Ok(Value::Vec2([expect_num("vec2", &args[0])?, expect_num("vec2", &args[1])?]))
        })),
    );

    env.set(
        "vec3",
        Value::NativeFn(Arc::new(|args, _env| {
            expect_arg_count("vec3", args, 3)?;
            Ok(Value::Vec3([
                expect_num("vec3", &args[0])?,
                expect_num("vec3", &args[1])?,
                expect_num("vec3", &args[2])?,
            ]))
        })),
    );

    env.set(
        "vec4",
        Value::NativeFn(Arc::new(|args, _env| {
            expect_arg_count("vec4", args, 4)?;
            Ok(Value::Vec4([
                expect_num("vec4", &args[0])?,
                expect_num("vec4", &args[1])?,
                expect_num("vec4", &args[2])?,
                expect_num("vec4", &args[3])?,
            ]))
        })),
    );
}

/// HSL color constructors: `hsv(h, s, v)` and `hsla(h, s, l, a)`.
fn register_hsl_constructors(env: &mut Environment) {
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

#[inline]
fn damped_spring(t: f64, damping: f64, frequency: f64) -> f64 {
    if t <= 0.0 || !t.is_finite() {
        return 0.0;
    }
    let d = damping.max(0.0);
    let w = frequency.max(0.0);
    let decay = (-d * t).exp();
    if w <= 1e-6 {
        1.0 - decay * (1.0 + d * t)
    } else {
        1.0 - decay * ((w * t).cos() + (d / w) * (w * t).sin())
    }
}

#[inline]
fn damped_osc(t: f64, damping: f64, frequency: f64) -> f64 {
    if t < 0.0 || !t.is_finite() {
        return 0.0;
    }
    (-damping.max(0.0) * t).exp() * (frequency * t).cos()
}
