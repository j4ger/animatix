use super::*;

impl Timeline {
    pub(in crate::timeline) fn write_spatial_assignment(
        &mut self,
        id: EntityId,
        n: &str,
        expr: &Expr,
        env: &Environment,
        start: u64,
        end: u64,
        e: Easing,
        blend: crate::timeline::plot::FuncBlendMode,
        subject: &str,
        span: Option<crate::ast::Span>,
        diag: &mut Vec<Diagnostic>,
    ) -> bool {
        let issue = |message| error(subject, message).with_ast_span(span);
        let Some(g) = self.world.geometry_mut(id).projection.as_deref_mut() else {
            if spatial_key(n) && n != "radius" {
                diag.push(issue(format!("{n} requires a spatial actor")));
                return true;
            }
            return false;
        };
        if !g.is_space()
            && let Some(message) = animatix_core::spatial::Domain::Model.property_error(n)
        {
            diag.push(issue(message.to_owned()));
            return true;
        }
        if g.kind == Kind::Mesh && model::declaration_property(n) {
            diag.push(issue(format!("Mesh3D {n} is fixed at declaration")));
            return true;
        }
        if n == "func"
            && (g.path.is_some() || g.surface.is_some() || g.tube.is_some())
            && matches!(blend, crate::timeline::plot::FuncBlendMode::Opacity)
        {
            diag.push(issue("Model functions support blend: output".into()));
            return true;
        }
        if let Some(path) = &mut g.path
            && path.owns(n)
        {
            let result = super::super::evaluate_expr(expr, env)
                .map_err(|e| e.to_string())
                .and_then(|v| path.assign(n, v, start, end, e));
            if let Err(message) = result {
                diag.push(issue(message));
            }
            return true;
        }
        if let Some(surface) = &mut g.surface
            && matches!(n, "func" | "x_domain" | "y_domain" | "resolution")
        {
            let result = super::super::evaluate_expr(expr, env)
                .map_err(|e| e.to_string())
                .and_then(|value| surface.assign(n, value, start, end, e));
            if let Err(message) = result {
                diag.push(issue(message));
            }
            return true;
        }
        if let Some(tube) = &mut g.tube
            && tube.owns(n)
        {
            let result = super::super::evaluate_expr(expr, env)
                .map_err(|e| e.to_string())
                .and_then(|value| tube.assign(n, value, start, end, e));
            if let Err(message) = result {
                diag.push(issue(message));
            }
            return true;
        }
        if !spatial_key(n) && !owns_dimension(g.kind, n) {
            return false;
        }
        let result =
            super::super::evaluate_expr(expr, env).map_err(|e| e.to_string()).and_then(|v| {
                if matches!(
                    n,
                    "order" | "mount" | "double_sided" | "shade" | "light_dir" | "section_normal"
                ) {
                    return Err(format!("{n} is a declaration property"));
                }
                g.set(n, v, start, end, e)
            });
        if let Err(e) = result {
            diag.push(issue(e));
        } else if matches!((g.kind, n), (Kind::Box, "size") | (Kind::Cylinder, "radius")) {
            self.resize_solid_faces(id, start, end, e, diag);
        }
        true
    }
}
