use super::*;
use crate::ast::Modifier;
use crate::visit::{AstFolder, walk_fold_stmt};
use std::borrow::Cow;

/// Resolve a particle component in the same lexical scope as an ordinary instance.
/// Its constructor stays private to the emitter and never enters the scene graph.
pub(super) fn expand_particle_shape<'a>(
    ty: &str,
    props: &'a [Property],
    components: &HashMap<String, ComponentEntry>,
    ctx: &mut ExpansionCtx,
) -> Cow<'a, [Property]> {
    if !animatix_core::builtins::caps_for_type(ty).is_some_and(|c| c.is_particle_emitter()) {
        return Cow::Borrowed(props);
    }
    let mut props = props.to_vec();
    for prop in props.iter_mut().filter(|p| p.name == "particle_shape") {
        let name = match &prop.value {
            Expr::Ident(name) => name.clone(),
            Expr::QualifiedPath(parts) => parts.join("::"),
            _ => continue,
        };
        if let Some(component) = components.get(&name) {
            if let Some(param) = component.definition.params.iter().find(|p| p.default.is_none()) {
                use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
                ctx.diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Particle shape {name} needs a default for its parameter '{}'",
                            param.name
                        ),
                    )
                    .with_subject("particle_shape"),
                );
                continue;
            }
            let (statements, instance_methods) = expand_component_instance(
                crate::module::PARTICLE_TEMPLATE_ROOT,
                &None,
                &[],
                &[],
                component,
                components,
                ctx,
            );
            prop.value = Expr::Timeline(crate::ast::PlanBody {
                statements,
                instance_methods,
            });
        }
    }
    Cow::Owned(props)
}

pub(super) fn expand_statements_inner(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    ctx: &mut ExpansionCtx,
) -> (Vec<Stmt>, InstanceFnRegistry) {
    let mut expanded = Vec::new();
    let mut registry = InstanceFnRegistry::new();
    for stmt in statements {
        expand_stmt_into(stmt, components, &mut expanded, &mut registry, ctx);
    }
    (expanded, registry)
}

/// The wrapper represents the caller's declaration, including its source and deferred index.
pub(super) fn carry_instance_declaration(
    mut statements: Vec<Stmt>,
    anonymous: bool,
    index: &Option<Expr>,
    source: Option<crate::ast::Span>,
) -> Vec<Stmt> {
    if let Some(Stmt::ActorDecl {
        is_anonymous,
        array_index,
        span,
        ..
    }) = statements.first_mut()
    {
        if anonymous {
            *is_anonymous = true;
        }
        *array_index = index.clone();
        *span = source;
    }
    statements
}

/// Attach the root index to assignments and actions so they address the
/// concrete instance. Keep declaration labels for hierarchy construction.
fn specialize_component_references(
    statements: Vec<Stmt>,
    instance_label: &str,
    index: Option<&Expr>,
) -> Vec<Stmt> {
    let Some(index) = index else {
        return statements;
    };
    let mut folder = ComponentIndexFolder {
        root: instance_label,
        index,
    };
    folder.fold_stmts(statements)
}

struct ComponentIndexFolder<'a> {
    root: &'a str,
    index: &'a Expr,
}

impl AstFolder for ComponentIndexFolder<'_> {
    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        match stmt {
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                value_span,
                span,
            } => {
                let target = self.specialize_target_path(target);
                Stmt::Assignment {
                    target,
                    property,
                    op,
                    value: self.fold_expr(value),
                    modifiers: modifiers.into_iter().map(|m| self.fold_modifier(m)).collect(),
                    easing,
                    value_span,
                    span,
                }
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                span,
            } => Stmt::ReactiveBinding {
                target: self.specialize_target_path(target),
                property,
                value: self.fold_expr(value),
                value_span,
                span,
            },
            Stmt::PublicProp {
                is_default,
                target,
                property,
                alias,
                owner,
                span,
            } => Stmt::PublicProp {
                is_default,
                target: self.specialize_target_path(target),
                property,
                alias,
                owner: self.specialize_target_path(owner),
                span,
            },
            other => walk_fold_stmt(self, other),
        }
    }
}

impl ComponentIndexFolder<'_> {
    fn specialize_target_path(
        &self,
        mut target: Vec<crate::ast::TargetSegment>,
    ) -> Vec<crate::ast::TargetSegment> {
        let root_segments: Vec<&str> = self.root.split('.').collect();
        let root_len = root_segments.len();
        if target.len() < root_len {
            return target;
        }
        let matches_root = target.iter().take(root_len).zip(&root_segments).all(
            |(segment, root_segment)| {
                matches!(segment, crate::ast::TargetSegment::Static(label) if label == root_segment)
            },
        );
        if matches_root {
            target[root_len - 1] = crate::ast::TargetSegment::Indexed {
                base: root_segments[root_len - 1].to_string(),
                index: Box::new(self.index.clone()),
            };
        }
        target
    }
}

fn is_inline_structure(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::ActorDecl { .. } => true,
        Stmt::ForLoop {
            body, modifiers, ..
        } => {
            modifiers.is_empty()
                && body.iter().any(|item| !matches!(item, Stmt::Comment(..)))
                && body
                    .iter()
                    .all(|item| matches!(item, Stmt::Comment(..)) || is_inline_structure(item))
        },
        _ => false,
    }
}

/// Preserve structural loops in the instance's coordinate domain.
pub(super) fn stmt_to_inline_item(stmt: &Stmt) -> Option<InlineItem> {
    match stmt {
        Stmt::ActorDecl {
            span,
            label,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
            ..
        } => Some(InlineItem::Labeled {
            span: *span,
            label: label.clone(),
            array_index: array_index.clone(),
            ty: ty.clone(),
            positional_args: positional_args.clone(),
            props: props.clone(),
            modifiers: modifiers.clone(),
            children: children.clone(),
        }),
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            span,
            ..
        } if is_inline_structure(stmt) => Some(InlineItem::ForLoop {
            var: var.clone(),
            index_var: index_var.clone(),
            iterable: iterable.clone(),
            body: body.iter().filter_map(stmt_to_inline_item).collect(),
            span: *span,
        }),
        _ => None,
    }
}

/// Universal actor properties that may be written directly on a component
/// instance. They apply to its Group, independently of the named parts.
/// Props sharing a name with a component parameter remain template bindings.
fn first_stmt_span(stmts: &[Stmt]) -> Option<crate::ast::Span> {
    for stmt in stmts {
        let span = match stmt {
            Stmt::ActorDecl { span, .. }
            | Stmt::LetDecl { span, .. }
            | Stmt::StateDecl { span, .. }
            | Stmt::PublicProp { span, .. }
            | Stmt::Assignment { span, .. }
            | Stmt::Keyframe { span, .. }
            | Stmt::RelativeKeyframe { span, .. }
            | Stmt::RelativeEndKeyframe { span, .. }
            | Stmt::Always { span, .. }
            | Stmt::ForLoop { span, .. }
            | Stmt::Conditional { span, .. }
            | Stmt::Match { span, .. }
            | Stmt::Sequence { span, .. }
            | Stmt::Stagger { span, .. }
            | Stmt::Evolve { span, .. }
            | Stmt::FnDecl { span, .. } => *span,
            _ => None,
        };
        if span.is_some() {
            return span;
        }
    }
    None
}

fn collect_instance_slots(
    children: &[InlineItem],
    component: &ComponentEntry,
    instance_label: &str,
    ctx: &mut ExpansionCtx,
) -> HashMap<String, (Vec<Modifier>, Vec<InlineItem>)> {
    use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
    let mut fills = HashMap::new();
    let mut items = children
        .iter()
        .filter_map(|item| match item {
            InlineItem::SlotFill {
                slot,
                modifiers,
                items,
            } => Some((slot, modifiers, items)),
            _ => None,
        })
        .peekable();
    if items.peek().is_none() {
        return fills;
    }
    let names = collect_slot_names(&component.definition.body);
    for (slot, slot_modifiers, items) in items {
        let message = if !names.contains(slot) {
            Some(format!(
                "Component '{}' has no slot '@{slot}'. Available slots: {}.",
                component.definition.name,
                if names.is_empty() {
                    "none".to_owned()
                } else {
                    names.join(", ")
                },
            ))
        } else if fills.contains_key(slot) {
            Some(format!("Slot '@{slot}' is filled more than once on '{instance_label}'."))
        } else {
            None
        };
        if let Some(message) = message {
            ctx.diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidComponentSlot,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_subject(instance_label),
            );
        }
        if names.contains(slot) {
            fills.insert(slot.clone(), (slot_modifiers.clone(), items.clone()));
        }
    }
    fills
}

pub(super) fn expand_component_instance(
    instance_label: &str,
    instance_array_index: &Option<Expr>,
    instance_props: &[Property],
    instance_children: &[InlineItem],
    component: &ComponentEntry,
    components: &HashMap<String, ComponentEntry>,
    ctx: &mut ExpansionCtx,
) -> (Vec<Stmt>, InstanceFnRegistry) {
    // Retain the existing resource budget. Repeated active definitions alone
    // are not proof of a cycle: finite same-type slot nesting can be legal.
    if ctx.depth >= MAX_EXPANSION_DEPTH {
        use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
        let chain = ctx
            .active
            .iter()
            .map(|(_, name, instance)| format!("{name}({instance})"))
            .chain(std::iter::once(format!("{}({instance_label})", component.definition.name)))
            .collect::<Vec<_>>()
            .join(" -> ");
        let code = DiagnosticCode::ComponentExpansionDepthExceeded;
        let message = format!(
            "Component expansion exceeds the guarded depth budget of {MAX_EXPANSION_DEPTH}; possible recursive reference: {chain}"
        );
        ctx.diagnostics.push(
            Diagnostic::error(code, DiagnosticPhase::Build, message)
                .with_subject(instance_label)
                .with_path(&component.source_path),
        );
        return (Vec::new(), InstanceFnRegistry::new());
    }
    ctx.depth += 1;
    ctx.active.push((
        component.source_path.clone(),
        component.definition.name.clone(),
        instance_label.to_string(),
    ));
    ctx.component_origins.insert(
        instance_label.to_string(),
        crate::module::ComponentOriginInfo {
            component_name: component.definition.name.clone(),
            definition_span: first_stmt_span(&component.definition.body),
            definition_path: component.source_path.clone(),
            is_anonymous: ctx.anon_component_labels.contains(instance_label),
        },
    );

    // Slot fills keep caller names; the component's defining module wins
    // when both scopes define a name.
    let scoped_components = ctx.component_scope(&component.source_path).map(|scope| {
        let mut merged = components.clone();
        merged.extend(scope.iter().map(|(name, entry)| (name.clone(), entry.clone())));
        merged
    });
    let components_for_body = scoped_components.as_ref().unwrap_or(components);

    let mut bindings = component_bindings(&component.definition.params, instance_props);
    let state_prefix = instance_label.replace('.', "__");
    for state_name in collect_pub_state_names(&component.definition.body) {
        let hygienic = format!("{state_prefix}__{state_name}");
        bindings.insert(state_name, Expr::Ident(hygienic));
    }
    let component_captures = component_capture_names(&component.definition.params, instance_props);
    let known_labels = collect_labels(&component.definition.body);

    let slot_fills = collect_instance_slots(instance_children, component, instance_label, ctx);

    // Resolve slots before rewriting their original labels. When there are no
    // slot fills and the body has no slot markers, borrow the body directly
    // instead of deep-cloning the component AST.
    let resolved: std::borrow::Cow<'_, [Stmt]> =
        if slot_fills.is_empty() && !has_any_slot_marker(&component.definition.body) {
            std::borrow::Cow::Borrowed(&component.definition.body)
        } else {
            std::borrow::Cow::Owned(resolve_slots(&component.definition.body, &slot_fills))
        };

    let domain = ctx.domain;
    let root_label = first_labeled_stmt(&resolved);
    let colliding_labels = collect_colliding_nested_labels(&component.definition.body);

    let type_aliases = ctx.type_alias_scope(&component.source_path);
    let normalized_enum_cmps = normalize_component_enum_comparisons(
        &resolved,
        &component.definition.params,
        &bindings,
        type_aliases.as_deref(),
    );
    let resolved_stmts: &[Stmt] = normalized_enum_cmps.as_deref().unwrap_or(&resolved);
    let rewritten = resolved_stmts
        .iter()
        .map(|stmt| rewrite_stmt(stmt, instance_label, None, &known_labels, &bindings))
        .collect::<Vec<_>>();
    let rewritten = if colliding_labels.is_empty() {
        rewritten
    } else {
        disambiguate_colliding_labels(rewritten, instance_label, &colliding_labels)
    };
    let rewritten =
        specialize_component_references(rewritten, instance_label, instance_array_index.as_ref());

    // Forward instance placement to the root or wrapper Group. Appended
    // properties win over authored defaults in the build.
    let forwarded: Vec<Property> = instance_props
        .iter()
        .filter(|p| {
            animatix_core::property::is_instance_forwarded_property(p.name.as_str())
                && !component.definition.params.iter().any(|param| param.name == p.name)
        })
        .cloned()
        .collect();

    let mut instance_methods: HashMap<String, crate::module::FnTemplate> = HashMap::new();
    let mut exported_aliases: HashSet<String> = HashSet::new();
    let mut has_default_export = false;
    let filtered: Vec<Stmt> = rewritten
        .into_iter()
        .filter_map(|stmt| match stmt {
            Stmt::FnDecl {
                is_pub,
                name,
                params,
                return_type,
                body,
                span,
            } => {
                instance_methods.insert(
                    name,
                    crate::module::FnTemplate {
                        params,
                        return_type,
                        body: specialize_component_references(
                            super::stmt::expand_embedded_plans_in_stmts(
                                &body,
                                components_for_body,
                                ctx,
                            ),
                            instance_label,
                            instance_array_index.as_ref(),
                        ),
                        is_pub,
                        definition_path: component.source_path.clone(),
                        span,
                        instance_index: instance_array_index.clone(),
                        component_captures: component_captures.clone(),
                    },
                );
                None
            },
            Stmt::PublicProp {
                is_default,
                target,
                property,
                alias,
                owner,
                span,
            } if owner.is_empty() => validate_and_bind_public_prop(
                is_default,
                target,
                property,
                alias,
                span,
                instance_label,
                &known_labels,
                component,
                &mut exported_aliases,
                &mut has_default_export,
                ctx,
            ),
            other => Some(other),
        })
        .collect();

    let (expanded_stmts, mut registry) =
        expand_statements_inner(&filtered, components_for_body, ctx);
    specialize_nested_instance_methods(
        &mut registry,
        instance_label,
        instance_array_index.as_ref(),
    );
    let expanded_stmts = specialize_component_references(
        expanded_stmts,
        instance_label,
        instance_array_index.as_ref(),
    );
    if !instance_methods.is_empty() {
        registry.insert(instance_label.to_string(), instance_methods);
    }
    ctx.depth -= 1;
    ctx.active.pop();

    assemble_component_instance(
        expanded_stmts,
        instance_label,
        root_label.as_deref(),
        domain,
        forwarded,
        registry,
    )
}

fn assemble_component_instance(
    expanded_stmts: Vec<Stmt>,
    instance_label: &str,
    root_label: Option<&str>,
    domain: Domain,
    forwarded: Vec<Property>,
    registry: InstanceFnRegistry,
) -> (Vec<Stmt>, InstanceFnRegistry) {
    let mut children = Vec::new();
    let mut hoisted = Vec::new();
    let mut group_props = forwarded;
    let first_part = root_label.map(|name| format!("{instance_label}.{name}"));
    for mut stmt in expanded_stmts {
        if !is_inline_structure(&stmt) {
            if matches!(
                stmt,
                Stmt::LetDecl { .. }
                    | Stmt::Conditional { .. }
                    | Stmt::Match { .. }
                    | Stmt::ForLoop { .. }
                    | Stmt::Sequence { .. }
                    | Stmt::Stagger { .. }
                    | Stmt::Evolve { .. }
            ) {
                children.push(InlineItem::ComponentBody(vec![stmt]));
            } else {
                hoisted.push(stmt);
            }
            continue;
        }
        if domain != Domain::Model
            && let Stmt::ActorDecl {
                label, ty, props, ..
            } = &mut stmt
            && first_part.as_ref() == Some(label)
        {
            if let Some(size) = props.iter().find(|p| p.name == "size").cloned() {
                group_props.push(size);
                normalize_group_root_size(props);
            } else if animatix_core::caps::ShapeKind::from_type_name(ty)
                == Some(animatix_core::caps::ShapeKind::Ellipse)
                && let Some(radius) = props.iter().find(|p| p.name == "radius")
            {
                let diameter = Expr::Binary(
                    Box::new(Expr::Num(2.0)),
                    crate::ast::BinaryOp::Mul,
                    Box::new(radius.value.clone()),
                );
                group_props.push(Property {
                    name: "size".to_string(),
                    value: Expr::Tuple(vec![diameter.clone(), diameter]),
                    trailing_comment: None,
                    value_span: radius.value_span,
                });
            }
        }
        if let Some(inline) = stmt_to_inline_item(&stmt) {
            children.push(inline);
        } else {
            hoisted.push(stmt);
        }
    }
    let group = Stmt::ActorDecl {
        is_pub: false,
        is_anonymous: instance_label.starts_with("__anon_"),
        label: instance_label.to_string(),
        array_index: None,
        ty: "Group".to_string(),
        positional_args: Vec::new(),
        props: group_props,
        modifiers: vec![],
        children,
        span: None,
    };
    let mut out = vec![group];
    out.extend(hoisted);
    (out, registry)
}

/// Convert relative dimensions on a component's inner root to
/// `fill`; the wrapper Group owns the original authored dimensions.
fn normalize_group_root_size(props: &mut [Property]) {
    let Some(size) = props.iter_mut().find(|property| property.name == "size") else {
        return;
    };
    size.value = match crate::module::resource_markers::plain_argument(&size.value) {
        Expr::Tuple(axes) => Expr::Tuple(axes.iter().map(relative_axis_to_fill).collect()),
        Expr::Percent(_) => Expr::Ident("fill".to_string()),
        Expr::Str(value) if value == "fill" || is_percent_literal(value) => {
            Expr::Ident("fill".to_string())
        },
        _ => size.value.clone(),
    };
}

fn relative_axis_to_fill(axis: &Expr) -> Expr {
    match crate::module::resource_markers::plain_argument(axis) {
        Expr::Percent(_) => Expr::Ident("fill".to_string()),
        Expr::Str(value) if value == "fill" || is_percent_literal(value) => {
            Expr::Ident("fill".to_string())
        },
        Expr::Ident(value) if value == "fill" => Expr::Ident("fill".to_string()),
        _ => axis.clone(),
    }
}

fn is_percent_literal(value: &str) -> bool {
    value.strip_suffix('%').is_some_and(|number| number.parse::<f64>().is_ok())
}

/// Inherit the index in the first path segment of nested method targets
/// (e.g. `cards.badge`) unless the nested instance has its own index.
fn specialize_nested_instance_methods(
    registry: &mut InstanceFnRegistry,
    instance_label: &str,
    instance_index: Option<&Expr>,
) {
    let Some(index) = instance_index else {
        return;
    };
    for (label, methods) in registry {
        if !label.strip_prefix(instance_label).is_some_and(|rest| rest.starts_with('.')) {
            continue;
        }
        for template in methods.values_mut() {
            if template.instance_index.is_some() {
                continue;
            }
            template.body =
                specialize_component_references(template.body.clone(), instance_label, Some(index));
            template.instance_index = Some(index.clone());
        }
    }
}

pub(super) fn component_bindings(
    params: &[ParamDef],
    instance_props: &[Property],
) -> HashMap<String, Expr> {
    let mut bindings = HashMap::new();

    for param in params {
        if let Some(default) = &param.default {
            bindings.insert(param.name.clone(), default.clone());
        }
    }

    for prop in instance_props {
        bindings.insert(prop.name.clone(), prop.value.clone());
    }

    bindings
}

/// Collect the caller-scope names used to supply this component instance's
/// declared parameters. Component defaults are declared in the component's
/// own module, so they resolve through the method's definition context.
fn component_capture_names(params: &[ParamDef], instance_props: &[Property]) -> Vec<String> {
    let mut captures = std::collections::BTreeSet::new();
    for property in instance_props {
        if !params.iter().any(|param| param.name == property.name) {
            continue;
        }
        crate::walk::walk_expr(&property.value, &mut |expr| {
            if let Expr::Ident(name) = expr {
                captures.insert(name.clone());
            }
        });
    }
    captures.into_iter().collect()
}

pub(super) fn first_labeled_stmt(body: &[Stmt]) -> Option<String> {
    for stmt in body {
        if let Stmt::ActorDecl { label, .. } = stmt {
            return Some(label.clone());
        }
    }
    None
}

fn validate_and_bind_public_prop(
    is_default: bool,
    target: Vec<TargetSegment>,
    property: String,
    alias: Option<String>,
    span: Option<crate::ast::Span>,
    instance_label: &str,
    known_labels: &HashSet<String>,
    component: &ComponentEntry,
    exported_aliases: &mut HashSet<String>,
    has_default_export: &mut bool,
    ctx: &mut ExpansionCtx,
) -> Option<Stmt> {
    use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
    let export_name = alias.as_deref().unwrap_or(property.as_str());
    let prefix_len = instance_label.split('.').count();

    if let Some(part_seg) = target.get(prefix_len)
        && !known_labels.contains(part_seg.label_str())
    {
        ctx.diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::UnknownTargetPath,
                DiagnosticPhase::Build,
                format!(
                    "Component '{}' has no part '{}' for public property '{export_name}'",
                    component.definition.name,
                    part_seg.label_str(),
                ),
            )
            .with_subject(instance_label)
            .with_ast_span(span),
        );
        return None;
    }

    let conflict_reason = if is_default && *has_default_export {
        Some(format!(
            "Component '{}' can declare at most one `pub default` property",
            component.definition.name
        ))
    } else if !exported_aliases.insert(export_name.to_string()) {
        Some(format!(
            "Duplicate public property alias '{export_name}' on component '{}'",
            component.definition.name
        ))
    } else if animatix_core::builtins::caps_for_type("Group").is_some_and(|caps| {
        animatix_core::property::descriptor(export_name)
            .is_some_and(|desc| desc.applies_to(&caps, "Group"))
    }) {
        Some(format!(
            "Public property alias '{export_name}' conflicts with built-in Group property '{export_name}'; use `as` to choose another name"
        ))
    } else {
        None
    };

    if let Some(message) = conflict_reason {
        ctx.diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                message,
            )
            .with_subject(instance_label)
            .with_ast_span(span),
        );
        return None;
    }

    if is_default {
        *has_default_export = true;
    }

    let owner = instance_label
        .split('.')
        .map(|segment| TargetSegment::Static(segment.to_string()))
        .collect();
    Some(Stmt::PublicProp {
        is_default,
        target,
        property,
        alias,
        owner,
        span,
    })
}

#[cfg(test)]
#[path = "component_tests.rs"]
mod component_index_tests;

fn stringify_enum_variant_expr(expr: &Expr, variants: &[String]) -> Expr {
    match expr {
        Expr::Ident(name) if variants.iter().any(|v| v == name) => Expr::Str(name.clone()),
        Expr::Conditional(cond, then_e, else_e) => Expr::Conditional(
            cond.clone(),
            Box::new(stringify_enum_variant_expr(then_e, variants)),
            Box::new(stringify_enum_variant_expr(else_e, variants)),
        ),
        Expr::LetChain(lets, tail) => {
            Expr::LetChain(lets.clone(), Box::new(stringify_enum_variant_expr(tail, variants)))
        },
        Expr::Match(scrutinee, arms) => Expr::Match(
            scrutinee.clone(),
            arms.iter()
                .map(|(pat, arm)| {
                    (pat.clone(), Box::new(stringify_enum_variant_expr(arm, variants)))
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

struct EnumComparisonNormalizer<'a> {
    enum_params: &'a HashMap<String, &'a [String]>,
    bindings: &'a HashMap<String, Expr>,
    shadowed: HashSet<String>,
}

impl<'a> EnumComparisonNormalizer<'a> {
    fn param_variants(&self, expr: &Expr) -> Option<(String, &'a [String])> {
        let Expr::Ident(name) = expr else {
            return None;
        };
        if self.shadowed.contains(name) {
            return None;
        }
        self.enum_params.get(name.as_str()).map(|v| (name.clone(), *v))
    }

    fn stringify_bound(&self, param_name: &str, variants: &[String]) -> Expr {
        self.bindings
            .get(param_name)
            .map(|bound| stringify_enum_variant_expr(bound, variants))
            .unwrap_or_else(|| Expr::Ident(param_name.to_owned()))
    }
}

impl AstFolder for EnumComparisonNormalizer<'_> {
    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        match stmt {
            Stmt::Match {
                scrutinee,
                arms,
                span,
            } => {
                let scrutinee = if let Some((param, variants)) = self.param_variants(&scrutinee) {
                    self.stringify_bound(&param, variants)
                } else {
                    self.fold_expr(scrutinee)
                };
                let arms =
                    arms.into_iter().map(|(pat, body)| (pat, self.fold_stmts(body))).collect();
                Stmt::Match {
                    scrutinee,
                    arms,
                    span,
                }
            },
            other => walk_fold_stmt(self, other),
        }
    }

    fn fold_expr(&mut self, expr: Expr) -> Expr {
        match expr {
            Expr::Binary(lhs, op @ (crate::ast::BinaryOp::Eq | crate::ast::BinaryOp::Neq), rhs) => {
                if let Some((param, variants)) = self.param_variants(&lhs) {
                    let new_lhs = self.stringify_bound(&param, variants);
                    let new_rhs = if let Some((r_param, r_vars)) = self.param_variants(&rhs) {
                        self.stringify_bound(&r_param, r_vars)
                    } else {
                        let folded_rhs = self.fold_expr(*rhs);
                        stringify_enum_variant_expr(&folded_rhs, variants)
                    };
                    return Expr::Binary(Box::new(new_lhs), op, Box::new(new_rhs));
                }
                if let Some((param, variants)) = self.param_variants(&rhs) {
                    let folded_lhs = self.fold_expr(*lhs);
                    let new_lhs = stringify_enum_variant_expr(&folded_lhs, variants);
                    let new_rhs = self.stringify_bound(&param, variants);
                    return Expr::Binary(Box::new(new_lhs), op, Box::new(new_rhs));
                }
                Expr::Binary(Box::new(self.fold_expr(*lhs)), op, Box::new(self.fold_expr(*rhs)))
            },
            Expr::Match(scrutinee, arms) => {
                let scrutinee = if let Some((param, variants)) = self.param_variants(&scrutinee) {
                    Box::new(self.stringify_bound(&param, variants))
                } else {
                    Box::new(self.fold_expr(*scrutinee))
                };
                let arms = arms
                    .into_iter()
                    .map(|(pat, arm)| (pat, Box::new(self.fold_expr(*arm))))
                    .collect();
                Expr::Match(scrutinee, arms)
            },
            Expr::Closure(params, body) => {
                let prev = self.shadowed.clone();
                self.shadowed.extend(params.iter().cloned());
                let body = Box::new(self.fold_expr(*body));
                self.shadowed = prev;
                Expr::Closure(params, body)
            },
            Expr::LetChain(lets, tail) => {
                let prev = self.shadowed.clone();
                let mut folded = Vec::with_capacity(lets.len());
                for (name, val) in lets {
                    let v = self.fold_expr(val);
                    self.shadowed.insert(name.clone());
                    folded.push((name, v));
                }
                let tail = Box::new(self.fold_expr(*tail));
                self.shadowed = prev;
                Expr::LetChain(folded, tail)
            },
            other => crate::visit::walk_fold_expr(self, other),
        }
    }
}

fn resolve_enum_variants<'a>(
    mut ann: &'a crate::ast::TypeAnnotation,
    type_aliases: Option<&'a HashMap<String, crate::ast::TypeAnnotation>>,
) -> Option<&'a [String]> {
    let mut visited = HashSet::new();
    loop {
        match ann {
            crate::ast::TypeAnnotation::Enum(variants) => return Some(variants.as_slice()),
            crate::ast::TypeAnnotation::Alias(name) => {
                if !visited.insert(name.as_str()) {
                    return None;
                }
                ann = type_aliases?.get(name)?;
            },
            _ => return None,
        }
    }
}

fn normalize_component_enum_comparisons(
    stmts: &[Stmt],
    params: &[ParamDef],
    bindings: &HashMap<String, Expr>,
    type_aliases: Option<&HashMap<String, crate::ast::TypeAnnotation>>,
) -> Option<Vec<Stmt>> {
    let enum_params: HashMap<String, &[String]> = params
        .iter()
        .filter_map(|p| {
            let variants =
                p.param_type.as_ref().and_then(|ann| resolve_enum_variants(ann, type_aliases))?;
            Some((p.name.clone(), variants))
        })
        .collect();
    if enum_params.is_empty() {
        return None;
    }
    let mut folder = EnumComparisonNormalizer {
        enum_params: &enum_params,
        bindings,
        shadowed: HashSet::new(),
    };
    Some(folder.fold_stmts(stmts.to_vec()))
}
