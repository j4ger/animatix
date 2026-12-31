use super::*;
use crate::ast::AssignOp;

impl Timeline {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::timeline) fn write_spatial_assignment(
        &mut self,
        id: EntityId,
        n: &str,
        op: AssignOp,
        expr: &Expr,
        env: &Environment,
        start: u64,
        end: u64,
        e: Easing,
        yoyo: bool,
        hold_ms: Option<u64>,
        blend: crate::timeline::plot::FuncBlendMode,
        subject: &str,
        span: Option<crate::ast::Span>,
        diag: &mut Vec<Diagnostic>,
    ) -> bool {
        let issue = |message| error(subject, message).with_ast_span(span);
        let compound_issue = |message: String| {
            Diagnostic::error(
                DiagnosticCode::InvalidCompoundAssignment,
                DiagnosticPhase::Build,
                message,
            )
            .with_subject(subject)
            .with_ast_span(span)
        };
        let Some(g) = std::sync::Arc::make_mut(&mut self.world)
            .geometry_mut(id)
            .projection
            .as_deref_mut()
        else {
            if spatial_key(n)
                && !matches!(n, "radius" | "rotate" | "at" | "anchor" | "offset" | "orient")
            {
                let actor_type = self.world.actor_type(id);
                if self
                    .extensions
                    .as_ref()
                    .is_some_and(|ctx| ctx.property_spec(actor_type, n).is_some())
                {
                    return false;
                }
                diag.push(issue(format!("{n} requires a spatial actor")));
                return true;
            }
            return false;
        };
        if g.is_space() && matches!(n, "at" | "anchor" | "offset" | "orient") {
            return false;
        }
        if !g.is_space()
            && !(g.kind() == Kind::Group && n == "scale")
            && let Some(message) = animatix_core::spatial::Domain::Model.property_error(n)
        {
            diag.push(issue(message.to_owned()));
            return true;
        }
        if g.kind() == Kind::Mesh && model::declaration_property(n) {
            diag.push(issue(format!("Mesh3D {n} is fixed at declaration")));
            return true;
        }
        if n == "func"
            && (g.path().is_some() || g.surface().is_some() || g.tube().is_some())
            && matches!(blend, crate::timeline::plot::FuncBlendMode::Opacity)
        {
            diag.push(issue("Model functions support blend: output".into()));
            return true;
        }
        if let Some(path) = g.path_mut()
            && path.owns(n)
        {
            if op.is_compound() {
                diag.push(compound_issue(format!(
                    "Compound assignment `{op}` is not supported for {n}"
                )));
                return true;
            }
            let result = super::super::evaluate_expr(expr, env)
                .map_err(|e| e.to_string())
                .and_then(|v| path.assign(n, v, start, end, e));
            if let Err(message) = result {
                diag.push(issue(message));
            }
            return true;
        }
        if let Some(surface) = g.surface_mut()
            && animatix_core::spatial::is_surface_plot_prop(n)
        {
            if op.is_compound() {
                diag.push(compound_issue(format!(
                    "Compound assignment `{op}` is not supported for {n}"
                )));
                return true;
            }
            let result = super::super::evaluate_expr(expr, env)
                .map_err(|e| e.to_string())
                .and_then(|value| surface.assign(n, value, start, end, e));
            if let Err(message) = result {
                diag.push(issue(message));
            }
            return true;
        }
        if let Some(tube) = g.tube_mut()
            && tube.owns(n)
        {
            if op.is_compound() {
                diag.push(compound_issue(format!(
                    "Compound assignment `{op}` is not supported for {n}"
                )));
                return true;
            }
            let result = super::super::evaluate_expr(expr, env)
                .map_err(|e| e.to_string())
                .and_then(|value| tube.assign(n, value, start, end, e));
            if let Err(message) = result {
                diag.push(issue(message));
            }
            return true;
        }
        if !spatial_key(n) && !g.kind().owns_dimension(n) {
            return false;
        }
        let evaluated = if op.is_compound() {
            let Some(rhs) = crate::timeline::lookup::evaluate_expr_with_lookup_diagnostic(
                expr, env, diag, subject,
            ) else {
                return true;
            };
            let Some(base) = g.read(n, start) else {
                diag.push(compound_issue(format!("{n} has no readable current value for `{op}`")));
                return true;
            };
            match crate::timeline::compound_assign::apply_compound_assign(op, &base, &rhs) {
                Ok(value) => value,
                Err(message) => {
                    diag.push(compound_issue(message));
                    return true;
                },
            }
        } else {
            match super::timeline::eval_spatial_prop(n, expr, env) {
                Ok(value) => value,
                Err(e) => {
                    diag.push(issue(e));
                    return true;
                },
            }
        };
        let result = if animatix_core::spatial::is_decl_only_spatial_prop(n) {
            Err(format!("{n} is a declaration property"))
        } else if yoyo && n.starts_with("view.") {
            match g.read(n, start) {
                Some(base) => {
                    let duration_ms = end.saturating_sub(start);
                    let (peak_start, peak_end, t_end) =
                        crate::timeline::utils::yoyo_schedule(start, duration_ms, hold_ms);
                    let mut result = g.set(n, evaluated.clone(), start, peak_start, e);
                    if result.is_ok() && peak_end > peak_start {
                        result = g.set(n, evaluated, peak_start, peak_end, Easing::Linear);
                    }
                    if result.is_ok() {
                        result = g.set(n, base, peak_end, t_end, e.mirror());
                    }
                    result
                },
                None => g.set(n, evaluated, start, end, e),
            }
        } else {
            g.set(n, evaluated, start, end, e)
        };
        if let Err(e) = result {
            diag.push(issue(e));
        } else if matches!((g.kind(), n), (Kind::Box, "size") | (Kind::Cylinder, "radius")) {
            self.resize_solid_faces(id, start, end, e, diag);
        }
        true
    }
}
