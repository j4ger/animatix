use crate::ast::*;

/// Trait for read-only traversal over the Animatix AST.
///
/// Implementors can override specific `visit_*` hooks. Default implementations
/// recurse through all children automatically.
pub trait AstVisitor<'ast> {
    /// Visit a statement node.
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        walk_stmt(self, stmt);
    }

    /// Visit an expression node.
    fn visit_expr(&mut self, expr: &'ast Expr) {
        walk_expr(self, expr);
    }

    /// Visit an inline item node inside a container.
    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        walk_inline_item(self, item);
    }

    /// Visit a property node.
    fn visit_property(&mut self, prop: &'ast Property) {
        self.visit_expr(&prop.value);
    }

    /// Visit a modifier node.
    fn visit_modifier(&mut self, modifier: &'ast Modifier) {
        self.visit_expr(&modifier.value);
    }

    /// Visit a target path segment (`a`, `a[i]`, `a[*]`, `a[s..e]`).
    fn visit_target_segment(&mut self, segment: &'ast TargetSegment) {
        walk_target_segment(self, segment);
    }
}

/// Sized view over a possibly-unsized visitor so the public generic entry
/// points keep their `?Sized` bounds while every traversal shares one `dyn`
/// implementation.
struct DynVisitor<'a, V: ?Sized>(&'a mut V);

impl<'ast, V: AstVisitor<'ast> + ?Sized> AstVisitor<'ast> for DynVisitor<'_, V> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        self.0.visit_stmt(stmt);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        self.0.visit_expr(expr);
    }

    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        self.0.visit_inline_item(item);
    }

    fn visit_property(&mut self, prop: &'ast Property) {
        self.0.visit_property(prop);
    }

    fn visit_modifier(&mut self, modifier: &'ast Modifier) {
        self.0.visit_modifier(modifier);
    }

    fn visit_target_segment(&mut self, segment: &'ast TargetSegment) {
        self.0.visit_target_segment(segment);
    }
}

/// Recursively walk the expression children of a [`TargetSegment`].
pub fn walk_target_segment<'ast, V: AstVisitor<'ast> + ?Sized>(
    visitor: &mut V,
    segment: &'ast TargetSegment,
) {
    walk_target_segment_dyn(&mut DynVisitor(visitor), segment);
}

fn walk_target_segment_dyn<'ast>(visitor: &mut dyn AstVisitor<'ast>, segment: &'ast TargetSegment) {
    match segment {
        TargetSegment::Static(_) | TargetSegment::Wildcard { .. } => {},
        TargetSegment::Indexed { index, .. } => visitor.visit_expr(index),
        TargetSegment::Slice { start, end, .. } => {
            visitor.visit_expr(start);
            visitor.visit_expr(end);
        },
    }
}

/// Recursively walk child nodes of a [`Stmt`].
pub fn walk_stmt<'ast, V: AstVisitor<'ast> + ?Sized>(visitor: &mut V, stmt: &'ast Stmt) {
    walk_stmt_dyn(&mut DynVisitor(visitor), stmt);
}

fn walk_stmt_dyn<'ast>(visitor: &mut dyn AstVisitor<'ast>, stmt: &'ast Stmt) {
    match stmt {
        Stmt::LetDecl { value, .. } | Stmt::StateDecl { value, .. } => {
            visitor.visit_expr(value);
        },
        Stmt::ActorDecl {
            positional_args,
            props,
            modifiers,
            children,
            array_index,
            ..
        } => {
            if let Some(idx) = array_index {
                visitor.visit_expr(idx);
            }
            for arg in positional_args {
                visitor.visit_expr(&arg.value);
            }
            for prop in props {
                visitor.visit_property(prop);
            }
            for modifier in modifiers {
                visitor.visit_modifier(modifier);
            }
            for child in children {
                visitor.visit_inline_item(child);
            }
        },
        Stmt::TypeAlias { .. } | Stmt::Import { .. } => {},
        Stmt::Keyframe {
            time,
            modifiers,
            cue_group,
            body,
            ..
        } => walk_keyframe_dyn(visitor, Some(time), modifiers, cue_group.as_deref(), body),
        Stmt::RelativeKeyframe {
            offset,
            modifiers,
            cue_group,
            body,
            ..
        } => walk_keyframe_dyn(visitor, Some(offset), modifiers, cue_group.as_deref(), body),
        Stmt::RelativeEndKeyframe {
            offset,
            modifiers,
            cue_group,
            body,
            ..
        } => walk_keyframe_dyn(visitor, offset.as_ref(), modifiers, cue_group.as_deref(), body),
        Stmt::Assignment {
            target,
            value,
            modifiers,
            ..
        } => {
            for seg in target {
                visitor.visit_target_segment(seg);
            }
            visitor.visit_expr(value);
            for modifier in modifiers {
                visitor.visit_modifier(modifier);
            }
        },
        Stmt::Block {
            body,
            instance_scope,
            ..
        } => {
            if let Some(scope) = instance_scope {
                visitor.visit_expr(&scope.index);
            }
            for stmt in body {
                visitor.visit_stmt(stmt);
            }
        },
        Stmt::Sequence { body, .. } | Stmt::Always { body, .. } => {
            for s in body {
                visitor.visit_stmt(s);
            }
        },
        Stmt::Stagger {
            modifiers, body, ..
        }
        | Stmt::Evolve {
            modifiers, body, ..
        } => {
            for modifier in modifiers {
                visitor.visit_modifier(modifier);
            }
            for s in body {
                visitor.visit_stmt(s);
            }
        },
        Stmt::Integrate { body, .. } => {
            walk_integrate_stmts(visitor, body);
        },
        Stmt::PoseDecl { variants, .. } => {
            for variant in variants {
                for s in &variant.body {
                    visitor.visit_stmt(s);
                }
            }
        },
        Stmt::OnEvent { target, body, .. } => {
            for seg in target {
                visitor.visit_target_segment(seg);
            }
            for s in body {
                visitor.visit_stmt(s);
            }
        },
        Stmt::ReactiveBinding { target, value, .. } => {
            for seg in target {
                visitor.visit_target_segment(seg);
            }
            visitor.visit_expr(value);
        },
        Stmt::PublicProp { target, owner, .. } => {
            for seg in target.iter().chain(owner.iter()) {
                visitor.visit_target_segment(seg);
            }
        },
        Stmt::Conditional { .. }
        | Stmt::Match { .. }
        | Stmt::ForLoop { .. }
        | Stmt::ComponentDef(..)
        | Stmt::FnDecl { .. }
        | Stmt::Return { .. }
        | Stmt::Expr { .. }
        | Stmt::Config { .. }
        | Stmt::Scene { .. } => walk_stmt_compound_dyn(visitor, stmt),
        Stmt::Play { .. } | Stmt::Step { .. } | Stmt::Comment(..) => {},
    }
}

fn walk_stmt_compound_dyn<'ast>(visitor: &mut dyn AstVisitor<'ast>, stmt: &'ast Stmt) {
    match stmt {
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            visitor.visit_expr(condition);
            for s in then_branch {
                visitor.visit_stmt(s);
            }
            if let Some(else_branch) = else_branch {
                for s in else_branch {
                    visitor.visit_stmt(s);
                }
            }
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            visitor.visit_expr(scrutinee);
            for (_, arm_body) in arms {
                for s in arm_body {
                    visitor.visit_stmt(s);
                }
            }
        },
        Stmt::ForLoop {
            iterable,
            body,
            modifiers,
            ..
        } => {
            visitor.visit_expr(iterable);
            for modifier in modifiers {
                visitor.visit_modifier(modifier);
            }
            for s in body {
                visitor.visit_stmt(s);
            }
        },
        Stmt::ComponentDef(comp, _) => {
            for param in &comp.params {
                if let Some(ref def) = param.default {
                    visitor.visit_expr(def);
                }
            }
            for s in &comp.body {
                visitor.visit_stmt(s);
            }
        },
        Stmt::FnDecl { body, .. } => {
            for s in body {
                visitor.visit_stmt(s);
            }
        },
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                visitor.visit_expr(v);
            }
        },
        Stmt::Expr {
            expr, modifiers, ..
        } => {
            visitor.visit_expr(expr);
            for modifier in modifiers {
                visitor.visit_modifier(modifier);
            }
        },
        Stmt::Config { settings, .. } => {
            for prop in settings {
                visitor.visit_property(prop);
            }
        },
        Stmt::Scene { config, body, .. } => {
            for prop in config {
                visitor.visit_property(prop);
            }
            for s in body {
                visitor.visit_stmt(s);
            }
        },
        _ => unreachable!("non-compound statement routed to walk_stmt_compound_dyn"),
    }
}

fn walk_keyframe_dyn<'ast>(
    visitor: &mut dyn AstVisitor<'ast>,
    time: Option<&'ast Time>,
    modifiers: &'ast [Modifier],
    cue_group: Option<&'ast CueGroup>,
    body: &'ast [Stmt],
) {
    if let Some(Time::Expression(expr)) = time {
        visitor.visit_expr(expr);
    }
    for modifier in modifiers {
        visitor.visit_modifier(modifier);
    }
    if let Some(group) = cue_group {
        for header in &group.preceding {
            let (header_time, header_mods) = match header {
                CueHeader::Absolute { time, modifiers } => (Some(time), modifiers.as_slice()),
                CueHeader::Relative { offset, modifiers } => (Some(offset), modifiers.as_slice()),
                CueHeader::RelativeEnd {
                    offset, modifiers, ..
                } => (offset.as_ref(), modifiers.as_slice()),
            };
            if let Some(Time::Expression(expr)) = header_time {
                visitor.visit_expr(expr);
            }
            for modifier in header_mods {
                visitor.visit_modifier(modifier);
            }
        }
    }
    for s in body {
        visitor.visit_stmt(s);
    }
}

/// Recursively walk child nodes of an [`Expr`].
pub fn walk_expr<'ast, V: AstVisitor<'ast> + ?Sized>(visitor: &mut V, expr: &'ast Expr) {
    walk_expr_dyn(&mut DynVisitor(visitor), expr);
}

fn walk_expr_dyn<'ast>(visitor: &mut dyn AstVisitor<'ast>, expr: &'ast Expr) {
    match expr {
        Expr::Num(_)
        | Expr::Percent(_)
        | Expr::Angle(_)
        | Expr::Str(_)
        | Expr::Color(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Duration(_)
        | Expr::Unit => {},
        Expr::Ident(_) => {},
        Expr::Path(_) | Expr::QualifiedPath(_) => {},
        Expr::Field(receiver, _) => visitor.visit_expr(receiver),
        Expr::Index(target, index) => {
            visitor.visit_expr(target);
            visitor.visit_expr(index);
        },
        Expr::Tuple(items) | Expr::List(items) => {
            for item in items {
                visitor.visit_expr(item);
            }
        },
        Expr::Binary(left, _, right) => {
            visitor.visit_expr(left);
            visitor.visit_expr(right);
        },
        Expr::Unary(_, inner) => {
            visitor.visit_expr(inner);
        },
        Expr::Call(callee, args) => {
            visitor.visit_expr(callee);
            for arg in args {
                visitor.visit_expr(&arg.value);
            }
        },
        Expr::Closure(_, body) => {
            visitor.visit_expr(body);
        },
        Expr::LetChain(bindings, tail) => {
            for (_, expr) in bindings {
                visitor.visit_expr(expr);
            }
            visitor.visit_expr(tail);
        },
        Expr::Conditional(cond, then_branch, else_branch) => {
            visitor.visit_expr(cond);
            visitor.visit_expr(then_branch);
            visitor.visit_expr(else_branch);
        },
        Expr::Match(scrutinee, arms) => {
            visitor.visit_expr(scrutinee);
            for (_, arm_expr) in arms {
                visitor.visit_expr(arm_expr);
            }
        },
        Expr::Construct(_, props) => {
            for prop in props {
                visitor.visit_property(prop);
            }
        },
        Expr::Timeline(plan) | Expr::Sequence(plan) => {
            for stmt in &plan.statements {
                visitor.visit_stmt(stmt);
            }
            visit_plan_methods_dyn(visitor, &plan.instance_methods);
        },
        Expr::Stagger { modifiers, plan } => {
            for modifier in modifiers {
                visitor.visit_modifier(modifier);
            }
            for stmt in &plan.statements {
                visitor.visit_stmt(stmt);
            }
            visit_plan_methods_dyn(visitor, &plan.instance_methods);
        },
    }
}

fn visit_plan_methods_dyn<'ast>(
    visitor: &mut dyn AstVisitor<'ast>,
    methods: &'ast crate::module::InstanceFnRegistry,
) {
    for per_instance in methods.values() {
        for template in per_instance.values() {
            for param in &template.params {
                if let Some(default) = &param.default {
                    visitor.visit_expr(default);
                }
            }
            for statement in &template.body {
                visitor.visit_stmt(statement);
            }
        }
    }
}

/// Recursively walk child nodes of an [`InlineItem`].
pub fn walk_inline_item<'ast, V: AstVisitor<'ast> + ?Sized>(
    visitor: &mut V,
    item: &'ast InlineItem,
) {
    walk_inline_item_dyn(&mut DynVisitor(visitor), item);
}

fn walk_inline_item_dyn<'ast>(visitor: &mut dyn AstVisitor<'ast>, item: &'ast InlineItem) {
    match item {
        InlineItem::Anonymous {
            positional_args,
            props,
            modifiers,
            children,
            ..
        } => {
            for arg in positional_args {
                visitor.visit_expr(&arg.value);
            }
            for prop in props {
                visitor.visit_property(prop);
            }
            for modifier in modifiers {
                visitor.visit_modifier(modifier);
            }
            for child in children {
                visitor.visit_inline_item(child);
            }
        },
        InlineItem::Labeled {
            array_index,
            positional_args,
            props,
            modifiers,
            children,
            ..
        } => {
            if let Some(idx) = array_index {
                visitor.visit_expr(idx);
            }
            for arg in positional_args {
                visitor.visit_expr(&arg.value);
            }
            for prop in props {
                visitor.visit_property(prop);
            }
            for modifier in modifiers {
                visitor.visit_modifier(modifier);
            }
            for child in children {
                visitor.visit_inline_item(child);
            }
        },
        InlineItem::ForLoop { iterable, body, .. } => {
            visitor.visit_expr(iterable);
            for child in body {
                visitor.visit_inline_item(child);
            }
        },
        InlineItem::Expr(expr, _) => visitor.visit_expr(expr),
        InlineItem::LetDecl { value, .. } => visitor.visit_expr(value),
        InlineItem::SlotFill { items, .. } => {
            for child in items {
                visitor.visit_inline_item(child);
            }
        },
        InlineItem::ComponentBody(body) => body.iter().for_each(|stmt| visitor.visit_stmt(stmt)),
        InlineItem::SlotMarker { modifiers } => {
            for m in modifiers {
                visitor.visit_modifier(m);
            }
        },
    }
}

fn walk_integrate_stmts<'a, V: AstVisitor<'a> + ?Sized>(
    visitor: &mut V,
    stmts: &'a [IntegrateStmt],
) {
    for stmt in stmts {
        match stmt {
            IntegrateStmt::LetDecl { value, .. } | IntegrateStmt::DerivAssign { value, .. } => {
                visitor.visit_expr(value);
            },
            IntegrateStmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                visitor.visit_expr(condition);
                walk_integrate_stmts(visitor, then_branch);
                if let Some(eb) = else_branch {
                    walk_integrate_stmts(visitor, eb);
                }
            },
        }
    }
}
