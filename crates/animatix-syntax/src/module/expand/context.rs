use super::stmt::{expand_embedded_plans_in_stmts, expand_expr, has_embedded_plans};
use crate::ast::Stmt;
use crate::module::{ComponentEntry, FnTemplate, FunctionContext, Namespace};
use animatix_core::spatial::Domain;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) type ComponentScopeMap = HashMap<PathBuf, Arc<HashMap<String, ComponentEntry>>>;

/// Maximum active component invocations before reporting a resource-limit error.
pub(super) const MAX_EXPANSION_DEPTH: usize = 64;

/// Mutable state threaded through the component expansion pipeline.
pub(super) struct ExpansionCtx {
    /// Monotonically increasing counter for generating unique anonymous labels.
    anon_counter: usize,
    /// Current active component invocation depth.
    pub(super) depth: usize,
    pub(super) domain: Domain,
    pub(super) active: Vec<(PathBuf, String, String)>,
    pub(super) diagnostics: Vec<crate::diagnostics::Diagnostic>,
    /// Per-source component maps used when expanding imported definitions.
    component_scopes: ComponentScopeMap,
}

impl ExpansionCtx {
    pub(super) fn new() -> Self {
        Self {
            anon_counter: 0,
            depth: 0,
            domain: Domain::Canvas,
            active: Vec::new(),
            diagnostics: Vec::new(),
            component_scopes: HashMap::new(),
        }
    }

    pub(super) fn with_component_scopes(component_scopes: ComponentScopeMap) -> Self {
        Self {
            component_scopes,
            ..Self::new()
        }
    }

    pub(super) fn in_domain<T>(&mut self, domain: Domain, f: impl FnOnce(&mut Self) -> T) -> T {
        let previous = std::mem::replace(&mut self.domain, domain);
        let result = f(self);
        self.domain = previous;
        result
    }

    pub(super) fn component_scope(
        &self,
        path: &Path,
    ) -> Option<Arc<HashMap<String, ComponentEntry>>> {
        self.component_scopes.get(path).cloned()
    }

    /// Generate a unique label for an anonymous component instance.
    pub(super) fn next_anon_label(&mut self) -> String {
        let label = format!("__anon_{}", self.anon_counter);
        self.anon_counter += 1;
        label
    }
}

/// Expand module functions and values against the component scope at origin.
pub(in crate::module) fn expand_function_context(
    context: &FunctionContext,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) -> FunctionContext {
    let scopes: ComponentScopeMap = context
        .modules
        .iter()
        .map(|(path, module)| (path.clone(), Arc::new(module.components.clone())))
        .collect();
    let mut expanded = context.clone();
    for module in Arc::make_mut(&mut expanded.modules).values_mut() {
        if has_embedded_plans(&module.statements) {
            let mut ctx = ExpansionCtx::with_component_scopes(scopes.clone());
            module.statements =
                expand_embedded_plans_in_stmts(&module.statements, &module.components, &mut ctx);
            diagnostics.extend(ctx.diagnostics);
        }
        // Only module values have been expanded. Keep original declarations
        // and scene bodies available for later expansion with their own scope.
        use crate::visit::AstFolder;
        for statement in &mut module.statements {
            if let Stmt::LetDecl { value, .. } = statement
                && crate::module::resource_markers::has_markers_in_expr(value)
            {
                *value = crate::module::resource_markers::ResolveArguments
                    .fold_expr(std::mem::replace(value, crate::ast::Expr::Unit));
            }
        }
        for template in module.functions.values_mut() {
            expand_template(template, &scopes, diagnostics);
        }
        for template in module.visible_functions.values_mut() {
            expand_template(template, &scopes, diagnostics);
        }
        for namespace in module.namespaces.values_mut() {
            expand_namespace(namespace, &scopes, diagnostics);
        }
    }
    for template in Arc::make_mut(&mut expanded.visible).values_mut() {
        expand_template(template, &scopes, diagnostics);
    }
    expanded
}

fn expand_template(
    template: &mut FnTemplate,
    scopes: &ComponentScopeMap,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) {
    let Some(components) = scopes.get(&template.definition_path) else {
        return;
    };
    let mut ctx = ExpansionCtx::with_component_scopes(scopes.clone());
    for param in &mut template.params {
        param.default = param.default.take().map(|expr| expand_expr(&expr, components, &mut ctx));
    }
    if has_embedded_plans(&template.body) {
        template.body = expand_embedded_plans_in_stmts(&template.body, components, &mut ctx);
    }
    diagnostics.extend(ctx.diagnostics);
    if crate::module::resource_markers::template_has_markers(template) {
        crate::module::resource_markers::ResolveArguments.template(template);
    }
}

fn expand_namespace(
    namespace: &mut Namespace,
    scopes: &ComponentScopeMap,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) {
    if let Some(components) = scopes.get(&namespace.definition_path) {
        let mut ctx = ExpansionCtx::with_component_scopes(scopes.clone());
        for export in namespace.exports.values_mut() {
            use crate::visit::AstFolder;
            if crate::module::resource_markers::has_markers_in_expr(export) {
                *export = crate::module::resource_markers::ResolveArguments
                    .fold_expr(expand_expr(export, components, &mut ctx));
            } else {
                *export = expand_expr(export, components, &mut ctx);
            }
        }
        diagnostics.extend(ctx.diagnostics);
    }
    for template in namespace.function_exports.values_mut() {
        expand_template(template, scopes, diagnostics);
    }
    for nested in namespace.namespaces.values_mut() {
        expand_namespace(nested, scopes, diagnostics);
    }
}

pub(crate) fn expand_statements_in_domain(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    scopes: &HashMap<PathBuf, HashMap<String, ComponentEntry>>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
    domain: Domain,
) -> crate::module::ExpandedProgram {
    let scopes = scopes
        .iter()
        .map(|(path, components)| (path.clone(), Arc::new(components.clone())))
        .collect();
    let mut ctx = ExpansionCtx::with_component_scopes(scopes);
    ctx.domain = domain;
    super::expand_statements_in_context(statements, components, ctx, diagnostics)
}
