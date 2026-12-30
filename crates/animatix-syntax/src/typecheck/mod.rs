//! Static type checker for Animatix.
//!
//! Validates component properties, unified callable argument contracts, strict
//! conditional branch and list homogeneity, bidirectional closure inference,
//! call-site monomorphization for non-pub module helpers, and `format(...)`
//! arguments, producing both diagnostics and a `TypedProgram` side-table.

mod assignment;
mod direct_assign;
mod env;
mod expr;
mod members;
mod property;
mod scope;
mod standard_callables;
mod stmt;
#[cfg(test)]
mod tests;
mod typed_program;

use std::collections::{HashMap, HashSet};

use crate::ast::Span;
use crate::typing::{Type, TypeEnv as TypedEnv};
use scope::ScopeJournal;
pub(super) use standard_callables::{CallableParamType, standard_callable_signature};
pub use typed_program::{
    MAX_MONOMORPHIZATIONS_PER_FN, MonomorphizedFn, TypedProgram, check_program_typed,
};

/// Type-checking environment.
pub struct TypeEnv<'a> {
    /// Component name → component definition.
    components: &'a HashMap<String, crate::module::ComponentEntry>,
    /// Module-scoped timeline functions: fn_name → template.
    module_fns: &'a HashMap<String, crate::module::FnTemplate>,
    /// Local functions discovered in checked statements (supports standalone `TypeEnv::new`).
    local_fns: HashMap<String, crate::module::FnTemplate>,
    /// Public functions exposed through namespace-qualified imports.
    namespace_fns: HashMap<String, crate::module::FnTemplate>,
    /// Extension callable contracts, keyed by qualified and visible names.
    callables: HashMap<String, animatix_core::callable::CallableDescriptor>,
    /// User-function aliases retain the original named/default parameter contract.
    function_aliases: HashMap<String, String>,
    /// Actor label → component type name (accumulated during AST walk).
    labels: HashMap<String, String>,
    /// Local variable, parameter, and loop binding names in scope (distinguishes
    /// `let x = 1; always { x = x + 1 }` from actor direct assignments).
    local_vars: HashSet<String>,
    /// Work-level input names declared in `config { inputs: { ... } }`.
    work_input_names: HashSet<String>,
    /// Read-only variable names exported from `evolve` blocks (`pub state`).
    readonly_vars: HashSet<String>,
    /// True while typechecking the step body of an `evolve` block.
    in_evolve: bool,
    /// State variable names declared at the top of the current `evolve` block.
    evolve_states: HashSet<String>,
    /// Symbol-aware type environment used for expression inference.
    typed: TypedEnv,
    /// Nesting depth while walking ordinary function bodies.
    function_depth: usize,
    /// Active undo journals for scoped statement walks.
    journals: Vec<ScopeJournal>,
    /// True when `typed.declared_actor_paths` was already populated from `SymbolTable`.
    has_declared_actor_paths: bool,
    /// Resolved expression types keyed by source span.
    expr_types: HashMap<Span, Type>,
    /// Resolved module-level symbol types keyed by symbol name.
    symbol_types: HashMap<String, Type>,
    /// Monomorphized instantiations of unannotated non-pub module functions.
    monomorphized_fns: HashMap<(String, Vec<Type>), MonomorphizedFn>,
    /// In-flight monomorphizations to guard against recursive cycles.
    monomorphizing: HashSet<(String, Vec<Type>)>,
    /// Set whenever a type error diagnostic or `Type::Error` is produced.
    has_errors: bool,
}
