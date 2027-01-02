use super::*;

pub(super) fn expand_actor_children(
    ty: &str,
    items: &[InlineItem],
    components: &HashMap<String, ComponentEntry>,
    registry: &mut InstanceFnRegistry,
    ctx: &mut ExpansionCtx,
) -> (Vec<InlineItem>, Vec<Stmt>) {
    ctx.in_domain(ctx.domain.children(ty), |ctx| {
        expand_inline_items(items, components, registry, ctx)
    })
}

/// Expand inline components. Append hoisted behavior (`always`, assignments,
/// reactive bindings) to the outer statement list: it has no inline form and
/// already targets the instance's dotted labels.
fn expand_inline_component(
    label: &str,
    array_index: &Option<Expr>,
    span: Option<crate::ast::Span>,
    ty: &str,
    positional_args: &[crate::ast::PositionalArg],
    props: &[Property],
    children: &[InlineItem],
    component: &ComponentEntry,
    components: &HashMap<String, ComponentEntry>,
    registry: &mut InstanceFnRegistry,
    ctx: &mut ExpansionCtx,
    result: &mut Vec<InlineItem>,
    hoisted: &mut Vec<Stmt>,
) {
    let (resolved_props, pos_diags) = crate::positional::resolve_actor_positional_args(
        ty,
        positional_args,
        props,
        Some(&component.definition.params),
        label,
        span,
        crate::diagnostics::DiagnosticPhase::Build,
    );
    ctx.diagnostics.extend(pos_diags);
    let (instance_stmts, instance_registry) = expand_component_instance(
        label,
        array_index,
        &resolved_props,
        children,
        component,
        components,
        ctx,
    );
    let instance_stmts = if span.is_some() || array_index.is_some() {
        carry_instance_declaration(instance_stmts, label.starts_with("__anon_"), array_index, span)
    } else {
        instance_stmts
    };
    merge_registry(registry, instance_registry);
    for stmt in instance_stmts {
        if matches!(stmt, Stmt::PublicProp { .. }) {
            result.push(InlineItem::ComponentBody(vec![stmt]));
        } else {
            match stmt_to_inline_item(&stmt) {
                Some(inline) => result.push(inline),
                None => hoisted.push(stmt),
            }
        }
    }
}

fn expand_inline_builtin(
    subject: &str,
    span: Option<crate::ast::Span>,
    ty: &str,
    positional_args: &[crate::ast::PositionalArg],
    props: &[Property],
    children: &[InlineItem],
    components: &HashMap<String, ComponentEntry>,
    registry: &mut InstanceFnRegistry,
    ctx: &mut ExpansionCtx,
    hoisted: &mut Vec<Stmt>,
) -> (String, Vec<Property>, Vec<InlineItem>) {
    let (resolved_props, pos_diags) = crate::positional::resolve_actor_positional_args(
        ty,
        positional_args,
        props,
        None,
        subject,
        span,
        crate::diagnostics::DiagnosticPhase::Build,
    );
    ctx.diagnostics.extend(pos_diags);
    let (canonical_ty, normalized_props) =
        crate::positional::normalize_actor_decl_type_and_props(ty, resolved_props);
    let (expanded_children, nested_hoisted) =
        expand_actor_children(&canonical_ty, children, components, registry, ctx);
    hoisted.extend(nested_hoisted);
    let expanded_props =
        expand_particle_shape(&canonical_ty, &normalized_props, components, ctx).into_owned();
    (canonical_ty, expanded_props, expanded_children)
}

fn expand_inline_items(
    items: &[InlineItem],
    components: &HashMap<String, ComponentEntry>,
    registry: &mut InstanceFnRegistry,
    ctx: &mut ExpansionCtx,
) -> (Vec<InlineItem>, Vec<Stmt>) {
    let mut result = Vec::new();
    let mut hoisted = Vec::new();
    for item in items {
        match item {
            InlineItem::Labeled {
                span,
                label,
                array_index,
                ty,
                positional_args,
                props,
                modifiers,
                children,
            } => {
                if let Some(component) = components.get(ty) {
                    expand_inline_component(
                        label,
                        array_index,
                        *span,
                        ty,
                        positional_args,
                        props,
                        children,
                        component,
                        components,
                        registry,
                        ctx,
                        &mut result,
                        &mut hoisted,
                    );
                } else {
                    let (canonical_ty, expanded_props, expanded_children) = expand_inline_builtin(
                        label,
                        *span,
                        ty,
                        positional_args,
                        props,
                        children,
                        components,
                        registry,
                        ctx,
                        &mut hoisted,
                    );
                    result.push(InlineItem::Labeled {
                        span: *span,
                        label: label.clone(),
                        array_index: array_index.clone(),
                        ty: canonical_ty,
                        positional_args: Vec::new(),
                        props: expanded_props,
                        modifiers: modifiers.clone(),
                        children: expanded_children,
                    });
                }
            },
            InlineItem::Anonymous {
                ty,
                positional_args,
                props,
                modifiers,
                children,
            } => {
                if let Some(component) = components.get(ty) {
                    let anon_label = ctx.next_anon_label();
                    expand_inline_component(
                        &anon_label,
                        &None,
                        None,
                        ty,
                        positional_args,
                        props,
                        children,
                        component,
                        components,
                        registry,
                        ctx,
                        &mut result,
                        &mut hoisted,
                    );
                } else {
                    let (canonical_ty, expanded_props, expanded_children) = expand_inline_builtin(
                        ty,
                        None,
                        ty,
                        positional_args,
                        props,
                        children,
                        components,
                        registry,
                        ctx,
                        &mut hoisted,
                    );
                    result.push(InlineItem::Anonymous {
                        ty: canonical_ty,
                        positional_args: Vec::new(),
                        props: expanded_props,
                        modifiers: modifiers.clone(),
                        children: expanded_children,
                    });
                }
            },
            InlineItem::ForLoop {
                var,
                index_var,
                iterable,
                body,
                span,
            } => {
                let (expanded_body, nested_hoisted) =
                    expand_inline_items(body, components, registry, ctx);
                // Inline loops cannot contain these statements. Hoist them
                // to the enclosing list, where they run once at build time.
                hoisted.extend(nested_hoisted);
                result.push(InlineItem::ForLoop {
                    var: var.clone(),
                    index_var: index_var.clone(),
                    iterable: expand_expr(iterable, components, ctx),
                    body: expanded_body,
                    span: *span,
                });
            },
            InlineItem::ComponentBody(_) | InlineItem::SlotMarker { .. } => {
                result.push(item.clone())
            },
            InlineItem::SlotFill {
                slot,
                modifiers,
                items,
            } => {
                let (expanded, nested_hoisted) = ctx.in_domain(
                    if ctx.domain == Domain::Model {
                        Domain::Surface
                    } else {
                        ctx.domain
                    },
                    |ctx| expand_inline_items(items, components, registry, ctx),
                );
                hoisted.extend(nested_hoisted);
                result.push(InlineItem::SlotFill {
                    slot: slot.clone(),
                    modifiers: modifiers.clone(),
                    items: expanded,
                });
            },
            InlineItem::Expr(expr, span) => {
                result.push(InlineItem::Expr(expand_expr(expr, components, ctx), *span));
            },
            InlineItem::LetDecl { name, value, span } => {
                result.push(InlineItem::LetDecl {
                    name: name.clone(),
                    value: expand_expr(value, components, ctx),
                    span: *span,
                });
            },
        }
    }
    (result, hoisted)
}
