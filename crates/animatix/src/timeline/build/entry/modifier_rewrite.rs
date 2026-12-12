//! Rewrite `always` / `:=` modifier assignments to resolve `pub default`,
//! direct primary-property targets (`actor = expr`), public property aliases,
//! and built-in property aliases (`src` -> `url`, `extent` -> `size`) once at
//! build time.

use std::collections::HashSet;

use super::*;
use crate::ast::{AssignOp, LoopPattern, TargetSegment};

pub(super) fn rewrite_modifiers(timeline: &mut Timeline, diagnostics: &mut Vec<Diagnostic>) {
    if timeline.modifiers.is_empty() {
        return;
    }
    let modifiers = std::mem::take(&mut timeline.modifiers);
    let mut resolver = ModifierAssignmentResolver {
        timeline,
        diagnostics,
        local_scopes: vec![HashSet::new()],
    };
    timeline.modifiers = animatix_syntax::visit::AstFolder::fold_stmts(&mut resolver, modifiers);
}

struct ModifierAssignmentResolver<'a> {
    timeline: &'a Timeline,
    diagnostics: &'a mut Vec<Diagnostic>,
    local_scopes: Vec<HashSet<String>>,
}

impl ModifierAssignmentResolver<'_> {
    fn push_scope(&mut self) {
        self.local_scopes.push(HashSet::new());
    }

    fn pop_scope(&mut self) {
        self.local_scopes.pop();
    }

    fn insert_local(&mut self, name: &str) {
        if let Some(scope) = self.local_scopes.last_mut() {
            scope.insert(name.to_string());
        }
    }

    fn insert_loop_pattern(&mut self, pattern: &LoopPattern, index_var: Option<&str>) {
        match pattern {
            LoopPattern::Single(name) => self.insert_local(name),
            LoopPattern::Tuple(names) => {
                for name in names {
                    self.insert_local(name);
                }
            },
        }
        if let Some(index) = index_var {
            self.insert_local(index);
        }
    }

    fn is_local_or_scene_var(&self, name: &str) -> bool {
        self.local_scopes.iter().any(|scope| scope.contains(name))
            || self.timeline.variable_tracks.contains_key(name)
            || self.timeline.cli_defines.contains(name)
            || self.timeline.runtime_input_names.iter().any(|input| input == name)
            || matches!(name, "t" | "scene_width" | "scene_height" | "w" | "h" | "center")
    }

    fn canonicalize_prop(&self, id: crate::timeline::EntityId, prop: &str) -> String {
        let actor_type = self.timeline.world.actor_type(id);
        animatix_core::builtins::canonical_property_alias(actor_type, prop).to_string()
    }

    fn static_segments(label: &str) -> Vec<TargetSegment> {
        label.split('.').map(|seg| TargetSegment::Static(seg.to_string())).collect()
    }

    fn find_indexed_representative(
        &self,
        target: &[TargetSegment],
    ) -> Option<(crate::timeline::EntityId, String)> {
        let rep0: Vec<String> = target
            .iter()
            .map(|seg| match seg {
                TargetSegment::Static(s) => s.clone(),
                TargetSegment::Indexed { base, .. }
                | TargetSegment::Wildcard { base }
                | TargetSegment::Slice { base, .. } => crate::ast::array_actor_label(base, 0),
            })
            .collect();
        let rep0_refs: Vec<&str> = rep0.iter().map(String::as_str).collect();
        if let Some(label) = self.timeline.world.resolve_path(&rep0_refs)
            && let Some(id) = self.timeline.world.get_id(&label)
        {
            return Some((id, label));
        }

        // Fall back to the first matching instantiated array element when index 0 is absent.
        let mut flat_expected = Vec::new();
        for seg in target {
            match seg {
                TargetSegment::Static(s) => {
                    for part in s.split('.') {
                        flat_expected.push((part, false));
                    }
                },
                TargetSegment::Indexed { base, .. }
                | TargetSegment::Wildcard { base }
                | TargetSegment::Slice { base, .. } => {
                    let mut parts = base.split('.').peekable();
                    while let Some(part) = parts.next() {
                        flat_expected.push((part, parts.peek().is_none()));
                    }
                },
            }
        }
        let mut best: Option<(crate::timeline::EntityId, String)> = None;
        for (label, id) in self.timeline.world.tracks.iter() {
            let parts: Vec<&str> = label.split('.').collect();
            if parts.len() != flat_expected.len() {
                continue;
            }
            let matches = parts.iter().zip(&flat_expected).all(|(part, (expected, indexed))| {
                if *indexed {
                    crate::ast::is_array_member_label(part) == Some(*expected)
                } else {
                    part == expected
                }
            });
            if matches && best.as_ref().is_none_or(|(_, prev)| label < prev.as_str()) {
                best = Some((id, label.to_string()));
            }
        }
        best
    }

    fn rewrite_indexed_assignment(
        &mut self,
        target: Vec<TargetSegment>,
        property: String,
        op: AssignOp,
        value: Expr,
        modifiers: Vec<crate::ast::Modifier>,
        easing: Option<Easing>,
        value_span: Option<crate::ast::ByteSpan>,
        span: Option<crate::ast::Span>,
    ) -> Stmt {
        let Some((rep_id, rep_label)) = self.find_indexed_representative(&target) else {
            return Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                value_span,
                span,
            };
        };
        let target_key = crate::timeline::lookup::assignment_target_key(&target);
        let subject = if property.is_empty() {
            target_key
        } else {
            format!("{target_key}.{property}")
        };
        let resolved = if property.is_empty() {
            self.timeline.resolve_direct_assignment_target(
                rep_id,
                rep_label.clone(),
                span,
                &subject,
                self.diagnostics,
            )
        } else {
            self.timeline.resolve_public_prop_alias(
                rep_id,
                rep_label.clone(),
                &property,
                span,
                &subject,
                self.diagnostics,
            )
        };
        let Some((resolved_id, resolved_label, resolved_prop)) = resolved else {
            return Stmt::Comment(String::new(), span);
        };
        let canonical_prop = self.canonicalize_prop(resolved_id, &resolved_prop);
        let mut new_target = target;
        if let Some(suffix) =
            resolved_label.strip_prefix(&rep_label).and_then(|rest| rest.strip_prefix('.'))
        {
            new_target.extend(Self::static_segments(suffix));
        }
        Stmt::Assignment {
            target: new_target,
            property: canonical_prop,
            op,
            value,
            modifiers,
            easing,
            value_span,
            span,
        }
    }

    fn rewrite_assignment(
        &mut self,
        target: Vec<TargetSegment>,
        property: String,
        op: AssignOp,
        value: Expr,
        modifiers: Vec<crate::ast::Modifier>,
        easing: Option<Easing>,
        value_span: Option<crate::ast::ByteSpan>,
        span: Option<crate::ast::Span>,
    ) -> Stmt {
        let value = animatix_syntax::visit::AstFolder::fold_expr(self, value);
        let modifiers = modifiers
            .into_iter()
            .map(|m| animatix_syntax::visit::AstFolder::fold_modifier(self, m))
            .collect();

        if target.is_empty() {
            if !self.is_local_or_scene_var(&property)
                && let Some(id) = self.timeline.world.get_id(&property)
            {
                let Some((resolved_id, resolved_label, resolved_prop)) =
                    self.timeline.resolve_direct_assignment_target(
                        id,
                        property.clone(),
                        span,
                        &property,
                        self.diagnostics,
                    )
                else {
                    return Stmt::Comment(String::new(), span);
                };
                let canonical_prop = self.canonicalize_prop(resolved_id, &resolved_prop);
                return Stmt::Assignment {
                    target: Self::static_segments(&resolved_label),
                    property: canonical_prop,
                    op,
                    value,
                    modifiers,
                    easing,
                    value_span,
                    span,
                };
            }
            return Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                value_span,
                span,
            };
        }

        if target.iter().any(|seg| matches!(seg, TargetSegment::Indexed { .. })) {
            return self.rewrite_indexed_assignment(
                target, property, op, value, modifiers, easing, value_span, span,
            );
        }

        if let Some(label) = self.timeline.resolve_hierarchical_target(&target)
            && let Some(id) = self.timeline.world.get_id(&label)
        {
            let target_key = crate::timeline::lookup::assignment_target_key(&target);
            if property.is_empty() {
                let Some((resolved_id, resolved_label, resolved_prop)) =
                    self.timeline.resolve_direct_assignment_target(
                        id,
                        label,
                        span,
                        &target_key,
                        self.diagnostics,
                    )
                else {
                    return Stmt::Comment(String::new(), span);
                };
                let canonical_prop = self.canonicalize_prop(resolved_id, &resolved_prop);
                return Stmt::Assignment {
                    target: Self::static_segments(&resolved_label),
                    property: canonical_prop,
                    op,
                    value,
                    modifiers,
                    easing,
                    value_span,
                    span,
                };
            }

            let subject = format!("{target_key}.{property}");
            let Some((resolved_id, resolved_label, resolved_prop)) = self
                .timeline
                .resolve_public_prop_alias(id, label, &property, span, &subject, self.diagnostics)
            else {
                return Stmt::Comment(String::new(), span);
            };
            let canonical_prop = self.canonicalize_prop(resolved_id, &resolved_prop);
            if resolved_id != id || canonical_prop != property {
                return Stmt::Assignment {
                    target: Self::static_segments(&resolved_label),
                    property: canonical_prop,
                    op,
                    value,
                    modifiers,
                    easing,
                    value_span,
                    span,
                };
            }
        }

        Stmt::Assignment {
            target,
            property,
            op,
            value,
            modifiers,
            easing,
            value_span,
            span,
        }
    }
}

impl animatix_syntax::visit::AstFolder for ModifierAssignmentResolver<'_> {
    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        match stmt {
            Stmt::LetDecl {
                is_pub,
                name,
                value,
                span,
            } => {
                let value = self.fold_expr(value);
                self.insert_local(&name);
                Stmt::LetDecl {
                    is_pub,
                    name,
                    value,
                    span,
                }
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                modifiers,
                body,
                span,
            } => {
                let iterable = self.fold_expr(iterable);
                let modifiers = modifiers.into_iter().map(|m| self.fold_modifier(m)).collect();
                self.push_scope();
                self.insert_loop_pattern(&var, index_var.as_deref());
                let body = self.fold_stmts(body);
                self.pop_scope();
                Stmt::ForLoop {
                    var,
                    index_var,
                    iterable,
                    modifiers,
                    body,
                    span,
                }
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                span,
            } => {
                let condition = self.fold_expr(condition);
                self.push_scope();
                let then_branch = self.fold_stmts(then_branch);
                self.pop_scope();
                let else_branch = else_branch.map(|branch| {
                    self.push_scope();
                    let folded = self.fold_stmts(branch);
                    self.pop_scope();
                    folded
                });
                Stmt::Conditional {
                    condition,
                    then_branch,
                    else_branch,
                    span,
                }
            },
            Stmt::Match {
                scrutinee,
                arms,
                span,
            } => {
                let scrutinee = self.fold_expr(scrutinee);
                let arms = arms
                    .into_iter()
                    .map(|(pat, body)| {
                        self.push_scope();
                        let body = self.fold_stmts(body);
                        self.pop_scope();
                        (pat, body)
                    })
                    .collect();
                Stmt::Match {
                    scrutinee,
                    arms,
                    span,
                }
            },
            Stmt::Block {
                body,
                span,
                instance_scope,
            } => {
                self.push_scope();
                let body = self.fold_stmts(body);
                self.pop_scope();
                Stmt::Block {
                    body,
                    span,
                    instance_scope,
                }
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                modifiers,
                easing,
                value_span,
                span,
            } => self.rewrite_assignment(
                target, property, op, value, modifiers, easing, value_span, span,
            ),
            other => animatix_syntax::visit::walk_fold_stmt(self, other),
        }
    }
}
