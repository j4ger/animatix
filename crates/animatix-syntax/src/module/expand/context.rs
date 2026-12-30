use super::stmt::{expand_embedded_plans_in_stmts, expand_expr, has_embedded_plans};
use crate::ast::{Stmt, TypeAnnotation};
use crate::module::{ComponentEntry, FnTemplate, FunctionContext, Namespace};
use animatix_core::spatial::Domain;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) type ComponentScopeMap = HashMap<PathBuf, Arc<HashMap<String, ComponentEntry>>>;
pub(super) type TypeAliasScopeMap = HashMap<PathBuf, Arc<HashMap<String, TypeAnnotation>>>;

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
    component_scopes: Arc<ComponentScopeMap>,
    /// Per-source type alias maps used when normalizing enum comparisons in components.
    type_alias_scopes: Arc<TypeAliasScopeMap>,
    /// Fallback type aliases collected from bare statement slices (e.g. unit tests without module scopes).
    fallback_type_aliases: Arc<HashMap<String, TypeAnnotation>>,
    /// Recorded template origins for component instances expanded in the current scope.
    pub(super) component_origins: crate::module::ComponentOriginRegistry,
    /// Compiler-synthesized anonymous component labels (`__anon_<N>`), excluding user labels.
    pub(super) anon_component_labels: std::collections::HashSet<String>,
}

impl ExpansionCtx {
    pub(super) fn new() -> Self {
        Self {
            anon_counter: 0,
            depth: 0,
            domain: Domain::Canvas,
            active: Vec::new(),
            diagnostics: Vec::new(),
            component_scopes: Arc::new(HashMap::new()),
            type_alias_scopes: Arc::new(HashMap::new()),
            fallback_type_aliases: Arc::new(HashMap::new()),
            component_origins: HashMap::new(),
            anon_component_labels: std::collections::HashSet::new(),
        }
    }

    pub(super) fn with_scopes(
        component_scopes: Arc<ComponentScopeMap>,
        type_alias_scopes: Arc<TypeAliasScopeMap>,
    ) -> Self {
        Self {
            component_scopes,
            type_alias_scopes,
            ..Self::new()
        }
    }

    #[cfg(test)]
    pub(super) fn with_fallback_type_aliases(
        mut self,
        aliases: HashMap<String, TypeAnnotation>,
    ) -> Self {
        self.fallback_type_aliases = Arc::new(aliases);
        self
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

    pub(super) fn type_alias_scope(
        &self,
        path: &Path,
    ) -> Option<Arc<HashMap<String, TypeAnnotation>>> {
        self.type_alias_scopes.get(path).cloned().or_else(|| {
            (!self.fallback_type_aliases.is_empty())
                .then(|| Arc::clone(&self.fallback_type_aliases))
        })
    }

    /// Advance `anon_counter` past any user-authored `__anon_<N>` labels/idents
    /// in `statements` so synthesized anonymous labels never collide.
    pub(super) fn seed_anon_counter(&mut self, statements: &[Stmt]) {
        if let Some(max_seen) = max_existing_anon_index(statements) {
            self.anon_counter = self.anon_counter.max(max_seen.saturating_add(1));
        }
    }

    /// Generate a unique label for an anonymous component instance.
    pub(super) fn next_anon_label(&mut self) -> String {
        let label = format!("__anon_{}", self.anon_counter);
        self.anon_counter += 1;
        self.anon_component_labels.insert(label.clone());
        label
    }
}

fn note_anon_name(name: &str, max_seen: &mut Option<usize>) {
    if let Some(suffix) = name.strip_prefix("__anon_")
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
        && let Ok(idx) = suffix.parse::<usize>()
    {
        *max_seen = Some(max_seen.map_or(idx, |prev| prev.max(idx)));
    }
}

fn scan_anon_names_in_stmts(statements: &[Stmt], max_seen: &mut Option<usize>) {
    use crate::visit::AstVisitor;

    struct AnonNameScanner<'a> {
        max_seen: &'a mut Option<usize>,
    }

    impl<'ast> AstVisitor<'ast> for AnonNameScanner<'_> {
        fn visit_stmt(&mut self, stmt: &'ast Stmt) {
            match stmt {
                Stmt::ActorDecl { label, .. } => {
                    note_anon_name(label, self.max_seen);
                },
                Stmt::LetDecl { name, .. } => {
                    note_anon_name(name, self.max_seen);
                },
                _ => {},
            }
            crate::visit::walk_stmt(self, stmt);
        }

        fn visit_expr(&mut self, expr: &'ast crate::ast::Expr) {
            if let crate::ast::Expr::Ident(name) = expr {
                note_anon_name(name, self.max_seen);
            }
            crate::visit::walk_expr(self, expr);
        }
    }

    let mut scanner = AnonNameScanner { max_seen };
    for stmt in statements {
        scanner.visit_stmt(stmt);
    }
}

fn max_existing_anon_index(statements: &[Stmt]) -> Option<usize> {
    let mut max_seen = None;
    scan_anon_names_in_stmts(statements, &mut max_seen);
    max_seen
}

/// Expand module functions and values against the component scope at origin.
pub(in crate::module) fn expand_function_context(
    context: &FunctionContext,
    scopes: Arc<ComponentScopeMap>,
    type_aliases: Arc<TypeAliasScopeMap>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) -> FunctionContext {
    let mut expanded_templates: HashMap<(PathBuf, String), FnTemplate> = HashMap::new();
    for module in context.modules.values() {
        for (name, template) in &module.functions {
            let key = (template.definition_path.clone(), name.clone());
            expanded_templates.entry(key).or_insert_with(|| {
                let mut cloned = template.clone();
                expand_template(&mut cloned, &scopes, &type_aliases, diagnostics);
                cloned
            });
        }
    }

    let mut new_modules = HashMap::with_capacity(context.modules.len());
    for (path, module) in context.modules.iter() {
        let mut statements = if has_embedded_plans(&module.statements) {
            let mut ctx = ExpansionCtx::with_scopes(Arc::clone(&scopes), Arc::clone(&type_aliases));
            ctx.seed_anon_counter(&module.statements);
            let statements =
                expand_embedded_plans_in_stmts(&module.statements, &module.components, &mut ctx);
            diagnostics.extend(ctx.diagnostics);
            statements
        } else {
            module.statements.clone()
        };
        // Only module values have been expanded. Keep original declarations
        // and scene bodies available for later expansion with their own scope.
        use crate::visit::AstFolder;
        for statement in &mut statements {
            if let Stmt::LetDecl { value, .. } = statement
                && crate::module::resource_markers::has_markers_in_expr(value)
            {
                *value = crate::module::resource_markers::ResolveArguments
                    .fold_expr(std::mem::replace(value, crate::ast::Expr::Unit));
            }
        }
        let functions = resolve_expanded_templates(
            &module.functions,
            &mut expanded_templates,
            &scopes,
            &type_aliases,
            diagnostics,
        );
        let visible_functions = resolve_expanded_templates(
            &module.visible_functions,
            &mut expanded_templates,
            &scopes,
            &type_aliases,
            diagnostics,
        );
        let namespaces = module
            .namespaces
            .iter()
            .map(|(alias, namespace)| {
                let mut cloned = namespace.clone();
                expand_namespace(
                    &mut cloned,
                    &mut expanded_templates,
                    &scopes,
                    &type_aliases,
                    diagnostics,
                );
                (alias.clone(), cloned)
            })
            .collect();
        let mut visible_lets = module.visible_lets.clone();
        for value in visible_lets.values_mut() {
            if crate::module::resource_markers::has_markers_in_expr(value) {
                *value = crate::module::resource_markers::ResolveArguments
                    .fold_expr(std::mem::replace(value, crate::ast::Expr::Unit));
            }
        }
        new_modules.insert(
            path.clone(),
            crate::module::FunctionModule {
                statements,
                functions,
                visible_functions,
                visible_lets,
                namespaces,
                components: Arc::clone(&module.components),
                type_aliases: Arc::clone(&module.type_aliases),
            },
        );
    }

    let new_visible = resolve_expanded_templates(
        &context.visible,
        &mut expanded_templates,
        &scopes,
        &type_aliases,
        diagnostics,
    );

    FunctionContext {
        source_files: Arc::clone(&context.source_files),
        visible: Arc::new(new_visible),
        modules: Arc::new(new_modules),
        scene_paths: Arc::clone(&context.scene_paths),
    }
}

fn resolve_expanded_templates(
    templates: &HashMap<String, FnTemplate>,
    cache: &mut HashMap<(PathBuf, String), FnTemplate>,
    scopes: &Arc<ComponentScopeMap>,
    type_aliases: &Arc<TypeAliasScopeMap>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) -> HashMap<String, FnTemplate> {
    let mut resolved = HashMap::with_capacity(templates.len());
    for (name, template) in templates {
        let key = (template.definition_path.clone(), name.clone());
        let expanded = cache
            .entry(key)
            .or_insert_with(|| {
                let mut cloned = template.clone();
                expand_template(&mut cloned, scopes, type_aliases, diagnostics);
                cloned
            })
            .clone();
        resolved.insert(name.clone(), expanded);
    }
    resolved
}

fn expand_template(
    template: &mut FnTemplate,
    scopes: &Arc<ComponentScopeMap>,
    type_aliases: &Arc<TypeAliasScopeMap>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) {
    let Some(components) = scopes.get(&template.definition_path) else {
        return;
    };
    let mut ctx = ExpansionCtx::with_scopes(Arc::clone(scopes), Arc::clone(type_aliases));
    ctx.seed_anon_counter(&template.body);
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
    cache: &mut HashMap<(PathBuf, String), FnTemplate>,
    scopes: &Arc<ComponentScopeMap>,
    type_aliases: &Arc<TypeAliasScopeMap>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
) {
    if let Some(components) = scopes.get(&namespace.definition_path) {
        let mut ctx = ExpansionCtx::with_scopes(Arc::clone(scopes), Arc::clone(type_aliases));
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
    namespace.function_exports = resolve_expanded_templates(
        &namespace.function_exports,
        cache,
        scopes,
        type_aliases,
        diagnostics,
    );
    for nested in namespace.namespaces.values_mut() {
        expand_namespace(nested, cache, scopes, type_aliases, diagnostics);
    }
}

pub(crate) fn expand_statements_in_domain(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    scopes: Arc<ComponentScopeMap>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
    domain: Domain,
) -> crate::module::ExpandedProgram {
    expand_statements_in_domain_with_type_aliases(
        statements,
        components,
        scopes,
        Arc::new(HashMap::new()),
        diagnostics,
        domain,
    )
}

pub(crate) fn expand_statements_in_domain_with_type_aliases(
    statements: &[Stmt],
    components: &HashMap<String, ComponentEntry>,
    scopes: Arc<ComponentScopeMap>,
    type_aliases: Arc<TypeAliasScopeMap>,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
    domain: Domain,
) -> crate::module::ExpandedProgram {
    let mut ctx = ExpansionCtx::with_scopes(scopes, type_aliases);
    ctx.domain = domain;
    super::expand_statements_in_context(statements, components, ctx, diagnostics)
}
