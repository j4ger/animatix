use super::*;
use animatix_syntax::visit::{AstVisitor, walk_inline_item, walk_stmt};

pub(super) fn restore_plan_scope(timeline: &mut Timeline) {
    if let Some(locals) = timeline.block_scope.pop() {
        for (name, previous) in locals {
            if let Some(value) = previous {
                timeline.env.set(&name, value);
            } else {
                timeline.env.overrides.remove(&name);
                timeline.env.mark_mutated();
            }
        }
    }
}

pub(super) fn remap_capture_values(
    captures: &crate::timeline::env::CapturedEnv,
    plan_id: u64,
    mount_id: u64,
    labels: &HashMap<String, String>,
) -> HashMap<String, Value> {
    captures
        .0
        .iter()
        .map(|(name, value)| (name.clone(), remap_value(value, plan_id, mount_id, labels)))
        .collect()
}

pub(super) fn remap_value(
    value: &Value,
    plan_id: u64,
    mount_id: u64,
    labels: &HashMap<String, String>,
) -> Value {
    match value {
        Value::ActorRef(reference) if reference.local_plan_id() == Some(plan_id) => {
            let label = remap_local_label(reference.label(), labels);
            Value::ActorRef(ActorRef::mounted(mount_id, label))
        },
        Value::List(items) => Value::List(
            items
                .iter()
                .map(|item| remap_value(item, plan_id, mount_id, labels))
                .collect::<Vec<_>>()
                .into(),
        ),
        Value::Object(name, fields) => Value::Object(
            name.clone(),
            fields
                .iter()
                .map(|(name, value)| (name.clone(), remap_value(value, plan_id, mount_id, labels)))
                .collect::<HashMap<_, _>>()
                .into(),
        ),
        other => other.clone(),
    }
}

fn remap_local_label(label: &str, labels: &HashMap<String, String>) -> String {
    labels
        .iter()
        .find_map(|(source, target)| {
            if label == source {
                Some(target.clone())
            } else {
                label
                    .strip_prefix(source)
                    .filter(|suffix| suffix.starts_with('.'))
                    .map(|suffix| format!("{target}{suffix}"))
            }
        })
        .unwrap_or_else(|| label.to_string())
}

pub(super) fn remap_instance_methods(
    methods: &crate::module::InstanceFnRegistry,
    declaration_labels: &HashMap<String, String>,
    reference_labels: &HashMap<String, String>,
) -> crate::module::InstanceFnRegistry {
    let mut remapped = crate::module::InstanceFnRegistry::new();
    for (label, templates) in methods {
        let label = remap_local_label(label, reference_labels);
        let entries = remapped.entry(label).or_default();
        for (name, template) in templates {
            let mut template = template.clone();
            let mut body_references = reference_labels.clone();
            for param in &template.params {
                body_references.remove(&param.name);
            }
            template.body = remap_statements(&template.body, declaration_labels, &body_references);
            if let Some(index) = template.instance_index.take() {
                template.instance_index =
                    Some(remap_expression(index, declaration_labels, reference_labels));
            }
            entries.insert(name.clone(), template);
        }
    }
    remapped
}

fn remap_expression(
    expression: Expr,
    declaration_labels: &HashMap<String, String>,
    reference_labels: &HashMap<String, String>,
) -> Expr {
    let expression = crate::timeline::actor_aliases::resolve_actor_aliases_expr(
        expression,
        reference_labels.clone(),
    );
    ActorMountFolder { declaration_labels }.fold_expr(expression)
}

pub(super) fn remap_statements(
    body: &[Stmt],
    declaration_labels: &HashMap<String, String>,
    reference_labels: &HashMap<String, String>,
) -> Vec<Stmt> {
    let body = crate::timeline::actor_aliases::resolve_actor_aliases(
        body.to_vec(),
        reference_labels.clone(),
    );
    ActorMountFolder { declaration_labels }.fold_stmts(body)
}

fn collect_op_actor_roots(ops: &[PlanOp], plan_id: u64, output: &mut Vec<String>) {
    fn collect_value(value: &Value, plan_id: u64, output: &mut Vec<String>) {
        match value {
            Value::ActorRef(actor) if actor.local_plan_id() == Some(plan_id) => {
                let root = actor.label().split('.').next().unwrap_or(actor.label());
                output.push(root.to_string());
            },
            Value::List(items) => {
                for value in items.iter() {
                    collect_value(value, plan_id, output);
                }
            },
            Value::Object(_, fields) => {
                for value in fields.values() {
                    collect_value(value, plan_id, output);
                }
            },
            _ => {},
        }
    }
    for op in ops {
        match op {
            PlanOp::Builtin(call) => {
                for (_, value) in &call.args {
                    collect_value(value, plan_id, output);
                }
            },
            PlanOp::Property { actor, .. } if actor.local_plan_id() == Some(plan_id) => {
                output.push(actor.label().split('.').next().unwrap_or(actor.label()).to_string());
            },
            _ => {},
        }
    }
}

pub(super) fn remap_builtin_call(
    call: &BoundBuiltinCall,
    plan_id: u64,
    mount_id: u64,
    labels: &HashMap<String, String>,
) -> BoundBuiltinCall {
    BoundBuiltinCall {
        name: call.name.clone(),
        args: call
            .args
            .iter()
            .map(|(name, value)| (name.clone(), remap_value(value, plan_id, mount_id, labels)))
            .collect(),
        duration_authored: call.duration_authored,
        delay_authored: call.delay_authored,
        byte_span: call.byte_span,
    }
}

struct ActorMountFolder<'a> {
    declaration_labels: &'a HashMap<String, String>,
}

impl AstFolder for ActorMountFolder<'_> {
    fn fold_stmt(&mut self, statement: Stmt) -> Stmt {
        let mut statement = walk_fold_stmt(self, statement);
        if let Stmt::ActorDecl { label, .. } = &mut statement {
            *label = remap_local_label(label, self.declaration_labels);
        }
        statement
    }

    fn fold_inline_item(&mut self, item: InlineItem) -> InlineItem {
        let mut item = animatix_syntax::visit::walk_fold_inline_item(self, item);
        if let InlineItem::Labeled { label, .. } = &mut item {
            *label = remap_local_label(label, self.declaration_labels);
        }
        item
    }
}

pub(super) fn collect_plan_actor_roots(plan: &TimelinePlan) -> Vec<String> {
    let mut roots = plan.local_actor_roots().to_vec();
    collect_op_actor_roots(plan.ops(), plan.id(), &mut roots);
    roots.sort();
    roots.dedup();
    roots
}

/// Append every actor label in a `target`/`targets` list value, rejecting a
/// non-actor element so a malformed batch never silently drops a target.
fn extend_target_list(
    targets: &mut Vec<String>,
    name: &str,
    value: &Value,
    span: Option<Span>,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    let Value::List(items) = value else {
        diagnostics.push(plan_timing_error(
            &format!("'{name}' expects a list of actors, got {value:?}"),
            span,
        ));
        return false;
    };
    for item in items.iter() {
        if let Value::ActorRef(actor) = item {
            targets.push(actor.label().to_string());
        } else {
            diagnostics.push(plan_timing_error(
                &format!("'{name}' contains a non-actor value {item:?}"),
                span,
            ));
            return false;
        }
    }
    true
}

pub(super) fn builtin_invocation(
    call: &BoundBuiltinCall,
    rate: f64,
    diagnostics: &mut Vec<Diagnostic>,
    span: Option<Span>,
) -> Option<crate::timeline::actions::BuiltinInvocation> {
    let mut targets = Vec::new();
    let mut modifiers = Vec::new();
    for (name, value) in &call.args {
        match name.as_str() {
            "target" => match value {
                Value::ActorRef(actor) => targets.push(actor.label().to_string()),
                Value::List(_) => {
                    if !extend_target_list(&mut targets, name, value, span, diagnostics) {
                        return None;
                    }
                },
                Value::Null => {},
                other => {
                    diagnostics.push(plan_timing_error(
                        &format!(
                            "'target' expects an actor reference or a list of actor references, got {other:?}"
                        ),
                        span,
                    ));
                    return None;
                },
            },
            "a" | "b" => {
                if let Value::ActorRef(actor) = value {
                    targets.push(actor.label().to_string());
                } else if !matches!(value, Value::Null) {
                    diagnostics.push(plan_timing_error(
                        &format!("'{name}' expects an actor reference, got {value:?}"),
                        span,
                    ));
                    return None;
                }
            },
            "from" | "to" if call.name == "handoff" => {
                let Value::ActorRef(actor) = value else {
                    diagnostics.push(plan_timing_error(
                        &format!("handoff '{name}' expects an actor reference"),
                        span,
                    ));
                    return None;
                };
                targets.push(actor.label().to_owned());
            },
            "order" if call.name == "reorder" => {
                let Value::List(items) = value else {
                    diagnostics.push(plan_timing_error("'order' expects a list of actors", span));
                    return None;
                };
                let mut labels = Vec::with_capacity(items.len());
                for item in items.iter() {
                    let Value::ActorRef(actor) = item else {
                        diagnostics
                            .push(plan_timing_error("'order' contains a non-actor value", span));
                        return None;
                    };
                    labels.push(Expr::Str(actor.label().to_string()));
                }
                modifiers.push(Modifier {
                    name: Some(name.clone()),
                    value: Expr::List(labels),
                });
            },
            "targets" => match value {
                Value::List(_) => {
                    if !extend_target_list(&mut targets, name, value, span, diagnostics) {
                        return None;
                    }
                },
                Value::Null => {},
                other => {
                    diagnostics.push(plan_timing_error(
                        &format!("'targets' expects a list of actors, got {other:?}"),
                        span,
                    ));
                    return None;
                },
            },
            _ if matches!(value, Value::Null) => {},
            "duration" if !call.duration_authored => {},
            "delay" if !call.delay_authored => {},
            _ => {
                let pulse_time =
                    call.name == "emit_pulse" && matches!(name.as_str(), "period" | "jitter");
                let value = match value {
                    Value::Num(seconds) if pulse_time => Value::Num(seconds * rate),
                    Value::Duration(seconds)
                        if pulse_time
                            || matches!(
                                name.as_str(),
                                "duration" | "delay" | "anticipate" | "stagger"
                            ) =>
                    {
                        Value::Duration(seconds * rate)
                    },
                    other => other.clone(),
                };
                let value_expr = if call.name == "highlight" && name == "blend" {
                    match &value {
                        Value::Str(s) => Some(Expr::Ident(s.clone())),
                        _ => crate::timeline::value_parser::value_to_expr(&value),
                    }
                } else {
                    crate::timeline::value_parser::value_to_expr(&value)
                };
                let Some(value) = value_expr else {
                    diagnostics.push(plan_timing_error(
                        &format!("argument '{name}' cannot be represented by the action backend"),
                        span,
                    ));
                    return None;
                };
                modifiers.push(Modifier {
                    name: Some(name.clone()),
                    value,
                });
            },
        }
    }
    if targets.is_empty() {
        diagnostics.push(plan_timing_error(
            &format!("'{}' needs at least one actor target", call.name),
            span,
        ));
        return None;
    }
    Some(crate::timeline::actions::BuiltinInvocation {
        verb: call.name.clone(),
        target_index: vec![None; targets.len()],
        target_index_position: vec![None; targets.len()],
        targets,
        args: Vec::new(),
        modifiers,
        byte_span: call.byte_span,
    })
}

pub(super) fn contains_private_actor(value: &Value) -> bool {
    match value {
        Value::ActorRef(actor) => !actor.is_caller(),
        Value::List(items) => items.iter().any(contains_private_actor),
        Value::Object(_, fields) => fields.values().any(contains_private_actor),
        _ => false,
    }
}

pub(super) fn builtin_extent_ms(call: &BoundBuiltinCall) -> f64 {
    call.args
        .iter()
        .filter(|(name, _)| matches!(name.as_str(), "duration" | "delay"))
        .filter_map(|(_, value)| match value {
            Value::Duration(seconds) => Some(seconds * 1000.0),
            _ => None,
        })
        .sum::<f64>()
}

pub(super) fn localize_always_body(
    body: &[Stmt],
    global_start_ms: f64,
    global_end_ms: f64,
    origin_ms: f64,
    rate: f64,
    authored_t_capture: bool,
) -> Vec<Stmt> {
    let mut folder = LocalClockFolder {
        origin_seconds: origin_ms / 1000.0,
        rate,
        bound_t: authored_t_capture,
    };
    let body = folder.fold_stmts(body.to_vec());
    let t = Expr::Ident(crate::timeline::env::FRAME_TIME_IDENT.into());
    let condition = Expr::Binary(
        Box::new(Expr::Binary(
            Box::new(t.clone()),
            BinaryOp::Gte,
            Box::new(Expr::Num(global_start_ms / 1000.0)),
        )),
        BinaryOp::And,
        Box::new(Expr::Binary(
            Box::new(t),
            BinaryOp::Lt,
            Box::new(Expr::Num(global_end_ms / 1000.0)),
        )),
    );
    vec![Stmt::Conditional {
        condition,
        then_branch: body,
        else_branch: None,
        span: None,
    }]
}

struct LocalClockFolder {
    origin_seconds: f64,
    rate: f64,
    bound_t: bool,
}

impl AstFolder for LocalClockFolder {
    fn fold_stmts(&mut self, statements: Vec<Stmt>) -> Vec<Stmt> {
        let previous = self.bound_t;
        let mut folded = Vec::with_capacity(statements.len());
        for statement in statements {
            match statement {
                Stmt::LetDecl {
                    is_pub,
                    name,
                    value,
                    span,
                } => {
                    let value = self.fold_expr(value);
                    if name == "t" {
                        self.bound_t = true;
                    }
                    folded.push(Stmt::LetDecl {
                        is_pub,
                        name,
                        value,
                        span,
                    });
                },
                other => folded.push(self.fold_stmt(other)),
            }
        }
        self.bound_t = previous;
        folded
    }

    fn fold_stmt(&mut self, statement: Stmt) -> Stmt {
        match statement {
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                modifiers,
                span,
            } => {
                let iterable = self.fold_expr(iterable);
                let modifiers =
                    modifiers.into_iter().map(|item| self.fold_modifier(item)).collect();
                let previous = self.bound_t;
                self.bound_t |= loop_binds_t(&var, index_var.as_deref());
                let body = self.fold_stmts(body);
                self.bound_t = previous;
                Stmt::ForLoop {
                    var,
                    index_var,
                    iterable,
                    body,
                    modifiers,
                    span,
                }
            },
            Stmt::FnDecl {
                is_pub,
                name,
                params,
                return_type,
                body,
                span,
            } => {
                let previous = self.bound_t;
                self.bound_t |= params.iter().any(|param| param.name == "t");
                let body = self.fold_stmts(body);
                self.bound_t = previous;
                Stmt::FnDecl {
                    is_pub,
                    name,
                    params,
                    return_type,
                    body,
                    span,
                }
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                value_span,
                span,
            } => Stmt::Assignment {
                target: target
                    .into_iter()
                    .map(|segment| self.fold_target_segment(segment))
                    .collect(),
                property,
                op: crate::ast::AssignOp::Set,
                value: self.fold_expr(value),
                modifiers: Vec::new(),
                easing: None,
                value_span,
                span,
            },
            other => walk_fold_stmt(self, other),
        }
    }

    fn fold_expr(&mut self, expression: Expr) -> Expr {
        match expression {
            Expr::Ident(name) if name == "t" && !self.bound_t => Expr::Binary(
                Box::new(Expr::Binary(
                    Box::new(Expr::Ident("t".into())),
                    BinaryOp::Sub,
                    Box::new(Expr::Num(self.origin_seconds)),
                )),
                BinaryOp::Div,
                Box::new(Expr::Num(self.rate)),
            ),
            Expr::Closure(params, body) => {
                let previous = self.bound_t;
                self.bound_t |= params.iter().any(|param| param == "t");
                let body = self.fold_expr(*body);
                self.bound_t = previous;
                Expr::Closure(params, Box::new(body))
            },
            Expr::LetChain(bindings, tail) => {
                let previous = self.bound_t;
                let mut folded = Vec::with_capacity(bindings.len());
                for (name, value) in bindings {
                    let value = self.fold_expr(value);
                    if name == "t" {
                        self.bound_t = true;
                    }
                    folded.push((name, value));
                }
                let tail = self.fold_expr(*tail);
                self.bound_t = previous;
                Expr::LetChain(folded, Box::new(tail))
            },
            other => walk_fold_expr(self, other),
        }
    }

    fn fold_inline_item(&mut self, item: InlineItem) -> InlineItem {
        match item {
            InlineItem::ForLoop {
                var,
                index_var,
                iterable,
                body,
                span,
            } => {
                let iterable = self.fold_expr(iterable);
                let previous = self.bound_t;
                self.bound_t |= loop_binds_t(&var, index_var.as_deref());
                let body = body.into_iter().map(|item| self.fold_inline_item(item)).collect();
                self.bound_t = previous;
                InlineItem::ForLoop {
                    var,
                    index_var,
                    iterable,
                    body,
                    span,
                }
            },
            other => animatix_syntax::visit::walk_fold_inline_item(self, other),
        }
    }
}

fn loop_binds_t(pattern: &crate::ast::LoopPattern, index_var: Option<&str>) -> bool {
    index_var == Some("t")
        || match pattern {
            crate::ast::LoopPattern::Single(name) => name == "t",
            crate::ast::LoopPattern::Tuple(names) => names.iter().any(|name| name == "t"),
        }
}

pub(super) fn plan_timing_error(message: &str, span: Option<Span>) -> Diagnostic {
    Diagnostic::error(DiagnosticCode::InvalidModifierValue, DiagnosticPhase::Build, message)
        .with_ast_span(span)
}

pub(super) fn plan_contains_audio(plan: &TimelinePlan) -> bool {
    fn statements_contain_audio(body: &[Stmt]) -> bool {
        struct Finder(bool);
        impl AstVisitor<'_> for Finder {
            fn visit_stmt(&mut self, statement: &Stmt) {
                if matches!(
                    statement,
                    Stmt::ActorDecl { ty, .. }
                        if animatix_core::builtins::caps_for_type(ty).is_some_and(|c| c.is_audio())
                ) {
                    self.0 = true;
                }
                walk_stmt(self, statement);
            }

            fn visit_inline_item(&mut self, item: &InlineItem) {
                if matches!(
                    item,
                    InlineItem::Anonymous { ty, .. } | InlineItem::Labeled { ty, .. }
                        if animatix_core::builtins::caps_for_type(ty).is_some_and(|c| c.is_audio())
                )
                {
                    self.0 = true;
                }
                walk_inline_item(self, item);
            }
        }
        let mut finder = Finder(false);
        for statement in body {
            finder.visit_stmt(statement);
            if finder.0 {
                return true;
            }
        }
        false
    }

    plan.ops().iter().any(|op| match op {
        PlanOp::Statements(body) => statements_contain_audio(body),
        PlanOp::Sequence(children) | PlanOp::Stagger { children, .. } => {
            children.iter().any(|child| plan_contains_audio(child))
        },
        PlanOp::Retimed { plan, .. } => plan_contains_audio(plan),
        PlanOp::Builtin(_) | PlanOp::Property { .. } => false,
    })
}
