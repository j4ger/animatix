//! Final expansion pass: diagnostics gate and resource-marker resolution.

/// Complete expansion atomically; never hand partial statements to a host.
pub(in crate::module) fn finish_expansion(
    mut output: crate::module::ExpandedProgram,
    diagnostics: Vec<crate::diagnostics::Diagnostic>,
) -> Result<crate::module::ExpandedProgram, crate::module::ExpansionError> {
    // The same function can appear in several lexical/exported contexts.
    // Unlike generic BuildReport deduplication, preserve distinct source paths.
    let mut unique = Vec::new();
    for diagnostic in diagnostics {
        if !unique.contains(&diagnostic) {
            unique.push(diagnostic);
        }
    }
    if unique.is_empty() {
        let registry_has_markers = |registry: &crate::module::InstanceFnRegistry| {
            registry
                .values()
                .flat_map(|methods| methods.values())
                .any(super::super::resource_markers::template_has_markers)
        };
        let needs_resolution =
            super::super::resource_markers::has_markers_in_stmts(&output.statements)
                || registry_has_markers(&output.instance_methods)
                || output.scene_methods.values().any(registry_has_markers);
        if needs_resolution {
            let mut resolver = super::super::resource_markers::ResolveArguments;
            resolver.statements(&mut output.statements);
            resolver.registry(&mut output.instance_methods);
            for registry in output.scene_methods.values_mut() {
                resolver.registry(registry);
            }
        }
        Ok(output)
    } else {
        Err(crate::module::ExpansionError {
            diagnostics: unique,
        })
    }
}
