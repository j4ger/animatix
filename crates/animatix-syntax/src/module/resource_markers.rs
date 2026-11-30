//! Internal calls inserted by the shared host resource pass; no authored name
//! can collide. Resolve argument provenance after components are substituted.

use crate::ast::{Expr, Stmt};
use crate::visit::{AstFolder, walk_fold_expr};

use super::{FnTemplate, InstanceFnRegistry};

/// A plain string with its component argument's source base.
pub const ARGUMENT: &str = "\0resource_argument";
/// Resolve one media property using source/argument provenance.
pub const PATH: &str = "\0resource_path";
/// Resolve a single file from the project entry, ignoring argument provenance.
pub const PROJECT_PATH: &str = "\0project_resource_path";
/// Resolve a list of project files.
pub const LIST: &str = "\0resource_list";

pub(super) fn plain_argument(expr: &Expr) -> &Expr {
    if let Expr::Call(callee, fields) = expr
        && matches!(callee.as_ref(), Expr::Ident(name) if name == ARGUMENT)
        && let [_, value] = fields.as_slice()
    {
        return &value.value;
    }
    expr
}

pub(super) struct ResolveArguments;

impl ResolveArguments {
    pub(super) fn statements(&mut self, statements: &mut Vec<Stmt>) {
        *statements = self.fold_stmts(std::mem::take(statements));
    }

    pub(super) fn template(&mut self, template: &mut FnTemplate) {
        for param in &mut template.params {
            param.default = param.default.take().map(|expr| self.fold_expr(expr));
        }
        self.statements(&mut template.body);
    }

    pub(super) fn registry(&mut self, registry: &mut InstanceFnRegistry) {
        for template in registry.values_mut().flat_map(|methods| methods.values_mut()) {
            self.template(template);
        }
    }
}

impl AstFolder for ResolveArguments {
    fn fold_stmt(&mut self, statement: Stmt) -> Stmt {
        // These are lexical source templates, not yet expanded programs.
        match statement {
            Stmt::ComponentDef(..) => statement,
            _ => crate::visit::walk_fold_stmt(self, statement),
        }
    }

    fn fold_expr(&mut self, mut expr: Expr) -> Expr {
        if let Expr::Call(callee, arguments) = &mut expr
            && let Expr::Ident(name) = callee.as_ref()
        {
            if name == ARGUMENT
                && let [_, value] = arguments.as_mut_slice()
            {
                return std::mem::replace(&mut value.value, Expr::Unit);
            }
            if name == PATH
                && let [base, _, value] = arguments.as_mut_slice()
                && let Expr::Call(callee, fields) = &mut value.value
                && matches!(callee.as_ref(), Expr::Ident(name) if name == ARGUMENT)
                && let [origin, inner] = fields.as_mut_slice()
            {
                base.value = std::mem::replace(&mut origin.value, Expr::Unit);
                value.value = std::mem::replace(&mut inner.value, Expr::Unit);
            }
        }
        walk_fold_expr(self, expr)
    }
}
