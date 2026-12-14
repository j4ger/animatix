//! AST Visitor and Folder traits for uniform traversal and transformation.
//!
//! Provides [`self::AstVisitor`] for recursive read-only walks and [`self::AstFolder`]
//! for in-place or owned tree rewrites, preventing repetitive pattern-matching
//! boilerplate in syntax passes (e.g. module expansion, rewrites, typechecking,
//! and semantic linting).

mod folder;
mod visitor;

#[cfg(test)]
mod tests;

pub use folder::{AstFolder, walk_fold_expr, walk_fold_inline_item, walk_fold_stmt};
pub use visitor::{AstVisitor, walk_expr, walk_inline_item, walk_stmt, walk_target_segment};
