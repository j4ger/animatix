use crate::ast::*;

/// Trait for in-place or owned rewriting of the Animatix AST.
///
/// Override methods for node types you want to transform; other nodes recurse
/// into children using the default fold implementations.
pub trait AstFolder {
    /// Transform a statement list. The default folds each statement; override
    /// to drop or reorder statements in a body.
    fn fold_stmts(&mut self, stmts: Vec<Stmt>) -> Vec<Stmt> {
        stmts.into_iter().map(|stmt| self.fold_stmt(stmt)).collect()
    }

    /// Transform a statement node.
    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        walk_fold_stmt(self, stmt)
    }

    /// Transform an expression node.
    fn fold_expr(&mut self, expr: Expr) -> Expr {
        walk_fold_expr(self, expr)
    }

    /// Transform an inline item node.
    fn fold_inline_item(&mut self, item: InlineItem) -> InlineItem {
        walk_fold_inline_item(self, item)
    }

    /// Transform a positional argument node.
    fn fold_positional_arg(&mut self, arg: PositionalArg) -> PositionalArg {
        PositionalArg {
            value: self.fold_expr(arg.value),
            span: arg.span,
        }
    }

    /// Transform a property node.
    fn fold_property(&mut self, prop: Property) -> Property {
        Property {
            name: prop.name,
            value: self.fold_expr(prop.value),
            trailing_comment: prop.trailing_comment,
            value_span: prop.value_span,
        }
    }

    /// Transform a modifier node.
    fn fold_modifier(&mut self, modifier: Modifier) -> Modifier {
        Modifier {
            name: modifier.name,
            value: self.fold_expr(modifier.value),
        }
    }

    /// Transform a target segment.
    fn fold_target_segment(&mut self, segment: TargetSegment) -> TargetSegment {
        match segment {
            TargetSegment::Static(s) => TargetSegment::Static(s),
            TargetSegment::Indexed { base, index } => TargetSegment::Indexed {
                base,
                index: Box::new(self.fold_expr(*index)),
            },
            TargetSegment::Wildcard { base } => TargetSegment::Wildcard { base },
            TargetSegment::Slice { base, start, end } => TargetSegment::Slice {
                base,
                start: Box::new(self.fold_expr(*start)),
                end: Box::new(self.fold_expr(*end)),
            },
        }
    }
}

/// Sized view over a possibly-unsized folder so the public generic entry
/// points keep their `?Sized` bounds while every traversal shares one `dyn`
/// implementation.
struct DynFolder<'a, F: ?Sized>(&'a mut F);

impl<V: AstFolder + ?Sized> AstFolder for DynFolder<'_, V> {
    fn fold_stmts(&mut self, stmts: Vec<Stmt>) -> Vec<Stmt> {
        self.0.fold_stmts(stmts)
    }

    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        self.0.fold_stmt(stmt)
    }

    fn fold_expr(&mut self, expr: Expr) -> Expr {
        self.0.fold_expr(expr)
    }

    fn fold_inline_item(&mut self, item: InlineItem) -> InlineItem {
        self.0.fold_inline_item(item)
    }

    fn fold_positional_arg(&mut self, arg: PositionalArg) -> PositionalArg {
        self.0.fold_positional_arg(arg)
    }

    fn fold_property(&mut self, prop: Property) -> Property {
        self.0.fold_property(prop)
    }

    fn fold_modifier(&mut self, modifier: Modifier) -> Modifier {
        self.0.fold_modifier(modifier)
    }

    fn fold_target_segment(&mut self, segment: TargetSegment) -> TargetSegment {
        self.0.fold_target_segment(segment)
    }
}

/// Fold child nodes of a [`Stmt`].
pub fn walk_fold_stmt<F: AstFolder + ?Sized>(folder: &mut F, stmt: Stmt) -> Stmt {
    walk_fold_stmt_dyn(&mut DynFolder(folder), stmt)
}

fn walk_fold_stmt_dyn(folder: &mut dyn AstFolder, stmt: Stmt) -> Stmt {
    match stmt {
        Stmt::LetDecl {
            is_pub,
            name,
            value,
            span,
        } => Stmt::LetDecl {
            is_pub,
            name,
            value: folder.fold_expr(value),
            span,
        },
        Stmt::StateDecl {
            is_pub,
            name,
            value,
            span,
        } => Stmt::StateDecl {
            is_pub,
            name,
            value: folder.fold_expr(value),
            span,
        },
        Stmt::ActorDecl {
            is_pub,
            is_anonymous,
            label,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
            span,
        } => Stmt::ActorDecl {
            is_pub,
            is_anonymous,
            label,
            array_index: array_index.map(|idx| folder.fold_expr(idx)),
            ty,
            positional_args: positional_args
                .into_iter()
                .map(|a| folder.fold_positional_arg(a))
                .collect(),
            props: props.into_iter().map(|p| folder.fold_property(p)).collect(),
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            children: children.into_iter().map(|c| folder.fold_inline_item(c)).collect(),
            span,
        },
        Stmt::TypeAlias { .. } | Stmt::Import { .. } => stmt,
        Stmt::Keyframe { .. }
        | Stmt::RelativeKeyframe { .. }
        | Stmt::RelativeEndKeyframe { .. } => fold_keyframe_dyn(folder, stmt),
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            modifiers,
            easing,
            value_span,
            span,
        } => Stmt::Assignment {
            target: target.into_iter().map(|seg| folder.fold_target_segment(seg)).collect(),
            property,
            op,
            value: folder.fold_expr(value),
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            easing,
            value_span,
            span,
        },
        Stmt::Sequence { body, span } => Stmt::Sequence {
            body: folder.fold_stmts(body),
            span,
        },
        Stmt::Stagger {
            modifiers,
            body,
            span,
        } => Stmt::Stagger {
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            body: folder.fold_stmts(body),
            span,
        },
        Stmt::Always { body, span } => Stmt::Always {
            body: folder.fold_stmts(body),
            span,
        },
        Stmt::Evolve {
            modifiers,
            body,
            span,
        } => Stmt::Evolve {
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            body: folder.fold_stmts(body),
            span,
        },
        Stmt::Integrate {
            kind,
            pairs,
            body,
            span,
        } => Stmt::Integrate {
            kind,
            pairs,
            body: fold_integrate_stmts(folder, body),
            span,
        },
        Stmt::PoseDecl {
            name,
            initial,
            variants,
            span,
        } => Stmt::PoseDecl {
            name,
            initial,
            variants: variants
                .into_iter()
                .map(|mut v| {
                    v.body = folder.fold_stmts(v.body);
                    v
                })
                .collect(),
            span,
        },
        Stmt::OnEvent {
            event,
            target,
            body,
            span,
        } => Stmt::OnEvent {
            event,
            target: target.into_iter().map(|seg| folder.fold_target_segment(seg)).collect(),
            body: folder.fold_stmts(body),
            span,
        },
        Stmt::ReactiveBinding {
            target,
            property,
            value,
            value_span,
            span,
        } => Stmt::ReactiveBinding {
            target: target.into_iter().map(|seg| folder.fold_target_segment(seg)).collect(),
            property,
            value: folder.fold_expr(value),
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
            target: target.into_iter().map(|seg| folder.fold_target_segment(seg)).collect(),
            property,
            alias,
            owner: owner.into_iter().map(|seg| folder.fold_target_segment(seg)).collect(),
            span,
        },
        Stmt::Conditional { .. }
        | Stmt::Match { .. }
        | Stmt::ForLoop { .. }
        | Stmt::ComponentDef(..)
        | Stmt::FnDecl { .. }
        | Stmt::Config { .. }
        | Stmt::Scene { .. } => fold_stmt_compound_dyn(folder, stmt),
        Stmt::Block {
            body,
            instance_scope,
            span,
        } => Stmt::Block {
            body: folder.fold_stmts(body),
            instance_scope: instance_scope.map(|mut scope| {
                scope.index = folder.fold_expr(scope.index);
                scope
            }),
            span,
        },
        Stmt::Return { value, span } => Stmt::Return {
            value: value.map(|v| folder.fold_expr(v)),
            span,
        },
        Stmt::Expr {
            expr,
            modifiers,
            span,
        } => Stmt::Expr {
            expr: folder.fold_expr(expr),
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            span,
        },
        Stmt::Play { .. } | Stmt::Step { .. } | Stmt::Comment(..) => stmt,
    }
}

fn fold_stmt_compound_dyn(folder: &mut dyn AstFolder, stmt: Stmt) -> Stmt {
    match stmt {
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            span,
        } => Stmt::Conditional {
            condition: folder.fold_expr(condition),
            then_branch: folder.fold_stmts(then_branch),
            else_branch: else_branch.map(|b| folder.fold_stmts(b)),
            span,
        },
        Stmt::Match {
            scrutinee,
            arms,
            span,
        } => Stmt::Match {
            scrutinee: folder.fold_expr(scrutinee),
            arms: arms.into_iter().map(|(pat, body)| (pat, folder.fold_stmts(body))).collect(),
            span,
        },
        Stmt::ForLoop {
            var,
            index_var,
            iterable,
            body,
            modifiers,
            span,
        } => Stmt::ForLoop {
            var,
            index_var,
            iterable: folder.fold_expr(iterable),
            body: folder.fold_stmts(body),
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            span,
        },
        Stmt::ComponentDef(comp, span) => Stmt::ComponentDef(
            ComponentDef {
                is_pub: comp.is_pub,
                name: comp.name,
                params: comp
                    .params
                    .into_iter()
                    .map(|p| ParamDef {
                        name: p.name,
                        param_type: p.param_type,
                        default: p.default.map(|expr| folder.fold_expr(expr)),
                    })
                    .collect(),
                body: folder.fold_stmts(comp.body),
            },
            span,
        ),
        Stmt::FnDecl {
            is_pub,
            name,
            params,
            return_type,
            body,
            span,
        } => Stmt::FnDecl {
            is_pub,
            name,
            params,
            return_type,
            body: folder.fold_stmts(body),
            span,
        },
        Stmt::Config { settings, span } => Stmt::Config {
            settings: settings.into_iter().map(|p| folder.fold_property(p)).collect(),
            span,
        },
        Stmt::Scene {
            name,
            config,
            body,
            span,
        } => Stmt::Scene {
            name,
            config: config.into_iter().map(|p| folder.fold_property(p)).collect(),
            body: folder.fold_stmts(body),
            span,
        },
        other => other,
    }
}

/// Fold child nodes of an [`Expr`].
pub fn walk_fold_expr<F: AstFolder + ?Sized>(folder: &mut F, expr: Expr) -> Expr {
    walk_fold_expr_dyn(&mut DynFolder(folder), expr)
}

fn walk_fold_expr_dyn(folder: &mut dyn AstFolder, expr: Expr) -> Expr {
    match expr {
        Expr::Num(_)
        | Expr::Percent(_)
        | Expr::Angle(_)
        | Expr::Str(_)
        | Expr::Color(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Duration(_)
        | Expr::Unit => expr,
        Expr::Ident(_) | Expr::Path(_) | Expr::QualifiedPath(_) => expr,
        Expr::Field(receiver, field) => Expr::Field(Box::new(folder.fold_expr(*receiver)), field),
        Expr::Index(target, index) => {
            Expr::Index(Box::new(folder.fold_expr(*target)), Box::new(folder.fold_expr(*index)))
        },
        Expr::Tuple(items) => Expr::Tuple(items.into_iter().map(|i| folder.fold_expr(i)).collect()),
        Expr::List(items) => Expr::List(items.into_iter().map(|i| folder.fold_expr(i)).collect()),
        Expr::Binary(left, op, right) => {
            Expr::Binary(Box::new(folder.fold_expr(*left)), op, Box::new(folder.fold_expr(*right)))
        },
        Expr::Unary(op, inner) => Expr::Unary(op, Box::new(folder.fold_expr(*inner))),
        Expr::Call(callee, args) => Expr::Call(
            Box::new(folder.fold_expr(*callee)),
            args.into_iter()
                .map(|mut arg| {
                    arg.value = folder.fold_expr(arg.value);
                    arg
                })
                .collect(),
        ),
        Expr::Closure(params, body) => Expr::Closure(params, Box::new(folder.fold_expr(*body))),
        Expr::LetChain(bindings, tail) => Expr::LetChain(
            bindings.into_iter().map(|(k, v)| (k, folder.fold_expr(v))).collect(),
            Box::new(folder.fold_expr(*tail)),
        ),
        Expr::Conditional(cond, then_branch, else_branch) => Expr::Conditional(
            Box::new(folder.fold_expr(*cond)),
            Box::new(folder.fold_expr(*then_branch)),
            Box::new(folder.fold_expr(*else_branch)),
        ),
        Expr::Match(scrutinee, arms) => Expr::Match(
            Box::new(folder.fold_expr(*scrutinee)),
            arms.into_iter()
                .map(|(pat, arm_expr)| (pat, Box::new(folder.fold_expr(*arm_expr))))
                .collect(),
        ),
        Expr::Construct(ty, props) => {
            Expr::Construct(ty, props.into_iter().map(|p| folder.fold_property(p)).collect())
        },
        Expr::Timeline(plan) => Expr::Timeline(fold_plan_body_dyn(folder, plan)),
        Expr::Sequence(plan) => Expr::Sequence(fold_plan_body_dyn(folder, plan)),
        Expr::Stagger { modifiers, plan } => Expr::Stagger {
            modifiers: modifiers
                .into_iter()
                .map(|modifier| folder.fold_modifier(modifier))
                .collect(),
            plan: fold_plan_body_dyn(folder, plan),
        },
    }
}

fn fold_plan_body_dyn(folder: &mut dyn AstFolder, plan: PlanBody) -> PlanBody {
    let instance_methods = plan
        .instance_methods
        .into_iter()
        .map(|(label, methods)| {
            let methods = methods
                .into_iter()
                .map(|(name, mut template)| {
                    for param in &mut template.params {
                        param.default = param.default.take().map(|expr| folder.fold_expr(expr));
                    }
                    template.body = folder.fold_stmts(template.body);
                    (name, template)
                })
                .collect();
            (label, methods)
        })
        .collect();
    PlanBody {
        statements: folder.fold_stmts(plan.statements),
        instance_methods,
    }
}

fn fold_time_dyn(folder: &mut dyn AstFolder, time: Time) -> Time {
    match time {
        Time::Expression(expr) => Time::Expression(Box::new(folder.fold_expr(*expr))),
        other => other,
    }
}

fn fold_cue_group_dyn(
    folder: &mut dyn AstFolder,
    cue_group: Option<Box<CueGroup>>,
) -> Option<Box<CueGroup>> {
    cue_group.map(|mut group| {
        group.preceding = group
            .preceding
            .into_iter()
            .map(|header| match header {
                CueHeader::Absolute { time, modifiers } => CueHeader::Absolute {
                    time: fold_time_dyn(folder, time),
                    modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
                },
                CueHeader::Relative { offset, modifiers } => CueHeader::Relative {
                    offset: fold_time_dyn(folder, offset),
                    modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
                },
                CueHeader::RelativeEnd {
                    offset,
                    negative,
                    modifiers,
                } => CueHeader::RelativeEnd {
                    offset: offset.map(|t| fold_time_dyn(folder, t)),
                    negative,
                    modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
                },
            })
            .collect();
        group
    })
}

fn fold_keyframe_dyn(folder: &mut dyn AstFolder, stmt: Stmt) -> Stmt {
    match stmt {
        Stmt::Keyframe {
            time,
            modifiers,
            cue_group,
            body,
            span,
        } => Stmt::Keyframe {
            time: fold_time_dyn(folder, time),
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            cue_group: fold_cue_group_dyn(folder, cue_group),
            body: folder.fold_stmts(body),
            span,
        },
        Stmt::RelativeKeyframe {
            offset,
            modifiers,
            cue_group,
            body,
            span,
        } => Stmt::RelativeKeyframe {
            offset: fold_time_dyn(folder, offset),
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            cue_group: fold_cue_group_dyn(folder, cue_group),
            body: folder.fold_stmts(body),
            span,
        },
        Stmt::RelativeEndKeyframe {
            offset,
            negative,
            modifiers,
            cue_group,
            body,
            span,
        } => Stmt::RelativeEndKeyframe {
            offset: offset.map(|t| fold_time_dyn(folder, t)),
            negative,
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            cue_group: fold_cue_group_dyn(folder, cue_group),
            body: folder.fold_stmts(body),
            span,
        },
        other => other,
    }
}

/// Fold child nodes of an [`InlineItem`].
pub fn walk_fold_inline_item<F: AstFolder + ?Sized>(
    folder: &mut F,
    item: InlineItem,
) -> InlineItem {
    walk_fold_inline_item_dyn(&mut DynFolder(folder), item)
}

fn walk_fold_inline_item_dyn(folder: &mut dyn AstFolder, item: InlineItem) -> InlineItem {
    match item {
        InlineItem::Anonymous {
            ty,
            positional_args,
            props,
            modifiers,
            children,
        } => InlineItem::Anonymous {
            ty,
            positional_args: positional_args
                .into_iter()
                .map(|a| folder.fold_positional_arg(a))
                .collect(),
            props: props.into_iter().map(|p| folder.fold_property(p)).collect(),
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            children: children.into_iter().map(|c| folder.fold_inline_item(c)).collect(),
        },
        InlineItem::Labeled {
            span,
            label,
            array_index,
            ty,
            positional_args,
            props,
            modifiers,
            children,
        } => InlineItem::Labeled {
            span,
            label,
            array_index: array_index.map(|idx| folder.fold_expr(idx)),
            ty,
            positional_args: positional_args
                .into_iter()
                .map(|a| folder.fold_positional_arg(a))
                .collect(),
            props: props.into_iter().map(|p| folder.fold_property(p)).collect(),
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            children: children.into_iter().map(|c| folder.fold_inline_item(c)).collect(),
        },
        InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body,
            span,
        } => InlineItem::ForLoop {
            var,
            index_var,
            iterable: folder.fold_expr(iterable),
            body: body.into_iter().map(|c| folder.fold_inline_item(c)).collect(),
            span,
        },
        InlineItem::SlotFill {
            slot,
            modifiers,
            items,
        } => InlineItem::SlotFill {
            slot,
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
            items: items.into_iter().map(|c| folder.fold_inline_item(c)).collect(),
        },
        InlineItem::Expr(expr, span) => InlineItem::Expr(folder.fold_expr(expr), span),
        InlineItem::LetDecl { name, value, span } => InlineItem::LetDecl {
            name,
            value: folder.fold_expr(value),
            span,
        },
        InlineItem::ComponentBody(body) => InlineItem::ComponentBody(folder.fold_stmts(body)),
        InlineItem::SlotMarker { modifiers } => InlineItem::SlotMarker {
            modifiers: modifiers.into_iter().map(|m| folder.fold_modifier(m)).collect(),
        },
    }
}

fn fold_integrate_stmts<F: AstFolder + ?Sized>(
    folder: &mut F,
    stmts: Vec<IntegrateStmt>,
) -> Vec<IntegrateStmt> {
    stmts
        .into_iter()
        .map(|stmt| match stmt {
            IntegrateStmt::LetDecl { name, value, span } => IntegrateStmt::LetDecl {
                name,
                value: folder.fold_expr(value),
                span,
            },
            IntegrateStmt::DerivAssign {
                target,
                value,
                span,
            } => IntegrateStmt::DerivAssign {
                target,
                value: folder.fold_expr(value),
                span,
            },
            IntegrateStmt::Conditional {
                condition,
                then_branch,
                else_branch,
                span,
            } => IntegrateStmt::Conditional {
                condition: folder.fold_expr(condition),
                then_branch: fold_integrate_stmts(folder, then_branch),
                else_branch: else_branch.map(|eb| fold_integrate_stmts(folder, eb)),
                span,
            },
        })
        .collect()
}
