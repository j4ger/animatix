//! Shared builtin-function evaluation.

use crate::timeline::builtins::{ScalarBuiltin, lookup_scalar_builtin};

use super::convert::*;
use super::curves::*;
use super::format::*;
use super::*;

/// Evaluate a builtin function by name with already-evaluated arguments.
///
/// Supports all pure scalar builtins registered in `timeline::builtins`
/// (plus the `log` alias for `ln`), as well as vector, list, curve, and
/// string-formatting builtins handled by the IR and tree-walker paths.
pub fn eval_builtin_fn(name: &str, args: &[Value]) -> Result<Value, EvalError> {
    if let Some(scalar) = lookup_scalar_builtin(name) {
        use animatix_core::builtins::scalar::ScalarArity;
        return match scalar {
            ScalarBuiltin::Op(op) => match op.arity() {
                ScalarArity::Unary => eval_unary_math(args, name, |x| op.eval1(x)),
                ScalarArity::Binary => {
                    let (a, b) = two_num_args(name, args)?;
                    Ok(Value::Num(op.eval2(a, b)))
                },
                ScalarArity::Ternary => {
                    let (a, b, c) = three_num_args(name, args)?;
                    Ok(Value::Num(op.eval3(a, b, c)))
                },
            },
            ScalarBuiltin::Unary(f) => eval_unary_math(args, name, f),
            ScalarBuiltin::Binary(f) => {
                let (a, b) = two_num_args(name, args)?;
                Ok(Value::Num(f(a, b)))
            },
            ScalarBuiltin::Ternary(f) => {
                let (a, b, c) = three_num_args(name, args)?;
                Ok(Value::Num(f(a, b, c)))
            },
        };
    }

    match name {
        "format" => eval_format(args),
        "lerp" | "mix" => eval_lerp(args),
        "dot" => eval_dot(args),
        "cross" => eval_cross(args),
        "length" => eval_length(args),
        "normalize" => eval_normalize(args),
        "distance" => eval_distance(args),
        "rotate_vec2" => eval_rotate_vec2(args),
        "reflect" => eval_reflect(args),
        "project" => eval_project(args),
        "angle_between" => eval_angle_between(args),
        "remap" => eval_remap(args, false),
        "remap_clamped" => eval_remap(args, true),
        "phys::damp" => eval_phys_damp(args),
        "phys::refract" => eval_phys_refract(args),
        "phys::clamp_length" => eval_phys_clamp_length(args),
        "phys::rotate_vec3" => eval_phys_rotate_vec3(args),
        "phys::from_polar" => eval_phys_from_polar(args),
        "phys::from_spherical" => eval_phys_from_spherical(args),
        "mean" | "stats::mean" => eval_mean(args),
        "variance" | "stats::variance" => eval_variance(args),
        "std_dev" | "stats::std_dev" => eval_std_dev(args),
        "prod" | "stats::prod" => eval_prod(args),
        "list_min" | "stats::min" => eval_list_min(args),
        "list_max" | "stats::max" => eval_list_max(args),
        "cumsum" | "stats::cumsum" => eval_cumsum(args),
        "interp" | "stats::interp" => eval_interp(args),
        "stats::diff" => eval_stats_diff(args),
        "stats::trapz" => eval_stats_trapz(args),
        "stats::arg_min" => eval_stats_arg_min(args),
        "stats::arg_max" => eval_stats_arg_max(args),
        "curve::bezier2" => eval_curve_bezier2(args),
        "curve::bezier3" => eval_curve_bezier3(args),
        "curve::catmull_rom" => eval_curve_catmull_rom(args),
        "curve::smooth_pulse" => eval_curve_smooth_pulse(args),
        "list_swap" => {
            if args.len() != 3 {
                return Err(EvalError::TypeMismatch(format!(
                    "list_swap requires 3 arguments (list, i, j), got {}",
                    args.len()
                )));
            }
            match &args[0] {
                Value::List(items) => {
                    let i = expect_list_index("list_swap", &args[1], items.len())?;
                    let j = expect_list_index("list_swap", &args[2], items.len())?;
                    let mut new_list = items.to_vec();
                    new_list.swap(i, j);
                    Ok(Value::List(new_list.into()))
                },
                _ => Err(EvalError::TypeMismatch(format!(
                    "list_swap requires a list as first argument, got {:?}",
                    args[0]
                ))),
            }
        },
        "list_set" => {
            if args.len() != 3 {
                return Err(EvalError::TypeMismatch(format!(
                    "list_set requires 3 arguments (list, i, value), got {}",
                    args.len()
                )));
            }
            match &args[0] {
                Value::List(items) => {
                    let i = expect_list_index("list_set", &args[1], items.len())?;
                    let new_value = args[2].clone();
                    let mut new_list = items.to_vec();
                    new_list[i] = new_value;
                    Ok(Value::List(new_list.into()))
                },
                _ => Err(EvalError::TypeMismatch(format!(
                    "list_set requires a list as first argument, got {:?}",
                    args[0]
                ))),
            }
        },
        "factorial" => {
            let n = single_num_arg(name, args)?;
            if n < 0.0 || n.fract() != 0.0 {
                return Err(EvalError::TypeMismatch(format!(
                    "factorial expects a non-negative integer, got {}",
                    n
                )));
            }
            if n > 170.0 {
                return Err(EvalError::TypeMismatch(format!(
                    "factorial overflows for n = {} (max 170)",
                    n as u64
                )));
            }
            Ok(Value::Num(animatix_core::builtins::scalar::factorial_f64(n)))
        },
        "sum" | "stats::sum" => {
            let Some(items) = args.first() else {
                return Err(EvalError::TypeMismatch("sum requires 1 argument (list)".to_string()));
            };
            match items {
                // List literals of 2-4 numeric items evaluate to Vec2/3/4;
                // summing their components keeps `{1, 2, 3}` and `{1, 2, 3,
                // 3.5}` usable as sums too.
                Value::List(items) => {
                    let mut acc = 0.0_f64;
                    for item in items.iter() {
                        acc += value_to_f64(item)?;
                    }
                    Ok(Value::Num(acc))
                },
                Value::Vec2(v) => Ok(Value::Num(v[0] + v[1])),
                Value::Vec3(v) => Ok(Value::Num(v[0] + v[1] + v[2])),
                Value::Vec4(v) => Ok(Value::Num(v[0] + v[1] + v[2] + v[3])),
                other => {
                    Err(EvalError::TypeMismatch(format!("sum requires a list, got {:?}", other)))
                },
            }
        },
        "curve_at" | "curve::at" => eval_curve_at(args),
        "curve_smooth" | "curve::smooth" => eval_curve_smooth(args),
        _ => Err(EvalError::UndefinedVariable(name.to_string())),
    }
}

// ─── Curve functions ────────────────────────────────────────────────────────

/// Zero-allocation view over a piecewise-linear curve stored in a Value::List.
#[derive(Clone, Copy)]
pub(crate) struct CurveSlice<'a> {
    items: &'a [Value],
}

impl<'a> CurveSlice<'a> {
    pub(crate) fn new(value: &'a Value) -> Result<Self, EvalError> {
        match value {
            Value::List(items) => {
                if items.len() % 2 != 0 {
                    return Err(EvalError::TypeMismatch(format!(
                        "Curve list must have an even number of elements [t0, v0, t1, v1, ...], got length {}",
                        items.len()
                    )));
                }
                for item in items.iter() {
                    if !matches!(item, Value::Num(_)) {
                        return Err(EvalError::TypeMismatch(format!(
                            "Curve expects numerical elements, got {:?}",
                            item
                        )));
                    }
                }
                Ok(CurveSlice { items })
            },
            other => Err(EvalError::TypeMismatch(format!(
                "Curve expects a List<Num> as first argument, got {:?}",
                other
            ))),
        }
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.items.len() / 2
    }

    #[inline]
    pub(crate) fn get(&self, idx: usize) -> (f64, f64) {
        match (&self.items[idx * 2], &self.items[idx * 2 + 1]) {
            (Value::Num(t), Value::Num(v)) => (*t, *v),
            _ => (0.0, 0.0),
        }
    }

    #[inline]
    pub(crate) fn first(&self) -> Option<(f64, f64)> {
        if self.is_empty() {
            None
        } else {
            Some(self.get(0))
        }
    }

    #[inline]
    pub(crate) fn last(&self) -> Option<(f64, f64)> {
        let n = self.len();
        if n == 0 { None } else { Some(self.get(n - 1)) }
    }

    pub(crate) fn binary_search_by_t(&self, t: f64) -> Result<usize, usize> {
        let mut low = 0;
        let mut high = self.len();
        while low < high {
            let mid = low + (high - low) / 2;
            let (pt, _) = self.get(mid);
            if pt < t {
                low = mid + 1;
            } else if pt > t {
                high = mid;
            } else {
                return Ok(mid);
            }
        }
        Err(low)
    }
}

pub(crate) fn eval_lerp(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::TypeMismatch(format!(
            "lerp requires 3 arguments, got {}",
            args.len()
        )));
    }
    let Value::Num(t) = args[2] else {
        return Err(EvalError::TypeMismatch(format!("lerp expects t as Num, got {:?}", args[2])));
    };
    match (&args[0], &args[1]) {
        (Value::Num(a), Value::Num(b)) => Ok(Value::Num(a + (b - a) * t)),
        (Value::Vec2(a), Value::Vec2(b)) => {
            Ok(Value::Vec2([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]))
        },
        (Value::Vec3(a), Value::Vec3(b)) => Ok(Value::Vec3([
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ])),
        (Value::Vec4(a), Value::Vec4(b)) => Ok(Value::Vec4([
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ])),
        (Value::Color(a), Value::Color(b)) => Ok(Value::Color([
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ])),
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "lerp expects matching Num, Vec2, Vec3, Vec4, or Color endpoints, got {a:?} and {b:?}"
        ))),
    }
}

pub(crate) fn eval_dot(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "dot requires 2 arguments, got {}",
            args.len()
        )));
    }
    match (&args[0], &args[1]) {
        (Value::Vec2(a), Value::Vec2(b)) => Ok(Value::Num(a[0] * b[0] + a[1] * b[1])),
        (Value::Vec3(a), Value::Vec3(b)) => Ok(Value::Num(a[0] * b[0] + a[1] * b[1] + a[2] * b[2])),
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "dot expects two Vec2 or two Vec3 values, got {a:?} and {b:?}"
        ))),
    }
}

pub(crate) fn eval_cross(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "cross requires 2 arguments, got {}",
            args.len()
        )));
    }
    match (&args[0], &args[1]) {
        (Value::Vec3(a), Value::Vec3(b)) => Ok(Value::Vec3([
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ])),
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "cross expects two Vec3 values, got {a:?} and {b:?}"
        ))),
    }
}

pub(crate) fn eval_length(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "length requires 1 argument, got {}",
            args.len()
        )));
    }
    match &args[0] {
        Value::Vec2([x, y]) => Ok(Value::Num((x * x + y * y).sqrt())),
        Value::Vec3([x, y, z]) => Ok(Value::Num((x * x + y * y + z * z).sqrt())),
        other => {
            Err(EvalError::TypeMismatch(format!("length expects Vec2 or Vec3, got {other:?}")))
        },
    }
}

pub(crate) fn eval_normalize(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "normalize requires 1 argument, got {}",
            args.len()
        )));
    }
    match &args[0] {
        Value::Vec2([x, y]) => {
            let len = (x * x + y * y).sqrt();
            if len > 0.0 {
                Ok(Value::Vec2([x / len, y / len]))
            } else {
                Ok(Value::Vec2([0.0, 0.0]))
            }
        },
        Value::Vec3([x, y, z]) => {
            let len = (x * x + y * y + z * z).sqrt();
            if len > 0.0 {
                Ok(Value::Vec3([x / len, y / len, z / len]))
            } else {
                Ok(Value::Vec3([0.0, 0.0, 0.0]))
            }
        },
        other => Err(EvalError::TypeMismatch(format!(
            "normalize expects Vec2 or Vec3, got {other:?}"
        ))),
    }
}

pub(crate) fn eval_distance(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "distance requires 2 arguments, got {}",
            args.len()
        )));
    }
    match (&args[0], &args[1]) {
        (Value::Vec2(a), Value::Vec2(b)) => {
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            Ok(Value::Num((dx * dx + dy * dy).sqrt()))
        },
        (Value::Vec3(a), Value::Vec3(b)) => {
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let dz = b[2] - a[2];
            Ok(Value::Num((dx * dx + dy * dy + dz * dz).sqrt()))
        },
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "distance expects two Vec2 or two Vec3 values, got {a:?} and {b:?}"
        ))),
    }
}

fn extract_num_sequence(name: &str, value: &Value) -> Result<Vec<f64>, EvalError> {
    match value {
        Value::List(items) => items.iter().map(value_to_f64).collect(),
        Value::Vec2(v) => Ok(v.to_vec()),
        Value::Vec3(v) => Ok(v.to_vec()),
        Value::Vec4(v) => Ok(v.to_vec()),
        other => Err(EvalError::TypeMismatch(format!("{name} requires a list, got {other:?}"))),
    }
}

pub(crate) fn eval_mean(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "mean requires 1 argument (list), got {}",
            args.len()
        )));
    }
    let vals = extract_num_sequence("mean", &args[0])?;
    if vals.is_empty() {
        return Err(EvalError::TypeMismatch("mean requires a non-empty list".into()));
    }
    let sum: f64 = vals.iter().sum();
    Ok(Value::Num(sum / vals.len() as f64))
}

pub(crate) fn eval_variance(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "variance requires 1 argument (list), got {}",
            args.len()
        )));
    }
    let vals = extract_num_sequence("variance", &args[0])?;
    if vals.is_empty() {
        return Err(EvalError::TypeMismatch("variance requires a non-empty list".into()));
    }
    let n = vals.len() as f64;
    let mean = vals.iter().sum::<f64>() / n;
    let sq_sum: f64 = vals.iter().map(|v| (v - mean).powi(2)).sum();
    Ok(Value::Num(sq_sum / n))
}

pub(crate) fn eval_std_dev(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "std_dev requires 1 argument (list), got {}",
            args.len()
        )));
    }
    match eval_variance(args)? {
        Value::Num(v) => Ok(Value::Num(v.sqrt())),
        other => Ok(other),
    }
}

pub(crate) fn eval_prod(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "prod requires 1 argument (list), got {}",
            args.len()
        )));
    }
    let vals = extract_num_sequence("prod", &args[0])?;
    Ok(Value::Num(vals.into_iter().product()))
}

pub(crate) fn eval_list_min(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "list_min requires 1 argument (list), got {}",
            args.len()
        )));
    }
    let vals = extract_num_sequence("list_min", &args[0])?;
    if vals.is_empty() {
        return Err(EvalError::TypeMismatch("list_min requires a non-empty list".into()));
    }
    let mut best = vals[0];
    for &v in &vals[1..] {
        if v.is_nan() || best.is_nan() {
            return Ok(Value::Num(f64::NAN));
        }
        if v < best {
            best = v;
        }
    }
    Ok(Value::Num(best))
}

pub(crate) fn eval_list_max(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "list_max requires 1 argument (list), got {}",
            args.len()
        )));
    }
    let vals = extract_num_sequence("list_max", &args[0])?;
    if vals.is_empty() {
        return Err(EvalError::TypeMismatch("list_max requires a non-empty list".into()));
    }
    let mut best = vals[0];
    for &v in &vals[1..] {
        if v.is_nan() || best.is_nan() {
            return Ok(Value::Num(f64::NAN));
        }
        if v > best {
            best = v;
        }
    }
    Ok(Value::Num(best))
}

pub(crate) fn eval_cumsum(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "cumsum requires 1 argument (list), got {}",
            args.len()
        )));
    }
    let vals = extract_num_sequence("cumsum", &args[0])?;
    let mut acc = 0.0_f64;
    let out: Vec<Value> = vals
        .into_iter()
        .map(|v| {
            acc += v;
            Value::Num(acc)
        })
        .collect();
    Ok(Value::List(out.into()))
}

pub(crate) fn eval_interp(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(EvalError::TypeMismatch(format!(
            "interp requires 3 or 4 arguments (x, xs, ys, easing?), got {}",
            args.len()
        )));
    }
    let x = value_to_f64(&args[0])?;
    let xs = extract_num_sequence("interp", &args[1])?;
    let ys = extract_num_sequence("interp", &args[2])?;
    let easing = match args.get(3) {
        None | Some(Value::Null) => None,
        Some(Value::Easing(easing)) => Some(*easing),
        Some(other) => {
            return Err(EvalError::TypeMismatch(format!(
                "interp expects an Easing as the 4th argument, got {other:?}"
            )));
        },
    };
    if xs.is_empty() || xs.len() != ys.len() {
        return Err(EvalError::TypeMismatch(format!(
            "interp requires non-empty xs and ys of equal length, got {} and {}",
            xs.len(),
            ys.len()
        )));
    }
    if x.is_nan() || xs.iter().any(|v| v.is_nan()) || ys.iter().any(|v| v.is_nan()) {
        return Ok(Value::Num(f64::NAN));
    }
    if xs.len() == 1 || x <= xs[0] {
        return Ok(Value::Num(ys[0]));
    }
    let last = xs.len() - 1;
    if x >= xs[last] {
        return Ok(Value::Num(ys[last]));
    }
    // Binary search for the right interval [xs[idx - 1], xs[idx]] containing x.
    let idx = xs.partition_point(|&xi| xi < x).min(last);
    if idx == 0 {
        return Ok(Value::Num(ys[0]));
    }
    if xs[idx] == x {
        return Ok(Value::Num(ys[idx]));
    }
    let x0 = xs[idx - 1];
    let x1 = xs[idx];
    let y0 = ys[idx - 1];
    let y1 = ys[idx];
    let span = x1 - x0;
    if span == 0.0 {
        Ok(Value::Num(y0))
    } else {
        let raw_t = (x - x0) / span;
        let t = match easing {
            Some(e) => f64::from(e.apply(raw_t as f32)),
            None => raw_t,
        };
        Ok(Value::Num(y0 + (y1 - y0) * t))
    }
}

pub(crate) fn eval_rotate_vec2(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "rotate_vec2 requires 2 arguments (v, angle), got {}",
            args.len()
        )));
    }
    let Value::Vec2([x, y]) = args[0] else {
        return Err(EvalError::TypeMismatch(format!(
            "rotate_vec2 expects Vec2 as first argument, got {:?}",
            args[0]
        )));
    };
    let angle = value_to_f64(&args[1])?;
    let (s, c) = angle.sin_cos();
    Ok(Value::Vec2([x * c - y * s, x * s + y * c]))
}

pub(crate) fn eval_reflect(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "reflect requires 2 arguments (v, normal), got {}",
            args.len()
        )));
    }
    match (&args[0], &args[1]) {
        (Value::Vec2(v), Value::Vec2(n)) => {
            let nn = n[0] * n[0] + n[1] * n[1];
            if nn == 0.0 {
                return Ok(Value::Vec2(*v));
            }
            let k = 2.0 * (v[0] * n[0] + v[1] * n[1]) / nn;
            Ok(Value::Vec2([v[0] - k * n[0], v[1] - k * n[1]]))
        },
        (Value::Vec3(v), Value::Vec3(n)) => {
            let nn = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
            if nn == 0.0 {
                return Ok(Value::Vec3(*v));
            }
            let k = 2.0 * (v[0] * n[0] + v[1] * n[1] + v[2] * n[2]) / nn;
            Ok(Value::Vec3([v[0] - k * n[0], v[1] - k * n[1], v[2] - k * n[2]]))
        },
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "reflect expects two Vec2 or two Vec3 values, got {a:?} and {b:?}"
        ))),
    }
}

pub(crate) fn eval_project(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "project requires 2 arguments (a, b), got {}",
            args.len()
        )));
    }
    match (&args[0], &args[1]) {
        (Value::Vec2(a), Value::Vec2(b)) => {
            let bb = b[0] * b[0] + b[1] * b[1];
            if bb == 0.0 {
                return Ok(Value::Vec2([0.0, 0.0]));
            }
            let k = (a[0] * b[0] + a[1] * b[1]) / bb;
            Ok(Value::Vec2([k * b[0], k * b[1]]))
        },
        (Value::Vec3(a), Value::Vec3(b)) => {
            let bb = b[0] * b[0] + b[1] * b[1] + b[2] * b[2];
            if bb == 0.0 {
                return Ok(Value::Vec3([0.0, 0.0, 0.0]));
            }
            let k = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / bb;
            Ok(Value::Vec3([k * b[0], k * b[1], k * b[2]]))
        },
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "project expects two Vec2 or two Vec3 values, got {a:?} and {b:?}"
        ))),
    }
}

pub(crate) fn eval_angle_between(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "angle_between requires 2 arguments (a, b), got {}",
            args.len()
        )));
    }
    match (&args[0], &args[1]) {
        (Value::Vec2(a), Value::Vec2(b)) => {
            let denom = (a[0] * a[0] + a[1] * a[1]).sqrt() * (b[0] * b[0] + b[1] * b[1]).sqrt();
            if denom == 0.0 {
                return Ok(Value::Num(0.0));
            }
            let cos_theta = ((a[0] * b[0] + a[1] * b[1]) / denom).clamp(-1.0, 1.0);
            Ok(Value::Num(cos_theta.acos()))
        },
        (Value::Vec3(a), Value::Vec3(b)) => {
            let denom = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
                * (b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).sqrt();
            if denom == 0.0 {
                return Ok(Value::Num(0.0));
            }
            let cos_theta = ((a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / denom).clamp(-1.0, 1.0);
            Ok(Value::Num(cos_theta.acos()))
        },
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "angle_between expects two Vec2 or two Vec3 values, got {a:?} and {b:?}"
        ))),
    }
}

pub(crate) fn eval_remap(args: &[Value], clamped: bool) -> Result<Value, EvalError> {
    let name = if clamped { "remap_clamped" } else { "remap" };
    if args.len() != 5 {
        return Err(EvalError::TypeMismatch(format!(
            "{name} requires 5 arguments (x, in_lo, in_hi, out_lo, out_hi), got {}",
            args.len()
        )));
    }
    let x = value_to_f64(&args[0])?;
    let in_lo = value_to_f64(&args[1])?;
    let in_hi = value_to_f64(&args[2])?;
    let out_lo = value_to_f64(&args[3])?;
    let out_hi = value_to_f64(&args[4])?;
    let span = in_hi - in_lo;
    if span == 0.0 {
        return Ok(Value::Num(out_lo));
    }
    let mut t = (x - in_lo) / span;
    if clamped {
        t = t.clamp(0.0, 1.0);
    }
    Ok(Value::Num(out_lo + (out_hi - out_lo) * t))
}

pub(crate) fn eval_phys_damp(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 4 {
        return Err(EvalError::TypeMismatch(format!(
            "phys::damp requires 4 arguments (current, target, lambda, dt), got {}",
            args.len()
        )));
    }
    let lambda = value_to_f64(&args[2])?;
    let dt = value_to_f64(&args[3])?;
    let alpha = 1.0 - (-lambda * dt).exp();
    eval_lerp(&[args[0].clone(), args[1].clone(), Value::Num(alpha)])
}

pub(crate) fn eval_phys_refract(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::TypeMismatch(format!(
            "phys::refract requires 3 arguments (v, normal, eta), got {}",
            args.len()
        )));
    }
    let eta = value_to_f64(&args[2])?;
    match (&args[0], &args[1]) {
        (Value::Vec2(i), Value::Vec2(n)) => {
            let n_len = (n[0] * n[0] + n[1] * n[1]).sqrt();
            if n_len == 0.0 {
                return Ok(Value::Vec2([0.0, 0.0]));
            }
            let n = [n[0] / n_len, n[1] / n_len];
            let ndoti = n[0] * i[0] + n[1] * i[1];
            let k = 1.0 - eta * eta * (1.0 - ndoti * ndoti);
            if k < 0.0 {
                Ok(Value::Vec2([0.0, 0.0]))
            } else {
                let c = eta * ndoti + k.sqrt();
                Ok(Value::Vec2([eta * i[0] - c * n[0], eta * i[1] - c * n[1]]))
            }
        },
        (Value::Vec3(i), Value::Vec3(n)) => {
            let n_len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if n_len == 0.0 {
                return Ok(Value::Vec3([0.0, 0.0, 0.0]));
            }
            let n = [n[0] / n_len, n[1] / n_len, n[2] / n_len];
            let ndoti = n[0] * i[0] + n[1] * i[1] + n[2] * i[2];
            let k = 1.0 - eta * eta * (1.0 - ndoti * ndoti);
            if k < 0.0 {
                Ok(Value::Vec3([0.0, 0.0, 0.0]))
            } else {
                let c = eta * ndoti + k.sqrt();
                Ok(Value::Vec3([
                    eta * i[0] - c * n[0],
                    eta * i[1] - c * n[1],
                    eta * i[2] - c * n[2],
                ]))
            }
        },
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "phys::refract expects two Vec2 or two Vec3 values, got {a:?} and {b:?}"
        ))),
    }
}

pub(crate) fn eval_phys_clamp_length(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "phys::clamp_length requires 2 arguments (v, max_len), got {}",
            args.len()
        )));
    }
    let max_len = value_to_f64(&args[1])?;
    match &args[0] {
        Value::Vec2(v) => {
            if max_len <= 0.0 {
                return Ok(Value::Vec2([0.0, 0.0]));
            }
            let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
            if len > max_len && len > 0.0 {
                let s = max_len / len;
                Ok(Value::Vec2([v[0] * s, v[1] * s]))
            } else {
                Ok(Value::Vec2(*v))
            }
        },
        Value::Vec3(v) => {
            if max_len <= 0.0 {
                return Ok(Value::Vec3([0.0, 0.0, 0.0]));
            }
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if len > max_len && len > 0.0 {
                let s = max_len / len;
                Ok(Value::Vec3([v[0] * s, v[1] * s, v[2] * s]))
            } else {
                Ok(Value::Vec3(*v))
            }
        },
        other => Err(EvalError::TypeMismatch(format!(
            "phys::clamp_length expects Vec2 or Vec3, got {other:?}"
        ))),
    }
}

pub(crate) fn eval_phys_rotate_vec3(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::TypeMismatch(format!(
            "phys::rotate_vec3 requires 3 arguments (v, axis, angle), got {}",
            args.len()
        )));
    }
    let Value::Vec3(v) = args[0] else {
        return Err(EvalError::TypeMismatch(format!(
            "phys::rotate_vec3 expects Vec3 as first argument, got {:?}",
            args[0]
        )));
    };
    let Value::Vec3(axis) = args[1] else {
        return Err(EvalError::TypeMismatch(format!(
            "phys::rotate_vec3 expects Vec3 axis as second argument, got {:?}",
            args[1]
        )));
    };
    let angle = value_to_f64(&args[2])?;
    let axis_len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if axis_len == 0.0 {
        return Ok(Value::Vec3(v));
    }
    let k = [axis[0] / axis_len, axis[1] / axis_len, axis[2] / axis_len];
    let (s, c) = angle.sin_cos();
    let kxv = [
        k[1] * v[2] - k[2] * v[1],
        k[2] * v[0] - k[0] * v[2],
        k[0] * v[1] - k[1] * v[0],
    ];
    let kv = k[0] * v[0] + k[1] * v[1] + k[2] * v[2];
    let one_minus_c = 1.0 - c;
    Ok(Value::Vec3([
        v[0] * c + kxv[0] * s + k[0] * kv * one_minus_c,
        v[1] * c + kxv[1] * s + k[1] * kv * one_minus_c,
        v[2] * c + kxv[2] * s + k[2] * kv * one_minus_c,
    ]))
}

pub(crate) fn eval_phys_from_polar(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "phys::from_polar requires 2 arguments (r, angle), got {}",
            args.len()
        )));
    }
    let r = value_to_f64(&args[0])?;
    let angle = value_to_f64(&args[1])?;
    let (s, c) = angle.sin_cos();
    Ok(Value::Vec2([r * c, r * s]))
}

pub(crate) fn eval_phys_from_spherical(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::TypeMismatch(format!(
            "phys::from_spherical requires 3 arguments (r, theta, phi), got {}",
            args.len()
        )));
    }
    let r = value_to_f64(&args[0])?;
    let theta = value_to_f64(&args[1])?;
    let phi = value_to_f64(&args[2])?;
    let (sin_phi, cos_phi) = phi.sin_cos();
    let (sin_theta, cos_theta) = theta.sin_cos();
    Ok(Value::Vec3([
        r * sin_phi * cos_theta,
        r * cos_phi,
        r * sin_phi * sin_theta,
    ]))
}

pub(crate) fn eval_stats_diff(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "stats::diff requires 1 argument (values), got {}",
            args.len()
        )));
    }
    let vals = extract_num_sequence("stats::diff", &args[0])?;
    if vals.len() <= 1 {
        return Ok(Value::List(Vec::new().into()));
    }
    let out: Vec<Value> = vals.windows(2).map(|w| Value::Num(w[1] - w[0])).collect();
    Ok(Value::List(out.into()))
}

pub(crate) fn eval_stats_trapz(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!(
            "stats::trapz requires 2 arguments (xs, ys), got {}",
            args.len()
        )));
    }
    let xs = extract_num_sequence("stats::trapz", &args[0])?;
    let ys = extract_num_sequence("stats::trapz", &args[1])?;
    if xs.len() != ys.len() {
        return Err(EvalError::TypeMismatch(format!(
            "stats::trapz requires xs and ys of equal length, got {} and {}",
            xs.len(),
            ys.len()
        )));
    }
    if xs.len() <= 1 {
        return Ok(Value::Num(0.0));
    }
    let mut area = 0.0_f64;
    for i in 0..(xs.len() - 1) {
        area += 0.5 * (ys[i] + ys[i + 1]) * (xs[i + 1] - xs[i]);
    }
    Ok(Value::Num(area))
}

pub(crate) fn eval_stats_arg_min(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "stats::arg_min requires 1 argument (values), got {}",
            args.len()
        )));
    }
    let vals = extract_num_sequence("stats::arg_min", &args[0])?;
    if vals.is_empty() {
        return Err(EvalError::TypeMismatch("stats::arg_min requires a non-empty list".into()));
    }
    let mut best_idx = 0usize;
    let mut best = vals[0];
    if best.is_nan() {
        return Ok(Value::Num(f64::NAN));
    }
    for (i, &v) in vals.iter().enumerate().skip(1) {
        if v.is_nan() {
            return Ok(Value::Num(f64::NAN));
        }
        if v < best {
            best = v;
            best_idx = i;
        }
    }
    Ok(Value::Num(best_idx as f64))
}

pub(crate) fn eval_stats_arg_max(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!(
            "stats::arg_max requires 1 argument (values), got {}",
            args.len()
        )));
    }
    let vals = extract_num_sequence("stats::arg_max", &args[0])?;
    if vals.is_empty() {
        return Err(EvalError::TypeMismatch("stats::arg_max requires a non-empty list".into()));
    }
    let mut best_idx = 0usize;
    let mut best = vals[0];
    if best.is_nan() {
        return Ok(Value::Num(f64::NAN));
    }
    for (i, &v) in vals.iter().enumerate().skip(1) {
        if v.is_nan() {
            return Ok(Value::Num(f64::NAN));
        }
        if v > best {
            best = v;
            best_idx = i;
        }
    }
    Ok(Value::Num(best_idx as f64))
}

#[inline]
fn bezier2_scalar(p0: f64, p1: f64, p2: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * p0 + 2.0 * u * t * p1 + t * t * p2
}

#[inline]
fn bezier3_scalar(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    let u2 = u * u;
    let t2 = t * t;
    u2 * u * p0 + 3.0 * u2 * t * p1 + 3.0 * u * t2 * p2 + t2 * t * p3
}

#[inline]
fn catmull_rom_scalar(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

pub(crate) fn eval_curve_bezier2(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 4 {
        return Err(EvalError::TypeMismatch(format!(
            "curve::bezier2 requires 4 arguments (p0, p1, p2, t), got {}",
            args.len()
        )));
    }
    let t = value_to_f64(&args[3])?;
    match (&args[0], &args[1], &args[2]) {
        (Value::Num(a), Value::Num(b), Value::Num(c)) => {
            Ok(Value::Num(bezier2_scalar(*a, *b, *c, t)))
        },
        (Value::Vec2(a), Value::Vec2(b), Value::Vec2(c)) => Ok(Value::Vec2([
            bezier2_scalar(a[0], b[0], c[0], t),
            bezier2_scalar(a[1], b[1], c[1], t),
        ])),
        (Value::Vec3(a), Value::Vec3(b), Value::Vec3(c)) => Ok(Value::Vec3([
            bezier2_scalar(a[0], b[0], c[0], t),
            bezier2_scalar(a[1], b[1], c[1], t),
            bezier2_scalar(a[2], b[2], c[2], t),
        ])),
        (a, b, c) => Err(EvalError::TypeMismatch(format!(
            "curve::bezier2 expects three Num, Vec2, or Vec3 points, got {a:?}, {b:?}, {c:?}"
        ))),
    }
}

pub(crate) fn eval_curve_bezier3(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 5 {
        return Err(EvalError::TypeMismatch(format!(
            "curve::bezier3 requires 5 arguments (p0, p1, p2, p3, t), got {}",
            args.len()
        )));
    }
    let t = value_to_f64(&args[4])?;
    match (&args[0], &args[1], &args[2], &args[3]) {
        (Value::Num(a), Value::Num(b), Value::Num(c), Value::Num(d)) => {
            Ok(Value::Num(bezier3_scalar(*a, *b, *c, *d, t)))
        },
        (Value::Vec2(a), Value::Vec2(b), Value::Vec2(c), Value::Vec2(d)) => Ok(Value::Vec2([
            bezier3_scalar(a[0], b[0], c[0], d[0], t),
            bezier3_scalar(a[1], b[1], c[1], d[1], t),
        ])),
        (Value::Vec3(a), Value::Vec3(b), Value::Vec3(c), Value::Vec3(d)) => Ok(Value::Vec3([
            bezier3_scalar(a[0], b[0], c[0], d[0], t),
            bezier3_scalar(a[1], b[1], c[1], d[1], t),
            bezier3_scalar(a[2], b[2], c[2], d[2], t),
        ])),
        (a, b, c, d) => Err(EvalError::TypeMismatch(format!(
            "curve::bezier3 expects four Num, Vec2, or Vec3 points, got {a:?}, {b:?}, {c:?}, {d:?}"
        ))),
    }
}

pub(crate) fn eval_curve_catmull_rom(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 5 {
        return Err(EvalError::TypeMismatch(format!(
            "curve::catmull_rom requires 5 arguments (p0, p1, p2, p3, t), got {}",
            args.len()
        )));
    }
    let t = value_to_f64(&args[4])?;
    match (&args[0], &args[1], &args[2], &args[3]) {
        (Value::Num(a), Value::Num(b), Value::Num(c), Value::Num(d)) => {
            Ok(Value::Num(catmull_rom_scalar(*a, *b, *c, *d, t)))
        },
        (Value::Vec2(a), Value::Vec2(b), Value::Vec2(c), Value::Vec2(d)) => Ok(Value::Vec2([
            catmull_rom_scalar(a[0], b[0], c[0], d[0], t),
            catmull_rom_scalar(a[1], b[1], c[1], d[1], t),
        ])),
        (Value::Vec3(a), Value::Vec3(b), Value::Vec3(c), Value::Vec3(d)) => Ok(Value::Vec3([
            catmull_rom_scalar(a[0], b[0], c[0], d[0], t),
            catmull_rom_scalar(a[1], b[1], c[1], d[1], t),
            catmull_rom_scalar(a[2], b[2], c[2], d[2], t),
        ])),
        (a, b, c, d) => Err(EvalError::TypeMismatch(format!(
            "curve::catmull_rom expects four Num, Vec2, or Vec3 points, got {a:?}, {b:?}, {c:?}, {d:?}"
        ))),
    }
}

pub(crate) fn eval_curve_smooth_pulse(args: &[Value]) -> Result<Value, EvalError> {
    if args.len() != 4 {
        return Err(EvalError::TypeMismatch(format!(
            "curve::smooth_pulse requires 4 arguments (t0, t1, ramp, x), got {}",
            args.len()
        )));
    }
    let t0 = value_to_f64(&args[0])?;
    let t1 = value_to_f64(&args[1])?;
    let ramp = value_to_f64(&args[2])?;
    let x = value_to_f64(&args[3])?;
    if ramp <= 0.0 {
        return Ok(Value::Num(if x >= t0 && x <= t1 { 1.0 } else { 0.0 }));
    }
    let rise = animatix_core::builtins::scalar::ScalarOp::Smoothstep.eval3(t0, t0 + ramp, x);
    let fall = animatix_core::builtins::scalar::ScalarOp::Smoothstep.eval3(t1 - ramp, t1, x);
    Ok(Value::Num((rise - fall).clamp(0.0, 1.0)))
}

fn expect_list_index(name: &str, value: &Value, len: usize) -> Result<usize, EvalError> {
    let Value::Num(n) = value else {
        return Err(EvalError::TypeMismatch(format!(
            "{name} expects an integer index, got {value:?}"
        )));
    };
    if !n.is_finite() || *n < 0.0 || n.fract() != 0.0 {
        return Err(EvalError::TypeMismatch(format!(
            "{name} expects a non-negative integer index, got {n}"
        )));
    }
    let idx = *n as usize;
    if idx >= len {
        return Err(EvalError::TypeMismatch(format!(
            "{name}: index {idx} out of range for list of length {len}"
        )));
    }
    Ok(idx)
}
