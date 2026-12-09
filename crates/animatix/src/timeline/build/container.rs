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
                    let stmt = Stmt::ActorDecl {
                        is_pub: false,
                        is_anonymous: true,
                        label: id.clone(),
                        array_index: None,
                        ty: ty.clone(),
                        positional_args: positional_args.clone(),
                        props: props.clone(),
                        modifiers: modifiers.clone(),
                        children: children.clone(),
                        span: None,
                    };
                    self.process_body(time_ms, &[stmt], Some(parent_label), diagnostics);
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
                    let stmt = Stmt::ActorDecl {
                        is_pub: false,
                        is_anonymous: false,
                        label: label.clone(),
                        array_index: array_index.clone(),
                        ty: ty.clone(),
                        positional_args: positional_args.clone(),
                        props: props.clone(),
                        modifiers: modifiers.clone(),
                        children: children.clone(),
                        span: *span,
                    };
                    self.process_body(time_ms, &[stmt], Some(parent_label), diagnostics);
                },
                crate::ast::InlineItem::ForLoop {
                    var,
                    index_var,
                    iterable,
                    body,
                    ..
                } => {
                    self.process_for_loop_inline_items(
                        var,
                        index_var,
                        iterable,
                        body,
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
                crate::ast::InlineItem::SlotMarker | crate::ast::InlineItem::SlotFill { .. } => {
                    // Unreachable after correct component expansion.
                    // Emitting a diagnostic here is noisy for a correctness-invariant;
                    // if they appear, the timeline simply ignores them.
                },
            }
        }
    }
}
