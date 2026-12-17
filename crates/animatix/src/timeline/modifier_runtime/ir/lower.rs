use super::types::{BuiltinFn, CompiledExpr, IrLowerError, ModifierIrProgram, ModifierIrStmt};
use crate::ast::{AssignOp, BinaryOp, Expr, MatchPattern, Stmt, TargetSegment};
use crate::timeline::ActorPoint;
use crate::timeline::Value;

/// Convenience wrapper that unwraps `Always`
/// statements and lowers their bodies. Kept for test compatibility.
pub fn lower_modifier_ir(program: &[Stmt]) -> Result<ModifierIrProgram, IrLowerError> {
    let mut statements = Vec::new();
    for stmt in program {
        lower_modifier_roots(stmt, &mut statements)?;
    }
    Ok(ModifierIrProgram::without_fast(statements))
}

fn lower_modifier_roots(stmt: &Stmt, output: &mut Vec<ModifierIrStmt>) -> Result<(), IrLowerError> {
    match stmt {
        Stmt::Always { body, .. } => {
            output.extend(lower_modifier_block(body)?);
        },
        Stmt::Keyframe { body, .. }
        | Stmt::RelativeKeyframe { body, .. }
        | Stmt::RelativeEndKeyframe { body, .. } => {
            for stmt in body {
                lower_modifier_roots(stmt, output)?;
            }
        },
        Stmt::Comment(..) => {},
        _ => {},
    }
    Ok(())
}

/// Lower a flat block of modifier body statements into IR statements.
pub fn lower_modifier_block(body: &[Stmt]) -> Result<Vec<ModifierIrStmt>, IrLowerError> {
    let mut locals = std::collections::HashSet::new();
    lower_modifier_block_in_scope(body, &mut locals)
}

fn lower_modifier_block_in_scope(
    body: &[Stmt],
    locals: &mut std::collections::HashSet<String>,
) -> Result<Vec<ModifierIrStmt>, IrLowerError> {
    let mut stmts = Vec::new();
    for stmt in body {
        if matches!(stmt, Stmt::Comment(..)) {
            continue;
        }
        stmts.extend(lower_modifier_stmt(stmt, locals)?);
    }
    Ok(stmts)
}

fn compile_property_assign_value(
    property: &str,
    value: &Expr,
    locals: &std::collections::HashSet<String>,
) -> Result<CompiledExpr, IrLowerError> {
    if let Expr::Ident(name) = value
        && !locals.contains(name)
        && let Some(desc) = animatix_core::property::descriptor(property)
        && let animatix_core::property::AuthoredTypeHint::Enum(variants) = desc.authored_type
        && variants.contains(&name.as_str())
    {
        return Ok(CompiledExpr::Const(Value::Str(name.clone())));
    }
    compile_expr(value)
}

/// Lower a flat list of modifier body statements (assignments, conditionals, lets)
/// into a ModifierIrProgram. Unlike `lower_modifier_ir`, this does not expect
/// Always wrapper statements.
pub fn lower_modifier_body(statements: &[Stmt]) -> Result<ModifierIrProgram, IrLowerError> {
    let mut program = ModifierIrProgram::without_fast(lower_modifier_block(statements)?);
    super::opt::optimize_program(&mut program, &std::collections::HashSet::new());
    program.fast = Some(super::fast_program::FastModifierProgram::compile(&program.statements));
    Ok(program)
}

fn lower_modifier_stmt(
    stmt: &Stmt,
    locals: &mut std::collections::HashSet<String>,
) -> Result<Vec<ModifierIrStmt>, IrLowerError> {
    match stmt {
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            ..
        } => {
            if *op != AssignOp::Set {
                return Err(IrLowerError::CompoundAssignment);
            }
            // Bare variable assignments (`freq = ...`) inside `always` are
            // frame-local variable writes, not actor-property overrides.
            if target.is_empty() {
                locals.insert(property.clone());
                return Ok(vec![ModifierIrStmt::Let {
                    name: property.clone(),
                    value: compile_expr(value)?,
                }]);
            }

            // Check whether the actor path contains a runtime index. Keep the
            // full path and the indexed path segment so dotted component targets
            // such as `cards[i].title.opacity` retain both root and child.
            if target.iter().any(TargetSegment::is_broadcast) {
                return Err(IrLowerError::BroadcastTarget);
            }
            let indexed_position =
                target.iter().position(|s| matches!(s, TargetSegment::Indexed { .. }));
            if let Some(position) = indexed_position
                && let TargetSegment::Indexed { base, index } = &target[position]
            {
                let mut indexed_path = Vec::new();
                for segment in &target[..position] {
                    match segment {
                        TargetSegment::Static(label) => indexed_path.push(label.clone()),
                        TargetSegment::Indexed { .. } => {
                            return Err(IrLowerError::UnsupportedStatement(
                                "multiple indexed target segments",
                            ));
                        },
                        TargetSegment::Wildcard { .. } | TargetSegment::Slice { .. } => {
                            return Err(IrLowerError::BroadcastTarget);
                        },
                    }
                }
                let index_position =
                    indexed_path.iter().map(|part| part.split('.').count()).sum::<usize>()
                        + base.split('.').count()
                        - 1;
                indexed_path.push(base.clone());
                for segment in target.iter().skip(position + 1) {
                    match segment {
                        TargetSegment::Static(label) => indexed_path.push(label.clone()),
                        TargetSegment::Indexed { .. } => {
                            return Err(IrLowerError::UnsupportedStatement(
                                "multiple indexed target segments",
                            ));
                        },
                        TargetSegment::Wildcard { .. } | TargetSegment::Slice { .. } => {
                            return Err(IrLowerError::BroadcastTarget);
                        },
                    }
                }
                Ok(vec![ModifierIrStmt::AssignIndexed {
                    base: indexed_path.join("."),
                    index_position,
                    index: compile_expr(index)?,
                    property: property.clone(),
                    value: compile_property_assign_value(property, value, locals)?,
                }])
            } else {
                // All-static fast path: join static segments for the target key.
                let static_target: Vec<String> = target
                    .iter()
                    .map(|s| match s {
                        TargetSegment::Static(t) => t.clone(),
                        _ => unreachable!(), // filtered above
                    })
                    .collect();
                let target_key = static_target.join(".");
                Ok(vec![ModifierIrStmt::Assign {
                    target: static_target,
                    target_key,
                    property: property.clone(),
                    value: compile_property_assign_value(property, value, locals)?,
                }])
            }
        },
        Stmt::LetDecl { name, value, .. } => {
            locals.insert(name.clone());
            Ok(vec![ModifierIrStmt::Let {
                name: name.clone(),
                value: compile_expr(value)?,
            }])
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => Ok(vec![ModifierIrStmt::If {
            condition: compile_expr(condition)?,
            then_branch: lower_modifier_block_in_scope(then_branch, &mut locals.clone())?,
            else_branch: lower_modifier_block_in_scope(
                else_branch.as_deref().unwrap_or(&[]),
                &mut locals.clone(),
            )?,
        }]),
        Stmt::Match {
            scrutinee, arms, ..
        } => lower_match_stmt(scrutinee, arms, locals),
        Stmt::Comment(..) => Err(IrLowerError::UnsupportedStatement("comment")),
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            ..
        } => {
            let compiled_iterable = compile_expr(iterable)?;
            Ok(vec![ModifierIrStmt::For {
                var: var.clone(),
                index_var: index_var.clone(),
                iterable: compiled_iterable,
                body: {
                    let mut loop_locals = locals.clone();
                    match var {
                        crate::ast::LoopPattern::Single(name) => {
                            loop_locals.insert(name.clone());
                        },
                        crate::ast::LoopPattern::Tuple(names) => {
                            for name in names {
                                loop_locals.insert(name.clone());
                            }
                        },
                    }
                    if let Some(idx) = index_var {
                        loop_locals.insert(idx.clone());
                    }
                    lower_modifier_block_in_scope(body, &mut loop_locals)?
                },
            }])
        },
        Stmt::ActorDecl { .. }
        | Stmt::Import { .. }
        | Stmt::TypeAlias { .. }
        | Stmt::Keyframe { .. }
        | Stmt::RelativeKeyframe { .. }
        | Stmt::RelativeEndKeyframe { .. }
        | Stmt::Sequence { .. }
        | Stmt::Stagger { .. }
        | Stmt::Always { .. }
        | Stmt::Evolve { .. }
        | Stmt::StateDecl { .. }
        | Stmt::ReactiveBinding { .. }
        | Stmt::PublicProp { .. }
        | Stmt::ComponentDef(..)
        | Stmt::FnDecl { .. }
        | Stmt::Block { .. }
        | Stmt::Return { .. }
        | Stmt::Expr { .. }
        | Stmt::Config { .. }
        | Stmt::Scene { .. }
        | Stmt::Step { .. }
        | Stmt::Play { .. } => Err(IrLowerError::UnsupportedStatement("non-modifier statement")),
    }
}

fn compile_static_path(parts: &[String]) -> CompiledExpr {
    let point_read = |parts: &[String]| {
        let (field, actor) = parts.split_last()?;
        if actor.is_empty() || actor[0] == "scene" {
            return None;
        }
        let anchor = ActorPoint::named(field)?;
        Some(CompiledExpr::AnchorLookup {
            actor: actor.join("."),
            anchor,
        })
    };
    if let Some(read) = point_read(parts) {
        return read;
    }
    if let Some((field, receiver)) = parts.split_last()
        && matches!(field.as_str(), "x" | "y")
        && let Some(read) = point_read(receiver)
    {
        return CompiledExpr::Field(Box::new(read), field.clone());
    }
    CompiledExpr::LoadEnv(parts.join("."))
}

/// Compile an AST expression into modifier IR.
pub fn compile_expr(expr: &Expr) -> Result<CompiledExpr, IrLowerError> {
    match expr {
        Expr::Num(n) => Ok(CompiledExpr::Const(Value::Num(*n))),
        Expr::Percent(n) => Ok(CompiledExpr::Const(Value::Num(*n / 100.0))),
        Expr::Str(s) => Ok(CompiledExpr::Const(Value::Str(s.clone()))),
        Expr::Color(rgba) => Ok(CompiledExpr::Const(Value::Color(
            rgba.map(|channel| f64::from(channel) / 255.0),
        ))),
        Expr::Bool(b) => Ok(CompiledExpr::Const(Value::Bool(*b))),
        Expr::Null => Ok(CompiledExpr::Const(Value::Null)),
        Expr::Ident(name) => Ok(CompiledExpr::LoadEnv(name.clone())),
        Expr::Path(parts) => Ok(compile_static_path(parts)),
        Expr::QualifiedPath(parts) => Ok(CompiledExpr::LoadEnv(parts.join("::"))),
        Expr::Field(receiver, field) => {
            if let Some(mut parts) = static_access_parts(receiver) {
                parts.push(field.clone());
                Ok(compile_static_path(&parts))
            } else {
                Ok(CompiledExpr::Field(Box::new(compile_expr(receiver)?), field.clone()))
            }
        },
        Expr::Tuple(items) => items
            .iter()
            .map(compile_expr)
            .collect::<Result<Vec<_>, _>>()
            .map(CompiledExpr::MakeVec),
        Expr::List(items) => items
            .iter()
            .map(compile_expr)
            .collect::<Result<Vec<_>, _>>()
            .map(CompiledExpr::MakeList),
        Expr::Unary(op, expr) => {
            if *op == crate::ast::UnaryOp::Ref {
                // `&label.prop` — the parser guarantees a two-segment path.
                if let Some(parts) = static_access_parts(expr)
                    && let [label, prop] = parts.as_slice()
                {
                    return Ok(CompiledExpr::PropRef {
                        label: label.clone(),
                        prop: prop.clone(),
                    });
                }
                return Err(IrLowerError::UnsupportedStatement(
                    "& expects a two-segment path: &actor.prop",
                ));
            }
            Ok(CompiledExpr::Unary(op.clone(), Box::new(compile_expr(expr)?)))
        },
        Expr::Binary(left, op, right) => Ok(CompiledExpr::Binary(
            Box::new(compile_expr(left)?),
            op.clone(),
            Box::new(compile_expr(right)?),
        )),
        Expr::Conditional(cond, then_expr, else_expr) => Ok(CompiledExpr::Select(
            Box::new(compile_expr(cond)?),
            Box::new(compile_expr(then_expr)?),
            Box::new(compile_expr(else_expr)?),
        )),
        Expr::Call(callee, args) => {
            if let Expr::Field(receiver, field) = callee.as_ref() {
                let receiver = compile_expr(receiver)?;
                let args = args
                    .iter()
                    .map(|arg| compile_expr(&arg.value).map(|value| (arg.name.clone(), value)))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(CompiledExpr::CallMember(Box::new(receiver), field.clone(), args))
            } else if let Some(name) = static_callee_name(callee) {
                if args.iter().all(|arg| arg.name.is_none())
                    && let Some(builtin) = builtin_for_name(&name)
                {
                    let args = args
                        .iter()
                        .map(|arg| compile_expr(&arg.value))
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok(CompiledExpr::CallBuiltin(builtin, args));
                }
                let args = args
                    .iter()
                    .map(|arg| compile_expr(&arg.value).map(|value| (arg.name.clone(), value)))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(CompiledExpr::CallNamed(name, args))
            } else {
                let callee = compile_expr(callee)?;
                let args = args
                    .iter()
                    .map(|arg| compile_expr(&arg.value).map(|value| (arg.name.clone(), value)))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(CompiledExpr::CallValue(Box::new(callee), args))
            }
        },
        Expr::Duration(seconds) => Ok(CompiledExpr::Const(Value::Duration(*seconds))),
        Expr::Unit => Ok(CompiledExpr::Const(Value::Unit)),
        Expr::Timeline(body) => Ok(CompiledExpr::Timeline(body.clone())),
        Expr::Sequence(body) => Ok(CompiledExpr::SequencePlan(body.clone())),
        Expr::Stagger { modifiers, plan } => {
            Ok(CompiledExpr::StaggerPlan(modifiers.clone(), plan.clone()))
        },
        Expr::Index(container, index) => {
            let container = compile_expr(container)?;
            let index = compile_expr(index)?;
            Ok(CompiledExpr::Index(Box::new(container), Box::new(index)))
        },
        Expr::Closure(params, body) => {
            Ok(CompiledExpr::Closure(params.clone(), Box::new(compile_expr(body)?)))
        },
        Expr::LetChain(bindings, tail) => {
            let mut compiled = Vec::with_capacity(bindings.len());
            for (name, value) in bindings {
                compiled.push((name.clone(), compile_expr(value)?));
            }
            Ok(CompiledExpr::LetChain(compiled, Box::new(compile_expr(tail)?)))
        },
        Expr::Match(scrutinee, arms) => {
            // Lower to nested Select expressions
            let scrutinee_compiled = compile_expr(scrutinee)?;
            let is_simple =
                matches!(scrutinee_compiled, CompiledExpr::Const(_) | CompiledExpr::LoadEnv(_));

            let has_wildcard_last =
                arms.last().map(|(p, _)| matches!(p, MatchPattern::Wildcard)).unwrap_or(false);

            let (default, iter_slice) = if has_wildcard_last {
                let (_, wildcard_expr) = arms.last().unwrap();
                (compile_expr(wildcard_expr)?, &arms[..arms.len() - 1])
            } else {
                (CompiledExpr::Const(Value::Num(0.0)), &arms[..])
            };

            let cond_scrutinee = if is_simple {
                scrutinee_compiled.clone()
            } else {
                CompiledExpr::LoadEnv("__amx_match_scrutinee".to_string())
            };

            let mut result = default;
            for (pat, arm_expr) in iter_slice.iter().rev() {
                let arm = compile_expr(arm_expr)?;
                let condition = pattern_to_compiled_condition(&cond_scrutinee, pat);
                result = CompiledExpr::Select(Box::new(condition), Box::new(arm), Box::new(result));
            }

            if is_simple {
                Ok(result)
            } else {
                Ok(CompiledExpr::LetChain(
                    vec![("__amx_match_scrutinee".to_string(), scrutinee_compiled)],
                    Box::new(result),
                ))
            }
        },
        Expr::Construct(name, properties) => {
            let fields = properties
                .iter()
                .map(|p| compile_expr(&p.value).map(|v| (p.name.clone(), v)))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(CompiledExpr::Construct(name.clone(), fields))
        },
    }
}

fn static_callee_name(callee: &Expr) -> Option<String> {
    match callee {
        Expr::Ident(name) => Some(name.clone()),
        Expr::Path(parts) => Some(parts.join(".")),
        Expr::QualifiedPath(parts) => Some(parts.join("::")),
        Expr::Field(receiver, field) => {
            let receiver = static_callee_name(receiver)?;
            Some(format!("{receiver}.{field}"))
        },
        _ => None,
    }
}

fn static_access_parts(expression: &Expr) -> Option<Vec<String>> {
    match expression {
        Expr::Ident(name) => Some(vec![name.clone()]),
        Expr::Path(parts) => Some(parts.clone()),
        Expr::Field(base, field) => {
            let mut parts = static_access_parts(base)?;
            parts.push(field.clone());
            Some(parts)
        },
        _ => None,
    }
}

fn builtin_for_name(name: &str) -> Option<BuiltinFn> {
    match name {
        "sin" => Some(BuiltinFn::Sin),
        "cos" => Some(BuiltinFn::Cos),
        "lerp" => Some(BuiltinFn::Lerp),
        "format" => Some(BuiltinFn::Format),
        "tan" => Some(BuiltinFn::Tan),
        "sqrt" => Some(BuiltinFn::Sqrt),
        "exp" => Some(BuiltinFn::Exp),
        "ln" | "log" => Some(BuiltinFn::Log),
        "atan2" => Some(BuiltinFn::Atan2),
        "clamp" => Some(BuiltinFn::Clamp),
        "abs" => Some(BuiltinFn::Abs),
        "min" => Some(BuiltinFn::Min),
        "max" => Some(BuiltinFn::Max),
        "floor" => Some(BuiltinFn::Floor),
        "ceil" => Some(BuiltinFn::Ceil),
        "deg" => Some(BuiltinFn::Deg),
        "rad" => Some(BuiltinFn::Rad),
        "signum" => Some(BuiltinFn::Signum),
        "fract" => Some(BuiltinFn::Fract),
        "hypot" => Some(BuiltinFn::Hypot),
        "pow" => Some(BuiltinFn::Pow),
        "rem" => Some(BuiltinFn::Rem),
        "step" => Some(BuiltinFn::Step),
        "round" => Some(BuiltinFn::Round),
        "list_swap" => Some(BuiltinFn::ListSwap),
        "list_set" => Some(BuiltinFn::ListSet),
        // Every builtin in eval_shared::eval_builtin_fn must have an arm here.
        // This match is not compiler-enforced; ir_tests checks its parity.
        "factorial" => Some(BuiltinFn::Factorial),
        "sum" => Some(BuiltinFn::SumList),
        "curve_at" => Some(BuiltinFn::CurveAt),
        "curve_smooth" => Some(BuiltinFn::CurveSmooth),
        "seeded_rand" => Some(BuiltinFn::SeededRand),
        "atan" => Some(BuiltinFn::Atan),
        "seeded_noise" => Some(BuiltinFn::SeededNoise),
        _ => None,
    }
}

/// Lower a `Stmt::Match` to nested `ModifierIrStmt::If` statements.
/// Builds from the last arm backwards: wildcard → else, then chain each arm.
fn lower_match_stmt(
    scrutinee: &Expr,
    arms: &[(MatchPattern, Vec<Stmt>)],
    locals: &std::collections::HashSet<String>,
) -> Result<Vec<ModifierIrStmt>, IrLowerError> {
    if arms.is_empty() {
        return Ok(vec![ModifierIrStmt::Noop]);
    }

    let compiled_scrutinee = compile_expr(scrutinee)?;
    let is_simple = matches!(compiled_scrutinee, CompiledExpr::Const(_) | CompiledExpr::LoadEnv(_));

    let cond_scrutinee = if is_simple {
        compiled_scrutinee.clone()
    } else {
        CompiledExpr::LoadEnv("__amx_match_scrutinee".to_string())
    };

    let mut else_body: Vec<ModifierIrStmt> = Vec::new();

    // Determine the range to iterate in reverse
    let has_wildcard_last =
        arms.last().map(|(p, _)| matches!(p, MatchPattern::Wildcard)).unwrap_or(false);

    // If the last arm is wildcard, set it as the else body and skip it in the iteration
    let iter_arms: Vec<&(MatchPattern, Vec<Stmt>)> = if has_wildcard_last {
        let (_, wildcard_body) = arms.last().unwrap();
        else_body = lower_modifier_block_in_scope(wildcard_body, &mut locals.clone())?;
        arms[..arms.len() - 1].iter().rev().collect()
    } else {
        arms.iter().rev().collect()
    };

    let mut result: Vec<ModifierIrStmt> = else_body;
    for (pat, body) in iter_arms {
        let body_ir = lower_modifier_block_in_scope(body, &mut locals.clone())?;
        let condition = pattern_to_compiled_condition(&cond_scrutinee, pat);
        result = vec![ModifierIrStmt::If {
            condition,
            then_branch: body_ir,
            else_branch: result,
        }];
    }

    if is_simple {
        Ok(result)
    } else {
        let mut stmts = Vec::with_capacity(1 + result.len());
        stmts.push(ModifierIrStmt::Let {
            name: "__amx_match_scrutinee".to_string(),
            value: compiled_scrutinee,
        });
        stmts.extend(result);
        Ok(stmts)
    }
}

/// Convert a match pattern to a condition expression (CompiledExpr) that evaluates
/// to `1.0` (true) when the scrutinee matches the pattern.
fn pattern_to_compiled_condition(scrutinee: &CompiledExpr, pat: &MatchPattern) -> CompiledExpr {
    match pat {
        MatchPattern::Wildcard => CompiledExpr::Const(Value::Num(1.0)),
        MatchPattern::Num(n) => {
            let rhs = CompiledExpr::Const(Value::Num(*n));
            CompiledExpr::Binary(Box::new(scrutinee.clone()), BinaryOp::Eq, Box::new(rhs))
        },
        MatchPattern::Str(s) => {
            let rhs = CompiledExpr::Const(Value::Str(s.clone()));
            CompiledExpr::Binary(Box::new(scrutinee.clone()), BinaryOp::Eq, Box::new(rhs))
        },
        MatchPattern::Bool(b) => {
            let rhs = CompiledExpr::Const(Value::Bool(*b));
            CompiledExpr::Binary(Box::new(scrutinee.clone()), BinaryOp::Eq, Box::new(rhs))
        },
        MatchPattern::Range(lo, hi) => {
            let lo_val = match lo.as_ref() {
                MatchPattern::Num(n) => *n,
                _ => return CompiledExpr::Const(Value::Num(0.0)),
            };
            let hi_val = match hi.as_ref() {
                MatchPattern::Num(n) => *n,
                _ => return CompiledExpr::Const(Value::Num(0.0)),
            };
            // scrutinee >= lo AND scrutinee <= hi
            let ge = CompiledExpr::Binary(
                Box::new(scrutinee.clone()),
                BinaryOp::Gte,
                Box::new(CompiledExpr::Const(Value::Num(lo_val))),
            );
            let le = CompiledExpr::Binary(
                Box::new(scrutinee.clone()),
                BinaryOp::Lte,
                Box::new(CompiledExpr::Const(Value::Num(hi_val))),
            );
            CompiledExpr::Binary(Box::new(ge), BinaryOp::And, Box::new(le))
        },
        MatchPattern::Or(pats) => {
            if pats.is_empty() {
                return CompiledExpr::Const(Value::Num(0.0));
            }
            let mut result = pattern_to_compiled_condition(scrutinee, &pats[0]);
            for p in &pats[1..] {
                let cond = pattern_to_compiled_condition(scrutinee, p);
                result = CompiledExpr::Binary(Box::new(result), BinaryOp::Or, Box::new(cond));
            }
            result
        },
        MatchPattern::Tuple(pats) => {
            if pats.is_empty() {
                return CompiledExpr::Const(Value::Num(1.0));
            }
            // For tuples, generate nested Index + comparisons
            // scrutinee[0] == pat0 && scrutinee[1] == pat1 && ...
            let mut result = pattern_to_compiled_index_condition(scrutinee, &pats[0], 0);
            for (i, p) in pats[1..].iter().enumerate() {
                let cond = pattern_to_compiled_index_condition(scrutinee, p, i + 1);
                result = CompiledExpr::Binary(Box::new(result), BinaryOp::And, Box::new(cond));
            }
            result
        },
    }
}

/// Helper for tuple patterns: generate `scrutinee[i] == pat` condition.
fn pattern_to_compiled_index_condition(
    scrutinee: &CompiledExpr,
    pat: &MatchPattern,
    index: usize,
) -> CompiledExpr {
    let indexed = CompiledExpr::Index(
        Box::new(scrutinee.clone()),
        Box::new(CompiledExpr::Const(Value::Num(index as f64))),
    );
    match pat {
        MatchPattern::Wildcard => CompiledExpr::Const(Value::Num(1.0)),
        MatchPattern::Num(n) => CompiledExpr::Binary(
            Box::new(indexed),
            BinaryOp::Eq,
            Box::new(CompiledExpr::Const(Value::Num(*n))),
        ),
        MatchPattern::Str(s) => CompiledExpr::Binary(
            Box::new(indexed),
            BinaryOp::Eq,
            Box::new(CompiledExpr::Const(Value::Str(s.clone()))),
        ),
        MatchPattern::Bool(b) => CompiledExpr::Binary(
            Box::new(indexed),
            BinaryOp::Eq,
            Box::new(CompiledExpr::Const(Value::Bool(*b))),
        ),
        // Nested or/range patterns inside tuples are not common but supported
        MatchPattern::Or(_pats) => pattern_to_compiled_condition(&indexed, pat),
        MatchPattern::Range(..) => pattern_to_compiled_condition(&indexed, pat),
        MatchPattern::Tuple(_) => {
            // Nested tuple: recurse with the indexed scrutinee
            pattern_to_compiled_condition(&indexed, pat)
        },
    }
}
