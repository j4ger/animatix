//! Side-table of resolved static types produced by the typechecker.

use std::collections::HashMap;

use crate::ast::Span;
use crate::diagnostics::Diagnostic;
use crate::typing::Type;

/// Maximum number of distinct call-site monomorphizations allowed per
/// unannotated non-pub module function.
pub const MAX_MONOMORPHIZATIONS_PER_FN: usize = 8;

/// A monomorphized instantiation of an unannotated non-pub module helper
/// function at a concrete call site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonomorphizedFn {
    /// Original function name.
    pub name: String,
    /// Concrete parameter types bound at the call site.
    pub param_types: Vec<Type>,
    /// Inferred concrete return type for this instantiation.
    pub return_type: Type,
}

/// Side-table of resolved static types produced by typechecking a program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypedProgram {
    /// Resolved expression types keyed by AST source span.
    pub expr_types: HashMap<Span, Type>,
    /// Resolved module-level symbol types keyed by symbol name.
    pub symbol_types: HashMap<String, Type>,
    /// Monomorphized instantiations of unannotated non-pub module functions,
    /// keyed by `(fn_name, concrete_arg_types)`.
    pub monomorphized_fns: HashMap<(String, Vec<Type>), MonomorphizedFn>,
    /// True if any type error diagnostic was emitted or `Type::Error` occurred.
    pub has_errors: bool,
}

/// Typecheck a loaded program and return both diagnostics and its resolved
/// [`TypedProgram`] side-table.
pub fn check_program_typed(
    program: &crate::module::LoadedProgram,
    callables: &[animatix_core::callable::CallableDescriptor],
) -> (Vec<Diagnostic>, TypedProgram) {
    let mut env = super::TypeEnv::new(&program.components, &program.module_fns);
    for callable in callables {
        env.register_callable(callable);
    }
    env.register_module_aliases(&program.namespaces);
    env.check_statements_typed(&program.statements)
}
