use super::{CompiledExpr, GeometryLookup, evaluate_with_geometry};
use crate::timeline::{Environment, EvalError, Value};

pub(super) fn eval_make_vec(
    items: &[CompiledExpr],
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    match items.len() {
        2 => {
            let v0 = evaluate_with_geometry(&items[0], env, geometry)?;
            let v1 = evaluate_with_geometry(&items[1], env, geometry)?;
            if matches!((&v0, &v1), (Value::Num(_), Value::Num(_))) {
                Ok(Value::Vec2([v0.as_num(), v1.as_num()]))
            } else {
                make_vec_value(vec![v0, v1])
            }
        },
        3 => {
            let v0 = evaluate_with_geometry(&items[0], env, geometry)?;
            let v1 = evaluate_with_geometry(&items[1], env, geometry)?;
            let v2 = evaluate_with_geometry(&items[2], env, geometry)?;
            if matches!((&v0, &v1, &v2), (Value::Num(_), Value::Num(_), Value::Num(_))) {
                Ok(Value::Vec3([v0.as_num(), v1.as_num(), v2.as_num()]))
            } else {
                make_vec_value(vec![v0, v1, v2])
            }
        },
        4 => {
            let v0 = evaluate_with_geometry(&items[0], env, geometry)?;
            let v1 = evaluate_with_geometry(&items[1], env, geometry)?;
            let v2 = evaluate_with_geometry(&items[2], env, geometry)?;
            let v3 = evaluate_with_geometry(&items[3], env, geometry)?;
            if matches!(
                (&v0, &v1, &v2, &v3),
                (Value::Num(_), Value::Num(_), Value::Num(_), Value::Num(_))
            ) {
                Ok(Value::Vec4([v0.as_num(), v1.as_num(), v2.as_num(), v3.as_num()]))
            } else {
                make_vec_value(vec![v0, v1, v2, v3])
            }
        },
        _ => {
            let values = items
                .iter()
                .map(|item| evaluate_with_geometry(item, env, geometry))
                .collect::<Result<Vec<_>, _>>()?;
            make_vec_value(values)
        },
    }
}

pub(super) fn eval_index(
    container: &CompiledExpr,
    index: &CompiledExpr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<Value, EvalError> {
    let (container, index) = evaluate_index_operands(container, index, env, geometry)?;
    index_value(container, index, env)
}

pub(super) fn evaluate_index_operands(
    container: &CompiledExpr,
    index: &CompiledExpr,
    env: &Environment,
    geometry: Option<GeometryLookup<'_>>,
) -> Result<(Value, Value), EvalError> {
    let index_val = evaluate_with_geometry(index, env, geometry)?;
    let container_val = match container {
        CompiledExpr::LoadEnv(name) if env.get_path(name).is_none() => {
            Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(name.as_str()))
        },
        _ => evaluate_with_geometry(container, env, geometry)?,
    };
    Ok((container_val, index_val))
}

pub(super) fn index_value(
    container_val: Value,
    index_val: Value,
    env: &Environment,
) -> Result<Value, EvalError> {
    if let (Value::FluentResources(messages), Value::Str(key)) = (&container_val, &index_val) {
        return messages.format(key, &[]);
    }
    let raw_index = match index_val {
        Value::Num(value) => value,
        other => {
            return Err(EvalError::TypeMismatch(format!("index must be Num, got {other:?}")));
        },
    };
    if let Value::ActorRef(reference) = &container_val {
        if !raw_index.is_finite() || raw_index < 0.0 || raw_index.fract() != 0.0 {
            return Err(EvalError::InvalidActorIndex(raw_index));
        }
        let index = raw_index as usize;
        if env.is_frame_phase() {
            return reference
                .indexed_resolved(index)
                .map(Value::ActorRef)
                .ok_or(EvalError::InvalidActorIndex(raw_index));
        }
        return Ok(Value::ActorRef(reference.indexed(index)));
    }
    if let Value::List(items) = &container_val {
        let idx = crate::timeline::env::checked_list_index(raw_index, items.len())?;
        return Ok(items[idx].clone());
    }
    if !raw_index.is_finite() || raw_index < 0.0 || raw_index.fract() != 0.0 {
        return Err(EvalError::TypeMismatch(format!(
            "index must be a non-negative integer, got {raw_index}"
        )));
    }
    let idx = raw_index as usize;
    match container_val {
        Value::Str(s) => s.chars().nth(idx).map(|c| Value::Str(c.to_string())).ok_or_else(|| {
            EvalError::TypeMismatch(format!(
                "Index {} out of bounds for string of length {}",
                idx,
                s.chars().count()
            ))
        }),
        Value::Vec2(v) => match idx {
            0 => Ok(Value::Num(v[0])),
            1 => Ok(Value::Num(v[1])),
            _ => Err(EvalError::TypeMismatch(format!("Index {} out of bounds for Vec2", idx))),
        },
        Value::Vec3(v) => match idx {
            0 => Ok(Value::Num(v[0])),
            1 => Ok(Value::Num(v[1])),
            2 => Ok(Value::Num(v[2])),
            _ => Err(EvalError::TypeMismatch(format!("Index {} out of bounds for Vec3", idx))),
        },
        Value::Vec4(v) => match idx {
            0 => Ok(Value::Num(v[0])),
            1 => Ok(Value::Num(v[1])),
            2 => Ok(Value::Num(v[2])),
            3 => Ok(Value::Num(v[3])),
            _ => Err(EvalError::TypeMismatch(format!("Index {} out of bounds for Vec4", idx))),
        },
        Value::Color(c) => match idx {
            0 => Ok(Value::Num(c[0])),
            1 => Ok(Value::Num(c[1])),
            2 => Ok(Value::Num(c[2])),
            3 => Ok(Value::Num(c[3])),
            _ => Err(EvalError::TypeMismatch(format!("Index {} out of bounds for Color", idx))),
        },
        other => Err(EvalError::TypeMismatch(format!("Cannot index into {:?}", other))),
    }
}

pub(crate) fn make_vec_value(values: Vec<Value>) -> Result<Value, EvalError> {
    let all_num = values.iter().all(|v| matches!(v, Value::Num(_)));
    if all_num {
        match values.len() {
            2 => Ok(Value::Vec2([values[0].as_num(), values[1].as_num()])),
            3 => Ok(Value::Vec3([values[0].as_num(), values[1].as_num(), values[2].as_num()])),
            4 => Ok(Value::Vec4([
                values[0].as_num(),
                values[1].as_num(),
                values[2].as_num(),
                values[3].as_num(),
            ])),
            _ => Ok(Value::List(values.into())),
        }
    } else {
        // Heterogeneous or non-numeric tuple (e.g. tuple of colors, strings, or nested tuples) becomes a List
        Ok(Value::List(values.into()))
    }
}
