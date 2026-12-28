use std::collections::HashSet;

use crate::ast::{InlineItem, Stmt};
use crate::diagnostics::DiagnosticPresentation;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticSeverity};
use crate::symbol_table::{LabelKind, SymbolTable};
use crate::token::Token;
use crate::visit::{AstVisitor, walk_inline_item, walk_stmt};

use super::checks::{check_actor_properties, check_stmt};
use super::spans::span_diagnostic;
use super::spatial::ContextualTypes;

/// Collect declared plot properties named in `func`. The symbol table and
/// analyzer use the same set for assignments and bare references.
pub fn plot_runtime_params(ty: &str, props: &[crate::ast::Property]) -> Vec<String> {
    let is_plot_host = animatix_core::builtins::caps_for_type(ty)
        .is_some_and(|caps| caps.plot_geometry || caps.plot_host);
    if !is_plot_host {
        return Vec::new();
    }
    let Some(func_prop) = props.iter().find(|p| p.name == "func") else {
        return Vec::new();
    };
    // Match named properties used inside calls too, e.g. freq in sin(freq * x).
    props
        .iter()
        .filter(|p| p.name != "func")
        .filter(|p| func_prop.value.references_ident(&p.name))
        .map(|p| p.name.clone())
        .collect()
}

/// True for container types whose label may be purely structural.
fn is_structural_container_type(ty: &str) -> bool {
    animatix_core::builtins::caps_for_type(ty)
        .is_some_and(|caps| caps.is_container || caps.is_effect_scope())
}

/// Emit analyzer lint diagnostics only. The type checker and build own their
/// diagnostics; the analyzer's `duplicates.rs` has keyframe/morph scope
/// information that the deduplicated symbol map loses.
pub fn collect_semantic_diagnostics(
    stmts: &[Stmt],
    symbols: &SymbolTable,
    tokens: &[Token],
    source: &str,
) -> Vec<Diagnostic> {
    let structural_containers = collect_structural_container_labels(stmts);
    let (mut diagnostics, contextual_types) =
        super::spatial::Placement::check(stmts, symbols, tokens);

    for (name, info) in &symbols.labels {
        if !symbols.referenced_labels.contains(name) {
            if name == "self"
                || name.starts_with('_')
                || info.kind == LabelKind::For
                || info.kind == LabelKind::Always
                || info.is_pub
                || symbols.array_labels.contains(name)
                || symbols.component_internal_labels.contains(name)
                || structural_containers.contains(name)
            {
                continue;
            }
            // Unreferenced actors can still paint; keep a hint for unintended
            // omissions such as an unused clip_shape. Unread lets are dead
            // bindings, and never-revealed covers hidden actors separately.
            let severity = if info.kind == LabelKind::Actor {
                DiagnosticSeverity::Hint
            } else {
                DiagnosticSeverity::Warning
            };
            diagnostics.push(
                span_diagnostic(
                    severity,
                    DiagnosticCode::UnusedLabel,
                    match info.kind {
                        LabelKind::Actor => format!("No reference to actor label '{name}'"),
                        LabelKind::Let => format!("Unused binding: '{name}'"),
                        LabelKind::Component => format!("Unused component: '{name}'"),
                        _ => format!("Unused label: '{name}'"),
                    },
                    info.line,
                    info.col,
                    info.col + name.len(),
                )
                .with_presentation(match info.kind {
                    LabelKind::Actor => DiagnosticPresentation::UnusedActor,
                    LabelKind::Let => DiagnosticPresentation::UnusedBinding,
                    LabelKind::Component => DiagnosticPresentation::UnusedComponent,
                    _ => DiagnosticPresentation::UnusedLabel,
                })
                .with_subject(name.clone()),
            );
        }
    }

    let mut visitor = DiagnosticVisitor {
        symbols,
        scoped_env: None,
        tokens,
        source,
        contextual_types: &contextual_types,
        diagnostics: &mut diagnostics,
    };
    for stmt in stmts {
        visitor.visit_stmt(stmt);
    }

    diagnostics
}

struct DiagnosticVisitor<'a> {
    symbols: &'a SymbolTable,
    scoped_env: Option<crate::typing::TypeEnv>,
    tokens: &'a [Token],
    source: &'a str,
    contextual_types: &'a ContextualTypes,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl DiagnosticVisitor<'_> {
    fn bind_params(&mut self, self_component: Option<&str>, params: &[crate::ast::ParamDef]) {
        let env = self.scoped_env.get_or_insert_with(|| self.symbols.type_env().clone());
        env.push_scope();
        if let Some(component_name) = self_component {
            env.bind("self", crate::typing::Type::Component(component_name.to_string()));
        }
        for param in params {
            let ty = param
                .param_type
                .as_ref()
                .map(|annotation| env.resolve_annotation(annotation))
                .or_else(|| {
                    param.default.as_ref().map(|value| crate::typing::infer_expr_type(value, env))
                })
                .unwrap_or(crate::typing::Type::Any);
            env.bind(&param.name, ty);
        }
    }

    fn pop_params(&mut self) {
        if let Some(env) = self.scoped_env.as_mut() {
            env.pop_scope();
        }
    }
}

impl<'ast> AstVisitor<'ast> for DiagnosticVisitor<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        let type_env = self.scoped_env.as_ref().unwrap_or_else(|| self.symbols.type_env());
        check_stmt(
            stmt,
            self.symbols,
            type_env,
            self.tokens,
            self.source,
            self.contextual_types,
            self.diagnostics,
        );
        match stmt {
            Stmt::ComponentDef(def, span) => {
                if animatix_core::builtins::catalog_lookup(&def.name).is_some()
                    || animatix_core::builtins::actor_alias_lookup(&def.name).is_some()
                {
                    let (line, col, end_col) = self
                        .symbols
                        .labels
                        .get(&def.name)
                        .filter(|info| info.kind == LabelKind::Component)
                        .map(|info| (info.line, info.col, info.col + def.name.len()))
                        .or_else(|| {
                            span.map(|sp| {
                                (sp.start_line, sp.start_col, sp.start_col + def.name.len())
                            })
                        })
                        .unwrap_or((1, 1, 1 + def.name.len()));
                    self.diagnostics.push(
                        span_diagnostic(
                            DiagnosticSeverity::Warning,
                            DiagnosticCode::ComponentShadowsBuiltin,
                            format!(
                                "Component '{}' shadows built-in actor '{}'; consider renaming the component to avoid hiding the built-in primitive",
                                def.name, def.name
                            ),
                            line,
                            col,
                            end_col,
                        )
                        .with_subject(def.name.clone()),
                    );
                }
                self.bind_params(Some(&def.name), &def.params);
                walk_stmt(self, stmt);
                self.pop_params();
            },
            Stmt::FnDecl { params, .. } => {
                self.bind_params(None, params);
                walk_stmt(self, stmt);
                self.pop_params();
            },
            _ => walk_stmt(self, stmt),
        }
    }

    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        if let InlineItem::Labeled {
            ty,
            positional_args,
            props,
            ..
        }
        | InlineItem::Anonymous {
            ty,
            positional_args,
            props,
            ..
        } = item
        {
            let type_env = self.scoped_env.as_ref().unwrap_or_else(|| self.symbols.type_env());
            check_actor_properties(
                ty,
                positional_args,
                props,
                &None,
                self.symbols,
                type_env,
                self.source,
                self.contextual_types,
                self.diagnostics,
            );
        }
        walk_inline_item(self, item);
    }
}

fn collect_nested_labeled_children(items: &[InlineItem], out: &mut HashSet<String>) {
    crate::walk::walk_inline_items(items, &mut |item| {
        if let InlineItem::Labeled { label, .. } = item {
            out.insert(label.clone());
        }
    });
}

fn collect_structural_container_labels(stmts: &[Stmt]) -> HashSet<String> {
    let mut structural = HashSet::new();
    crate::walk::walk_stmts(stmts, &mut |stmt| {
        if let Stmt::ActorDecl {
            label,
            ty,
            children,
            ..
        } = stmt
        {
            if !children.is_empty() && is_structural_container_type(ty) {
                structural.insert(label.clone());
                collect_nested_labeled_children(children, &mut structural);
            }
            crate::walk::walk_inline_items(children, &mut |item| {
                if let InlineItem::Labeled {
                    label,
                    ty,
                    children,
                    ..
                } = item
                    && !children.is_empty()
                    && is_structural_container_type(ty)
                {
                    structural.insert(label.clone());
                    collect_nested_labeled_children(children, &mut structural);
                }
            });
        }
    });
    structural
}
