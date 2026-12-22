//! Value formatting and `format()` evaluation backed by `animatix_core::format`.

use animatix_core::format::{FormatArgSpec, write_formatted_num, write_formatted_str};

use super::*;

pub(super) fn eval_unary_math(
    args: &[Value],
    name: &str,
    f: impl Fn(f64) -> f64,
) -> Result<Value, EvalError> {
    let x = single_num_arg(name, args)?;
    Ok(Value::Num(f(x)))
}

// ─── Shared format implementation ─────────────────────────────────────────────

/// Format one argument value for `format()` substitution.
pub(super) fn format_value(arg: &Value, spec: FormatArgSpec) -> String {
    match arg {
        Value::Null => "null".to_string(),
        Value::PropRef { label, prop } => {
            format!("&{label}.{prop} (not a value; read {label}.{prop})")
        },
        Value::Num(n) => {
            let mut out = String::with_capacity(16);
            write_formatted_num(&mut out, *n, spec);
            out
        },
        Value::Str(s) => {
            let mut out = String::with_capacity(s.len().max(usize::from(spec.width)));
            write_formatted_str(&mut out, s, spec);
            out
        },
        Value::Bool(b) => b.to_string(),
        Value::Vec2(v) => format!("({}, {})", v[0], v[1]),
        Value::Vec3(v) => format!("({}, {}, {})", v[0], v[1], v[2]),
        Value::Vec4(v) => {
            format!("({}, {}, {}, {})", v[0], v[1], v[2], v[3])
        },
        Value::Color(v) => {
            let to_u8 = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            let [r, g, b, a] = [to_u8(v[0]), to_u8(v[1]), to_u8(v[2]), to_u8(v[3])];
            if a == 255 {
                format!("#{r:02x}{g:02x}{b:02x}")
            } else {
                format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
            }
        },
        Value::List(items) => format!("{:?}", items),
        Value::Object(name, fields) => format!("{}({:?})", name, fields),
        Value::NativeFn(_) => "<NativeFn>".to_string(),
        Value::RegisteredFn { name, .. } => format!("<Callable({name})>"),
        Value::Closure(_, _, _) => "<Closure>".to_string(),
        Value::FluentResources(_) => "<FluentResources>".into(),
        Value::UserFn { name, .. } => format!("<UserFn({})>", name),
        Value::Duration(seconds) => {
            let mut out = String::with_capacity(16);
            write_formatted_num(&mut out, *seconds, spec);
            out.push('s');
            out
        },
        Value::Unit => "()".to_string(),
        Value::Easing(easing) => format!("{easing:?}"),
        Value::ActorRef(actor) => format!("<ActorRef({})>", actor.label()),
        Value::TimelinePlan(plan) => format!("<TimelinePlan({})>", plan.id()),
    }
}

pub(super) fn eval_format(args: &[Value]) -> Result<Value, EvalError> {
    let Some((template, rest)) = args.split_first() else {
        return Ok(Value::Str(String::new()));
    };
    let Value::Str(template) = template else {
        return Ok(Value::Str(String::new()));
    };
    let template: &str = template;
    let bytes = template.as_bytes();
    let mut output = String::with_capacity(template.len() + 16);
    let mut byte_pos = 0;
    let mut arg_index = 0;
    while let Some(offset) = template[byte_pos..].find(['{', '}']) {
        let brace = byte_pos + offset;
        output.push_str(&template[byte_pos..brace]);
        if bytes[brace] == b'{' {
            if bytes.get(brace + 1) == Some(&b'{') {
                output.push('{');
                byte_pos = brace + 2;
                continue;
            }
            let Some(close_off) = template[brace..].find('}') else {
                output.push_str(&template[brace..]);
                byte_pos = template.len();
                break;
            };
            let close = brace + close_off;
            let inner = &template[brace + 1..close];
            let spec = FormatArgSpec::parse_placeholder(inner).map_err(|err| {
                EvalError::TypeMismatch(format!("invalid format specifier '{{{inner}}}': {err}"))
            })?;
            if arg_index < rest.len() {
                output.push_str(&format_value(&rest[arg_index], spec));
                arg_index += 1;
            } else {
                output.push_str(&template[brace..=close]);
            }
            byte_pos = close + 1;
        } else {
            output.push('}');
            byte_pos = if bytes.get(brace + 1) == Some(&b'}') {
                brace + 2
            } else {
                brace + 1
            };
        }
    }
    output.push_str(&template[byte_pos..]);
    Ok(Value::Str(output))
}

// ─── Argument extraction ──────────────────────────────────────────────────────

/// Extract a single numeric argument, returning a type error otherwise.
pub(super) fn single_num_arg(name: &str, args: &[Value]) -> Result<f64, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::TypeMismatch(format!("{} expects 1 argument", name)));
    }
    match &args[0] {
        Value::Num(n) => Ok(*n),
        other => {
            Err(EvalError::TypeMismatch(format!("{} expects a number, got {:?}", name, other)))
        },
    }
}

/// Extract two numeric arguments, returning a type error otherwise.
pub(super) fn two_num_args(name: &str, args: &[Value]) -> Result<(f64, f64), EvalError> {
    if args.len() != 2 {
        return Err(EvalError::TypeMismatch(format!("{} expects 2 arguments", name)));
    }
    match (&args[0], &args[1]) {
        (Value::Num(a), Value::Num(b)) => Ok((*a, *b)),
        _ => Err(EvalError::TypeMismatch(format!(
            "{} expects numbers, got {:?} and {:?}",
            name, args[0], args[1]
        ))),
    }
}

/// Extract three numeric arguments, returning a type error otherwise.
pub(super) fn three_num_args(name: &str, args: &[Value]) -> Result<(f64, f64, f64), EvalError> {
    if args.len() != 3 {
        return Err(EvalError::TypeMismatch(format!("{} expects 3 arguments", name)));
    }
    match (&args[0], &args[1], &args[2]) {
        (Value::Num(a), Value::Num(b), Value::Num(c)) => Ok((*a, *b, *c)),
        _ => Err(EvalError::TypeMismatch(format!(
            "{} expects numbers, got {:?}, {:?}, {:?}",
            name, args[0], args[1], args[2]
        ))),
    }
}
