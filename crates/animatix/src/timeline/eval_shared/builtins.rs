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
        "lerp" => eval_lerp(args),
        "dot" => eval_dot(args),
        "cross" => eval_cross(args),
        "length" => eval_length(args),
        "normalize" => eval_normalize(args),
        "distance" => eval_distance(args),
        "rotate_vec2" => eval_rotate_vec2(args),
        "reflect" => eval_reflect(args),
        "project" => eval_project(args),
        "angle_between" => eval_angle_between(args),
        "mean" => eval_mean(args),
        "variance" => eval_variance(args),
        "std_dev" => eval_std_dev(args),
        "prod" => eval_prod(args),
        "list_min" => eval_list_min(args),
        "list_max" => eval_list_max(args),
        "cumsum" => eval_cumsum(args),
        "interp" => eval_interp(args),
        "list_swap" => {
            if args.len() != 3 {
                return Err(EvalError::TypeMismatch(format!(
                    "list_swap requires 3 arguments (list, i, j), got {}",
                    args.len()
                )));
            }
            match &args[0] {
                Value::List(items) => {
                    let i = args[1].as_num() as usize;
                    let j = args[2].as_num() as usize;
                    if i >= items.len() || j >= items.len() {
                        tracing::warn!(
                            "list_swap: index out of range (len={}, i={}, j={})",
                            items.len(),
                            i,
                            j
                        );
                        return Ok(Value::List(items.clone()));
                    }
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
                    let i = args[1].as_num() as usize;
                    let new_value = args[2].clone();
                    if i >= items.len() {
                        tracing::warn!(
                            "list_set: index {} out of range for list of length {}",
                            i,
                            items.len()
                        );
                        return Ok(Value::List(items.clone()));
                    }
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
        "sum" => {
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
        "curve_at" => eval_curve_at(args),
        "curve_smooth" => eval_curve_smooth(args),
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
        (Value::Color(a), Value::Color(b)) => Ok(Value::Color([
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ])),
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "lerp expects matching Num, Vec2, Vec3, or Color endpoints, got {a:?} and {b:?}"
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
    if args.len() != 3 {
        return Err(EvalError::TypeMismatch(format!(
            "interp requires 3 arguments (x, xs, ys), got {}",
            args.len()
        )));
    }
    let x = value_to_f64(&args[0])?;
    let xs = extract_num_sequence("interp", &args[1])?;
    let ys = extract_num_sequence("interp", &args[2])?;
    if xs.is_empty() || xs.len() != ys.len() {
        return Err(EvalError::TypeMismatch(format!(
            "interp requires non-empty xs and ys of equal length, got {} and {}",
            xs.len(),
            ys.len()
        )));
    }
    if x.is_nan() {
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
    let idx = xs.partition_point(|&xi| xi < x);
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
        let t = (x - x0) / span;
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
            let cos_theta =
                ((a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / denom).clamp(-1.0, 1.0);
            Ok(Value::Num(cos_theta.acos()))
        },
        (a, b) => Err(EvalError::TypeMismatch(format!(
            "angle_between expects two Vec2 or two Vec3 values, got {a:?} and {b:?}"
        ))),
    }
}
