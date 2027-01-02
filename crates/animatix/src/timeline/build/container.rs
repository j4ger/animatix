//! Container and inline-item processing: layout metadata registration,
//! child ordering, and anonymous/labeled inline item expansion.

use super::*;
use animatix_core::builtins::effect_declaration;

impl Timeline {
    /// Apply layout algorithm for Row and Col containers.
    /// Computes and sets child positions based on container type, gap, and alignment.
    ///
    /// - `gap`: spacing between children (default 0.0)
    /// - `align`: alignment perpendicular to the layout axis. For Row: "center" (default), "start"
    ///   (top), "end" (bottom) For Col: "center" (default), "start" (left), "end" (right)
    pub(super) fn process_inline_items(
        &mut self,
        time_ms: f64,
        items: &[crate::ast::InlineItem],
        parent_label: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut saved_lets: Vec<(String, Option<Value>)> = Vec::new();
        let saved_authored_t = self.env.has_authored_t_binding();
        for (index, item) in items.iter().enumerate() {
            match item {
                crate::ast::InlineItem::Anonymous {
                    ty,
                    positional_args,
                    props,
                    modifiers,
                    children,
                    ..
                } => {
                    let id = format!("__anon_{}_{}", parent_label, index);
                    if let Some((effect, input)) = effect_declaration(ty) {
                        self.lower_effect_stage(
                            parent_label,
                            &id,
                            effect.as_effect(),
                            input,
                            props,
                            modifiers,
                            time_ms,
                            diagnostics,
                        );
                        continue;
                    }
                    self.process_actor_decl_stmt(
                        &id,
                        true,
                        &None,
                        ty,
                        positional_args,
                        props,
                        modifiers,
                        children,
                        time_ms,
                        Some(parent_label),
                        diagnostics,
                        None,
                    );
                },
                crate::ast::InlineItem::Labeled {
                    label,
                    span,
                    array_index,
                    ty,
                    positional_args,
                    props,
                    modifiers,
                    children,
                    ..
                } => {
                    if let Some((effect, input)) = effect_declaration(ty) {
                        self.lower_effect_stage(
                            parent_label,
                            label,
                            effect.as_effect(),
                            input,
                            props,
                            modifiers,
                            time_ms,
                            diagnostics,
                        );
                        continue;
                    }
                    self.process_actor_decl_stmt(
                        label,
                        false,
                        array_index,
                        ty,
                        positional_args,
                        props,
                        modifiers,
                        children,
                        time_ms,
                        Some(parent_label),
                        diagnostics,
                        *span,
                    );
                },
                crate::ast::InlineItem::ForLoop {
                    var,
                    index_var,
                    iterable,
                    body,
                    span,
                } => {
                    self.process_for_loop_inline_items(
                        var,
                        index_var,
                        iterable,
                        body,
                        *span,
                        time_ms,
                        parent_label,
                        diagnostics,
                    );
                },
                crate::ast::InlineItem::Expr(expr, span) => {
                    self.mount_plan_expression(
                        expr,
                        &[],
                        *span,
                        time_ms,
                        Some(parent_label),
                        diagnostics,
                    );
                },
                crate::ast::InlineItem::ComponentBody(body) => {
                    self.process_body(time_ms, body, Some(parent_label), diagnostics);
                },
                // SlotMarker and SlotFill are resolved during component expansion.
                // At timeline build time they should never appear in the AST.
                crate::ast::InlineItem::LetDecl { name, value, .. } => {
                    if let Some(evaluated) = crate::timeline::evaluate_expr_with_lookup_diagnostic(
                        value,
                        &self.env,
                        diagnostics,
                        name,
                    ) {
                        saved_lets.push((name.clone(), self.env.get(name)));
                        if name == "t" {
                            self.env.set_authored_t(evaluated);
                        } else {
                            self.env.set(name, evaluated);
                        }
                    }
                },
                crate::ast::InlineItem::SlotMarker { .. }
                | crate::ast::InlineItem::SlotFill { .. } => {
                    // Unreachable after correct component expansion.
                    // Emitting a diagnostic here is noisy for a correctness-invariant;
                    // if they appear, the timeline simply ignores them.
                },
            }
        }
        for (name, previous) in saved_lets.into_iter().rev() {
            match previous {
                Some(val) => self.env.set(&name, val),
                None => {
                    self.env.overrides.remove(&name);
                    self.env.mark_mutated();
                },
            }
        }
        self.env.set_authored_t_binding(saved_authored_t);
    }
}
