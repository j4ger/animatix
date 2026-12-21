use std::sync::Arc;

use animatix_core::builtins::constants::{MathConst, NamedColor};
use animatix_core::builtins::scalar::{ScalarArity, ScalarOp, safe_clamp};

use super::{Environment, EvalError, Value};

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
    Op(ScalarOp),
    Unary(Num1Fn),
    Binary(Num2Fn),
    Ternary(Num3Fn),
}

fn make_scalar_op(name: &'static str, op: ScalarOp) -> Value {
    match op.arity() {
        ScalarArity::Unary => Value::NativeFn(Arc::new(move |args, _env| {
            expect_arg_count(name, args, 1)?;
            Ok(Value::Num(op.eval1(expect_num(name, &args[0])?)))
        })),
        ScalarArity::Binary => Value::NativeFn(Arc::new(move |args, _env| {
            expect_arg_count(name, args, 2)?;
            let a = expect_num(name, &args[0])?;
            let b = expect_num(name, &args[1])?;
            Ok(Value::Num(op.eval2(a, b)))
        })),
        ScalarArity::Ternary => Value::NativeFn(Arc::new(move |args, _env| {
            expect_arg_count(name, args, 3)?;
            let a = expect_num(name, &args[0])?;
            let b = expect_num(name, &args[1])?;
            let c = expect_num(name, &args[2])?;
            Ok(Value::Num(op.eval3(a, b, c)))
        })),
    }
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
        let lookup_key = if descriptor.namespace == "std" {
            descriptor.name.clone()
        } else {
            descriptor.qualified_name()
        };
        if let Some(Value::NativeFn(call)) = env.get(&lookup_key) {
            env.register_callable(descriptor.clone(), call);
        }
    }
}

/// Mathematical and time constants (`PI`, `TAU`, `E`, …) derived from `MathConst`.
fn register_constants(env: &mut Environment) {
    for &c in MathConst::ALL {
        let val = Value::Num(c.value());
        for &name in c.names() {
            env.set(name, val.clone());
        }
    }
}

/// Elementary and numeric-combinator functions (`sin`, `min`, `clamp`, `lerp`, …).
fn register_numeric_fns(env: &mut Environment) {
    for &op in ScalarOp::ALL {
        if op == ScalarOp::Factorial {
            continue;
        }
        let primary = op.canonical_name();
        let func = make_scalar_op(primary, op);
        env.set(primary, func.clone());
        for &alias in op.aliases() {
            env.set(alias, func.clone());
        }
    }
    env.set("abs", make_num1("abs", f64::abs));
    env.set("min", make_num2("min", f64::min));
    env.set("max", make_num2("max", f64::max));
    env.set("clamp", make_num3("clamp", safe_clamp));
    for name in [
        "lerp",
        "dot",
        "cross",
        "length",
        "normalize",
        "distance",
        "rotate_vec2",
        "reflect",
        "project",
        "angle_between",
        "factorial",
        "mean",
        "variance",
        "std_dev",
        "prod",
        "list_min",
        "list_max",
        "cumsum",
        "interp",
        "remap",
        "remap_clamped",
        "phys::damp",
        "phys::refract",
        "phys::clamp_length",
        "phys::rotate_vec3",
        "phys::from_polar",
        "phys::from_spherical",
        "stats::sum",
        "stats::mean",
        "stats::variance",
        "stats::std_dev",
        "stats::prod",
        "stats::min",
        "stats::max",
        "stats::cumsum",
        "stats::interp",
        "stats::diff",
        "stats::trapz",
        "stats::arg_min",
        "stats::arg_max",
        "curve::at",
        "curve::smooth",
        "curve::bezier2",
        "curve::bezier3",
        "curve::catmull_rom",
        "curve::smooth_pulse",
    ] {
        env.set(
            name,
            Value::NativeFn(Arc::new(move |args, _env| {
                crate::timeline::eval_shared::eval_builtin_fn(name, args)
            })),
        );
    }
    env.set("linear_progress", Value::NativeFn(Arc::new(|args, _env| linear_progress(args))));
}

/// Look up a pure scalar builtin by name for direct evaluation.
#[inline]
pub(crate) fn lookup_scalar_builtin(name: &str) -> Option<ScalarBuiltin> {
    if let Some(op) = ScalarOp::from_name(name) {
        // Keep `factorial` on `eval_shared` so negative/non-integer/overflow
        // inputs return `EvalError::TypeMismatch` in the tree-walker.
        return if op == ScalarOp::Factorial {
            None
        } else {
            Some(ScalarBuiltin::Op(op))
        };
    }
    match name {
        "abs" => Some(ScalarBuiltin::Unary(f64::abs)),
        "min" => Some(ScalarBuiltin::Binary(f64::min)),
        "max" => Some(ScalarBuiltin::Binary(f64::max)),
        "clamp" => Some(ScalarBuiltin::Ternary(safe_clamp)),
        _ => None,
    }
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

    // Perceptual color interpolation in OKLab: hue stays even and lightness
    // moves monotonically through the mix without muddy sRGB midpoints.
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
                acc += crate::timeline::utils::evaluate_expr(body, &child_env)?.as_num();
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

/// Named-color constants (`RED`, `red`, `YELLOW`, …) derived from `NamedColor`.
fn register_named_color_constants(env: &mut Environment) {
    for &c in NamedColor::ALL {
        let val = Value::Color(c.rgba());
        env.set(c.uppercase_name(), val.clone());
        env.set(c.canonical_name(), val);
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

#[cfg(test)]
mod ssot_tests {
    use super::*;
    use crate::timeline::compiler::{CompileContext, HirTy, compile_expr};
    use animatix_core::builtins::scalar::{BuiltinCaps, builtin_caps};
    use smallvec::SmallVec;

    #[test]
    fn every_scalar_op_and_alias_is_registered_in_standard_env() {
        let env = standard_environment();
        for &op in ScalarOp::ALL {
            assert!(
                matches!(env.get(op.canonical_name()), Some(Value::NativeFn(_))),
                "ScalarOp `{}` missing from standard_environment()",
                op.canonical_name()
            );
            for &alias in op.aliases() {
                assert!(
                    matches!(env.get(alias), Some(Value::NativeFn(_))),
                    "ScalarOp alias `{alias}` missing from standard_environment()"
                );
            }
        }
    }

    #[test]
    fn every_math_const_and_named_color_is_registered_and_vm_lowerable() {
        let env = standard_environment();
        let ctx = CompileContext::default();
        let mut scratch = SmallVec::new();
        for &c in MathConst::ALL {
            for &name in c.names() {
                let Some(Value::Num(v)) = env.get(name) else {
                    panic!("MathConst `{name}` missing from standard_environment()");
                };
                assert_eq!(v.to_bits(), c.value().to_bits());
                let expr = animatix_syntax::ast::Expr::Ident(name.to_string());
                let prog = compile_expr(&expr, &ctx).unwrap_or_else(|e| {
                    panic!("MathConst `{name}` failed to compile in VM: {e:?}")
                });
                let out = prog.eval_scalar_1(0.0, &mut scratch);
                assert_eq!(out.to_bits(), c.value().to_bits(), "VM mismatch for `{name}`");
            }
        }
        for &c in NamedColor::ALL {
            for name in [c.canonical_name(), c.uppercase_name()] {
                let Some(Value::Color(rgba)) = env.get(name) else {
                    panic!("NamedColor `{name}` missing from standard_environment()");
                };
                assert_eq!(rgba, c.rgba());
            }
        }
    }

    #[test]
    fn vm_call_scalar_ops_match_core_eval() {
        let samples = [0.25_f64, 0.5, 0.75];
        let mut scratch = SmallVec::new();
        for &op in ScalarOp::ALL {
            if !op.caps().contains(BuiltinCaps::VM_CAPABLE) {
                continue;
            }
            let (ctx, args) = match op.arity() {
                ScalarArity::Unary => (
                    CompileContext::default().with_param("x", HirTy::Scalar),
                    vec![animatix_syntax::ast::Expr::Ident("x".to_string())],
                ),
                ScalarArity::Binary => (
                    CompileContext::default()
                        .with_param("x", HirTy::Scalar)
                        .with_param("y", HirTy::Scalar),
                    vec![
                        animatix_syntax::ast::Expr::Ident("x".to_string()),
                        animatix_syntax::ast::Expr::Ident("y".to_string()),
                    ],
                ),
                ScalarArity::Ternary => (
                    CompileContext::default()
                        .with_param("x", HirTy::Scalar)
                        .with_param("y", HirTy::Scalar),
                    vec![
                        animatix_syntax::ast::Expr::Ident("x".to_string()),
                        animatix_syntax::ast::Expr::Ident("y".to_string()),
                        animatix_syntax::ast::Expr::Num(samples[2]),
                    ],
                ),
            };
            let expr = animatix_syntax::ast::Expr::call(op.canonical_name(), args);
            let prog = compile_expr(&expr, &ctx).unwrap_or_else(|e| {
                panic!("VM_CAPABLE ScalarOp `{}` failed to compile: {e:?}", op.canonical_name())
            });
            let vm_val = match op.arity() {
                ScalarArity::Unary => prog.eval_scalar_1(samples[0], &mut scratch),
                ScalarArity::Binary | ScalarArity::Ternary => {
                    prog.eval_scalar_2(samples[0], samples[1], &mut scratch)
                },
            };
            let core_val = match op.arity() {
                ScalarArity::Unary => op.eval1(samples[0]),
                ScalarArity::Binary => op.eval2(samples[0], samples[1]),
                ScalarArity::Ternary => op.eval3(samples[0], samples[1], samples[2]),
            };
            if core_val.is_nan() {
                assert!(vm_val.is_nan(), "expected NaN for `{}`", op.canonical_name());
            } else {
                assert!(
                    (vm_val - core_val).abs() < 1e-12,
                    "VM vs core mismatch for `{}`: vm={vm_val}, core={core_val}",
                    op.canonical_name()
                );
            }
        }
    }

    #[test]
    fn inverted_clamp_is_panic_safe_in_tree_walker() {
        let out = crate::timeline::eval_shared::eval_builtin_fn(
            "clamp",
            &[Value::Num(5.0), Value::Num(10.0), Value::Num(0.0)],
        )
        .unwrap();
        assert!(out.as_num().is_nan());
    }

    #[test]
    fn newly_exposed_hyperbolic_and_log_builtins_work_end_to_end() {
        let env = standard_environment();
        for name in ["sinh", "cosh", "tanh", "cbrt", "log2", "sign"] {
            assert!(env.get(name).is_some(), "`{name}` missing from env");
            assert!(builtin_caps(name).contains(BuiltinCaps::VM_CAPABLE));
            assert!(
                crate::timeline::eval_shared::eval_builtin_fn(name, &[Value::Num(8.0)]).is_ok()
            );
        }
    }

    #[test]
    fn tier2_stats_interp_and_vector_geometry_builtins_work() {
        use crate::timeline::eval_shared::eval_builtin_fn;
        let nums = Value::List(Arc::from([
            Value::Num(2.0),
            Value::Num(4.0),
            Value::Num(4.0),
            Value::Num(4.0),
            Value::Num(5.0),
            Value::Num(5.0),
            Value::Num(7.0),
            Value::Num(9.0),
        ]));
        assert!(
            (eval_builtin_fn("mean", std::slice::from_ref(&nums)).unwrap().as_num() - 5.0).abs()
                < 1e-12
        );
        assert!(
            (eval_builtin_fn("variance", std::slice::from_ref(&nums)).unwrap().as_num() - 4.0)
                .abs()
                < 1e-12
        );
        assert!(
            (eval_builtin_fn("std_dev", std::slice::from_ref(&nums)).unwrap().as_num() - 2.0).abs()
                < 1e-12
        );
        assert!(
            (eval_builtin_fn("list_min", std::slice::from_ref(&nums)).unwrap().as_num() - 2.0)
                .abs()
                < 1e-12
        );
        assert!(
            (eval_builtin_fn("list_max", std::slice::from_ref(&nums)).unwrap().as_num() - 9.0)
                .abs()
                < 1e-12
        );
        assert!(
            (eval_builtin_fn(
                "prod",
                &[Value::List(Arc::from([
                    Value::Num(2.0),
                    Value::Num(3.0),
                    Value::Num(4.0)
                ]))]
            )
            .unwrap()
            .as_num()
                - 24.0)
                .abs()
                < 1e-12
        );
        assert_eq!(eval_builtin_fn("prod", &[Value::List(Arc::from([]))]).unwrap().as_num(), 1.0);
        let cs = eval_builtin_fn(
            "cumsum",
            &[Value::List(Arc::from([
                Value::Num(1.0),
                Value::Num(2.0),
                Value::Num(3.0),
            ]))],
        )
        .unwrap();
        let Value::List(cs_items) = cs else {
            panic!("expected list")
        };
        assert_eq!(cs_items.iter().map(Value::as_num).collect::<Vec<_>>(), vec![1.0, 3.0, 6.0]);

        let xs = Value::List(Arc::from([Value::Num(0.0), Value::Num(2.0), Value::Num(4.0)]));
        let ys = Value::List(Arc::from([Value::Num(0.0), Value::Num(10.0), Value::Num(20.0)]));
        assert!(
            (eval_builtin_fn("interp", &[Value::Num(1.0), xs.clone(), ys.clone()])
                .unwrap()
                .as_num()
                - 5.0)
                .abs()
                < 1e-12
        );
        assert!(
            (eval_builtin_fn("interp", &[Value::Num(-5.0), xs.clone(), ys.clone()])
                .unwrap()
                .as_num()
                - 0.0)
                .abs()
                < 1e-12
        );
        assert!(
            (eval_builtin_fn("interp", &[Value::Num(9.0), xs, ys]).unwrap().as_num() - 20.0).abs()
                < 1e-12
        );

        let rot = eval_builtin_fn(
            "rotate_vec2",
            &[
                Value::Vec2([1.0, 0.0]),
                Value::Num(std::f64::consts::FRAC_PI_2),
            ],
        )
        .unwrap();
        let Value::Vec2([rx, ry]) = rot else {
            panic!("expected Vec2")
        };
        assert!(rx.abs() < 1e-12 && (ry - 1.0).abs() < 1e-12);

        let refl = eval_builtin_fn("reflect", &[Value::Vec2([1.0, -1.0]), Value::Vec2([0.0, 1.0])])
            .unwrap();
        let Value::Vec2([fx, fy]) = refl else {
            panic!("expected Vec2")
        };
        assert!((fx - 1.0).abs() < 1e-12 && (fy - 1.0).abs() < 1e-12);

        let proj = eval_builtin_fn("project", &[Value::Vec2([3.0, 4.0]), Value::Vec2([1.0, 0.0])])
            .unwrap();
        let Value::Vec2([px, py]) = proj else {
            panic!("expected Vec2")
        };
        assert!((px - 3.0).abs() < 1e-12 && py.abs() < 1e-12);

        let ang =
            eval_builtin_fn("angle_between", &[Value::Vec2([1.0, 0.0]), Value::Vec2([0.0, 1.0])])
                .unwrap()
                .as_num();
        assert!((ang - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    }

    #[test]
    fn tier2_logspace_filter_and_reduce_work_in_env() {
        let env = standard_environment();
        let Value::NativeFn(logspace_fn) = env.get("logspace").unwrap() else {
            panic!()
        };
        let res = logspace_fn(
            &[
                Value::Num(0.0),
                Value::Num(2.0),
                Value::Num(3.0),
                Value::Num(10.0),
                Value::Bool(true),
            ],
            &env,
        )
        .unwrap();
        let Value::List(items) = res else { panic!() };
        let vals: Vec<f64> = items.iter().map(Value::as_num).collect();
        assert!((vals[0] - 1.0).abs() < 1e-12);
        assert!((vals[1] - 10.0).abs() < 1e-12);
        assert!((vals[2] - 100.0).abs() < 1e-12);

        let Value::NativeFn(filter_fn) = env.get("list_filter").unwrap() else {
            panic!()
        };
        let pred = Value::NativeFn(Arc::new(|args, _| Ok(Value::Bool(args[0].as_num() > 2.0))));
        let kept = filter_fn(
            &[
                Value::List(Arc::from([
                    Value::Num(1.0),
                    Value::Num(3.0),
                    Value::Num(2.0),
                    Value::Num(5.0),
                ])),
                pred,
            ],
            &env,
        )
        .unwrap();
        let Value::List(kept_items) = kept else {
            panic!()
        };
        assert_eq!(kept_items.iter().map(Value::as_num).collect::<Vec<_>>(), vec![3.0, 5.0]);

        let Value::NativeFn(reduce_fn) = env.get("list_reduce").unwrap() else {
            panic!()
        };
        let add = Value::NativeFn(Arc::new(|args, _| {
            Ok(Value::Num(args[0].as_num() + args[1].as_num()))
        }));
        let total = reduce_fn(
            &[
                Value::Num(10.0),
                Value::List(Arc::from([Value::Num(1.0), Value::Num(2.0), Value::Num(3.0)])),
                add,
            ],
            &env,
        )
        .unwrap();
        assert_eq!(total.as_num(), 16.0);
    }

    #[test]
    fn domain_namespace_builtins_and_remap_work_end_to_end() {
        use crate::timeline::eval_shared::eval_builtin_fn;
        let env = standard_environment();

        // Bare prelude must not be polluted by new domain-only functions.
        for bare in [
            "damp",
            "refract",
            "angle_diff",
            "diff",
            "trapz",
            "bezier3",
            "gaussian",
        ] {
            assert!(env.get(bare).is_none(), "bare `{bare}` should not exist in prelude");
        }

        // Prelude remap / remap_clamped
        assert!(
            (eval_builtin_fn(
                "remap",
                &[
                    Value::Num(5.0),
                    Value::Num(0.0),
                    Value::Num(10.0),
                    Value::Num(100.0),
                    Value::Num(200.0)
                ]
            )
            .unwrap()
            .as_num()
                - 150.0)
                .abs()
                < 1e-12
        );
        assert!(
            (eval_builtin_fn(
                "remap_clamped",
                &[
                    Value::Num(15.0),
                    Value::Num(0.0),
                    Value::Num(10.0),
                    Value::Num(100.0),
                    Value::Num(200.0)
                ]
            )
            .unwrap()
            .as_num()
                - 200.0)
                .abs()
                < 1e-12
        );

        // phys::
        let damped = eval_builtin_fn(
            "phys::damp",
            &[
                Value::Num(0.0),
                Value::Num(10.0),
                Value::Num(2.0),
                Value::Num(0.5),
            ],
        )
        .unwrap()
        .as_num();
        assert!((damped - 10.0 * (1.0 - (-1.0_f64).exp())).abs() < 1e-12);
        let damped_v2 = eval_builtin_fn(
            "phys::damp",
            &[
                Value::Vec2([0.0, 0.0]),
                Value::Vec2([10.0, 20.0]),
                Value::Num(2.0),
                Value::Num(0.5),
            ],
        )
        .unwrap();
        let Value::Vec2([dx, dy]) = damped_v2 else {
            panic!("expected Vec2")
        };
        assert!((dx - damped).abs() < 1e-12 && (dy - 2.0 * damped).abs() < 1e-12);

        let clamped =
            eval_builtin_fn("phys::clamp_length", &[Value::Vec2([3.0, 4.0]), Value::Num(2.5)])
                .unwrap();
        let Value::Vec2([cx, cy]) = clamped else {
            panic!("expected Vec2")
        };
        assert!((cx - 1.5).abs() < 1e-12 && (cy - 2.0).abs() < 1e-12);

        let refr = eval_builtin_fn(
            "phys::refract",
            &[
                Value::Vec2([0.0, -1.0]),
                Value::Vec2([0.0, 1.0]),
                Value::Num(0.75),
            ],
        )
        .unwrap();
        let Value::Vec2([rx, ry]) = refr else {
            panic!("expected Vec2")
        };
        assert!(rx.abs() < 1e-12 && (ry + 1.0).abs() < 1e-12);

        let rot3 = eval_builtin_fn(
            "phys::rotate_vec3",
            &[
                Value::Vec3([1.0, 0.0, 0.0]),
                Value::Vec3([0.0, 0.0, 1.0]),
                Value::Num(std::f64::consts::FRAC_PI_2),
            ],
        )
        .unwrap();
        let Value::Vec3([r3x, r3y, r3z]) = rot3 else {
            panic!("expected Vec3")
        };
        assert!(r3x.abs() < 1e-12 && (r3y - 1.0).abs() < 1e-12 && r3z.abs() < 1e-12);

        let polar = eval_builtin_fn(
            "phys::from_polar",
            &[Value::Num(2.0), Value::Num(std::f64::consts::FRAC_PI_2)],
        )
        .unwrap();
        let Value::Vec2([px, py]) = polar else {
            panic!("expected Vec2")
        };
        assert!(px.abs() < 1e-12 && (py - 2.0).abs() < 1e-12);

        let sph = eval_builtin_fn(
            "phys::from_spherical",
            &[Value::Num(3.0), Value::Num(0.0), Value::Num(0.0)],
        )
        .unwrap();
        let Value::Vec3([sx, sy, sz]) = sph else {
            panic!("expected Vec3")
        };
        assert!(sx.abs() < 1e-12 && (sy - 3.0).abs() < 1e-12 && sz.abs() < 1e-12);

        // stats::
        let vals = Value::List(Arc::from([
            Value::Num(3.0),
            Value::Num(1.0),
            Value::Num(4.0),
            Value::Num(2.0),
        ]));
        assert_eq!(
            eval_builtin_fn("stats::arg_min", std::slice::from_ref(&vals)).unwrap().as_num(),
            1.0
        );
        assert_eq!(
            eval_builtin_fn("stats::arg_max", std::slice::from_ref(&vals)).unwrap().as_num(),
            2.0
        );
        let diffs = eval_builtin_fn("stats::diff", &[vals]).unwrap();
        let Value::List(d_items) = diffs else {
            panic!("expected List")
        };
        assert_eq!(d_items.len(), 3);
        assert!(
            (d_items[0].as_num() + 2.0).abs() < 1e-12 && (d_items[1].as_num() - 3.0).abs() < 1e-12
        );

        let xs = Value::List(Arc::from([Value::Num(0.0), Value::Num(1.0), Value::Num(2.0)]));
        let ys = Value::List(Arc::from([Value::Num(0.0), Value::Num(2.0), Value::Num(4.0)]));
        assert!((eval_builtin_fn("stats::trapz", &[xs, ys]).unwrap().as_num() - 4.0).abs() < 1e-12);

        // curve::
        let b2 = eval_builtin_fn(
            "curve::bezier2",
            &[
                Value::Num(0.0),
                Value::Num(2.0),
                Value::Num(4.0),
                Value::Num(0.5),
            ],
        )
        .unwrap()
        .as_num();
        assert!((b2 - 2.0).abs() < 1e-12);
        let b3 = eval_builtin_fn(
            "curve::bezier3",
            &[
                Value::Vec2([0.0, 0.0]),
                Value::Vec2([0.0, 2.0]),
                Value::Vec2([2.0, 2.0]),
                Value::Vec2([2.0, 0.0]),
                Value::Num(0.5),
            ],
        )
        .unwrap();
        let Value::Vec2([bx, by]) = b3 else {
            panic!("expected Vec2")
        };
        assert!((bx - 1.0).abs() < 1e-12 && (by - 1.5).abs() < 1e-12);
        let cr = eval_builtin_fn(
            "curve::catmull_rom",
            &[
                Value::Num(0.0),
                Value::Num(1.0),
                Value::Num(2.0),
                Value::Num(3.0),
                Value::Num(0.5),
            ],
        )
        .unwrap()
        .as_num();
        assert!((cr - 1.5).abs() < 1e-12);
        let pulse_mid = eval_builtin_fn(
            "curve::smooth_pulse",
            &[
                Value::Num(0.0),
                Value::Num(2.0),
                Value::Num(0.4),
                Value::Num(1.0),
            ],
        )
        .unwrap()
        .as_num();
        let pulse_out = eval_builtin_fn(
            "curve::smooth_pulse",
            &[
                Value::Num(0.0),
                Value::Num(2.0),
                Value::Num(0.4),
                Value::Num(2.5),
            ],
        )
        .unwrap()
        .as_num();
        assert!((pulse_mid - 1.0).abs() < 1e-12 && pulse_out.abs() < 1e-12);

        // QualifiedPath VM lowering & execution for namespaced ScalarOp
        let ctx = CompileContext::default().with_param("x", HirTy::Scalar);
        let q_expr = animatix_syntax::ast::Expr::Call(
            Box::new(animatix_syntax::ast::Expr::QualifiedPath(vec![
                "curve".into(),
                "gaussian".into(),
            ])),
            vec![
                animatix_syntax::ast::CallArgument::positional(animatix_syntax::ast::Expr::Ident(
                    "x".into(),
                )),
                animatix_syntax::ast::CallArgument::positional(animatix_syntax::ast::Expr::Num(
                    0.0,
                )),
                animatix_syntax::ast::CallArgument::positional(animatix_syntax::ast::Expr::Num(
                    1.0,
                )),
            ],
        );
        let prog = compile_expr(&q_expr, &ctx).expect("curve::gaussian should compile in VM");
        let mut scratch = SmallVec::new();
        assert!((prog.eval_scalar_1(0.0, &mut scratch) - 1.0).abs() < 1e-12);
    }
}
