use super::*;

impl SymbolTable {
    /// Collect every label reference in the AST.
    pub fn collect_references(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            self.collect_refs_from_stmt(stmt);
        }
    }

    fn collect_refs_from_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::ActorDecl {
                ty,
                positional_args,
                props,
                children,
                ..
            } => {
                for arg in positional_args {
                    self.collect_refs_from_expr(&arg.value);
                }
                for prop in props {
                    if ty == "Callout" && prop.name == "target" {
                        self.collect_callout_target_ref(&prop.value);
                    } else {
                        self.collect_refs_from_expr(&prop.value);
                    }
                }
                for child in children {
                    self.collect_inline_references(child);
                }
            },
            Stmt::FnDecl { body, .. } | Stmt::Block { body, .. } => {
                for stmt in body {
                    self.collect_refs_from_stmt(stmt);
                }
            },
            Stmt::Expr {
                expr, modifiers, ..
            } => {
                self.collect_refs_from_expr(expr);
                for modifier in modifiers {
                    self.collect_refs_from_expr(&modifier.value);
                }
            },
            Stmt::Assignment {
                target,
                property,
                value,
                ..
            } => {
                if target.is_empty() && self.labels.contains_key(property) {
                    self.referenced_labels.insert(property.clone());
                }
                for seg in target {
                    match seg {
                        TargetSegment::Static(label) => {
                            self.referenced_labels.insert(label.clone());
                            if let Some(base) = is_array_member_label(label) {
                                self.referenced_labels.insert(base.to_string());
                            }
                        },
                        TargetSegment::Indexed { base, index } => {
                            self.referenced_labels.insert(base.clone());
                            self.collect_refs_from_expr(index);
                        },
                        TargetSegment::Wildcard { base } => {
                            self.referenced_labels.insert(base.clone());
                        },
                        TargetSegment::Slice { base, start, end } => {
                            self.referenced_labels.insert(base.clone());
                            self.collect_refs_from_expr(start);
                            self.collect_refs_from_expr(end);
                        },
                    }
                }
                if property == "target" && self.target_is_callout(target) {
                    self.collect_callout_target_ref(value);
                }
                // The RHS may reference bindings (e.g. `cx` inside an always
                // block), so collect its references too.
                self.collect_refs_from_expr(value);
            },
            Stmt::Play { scene_name, .. } => {
                self.referenced_labels.insert(scene_name.clone());
            },
            // Recurse into blocks
            Stmt::Keyframe {
                time,
                modifiers,
                cue_group,
                body,
                ..
            } => self.collect_keyframe_refs(Some(time), modifiers, cue_group.as_deref(), body),
            Stmt::RelativeKeyframe {
                offset,
                modifiers,
                cue_group,
                body,
                ..
            } => self.collect_keyframe_refs(Some(offset), modifiers, cue_group.as_deref(), body),
            Stmt::RelativeEndKeyframe {
                offset,
                modifiers,
                cue_group,
                body,
                ..
            } => self.collect_keyframe_refs(offset.as_ref(), modifiers, cue_group.as_deref(), body),
            Stmt::Sequence { body, .. }
            | Stmt::Stagger { body, .. }
            | Stmt::Always { body, .. } => {
                for stmt in body {
                    self.collect_refs_from_stmt(stmt);
                }
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.collect_refs_from_expr(condition);
                for stmt in then_branch {
                    self.collect_refs_from_stmt(stmt);
                }
                if let Some(else_stmts) = else_branch {
                    for stmt in else_stmts {
                        self.collect_refs_from_stmt(stmt);
                    }
                }
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                self.collect_refs_from_expr(scrutinee);
                for (_, body) in arms {
                    for stmt in body {
                        self.collect_refs_from_stmt(stmt);
                    }
                }
            },
            Stmt::ForLoop { iterable, body, .. } => {
                self.collect_refs_from_expr(iterable);
                for stmt in body {
                    self.collect_refs_from_stmt(stmt);
                }
            },
            Stmt::Config { settings, .. } => {
                for setting in settings {
                    self.collect_refs_from_expr(&setting.value);
                    // A quoted runtime input exposes its binding to external callers.
                    if setting.name == "runtime_inputs"
                        && let Expr::List(items) = &setting.value
                    {
                        for item in items {
                            if let Expr::Str(name) = item {
                                self.referenced_labels.insert(name.clone());
                            }
                        }
                    }
                }
            },
            Stmt::LetDecl { value, .. } => {
                self.collect_refs_from_expr(value);
            },
            Stmt::ComponentDef(def, ..) => {
                for stmt in &def.body {
                    self.collect_refs_from_stmt(stmt);
                }
            },
            Stmt::Scene { body, .. } => {
                for stmt in body {
                    self.collect_refs_from_stmt(stmt);
                }
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                ..
            } => {
                for seg in target {
                    self.referenced_labels.insert(seg.label_str().to_string());
                    if let TargetSegment::Indexed { index, .. } = seg {
                        self.collect_refs_from_expr(index);
                    }
                }
                if property == "target" && self.target_is_callout(target) {
                    self.collect_callout_target_ref(value);
                }
            },
            Stmt::PublicProp { target, owner, .. } => {
                for seg in target.iter().chain(owner.iter()) {
                    if seg.label_str() != "self" {
                        self.referenced_labels.insert(seg.label_str().to_string());
                    }
                    if let TargetSegment::Indexed { index, .. } = seg {
                        self.collect_refs_from_expr(index);
                    }
                }
            },
            _ => {},
        }
    }

    fn collect_keyframe_refs(
        &mut self,
        time: Option<&Time>,
        modifiers: &[Modifier],
        cue_group: Option<&CueGroup>,
        body: &[Stmt],
    ) {
        if let Some(Time::Expression(expr)) = time {
            self.collect_refs_from_expr(expr);
        }
        for modifier in modifiers {
            self.collect_refs_from_expr(&modifier.value);
        }
        if let Some(group) = cue_group {
            for header in &group.preceding {
                let (header_time, header_mods) = match header {
                    CueHeader::Absolute { time, modifiers } => (Some(time), modifiers.as_slice()),
                    CueHeader::Relative { offset, modifiers } => {
                        (Some(offset), modifiers.as_slice())
                    },
                    CueHeader::RelativeEnd {
                        offset, modifiers, ..
                    } => (offset.as_ref(), modifiers.as_slice()),
                };
                if let Some(Time::Expression(expr)) = header_time {
                    self.collect_refs_from_expr(expr);
                }
                for modifier in header_mods {
                    self.collect_refs_from_expr(&modifier.value);
                }
            }
        }
        for stmt in body {
            self.collect_refs_from_stmt(stmt);
        }
    }

    fn target_is_callout(&self, target: &[TargetSegment]) -> bool {
        target.first().is_some_and(|seg| {
            self.labels
                .get(seg.label_str())
                .is_some_and(|info| info.ty.as_deref() == Some("Callout"))
        })
    }

    fn collect_callout_target_ref(&mut self, expr: &Expr) {
        match expr {
            Expr::Ident(name) => {
                self.referenced_labels.insert(name.clone());
            },
            Expr::Path(parts) => {
                if let Some(first) = parts.first() {
                    self.referenced_labels.insert(first.clone());
                }
            },
            Expr::Str(name) => {
                self.referenced_labels.insert(name.clone());
            },
            _ => self.collect_refs_from_expr(expr),
        }
    }

    /// Walk an expression and mark identifier references into `referenced_labels`.
    ///
    /// Delegates the recursion to [`crate::walk::walk_expr`] so a new `Expr`
    /// variant is handled by the shared walker instead of a second hand-written
    /// match here.
    fn collect_refs_from_expr(&mut self, expr: &Expr) {
        crate::walk::walk_expr(expr, &mut |expr| match expr {
            Expr::Ident(name) => {
                self.referenced_labels.insert(name.clone());
            },
            Expr::Path(parts) => {
                // First part is the receiver object (label reference).
                if let Some(first) = parts.first() {
                    self.referenced_labels.insert(first.clone());
                }
            },
            // Literals and operators own no identifier references.
            _ => {},
        });
    }

    /// Collect references owned by an inline item tree.
    ///
    /// Declarations in the same tree are registered by the declaration pass
    /// (`SymbolTable::collect_inline_declarations`); this pass only reads
    /// expressions.
    fn collect_inline_references(&mut self, item: &InlineItem) {
        match item {
            InlineItem::Labeled {
                positional_args,
                props,
                children,
                ..
            } => {
                for arg in positional_args {
                    self.collect_refs_from_expr(&arg.value);
                }
                for prop in props {
                    self.collect_refs_from_expr(&prop.value);
                }
                for child in children {
                    self.collect_inline_references(child);
                }
            },
            InlineItem::Anonymous {
                positional_args,
                props,
                children,
                ..
            } => {
                for arg in positional_args {
                    self.collect_refs_from_expr(&arg.value);
                }
                for prop in props {
                    self.collect_refs_from_expr(&prop.value);
                }
                for child in children {
                    self.collect_inline_references(child);
                }
            },
            InlineItem::ForLoop { body, .. } => {
                for item in body {
                    self.collect_inline_references(item);
                }
            },
            InlineItem::Expr(expr, _) => self.collect_refs_from_expr(expr),
            InlineItem::ComponentBody(body) => self.collect_references(body),
            InlineItem::SlotMarker => {},
            InlineItem::SlotFill { items, .. } => {
                for item in items {
                    self.collect_inline_references(item);
                }
            },
        }
    }
}
