use std::sync::Arc;

use super::{Environment, EvalError, Value};

mod collections;
mod color;
mod scalar;
mod series;

pub(super) use collections::{invoke, require_callback};
pub(crate) use color::{oklab_from_srgb, srgb_from_oklab};
pub(crate) use scalar::{Num1Fn, Num2Fn, Num3Fn, ScalarBuiltin, lookup_scalar_builtin, splitmix64};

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
    scalar::register_numeric_fns(env);
    color::register_interpolation_fns(env);
    register_random_fn(env);
    collections::register(env);
    series::register_series_fn(env);
    register_property_query_fn(env);
    color::register_named_color_constants(env);
    color::register_rgb_constructors(env);
    color::register_with_alpha(env);
    register_vector_constructors(env);
    color::register_hsl_constructors(env);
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

/// `rand()` — non-deterministic; prefer `seeded_rand`/`noise` in `always` blocks.
fn register_random_fn(env: &mut Environment) {
    env.set("rand", Value::NativeFn(Arc::new(|_args, _env| Ok(Value::Num(fastrand::f64())))));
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
