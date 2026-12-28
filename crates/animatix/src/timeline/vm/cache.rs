//! Structural AST cache for [`CompiledProgram`], enabling //! for zero-relower GUI rebuilds when only source line numbers or comments change.

use std::sync::Arc;

use animatix_syntax::ast::{Expr, Property, Stmt};
use animatix_syntax::visit::{AstFolder, walk_fold_expr, walk_fold_stmt};

use super::isa::CompiledProgram;

/// Cached compiled VM program keyed by span-normalized AST structure and exact
/// IEEE-754 numeric literal bits.
#[derive(Clone)]
pub struct CompiledProgramCacheEntry {
    source: Vec<Stmt>,
    numbers: Vec<u64>,
    pub program: Arc<CompiledProgram>,
}

/// Structural AST cache for compiled VM programs.
#[derive(Default)]
pub struct CompiledProgramCache {
    entries: Vec<Arc<CompiledProgramCacheEntry>>,
}

impl CompiledProgramCache {
    /// Look up a cached program for `body` or compile and cache it via `compile`.
    pub fn get_or_compile<E>(
        &mut self,
        body: &[Stmt],
        compile: impl FnOnce(&[Stmt]) -> Result<CompiledProgram, E>,
    ) -> Result<Arc<CompiledProgram>, E> {
        let mut key = CacheKey::default();
        let source = key.fold_stmts(body.to_vec());
        if let Some(hit) = self
            .entries
            .iter()
            .find(|entry| entry.numbers == key.numbers && entry.source == source)
        {
            return Ok(Arc::clone(&hit.program));
        }
        let program = Arc::new(compile(body)?);
        self.entries.push(Arc::new(CompiledProgramCacheEntry {
            source,
            numbers: key.numbers,
            program: Arc::clone(&program),
        }));
        Ok(program)
    }

    /// Number of cached compiled programs.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the cache currently holds no compiled programs.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Default)]
struct CacheKey {
    numbers: Vec<u64>,
}

impl AstFolder for CacheKey {
    fn fold_stmts(&mut self, stmts: Vec<Stmt>) -> Vec<Stmt> {
        stmts
            .into_iter()
            .filter(|stmt| !matches!(stmt, Stmt::Comment(..)))
            .map(|stmt| self.fold_stmt(stmt))
            .collect()
    }

    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        let mut stmt = walk_fold_stmt(self, stmt);
        match &mut stmt {
            Stmt::Assignment {
                span, value_span, ..
            } => {
                *span = None;
                *value_span = None;
            },
            Stmt::ReactiveBinding {
                span, value_span, ..
            } => {
                *span = None;
                *value_span = None;
            },
            Stmt::LetDecl { span, .. }
            | Stmt::StateDecl { span, .. }
            | Stmt::ForLoop { span, .. }
            | Stmt::Conditional { span, .. }
            | Stmt::Match { span, .. }
            | Stmt::Return { span, .. }
            | Stmt::Block { span, .. }
            | Stmt::Expr { span, .. } => *span = None,
            _ => {},
        }
        stmt
    }

    fn fold_expr(&mut self, expr: Expr) -> Expr {
        let mut expr = walk_fold_expr(self, expr);
        match &mut expr {
            Expr::Num(value)
            | Expr::Percent(value)
            | Expr::Angle(value)
            | Expr::Duration(value) => {
                self.numbers.push(value.to_bits());
            },
            Expr::Call(_, args) => {
                for arg in args {
                    arg.byte_span = None;
                }
            },
            _ => {},
        }
        expr
    }

    fn fold_property(&mut self, property: Property) -> Property {
        Property::new(property.name, self.fold_expr(property.value))
    }
}
