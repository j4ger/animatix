//! Identifier-reference collection used by lazy module-let and namespace
//! seeding.
//!
//! Module-level `let`s and namespace exports are only evaluated when a
//! function body (or a `let` it pulls in) actually reads them, so this module
//! walks the AST once and reports the free identifiers a body or expression
//! refers to.

use std::collections::HashSet;

use animatix_syntax::ast::{Expr, InlineItem, LoopPattern};
use animatix_syntax::visit::{AstVisitor, walk_expr, walk_inline_item, walk_stmt};

use crate::ast::Stmt;

/// Free identifiers a function body reads, minus the names it binds locally.
pub(super) fn referenced_names(body: &[Stmt]) -> HashSet<String> {
    let mut references = IdentifierReferences::default();
    let mut locals = LocalNames::default();
    for statement in body {
        references.visit_stmt(statement);
        locals.visit_stmt(statement);
    }
    references.names.retain(|name| !locals.names.contains(name));
    references.names
}

/// Every identifier an expression names.
pub(super) fn referenced_expr_names(expression: &Expr) -> HashSet<String> {
    let mut references = IdentifierReferences::default();
    references.visit_expr(expression);
    references.names
}

#[derive(Default)]
struct IdentifierReferences {
    names: HashSet<String>,
}

impl<'ast> AstVisitor<'ast> for IdentifierReferences {
    fn visit_expr(&mut self, expression: &'ast Expr) {
        match expression {
            Expr::Ident(name) => {
                self.names.insert(name.clone());
            },
            Expr::Path(parts) => {
                if let Some(root) = parts.first() {
                    self.names.insert(root.clone());
                }
            },
            Expr::QualifiedPath(parts) => {
                self.names.insert(parts.join("::"));
            },
            _ => walk_expr(self, expression),
        }
    }
}

#[derive(Default)]
struct LocalNames {
    names: HashSet<String>,
}

impl<'ast> AstVisitor<'ast> for LocalNames {
    fn visit_stmt(&mut self, statement: &'ast Stmt) {
        match statement {
            Stmt::LetDecl { name, .. } | Stmt::FnDecl { name, .. } => {
                self.names.insert(name.clone());
            },
            Stmt::ForLoop { var, index_var, .. } => {
                self.add_loop_pattern(var);
                if let Some(index) = index_var {
                    self.names.insert(index.clone());
                }
            },
            _ => {},
        }
        walk_stmt(self, statement);
    }

    fn visit_expr(&mut self, expression: &'ast Expr) {
        match expression {
            Expr::Closure(params, _) => self.names.extend(params.iter().cloned()),
            Expr::LetChain(bindings, _) => {
                self.names.extend(bindings.iter().map(|(name, _)| name.clone()));
            },
            _ => {},
        }
        walk_expr(self, expression);
    }

    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        if let InlineItem::ForLoop { var, index_var, .. } = item {
            self.add_loop_pattern(var);
            if let Some(index) = index_var {
                self.names.insert(index.clone());
            }
        }
        walk_inline_item(self, item);
    }
}

impl LocalNames {
    fn add_loop_pattern(&mut self, pattern: &LoopPattern) {
        match pattern {
            LoopPattern::Single(name) => {
                self.names.insert(name.clone());
            },
            LoopPattern::Tuple(names) => self.names.extend(names.iter().cloned()),
        }
    }
}
