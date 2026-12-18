use crate::typecheck::TypedProgram;

use super::LoadedProgram;

impl LoadedProgram {
    /// Run the static type checker on the program's statements.
    ///
    /// Returns diagnostics for any type errors or warnings found.
    pub fn typecheck(&mut self) -> Vec<crate::diagnostics::Diagnostic> {
        self.typecheck_with_callables(&[])
    }

    /// Type-check the program with host-provided callable contracts.
    ///
    /// Native extensions are not part of the built-in standard catalog, so
    /// hosts pass the descriptors available in their extension context here.
    pub fn typecheck_with_callables(
        &mut self,
        callables: &[animatix_core::callable::CallableDescriptor],
    ) -> Vec<crate::diagnostics::Diagnostic> {
        self.typecheck_program_typed(callables).0
    }

    /// Type-check the program with host-provided callable contracts and return
    /// both diagnostics and the resolved [`TypedProgram`] side-table.
    pub fn typecheck_program_typed(
        &mut self,
        callables: &[animatix_core::callable::CallableDescriptor],
    ) -> (Vec<crate::diagnostics::Diagnostic>, TypedProgram) {
        crate::typecheck::check_program_typed(self, callables)
    }

    /// Expand component instances and callable bodies atomically.
    ///
    /// Failure contains all structured diagnostics and no partial program.
    pub fn expand_components(&self) -> Result<super::ExpandedProgram, super::ExpansionError> {
        let mut diagnostics = Vec::new();
        let component_scopes: std::collections::HashMap<_, _> = self
            .function_context
            .modules
            .iter()
            .map(|(path, module)| (path.clone(), std::sync::Arc::clone(&module.components)))
            .collect();
        let component_scopes = std::sync::Arc::new(component_scopes);
        let mut expanded = super::expand::expand_statements_with_component_scopes(
            &self.statements,
            &self.components,
            std::sync::Arc::clone(&component_scopes),
            &mut diagnostics,
        );
        expanded.expanded_function_context = Some(super::expand::expand_function_context(
            &self.function_context,
            component_scopes,
            &mut diagnostics,
        ));
        super::expand::finish_expansion(expanded, diagnostics)
    }
}
