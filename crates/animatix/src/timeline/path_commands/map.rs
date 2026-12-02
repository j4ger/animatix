//! Pointwise mapping of a path's anchors and the tangent vectors at each anchor.

use super::{command, to_path};
use crate::timeline::builtins::{invoke, require_callback};
use crate::timeline::{Environment, EvalError, Value};
use kurbo::{CubicBez, PathEl, Point, QuadBez};

pub(super) fn path_map(args: &[Value], env: &Environment) -> Result<Value, EvalError> {
    let [commands, function, Value::Num(handle_scale)] = args else {
        return Err(EvalError::TypeMismatch(
            "path_map expects commands, a point function and a numeric handle scale".into(),
        ));
    };
    if !(0.0 < *handle_scale && *handle_scale <= 1.0) {
        return Err(EvalError::TypeMismatch("path_map handle_scale must be in (0, 1]".into()));
    }
    require_callback("path_map", function)?;
    let path = to_path(commands)?;
    let map = |point: Point| -> Result<Point, EvalError> {
        if !point.is_finite() {
            return Err(EvalError::TypeMismatch(
                "path_map encountered a non-finite sample point".into(),
            ));
        }
        let result = invoke(function, [Value::Vec2([point.x, point.y])], "path_map callback", env)?;
        if let Value::Vec2([x, y]) = result
            && x.is_finite()
            && y.is_finite()
        {
            Ok(Point::new(x, y))
        } else {
            Err(EvalError::TypeMismatch("path_map callback must return a finite Vec2".into()))
        }
    };

    // to_path guarantees that the first element initializes the source and mapped pens.
    let mut start = Point::ORIGIN;
    let mut source = Point::ORIGIN;
    let mut mapped_start = Point::ORIGIN;
    let mut mapped_source = Point::ORIGIN;
    let mut output = Vec::with_capacity(path.elements().len());
    for &element in path.elements() {
        let cubic = match element {
            PathEl::MoveTo(p) => {
                start = p;
                source = p;
                mapped_start = map(p)?;
                mapped_source = mapped_start;
                output.push(points_command("move_to", &[mapped_start]));
                continue;
            },
            PathEl::LineTo(p) => line_cubic(source, p),
            PathEl::QuadTo(control, p) => QuadBez::new(source, control, p).raise(),
            PathEl::CurveTo(c1, c2, p) => CubicBez::new(source, c1, c2, p),
            PathEl::ClosePath if source == start => {
                output.push(command("close", vec![]));
                continue;
            },
            PathEl::ClosePath => line_cubic(source, start),
        };
        let closing = matches!(element, PathEl::ClosePath);
        let end = if closing {
            mapped_start
        } else {
            map(cubic.p3)?
        };
        let transport = |anchor: Point, handle: Point, mapped: Point| -> Result<Point, EvalError> {
            if *handle_scale == 1.0 {
                return map(handle);
            }
            let sample = map(anchor.lerp(handle, *handle_scale))?;
            let control = mapped + (sample - mapped) / *handle_scale;
            if !control.is_finite() {
                return Err(EvalError::TypeMismatch(
                    "path_map produced a non-finite control point".into(),
                ));
            }
            Ok(control)
        };
        let c1 = transport(cubic.p0, cubic.p1, mapped_source)?;
        let c2 = transport(cubic.p3, cubic.p2, end)?;
        output.push(points_command("curve_to", &[c1, c2, end]));
        if closing {
            output.push(command("close", vec![]));
        }
        source = cubic.p3;
        mapped_source = end;
    }
    Ok(Value::List(output.into()))
}

// Evenly spaced handles give a straight segment its constant-speed tangent.
fn line_cubic(a: Point, b: Point) -> CubicBez {
    CubicBez::new(a, a.lerp(b, 1.0 / 3.0), b.lerp(a, 1.0 / 3.0), b)
}

fn points_command(name: &str, points: &[Point]) -> Value {
    command(name, points.iter().flat_map(|p| [Value::Num(p.x), Value::Num(p.y)]).collect())
}

#[cfg(test)]
mod tests;
