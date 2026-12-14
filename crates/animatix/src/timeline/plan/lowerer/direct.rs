//! Direct built-in action fast-path for timeline expressions that do not need
//! intermediate plan materialization or a sampled build environment.

use super::*;

impl Timeline {
    /// Lower a direct, unshadowed timeline action without materializing an
    /// intermediate `TimelinePlan` or rebuilding the sampled build environment.
    ///
    /// Only argument expressions already resolvable from the live build
    /// environment take this path. Actor properties, calls, dynamic plans, and
    /// stretched clocks retain the full plan evaluation path.
    pub(super) fn mount_direct_builtin_expression(
        &mut self,
        expr: &Expr,
        time_ms: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        if (self.plan_clock_rate - 1.0).abs() > f64::EPSILON || self.compiling_particle_clip {
            return false;
        }
        let Expr::Call(callee, args) = expr else {
            return false;
        };
        let Some(written_name) = callee.callable_name() else {
            return false;
        };
        let name = written_name.strip_prefix("std::").unwrap_or(&written_name);
        if self.env.get(&written_name).is_some() || self.env.get(name).is_some() {
            return false;
        }
        let Some(kind) = animatix_core::builtins::callable::TimelineBuiltin::from_name(name) else {
            return false;
        };
        if !args.iter().all(|arg| self.builtin_argument_is_direct(&arg.value)) {
            return false;
        }
        let Some(descriptor) = self.env.callable_descriptor(name) else {
            return false;
        };
        let mut evaluated = Vec::with_capacity(args.len());
        for arg in args {
            let Ok(value) = evaluate_expr(&arg.value, &self.env) else {
                return false;
            };
            evaluated.push((arg.name.clone(), value));
        }
        // `persist` releasing a plan-local actor is rejected during mount with
        // a plan-scoped diagnostic; keep that escaping case on the full path
        // rather than reporting it as a generic action error here.
        if kind.descriptor().name == "persist"
            && evaluated.iter().any(|(_, value)| {
                contains_private_actor(value)
                    || matches!(value, Value::ActorRef(actor)
                    if self.world.get_id(actor.label()).is_some_and(|entity| {
                        self.world.plan_ownership(entity).is_some()
                    }))
            })
        {
            return false;
        }
        let Ok((values, authored)) =
            crate::timeline::callable::bind_descriptor_arguments_with_authored(
                name,
                &descriptor.params,
                evaluated,
            )
        else {
            return false;
        };
        let duration_authored = descriptor
            .params
            .iter()
            .zip(&authored)
            .any(|(param, authored)| param.name == "duration" && *authored);
        let delay_authored = descriptor
            .params
            .iter()
            .zip(&authored)
            .any(|(param, authored)| param.name == "delay" && *authored);
        let call = BoundBuiltinCall {
            name: kind.descriptor().name.clone(),
            args: descriptor
                .params
                .iter()
                .zip(values)
                .map(|(param, value)| (param.name.clone(), value))
                .collect(),
            duration_authored,
            delay_authored,
            byte_span: None,
        };
        let end_ms = self.lower_builtin_call(&call, time_ms, 1.0, span, diagnostics);
        if end_ms.is_finite() && end_ms > 0.0 {
            let global_end = time_ms + end_ms;
            self.local_time_scope_end_ms =
                self.local_time_scope_end_ms.max(global_end.ceil() as u64);
        }
        true
    }

    /// Whether an action argument can be evaluated without sampling the build
    /// lookup environment. Track-backed identifiers and property reads need
    /// the full environment and deliberately fall back.
    fn builtin_argument_is_direct(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Num(_)
            | Expr::Duration(_)
            | Expr::Unit
            | Expr::Percent(_)
            | Expr::Str(_)
            | Expr::Color(_)
            | Expr::Bool(_)
            | Expr::Null => true,
            Expr::Ident(name) => {
                !self.variable_tracks.contains_key(name) && self.env.get(name).is_some()
            },
            Expr::QualifiedPath(parts) => {
                let name = parts.join("::");
                !self.variable_tracks.contains_key(&name) && self.env.get(&name).is_some()
            },
            Expr::Tuple(items) | Expr::List(items) => {
                items.iter().all(|item| self.builtin_argument_is_direct(item))
            },
            Expr::Construct(_, properties) => properties
                .iter()
                .all(|property| self.builtin_argument_is_direct(&property.value)),
            Expr::Unary(op, operand) => {
                matches!(op, crate::ast::UnaryOp::Neg | crate::ast::UnaryOp::Not)
                    && self.builtin_argument_is_direct(operand)
            },
            Expr::Binary(left, _, right) => {
                self.builtin_argument_is_direct(left) && self.builtin_argument_is_direct(right)
            },
            Expr::Conditional(condition, then_expr, else_expr) => {
                self.builtin_argument_is_direct(condition)
                    && self.builtin_argument_is_direct(then_expr)
                    && self.builtin_argument_is_direct(else_expr)
            },
            _ => false,
        }
    }
}
