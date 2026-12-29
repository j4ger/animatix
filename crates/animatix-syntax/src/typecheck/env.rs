use std::collections::{HashMap, HashSet};

use crate::ast::Stmt;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typing::{self, TypeEnv as TypedEnv};

use super::TypeEnv;
use animatix_core::callable::CallableDescriptor;

#[derive(Default)]
struct FunctionCalls(HashSet<String>);

impl FunctionCalls {
    fn in_body(body: &[Stmt]) -> HashSet<String> {
        let mut calls = Self::default();
        for stmt in body {
            crate::visit::AstVisitor::visit_stmt(&mut calls, stmt);
        }
        calls.0
    }
}

impl<'ast> crate::visit::AstVisitor<'ast> for FunctionCalls {
    fn visit_expr(&mut self, expr: &'ast crate::ast::Expr) {
        if let crate::ast::Expr::Call(callee, _) = expr
            && let Some(name) = callee.callable_name()
        {
            self.0.insert(name);
        }
        crate::visit::walk_expr(self, expr);
    }
}

fn function_is_recursive(name: &str, graph: &HashMap<String, HashSet<String>>) -> bool {
    fn reaches_start(
        current: &str,
        start: &str,
        graph: &HashMap<String, HashSet<String>>,
        visited: &mut HashSet<String>,
    ) -> bool {
        for next in graph.get(current).into_iter().flatten() {
            if next == start {
                return true;
            }
            if graph.contains_key(next)
                && visited.insert(next.clone())
                && reaches_start(next, start, graph, visited)
            {
                return true;
            }
        }
        false
    }

    reaches_start(name, name, graph, &mut HashSet::from([name.to_string()]))
}

impl<'a> TypeEnv<'a> {
    /// Create a new type environment from a component registry and module actions.
    pub fn new(
        components: &'a HashMap<String, crate::module::ComponentEntry>,
        module_fns: &'a HashMap<String, crate::module::FnTemplate>,
    ) -> Self {
        Self::new_with_aliases(components, module_fns, &HashMap::new())
    }

    /// Create a new type environment pre-seeded with type aliases (e.g. from
    /// direct imports) before resolving component parameter annotations.
    pub fn new_with_aliases(
        components: &'a HashMap<String, crate::module::ComponentEntry>,
        module_fns: &'a HashMap<String, crate::module::FnTemplate>,
        type_aliases: &HashMap<String, crate::ast::TypeAnnotation>,
    ) -> Self {
        let mut typed = TypedEnv::with_stdlib();
        for (name, annotation) in type_aliases {
            typed.register_alias(name, annotation);
        }
        for (name, entry) in components {
            let mut signature = crate::symbol_table::component_signature(
                entry.definition.params.iter().map(|param| {
                    (param.name.as_str(), param.param_type.as_ref(), param.default.as_ref())
                }),
                &mut |default| Some(typing::infer_expr_type(default, &typed)),
            );
            signature.members =
                crate::symbol_table::declared_actor_members(&entry.definition.body, &|ty| {
                    components.contains_key(ty)
                });
            typed.register_component(name, signature);
        }
        Self {
            components,
            module_fns,
            local_fns: HashMap::new(),
            namespace_fns: HashMap::new(),
            callables: HashMap::new(),
            function_aliases: HashMap::new(),
            labels: HashMap::new(),
            local_vars: HashSet::new(),
            work_input_names: HashSet::new(),
            readonly_vars: HashSet::new(),
            in_evolve: false,
            evolve_states: HashSet::new(),
            typed,
            function_depth: 0,
            journals: Vec::new(),
            has_declared_actor_paths: false,
            expr_types: HashMap::new(),
            symbol_types: HashMap::new(),
            monomorphized_fns: HashMap::new(),
            monomorphizing: HashSet::new(),
            has_errors: false,
        }
    }

    /// Record a resolved expression type in the side-table if a span is present,
    /// marking `has_errors` when `Type::Error` is observed.
    pub(super) fn record_expr_type(&mut self, span: Option<crate::ast::Span>, ty: typing::Type) {
        if ty == typing::Type::Error {
            self.has_errors = true;
        }
        if let Some(span) = span {
            self.expr_types.insert(span, ty);
        }
    }

    /// Record a resolved symbol type in the side-table.
    pub(super) fn record_symbol_type(&mut self, name: impl Into<String>, ty: typing::Type) {
        if ty == typing::Type::Error {
            self.has_errors = true;
        }
        if self.function_depth == 0 {
            self.symbol_types.insert(name.into(), ty);
        }
    }

    /// Look up a user function template across module, local, and namespace registries.
    pub(super) fn lookup_fn_template(&self, name: &str) -> Option<&crate::module::FnTemplate> {
        self.module_fns
            .get(name)
            .or_else(|| self.local_fns.get(name))
            .or_else(|| self.namespace_fns.get(name))
    }

    /// Use the authored actor placement and imported bindings collected by the declaration pass.
    pub fn register_actor_placement(&mut self, symbols: &crate::symbol_table::SymbolTable) {
        self.typed.endpoint_types = symbols.endpoint_types.clone();
        self.typed.declared_actor_paths = symbols.declared_actor_paths.clone();
        for (name, info) in &symbols.labels {
            if info.is_pub
                && info.line == 0
                && info.col == 0
                && matches!(info.kind, crate::symbol_table::LabelKind::Let)
                && let Some(ty) = &info.inferred_type
            {
                self.typed.bind(name, ty.clone());
            }
        }
        for (alias, namespace) in &symbols.namespaces {
            self.typed.register_namespace(
                alias,
                crate::symbol_table::namespace_type_from_symbols(namespace),
            );
        }
        self.has_declared_actor_paths = true;
    }

    /// Register type aliases exported by aliased module imports.
    pub fn register_module_aliases(
        &mut self,
        namespaces: &HashMap<String, crate::module::Namespace>,
    ) {
        fn register_ns(
            prefix: &str,
            ns: &crate::module::Namespace,
            typed: &mut TypedEnv,
            functions: &mut HashMap<String, crate::module::FnTemplate>,
        ) {
            for (name, annotation) in &ns.type_exports {
                typed.register_alias(&format!("{prefix}::{name}"), annotation);
            }
            for (name, template) in &ns.function_exports {
                functions.insert(format!("{prefix}::{name}"), template.clone());
            }
            for (name, nested) in &ns.namespaces {
                register_ns(&format!("{prefix}::{name}"), nested, typed, functions);
            }
        }
        for (alias, ns) in namespaces {
            register_ns(alias, ns, &mut self.typed, &mut self.namespace_fns);
        }
    }

    /// Register a callable contract from an extension manifest.
    pub fn register_callable(&mut self, descriptor: &CallableDescriptor) {
        self.callables.insert(descriptor.qualified_name(), descriptor.clone());
        self.callables.insert(descriptor.name.clone(), descriptor.clone());
        let function = typing::Type::Function {
            params: descriptor
                .params
                .iter()
                .map(|param| typing::Type::from_callable_type(&param.ty))
                .collect(),
            ret: Box::new(typing::Type::from_callable_type(&descriptor.return_type)),
        };
        self.typed.register_function(&descriptor.qualified_name(), function.clone());
        self.typed.register_function(&descriptor.name, function);
    }

    /// Register function signatures before checking bodies so forward calls
    /// and inferred return values have a stable type.
    fn register_function_signatures(&mut self, stmts: &[Stmt], diagnostics: &mut Vec<Diagnostic>) {
        let has_local_fns = has_fn_decl(stmts);
        if self.module_fns.is_empty()
            && self.namespace_fns.is_empty()
            && self.components.values().all(|component| component.methods.is_empty())
            && !has_local_fns
        {
            return;
        }
        let mut templates = if has_local_fns {
            let collected = crate::module::ModuleGraph::collect_module_fns(stmts);
            self.local_fns = collected.clone();
            collected
        } else {
            HashMap::new()
        };
        templates.extend(self.module_fns.clone());
        templates.extend(self.namespace_fns.clone());
        for (component_name, component) in self.components {
            for (method_name, method) in &component.methods {
                templates.insert(format!("{component_name}.{method_name}"), method.clone());
            }
        }

        let call_graph = templates
            .iter()
            .map(|(name, template)| (name.clone(), FunctionCalls::in_body(&template.body)))
            .collect::<HashMap<_, _>>();
        for (name, template) in &templates {
            if template.return_type.is_none() && function_is_recursive(name, &call_graph) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::RecursiveFunctionNeedsAnnotation,
                        DiagnosticPhase::Build,
                        format!("Recursive function '{name}' must declare its return type"),
                    )
                    .with_ast_span(template.span)
                    .with_subject(name.clone()),
                );
            }
        }

        for (name, template) in &templates {
            let return_type = template
                .return_type
                .as_ref()
                .map(|annotation| self.typed.resolve_annotation(annotation))
                .unwrap_or(typing::Type::Any);
            let signature = self.template_signature(&template.params, return_type);
            self.typed.register_function(name, signature.clone());
            self.symbol_types.insert(name.clone(), signature);
        }

        for _ in 0..templates.len().max(1) {
            let mut changed = false;
            for (name, template) in &templates {
                if template.return_type.is_some() {
                    continue;
                }
                let inferred = self.infer_template_result(template);
                if inferred == typing::Type::Any {
                    continue;
                }
                if self.typed.function_return_type(name).as_ref() != Some(&inferred) {
                    let signature = self.template_signature(&template.params, inferred);
                    self.typed.register_function(name, signature.clone());
                    self.symbol_types.insert(name.clone(), signature);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn template_signature(
        &mut self,
        params: &[crate::ast::ParamDef],
        return_type: typing::Type,
    ) -> typing::Type {
        self.typed.push_scope();
        let mut param_types = Vec::with_capacity(params.len());
        for param in params {
            let ty = param
                .param_type
                .as_ref()
                .map(|annotation| self.typed.resolve_annotation(annotation))
                .or_else(|| {
                    param.default.as_ref().map(|value| typing::infer_expr_type(value, &self.typed))
                })
                .unwrap_or(typing::Type::Any);
            self.typed.bind(&param.name, ty.clone());
            param_types.push(ty);
        }
        self.typed.pop_scope();
        typing::Type::Function {
            params: param_types,
            ret: Box::new(return_type),
        }
    }

    fn infer_template_result(&mut self, template: &crate::module::FnTemplate) -> typing::Type {
        self.typed.push_scope();
        for param in &template.params {
            let ty = param
                .param_type
                .as_ref()
                .map(|annotation| self.typed.resolve_annotation(annotation))
                .or_else(|| {
                    param.default.as_ref().map(|value| typing::infer_expr_type(value, &self.typed))
                })
                .unwrap_or(typing::Type::Any);
            self.typed.bind(&param.name, ty);
        }
        let result = super::stmt::infer_function_result(&template.body, &self.typed).0;
        self.typed.pop_scope();
        result
    }

    /// Check all statements in a program, returning any type errors.
    ///
    /// Two passes only: a top-level alias pre-registration (so forward alias
    /// references resolve) and one recursive check. Unknown-alias warnings are
    /// collected separately and emitted first, preserving the diagnostic order
    /// the previous three-loop implementation produced.
    pub fn check_statements(&mut self, stmts: &[Stmt]) -> Vec<Diagnostic> {
        self.check_statements_typed(stmts).0
    }

    /// Check all statements in a program, returning diagnostics and the
    /// resolved [`super::TypedProgram`] side-table.
    pub fn check_statements_typed(
        &mut self,
        stmts: &[Stmt],
    ) -> (Vec<Diagnostic>, super::TypedProgram) {
        if !self.has_declared_actor_paths {
            self.typed.declared_actor_paths =
                crate::symbol_table::declared_actor_members(stmts, &|ty| {
                    self.components.contains_key(ty)
                });
        }
        let mut function_diagnostics = Vec::new();
        self.register_function_signatures(stmts, &mut function_diagnostics);
        for stmt in stmts {
            if let Stmt::TypeAlias {
                name, annotation, ..
            } = stmt
            {
                self.typed.register_alias(name, annotation);
            }
        }
        let mut alias_diagnostics = Vec::new();
        let mut diagnostics = function_diagnostics;
        for stmt in stmts {
            if let Stmt::TypeAlias {
                name,
                annotation,
                span,
                is_pub: _,
            } = stmt
                && let Some(alias) = self.typed.unresolved_alias(annotation)
            {
                alias_diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::UnknownTypeAlias,
                        DiagnosticPhase::Build,
                        format!("Type alias '{name}' references unknown type alias '{alias}'"),
                    )
                    .with_ast_span(*span)
                    .with_subject(alias),
                );
            }
            self.check_stmt(stmt, &mut diagnostics);
        }
        alias_diagnostics.extend(diagnostics);
        let has_errors = self.has_errors || alias_diagnostics.iter().any(Diagnostic::is_error);
        let typed_program = super::TypedProgram {
            expr_types: self.expr_types.clone(),
            symbol_types: self.symbol_types.clone(),
            monomorphized_fns: self.monomorphized_fns.clone(),
            has_errors,
        };
        (alias_diagnostics, typed_program)
    }
}

fn has_fn_decl(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        Stmt::FnDecl { .. } => true,
        Stmt::Keyframe { body, .. }
        | Stmt::RelativeKeyframe { body, .. }
        | Stmt::RelativeEndKeyframe { body, .. }
        | Stmt::Sequence { body, .. }
        | Stmt::Stagger { body, .. }
        | Stmt::Always { body, .. }
        | Stmt::ForLoop { body, .. }
        | Stmt::Block { body, .. }
        | Stmt::Scene { body, .. } => has_fn_decl(body),
        Stmt::Conditional {
            then_branch,
            else_branch,
            ..
        } => has_fn_decl(then_branch) || else_branch.as_deref().is_some_and(has_fn_decl),
        _ => false,
    })
}
