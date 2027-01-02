//! Build-time extent estimation and affine modifier scaling for reusable plans.

use super::*;
use crate::timeline::utils::seconds_to_millis;

pub(super) fn statement_list_extent_ms(body: &[Stmt], env: &Environment) -> Option<f64> {
    statement_list_extent_ms_with_defaults(body, env, None)
}

fn statement_list_extent_ms_with_defaults(
    body: &[Stmt],
    env: &Environment,
    block_defaults: Option<BlockTimingDefaults>,
) -> Option<f64> {
    let scoped_env = env.clone();
    scoped_env.push_let_scope([]);
    let extent = statement_list_extent_in_scope(body, &scoped_env, block_defaults);
    scoped_env.pop_let_scope();
    extent
}

pub(crate) fn estimate_statements_extent_ms(body: &[Stmt], env: &Environment) -> Option<f64> {
    estimate_statements_extent_from(body, env, 0.0, None)
}

/// Estimate the end timestamp (in ms) of one keyframe block starting at `start_ms`
/// with header `modifiers` and `body`.
pub(crate) fn estimate_block_end_ms(
    start_ms: f64,
    modifiers: &[Modifier],
    body: &[Stmt],
    env: &Environment,
) -> Option<f64> {
    let defaults = parse_plan_block_defaults(modifiers, env);
    estimate_statements_extent_from(body, env, start_ms, defaults)
}

fn estimate_statements_extent_from(
    body: &[Stmt],
    env: &Environment,
    initial_cursor_ms: f64,
    block_defaults: Option<BlockTimingDefaults>,
) -> Option<f64> {
    let scoped_env = env.clone();
    scoped_env.push_let_scope([]);
    let extent =
        estimate_statements_extent_in_scope(body, &scoped_env, initial_cursor_ms, block_defaults);
    scoped_env.pop_let_scope();
    extent
}

fn estimate_statements_extent_in_scope(
    body: &[Stmt],
    env: &Environment,
    initial_cursor_ms: f64,
    block_defaults: Option<BlockTimingDefaults>,
) -> Option<f64> {
    let mut cursor_ms = initial_cursor_ms;
    let mut prev_block_max_end_ms = initial_cursor_ms;
    let mut extent_ms = initial_cursor_ms;
    for statement in body {
        match statement {
            Stmt::LetDecl { name, value, .. } => {
                if let Ok(value) = evaluate_expr(value, env) {
                    env.set_let_binding(name, value);
                }
            },
            Stmt::Keyframe {
                time,
                modifiers,
                body,
                ..
            } => {
                cursor_ms = measure_time_ms(time, env)?;
                let defaults = parse_plan_block_defaults(modifiers, env);
                let block_end = estimate_statements_extent_from(body, env, cursor_ms, defaults)?;
                prev_block_max_end_ms = block_end;
                extent_ms = extent_ms.max(block_end);
            },
            Stmt::RelativeKeyframe {
                offset,
                modifiers,
                body,
                ..
            } => {
                cursor_ms += measure_time_ms(offset, env)?;
                let defaults = parse_plan_block_defaults(modifiers, env);
                let block_end = estimate_statements_extent_from(body, env, cursor_ms, defaults)?;
                prev_block_max_end_ms = block_end;
                extent_ms = extent_ms.max(block_end);
            },
            Stmt::RelativeEndKeyframe {
                offset,
                negative,
                modifiers,
                body,
                ..
            } => {
                let offset_ms = match offset {
                    Some(time) => measure_time_ms(time, env)?,
                    None => 0.0,
                };
                cursor_ms = if *negative {
                    (prev_block_max_end_ms - offset_ms).max(0.0)
                } else {
                    prev_block_max_end_ms + offset_ms
                };
                let defaults = parse_plan_block_defaults(modifiers, env);
                let block_end = estimate_statements_extent_from(body, env, cursor_ms, defaults)?;
                prev_block_max_end_ms = block_end;
                extent_ms = extent_ms.max(block_end);
            },
            Stmt::Block { body, .. } => {
                let block_end =
                    estimate_statements_extent_from(body, env, cursor_ms, block_defaults)?;
                prev_block_max_end_ms = prev_block_max_end_ms.max(block_end);
                extent_ms = extent_ms.max(block_end);
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let branch = match evaluate_expr(condition, env) {
                    Ok(value) if value.is_truthy() => Some(then_branch.as_slice()),
                    Ok(_) => else_branch.as_deref(),
                    Err(_) => None,
                };
                if let Some(branch) = branch {
                    let branch_end =
                        estimate_statements_extent_from(branch, env, cursor_ms, block_defaults)?;
                    prev_block_max_end_ms = prev_block_max_end_ms.max(branch_end);
                    extent_ms = extent_ms.max(branch_end);
                }
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let value = evaluate_expr(scrutinee, env).ok()?;
                if let Some((_, branch)) = arms
                    .iter()
                    .find(|(pattern, _)| crate::timeline::build::pattern_matches(pattern, &value))
                {
                    let branch_end =
                        estimate_statements_extent_from(branch, env, cursor_ms, block_defaults)?;
                    prev_block_max_end_ms = prev_block_max_end_ms.max(branch_end);
                    extent_ms = extent_ms.max(branch_end);
                }
            },
            _ => {
                let end =
                    cursor_ms + statement_span_ms_with_defaults(statement, env, block_defaults)?;
                prev_block_max_end_ms = prev_block_max_end_ms.max(end);
                extent_ms = extent_ms.max(end);
            },
        }
    }
    Some(extent_ms.max(cursor_ms))
}

fn statement_list_extent_in_scope(
    body: &[Stmt],
    env: &Environment,
    block_defaults: Option<BlockTimingDefaults>,
) -> Option<f64> {
    let mut extent_ms = 0.0f64;
    for statement in body {
        if let Stmt::LetDecl { name, value, .. } = statement {
            if let Ok(value) = evaluate_expr(value, env) {
                env.set_let_binding(name, value);
            }
            continue;
        }
        extent_ms = extent_ms.max(statement_span_ms_with_defaults(statement, env, block_defaults)?);
    }
    Some(extent_ms)
}

pub(crate) fn statement_span_ms(statement: &Stmt, env: &Environment) -> Option<f64> {
    statement_span_ms_with_defaults(statement, env, None)
}

pub(super) fn statement_span_ms_with_defaults(
    statement: &Stmt,
    env: &Environment,
    block_defaults: Option<BlockTimingDefaults>,
) -> Option<f64> {
    match statement {
        Stmt::Assignment { modifiers, .. } => {
            modifier_span_ms_with_defaults(modifiers, env, block_defaults)
        },
        Stmt::ActorDecl {
            ty,
            modifiers,
            children,
            ..
        } => actor_declaration_extent_ms(ty, modifiers, children, env),
        Stmt::Expr {
            expr, modifiers, ..
        } => {
            let merged =
                animatix_syntax::call_modifiers::merge_call_modifiers_best_effort(expr, modifiers);
            match evaluate_expr(&merged, env).ok()? {
                Value::TimelinePlan(plan) => plan_expr_extent_ms(&plan, block_defaults),
                Value::Unit => Some(0.0),
                _ => Some(0.0),
            }
        },
        Stmt::Sequence { body, .. } => sequence_statement_extent_ms(body, env, block_defaults),
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            modifiers,
            ..
        } => for_loop_extent_ms(
            var,
            index_var.as_deref(),
            iterable,
            body,
            modifiers,
            env,
            block_defaults,
        ),
        Stmt::Stagger {
            modifiers, body, ..
        } => {
            let interval = modifier_span_ms(modifiers, env)?;
            let child = statement_list_extent_ms_with_defaults(body, env, block_defaults)?;
            Some(child + interval * body.len().saturating_sub(1) as f64)
        },
        Stmt::Keyframe {
            modifiers, body, ..
        }
        | Stmt::RelativeKeyframe {
            modifiers, body, ..
        }
        | Stmt::RelativeEndKeyframe {
            modifiers, body, ..
        } => {
            let defaults = parse_plan_block_defaults(modifiers, env);
            statement_list_extent_ms_with_defaults(body, env, defaults)
        },
        Stmt::LetDecl { .. }
        | Stmt::Always { .. }
        | Stmt::ReactiveBinding { .. }
        | Stmt::Comment(..)
        | Stmt::PublicProp { .. }
        | Stmt::TypeAlias { .. } => Some(0.0),
        _ => None,
    }
}

fn plan_expr_extent_ms(
    plan: &TimelinePlan,
    block_defaults: Option<BlockTimingDefaults>,
) -> Option<f64> {
    if let Some(defaults) = block_defaults
        && let [PlanOp::Builtin(call)] = plan.ops()
        && !matches!(call.name.as_str(), "persist" | "burst" | "emit_pulse" | "capture")
        && animatix_core::builtins::callable::callable(&call.name)
            .is_some_and(|sig| sig.params.iter().any(|p| p.name == "duration"))
    {
        let mut duration_ms = 0.0;
        let mut delay_ms = 0.0;
        for (name, value) in &call.args {
            if name == "duration"
                && call.duration_authored
                && let Value::Duration(seconds) = value
            {
                duration_ms = seconds * 1000.0;
            } else if name == "delay"
                && call.delay_authored
                && let Value::Duration(seconds) = value
            {
                delay_ms = seconds * 1000.0;
            }
        }
        if !call.duration_authored
            && let Some(ms) = defaults.duration_ms
        {
            duration_ms = ms;
        }
        if !call.delay_authored
            && let Some(ms) = defaults.delay_ms
        {
            delay_ms = ms;
        }
        return Some(duration_ms + delay_ms);
    }
    plan.extent().map(PlanDuration::milliseconds)
}

fn actor_declaration_extent_ms(
    ty: &str,
    modifiers: &[Modifier],
    children: &[InlineItem],
    env: &Environment,
) -> Option<f64> {
    if animatix_core::builtins::caps_for_type(ty).is_some_and(|c| c.is_audio()) {
        return None;
    }
    let declaration_ms = modifier_span_ms(modifiers, env)?;
    let children_ms = inline_items_extent_ms(children, env)?;
    Some(declaration_ms.max(children_ms))
}

fn inline_items_extent_ms(items: &[InlineItem], env: &Environment) -> Option<f64> {
    items
        .iter()
        .map(|item| inline_item_extent_ms(item, env))
        .collect::<Option<Vec<_>>>()
        .map(|spans| spans.into_iter().fold(0.0, f64::max))
}

fn inline_item_extent_ms(item: &InlineItem, env: &Environment) -> Option<f64> {
    match item {
        InlineItem::Anonymous {
            ty,
            modifiers,
            children,
            ..
        }
        | InlineItem::Labeled {
            ty,
            modifiers,
            children,
            ..
        } => actor_declaration_extent_ms(ty, modifiers, children, env),
        InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body,
            ..
        } => inline_for_loop_extent_ms(var, index_var.as_deref(), iterable, body, env),
        InlineItem::Expr(expression, _) => match evaluate_expr(expression, env).ok()? {
            Value::TimelinePlan(plan) => plan.extent().map(PlanDuration::milliseconds),
            Value::Unit => Some(0.0),
            _ => Some(0.0),
        },
        InlineItem::SlotFill { items, .. } => inline_items_extent_ms(items, env),
        InlineItem::ComponentBody(body) => statement_list_extent_ms(body, env),
        InlineItem::SlotMarker { .. } | InlineItem::LetDecl { .. } => Some(0.0),
    }
}

fn inline_for_loop_extent_ms(
    pattern: &crate::ast::LoopPattern,
    index_var: Option<&str>,
    iterable: &Expr,
    body: &[InlineItem],
    env: &Environment,
) -> Option<f64> {
    let mut extent = 0.0f64;
    for (index, value) in
        crate::timeline::lookup::for_iter_values(iterable, env).into_iter().enumerate()
    {
        let iteration_env = scoped_loop_environment(env, pattern, value, index, index_var);
        extent = extent.max(inline_items_extent_ms(body, &iteration_env)?);
    }
    Some(extent)
}

fn sequence_statement_extent_ms(
    body: &[Stmt],
    env: &Environment,
    block_defaults: Option<BlockTimingDefaults>,
) -> Option<f64> {
    let scoped_env = env.clone();
    scoped_env.push_let_scope([]);
    let mut cursor_ms = 0.0;
    let mut extent_ms = 0.0f64;
    for statement in body {
        if let Stmt::LetDecl { name, value, .. } = statement {
            if let Ok(value) = evaluate_expr(value, &scoped_env) {
                scoped_env.set_let_binding(name, value);
            }
            continue;
        }
        let span_ms = statement_span_ms_with_defaults(statement, &scoped_env, block_defaults)?;
        cursor_ms += span_ms;
        extent_ms = extent_ms.max(cursor_ms);
    }
    scoped_env.pop_let_scope();
    Some(extent_ms)
}

fn scoped_loop_environment(
    env: &Environment,
    pattern: &crate::ast::LoopPattern,
    value: Value,
    index: usize,
    index_var: Option<&str>,
) -> Environment {
    let mut iteration_env = env.clone();
    iteration_env.push_let_scope([]);
    crate::timeline::build::bind_loop_var(
        &mut iteration_env,
        pattern,
        value,
        index,
        &mut Vec::new(),
    );
    let names = match pattern {
        crate::ast::LoopPattern::Single(name) => std::slice::from_ref(name),
        crate::ast::LoopPattern::Tuple(names) => names.as_slice(),
    };
    for name in names {
        if let Some(value) = iteration_env.overrides.get(name).cloned() {
            iteration_env.set_let_binding(name, value);
        }
    }
    if let Some(index_var) = index_var {
        iteration_env.set_let_binding(index_var, Value::Num(index as f64));
        if index_var == "t" {
            iteration_env.set_authored_t_binding(true);
        }
    }
    iteration_env
}

fn for_loop_extent_ms(
    pattern: &crate::ast::LoopPattern,
    index_var: Option<&str>,
    iterable: &Expr,
    body: &[Stmt],
    modifiers: &[Modifier],
    env: &Environment,
    block_defaults: Option<BlockTimingDefaults>,
) -> Option<f64> {
    let step = match modifiers.iter().find(|modifier| modifier.name.as_deref() == Some("step")) {
        Some(modifier) => duration_ms(&modifier.value, env)?,
        None => 0.0,
    };
    let values = crate::timeline::lookup::for_iter_values(iterable, env);
    let mut extent = 0.0f64;
    for (index, value) in values.into_iter().enumerate() {
        let iteration_env = scoped_loop_environment(env, pattern, value, index, index_var);
        let body_extent =
            estimate_statements_extent_from(body, &iteration_env, 0.0, block_defaults)?;
        extent = extent.max(index as f64 * step + body_extent);
    }
    Some(extent)
}

fn measure_time_ms(time: &Time, env: &Environment) -> Option<f64> {
    let time_ms = match time {
        Time::Seconds(seconds) => seconds_to_millis(*seconds),
        Time::Milliseconds(milliseconds) => *milliseconds as f64,
        Time::Beats(beats) => beats * crate::ast::beat_seconds(crate::ast::DEFAULT_BPM) * 1000.0,
        Time::Expression(expr) => match evaluate_expr(expr, env).ok()? {
            Value::Duration(seconds) => seconds_to_millis(seconds),
            _ => return None,
        },
        Time::SpeechMarker { .. } | Time::SpeechWord { .. } => return None,
    };
    (time_ms.is_finite() && time_ms >= 0.0).then_some(time_ms)
}

/// Scale explicit assignment timing values while a plan's affine clock is active.
pub(crate) fn scale_modifiers(modifiers: &[Modifier], rate: f64) -> Vec<Modifier> {
    modifiers
        .iter()
        .cloned()
        .map(|mut modifier| {
            // A bare `yoyo` is a flag, not a time value; multiplying it by the
            // clock rate would turn it into a numeric expression.
            if modifier.name.is_none() && crate::timeline::timing::is_bare_yoyo(&modifier.value) {
                return modifier;
            }
            let is_time = match modifier.name.as_deref() {
                Some("duration" | "delay" | "anticipate" | "hold") => true,
                None => {
                    crate::timeline::timing::duration_expr_to_ms(&modifier.value).is_some()
                        || crate::easing::parse_easing_expr(&modifier.value).is_none()
                },
                _ => false,
            };
            if is_time && (rate - 1.0).abs() > f64::EPSILON {
                if let Expr::Duration(seconds) = &modifier.value {
                    modifier.value = Expr::Duration(*seconds * rate);
                } else {
                    modifier.value = Expr::Binary(
                        Box::new(modifier.value),
                        BinaryOp::Mul,
                        Box::new(Expr::Num(rate)),
                    );
                }
            }
            modifier
        })
        .collect()
}

fn parse_plan_block_defaults(
    modifiers: &[Modifier],
    env: &Environment,
) -> Option<BlockTimingDefaults> {
    if modifiers.is_empty() {
        return None;
    }
    let mut defaults = BlockTimingDefaults::default();
    for modifier in modifiers {
        match modifier.name.as_deref() {
            Some("duration") => {
                if let Some(ms) = duration_ms(&modifier.value, env) {
                    defaults.duration_ms = Some(ms);
                }
            },
            Some("delay") => {
                if let Some(ms) = duration_ms(&modifier.value, env) {
                    defaults.delay_ms = Some(ms);
                }
            },
            Some("ease") => {
                if let Some(easing) = crate::easing::parse_easing_expr(&modifier.value) {
                    defaults.easing = Some(easing);
                }
            },
            Some("hold") => {
                if let Some(ms) = duration_ms(&modifier.value, env) {
                    defaults.hold_ms = Some(ms.round().max(0.0) as u64);
                }
            },
            None => {
                if crate::timeline::timing::is_bare_yoyo(&modifier.value) {
                    defaults.yoyo = true;
                } else if let Some(ms) = duration_ms(&modifier.value, env) {
                    defaults.duration_ms = Some(ms);
                } else if let Some(easing) = crate::easing::parse_easing_expr(&modifier.value) {
                    defaults.easing = Some(easing);
                }
            },
            _ => {},
        }
    }
    (!defaults.is_empty()).then_some(defaults)
}

fn modifier_span_ms(modifiers: &[Modifier], env: &Environment) -> Option<f64> {
    modifier_span_ms_with_defaults(modifiers, env, None)
}

fn modifier_span_ms_with_defaults(
    modifiers: &[Modifier],
    env: &Environment,
    block_defaults: Option<BlockTimingDefaults>,
) -> Option<f64> {
    let mut duration = 0.0;
    let mut delay = 0.0;
    let mut saw_duration = false;
    let mut saw_delay = false;
    for modifier in modifiers {
        match modifier.name.as_deref() {
            Some("duration") => {
                duration = duration_ms(&modifier.value, env)?;
                saw_duration = true;
            },
            Some("delay") => {
                delay = duration_ms(&modifier.value, env)?;
                saw_delay = true;
            },
            // `hold:` and bare `yoyo` change the shape of the round trip, not
            // its span: the total stays `delay + duration`.
            Some("hold") => continue,
            None => {
                if crate::timeline::timing::is_bare_yoyo(&modifier.value) {
                    continue;
                }
                if crate::timeline::timing::duration_expr_to_ms(&modifier.value).is_none()
                    && crate::easing::parse_easing_expr(&modifier.value).is_some()
                {
                    continue;
                }
                duration = duration_ms(&modifier.value, env)?;
                saw_duration = true;
            },
            _ => continue,
        }
    }
    if let Some(defaults) = block_defaults {
        if !saw_duration && let Some(ms) = defaults.duration_ms {
            duration = ms;
        }
        if !saw_delay && let Some(ms) = defaults.delay_ms {
            delay = ms;
        }
    }
    Some(duration + delay)
}

fn duration_ms(expr: &Expr, env: &Environment) -> Option<f64> {
    if let Some(milliseconds) = crate::timeline::timing::duration_expr_to_ms(expr) {
        return Some(milliseconds);
    }
    match evaluate_expr(expr, env).ok()? {
        Value::Duration(seconds) if seconds.is_finite() && seconds >= 0.0 => Some(seconds * 1000.0),
        _ => None,
    }
}

#[cfg(test)]
mod extent_tests {
    use super::*;

    #[test]
    fn computed_marker_uses_a_prior_plan_local_duration_binding() {
        let mut env = Environment::new();
        env.set("pause", Value::Duration(2.0));
        let body = crate::ast::PlanBody::new(vec![
            Stmt::LetDecl {
                is_pub: false,
                name: "pause".into(),
                value: Expr::Duration(0.5),
                span: None,
            },
            Stmt::Keyframe {
                cue_group: None,
                time: Time::Expression(Box::new(Expr::Ident("pause".into()))),
                modifiers: vec![],
                body: Vec::new(),
                span: None,
            },
        ]);

        let plan = TimelinePlan::capture_plan_body(body, &env);

        assert_eq!(plan.extent().map(PlanDuration::milliseconds), Some(500.0));
        assert_eq!(env.get("pause"), Some(Value::Duration(2.0)));
    }
}
