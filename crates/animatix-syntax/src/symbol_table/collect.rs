use super::*;
use animatix_core::spatial::{Domain, SpatialRole, role_for_type};

struct ExprPlanCollector<'a> {
    table: &'a mut SymbolTable,
    component_depth: usize,
    collect_env: &'a mut typing::TypeEnv,
}

impl<'ast> crate::visit::AstVisitor<'ast> for ExprPlanCollector<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Timeline(plan) | Expr::Sequence(plan) | Expr::Stagger { plan, .. } => {
                self.table
                    .collect_body(&plan.statements, self.component_depth, self.collect_env);
            },
            _ => crate::visit::walk_expr(self, expr),
        }
    }
}

fn bind_in_collect_env(env: &mut typing::TypeEnv, name: &str, ty: &typing::Type) {
    match ty {
        typing::Type::Component(component) => env.declare_component_instance(name, component),
        typing::Type::Actor(actor_ty) => env.declare_actor(name, actor_ty),
        _ => env.bind(name, ty.clone()),
    }
}

impl SymbolTable {
    /// Build a symbol table for one parsed AST.
    ///
    /// Declaration pass only: it records labels, components, scenes, imports,
    /// and aliases. References are resolved by [`Self::collect_references`];
    /// [`Self::build`] runs both passes.
    pub fn build_from_ast(stmts: &[Stmt]) -> Self {
        let mut table = Self {
            include_builtins: true,
            ..Default::default()
        };

        let mut collect_env = typing::TypeEnv::with_stdlib();
        for stmt in stmts {
            table.collect_stmt(stmt, 0, &mut collect_env);
        }

        table.declared_actor_paths =
            declared_actor_members(stmts, &|ty| table.components.contains_key(ty));
        table
    }

    /// Register a label that names an actor instance.
    ///
    /// Actor declarations and labeled inline children (`pix: Pixelate`) agree
    /// on every field except the ones they pass here; keeping the `LabelInfo`
    /// shape in one place is what stopped the two collection sites from
    /// drifting apart.
    pub(super) fn register_actor_like(
        &mut self,
        label: &str,
        ty: Option<String>,
        span: Option<Span>,
        inferred_type: Option<typing::Type>,
        is_pub: bool,
        plot_params: Vec<String>,
    ) {
        if label == "_" {
            return;
        }
        self.labels.insert(
            label.to_string(),
            LabelInfo {
                name: label.to_string(),
                kind: LabelKind::Actor,
                line: 0,
                col: 0,
                span,
                ty,
                inferred_type,
                is_pub,
                plot_params,
            },
        );
    }

    fn collect_stmt(
        &mut self,
        stmt: &Stmt,
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        match stmt {
            Stmt::LetDecl {
                is_pub,
                name,
                value,
                span,
                ..
            } => {
                self.collect_let_decl(*is_pub, name, value, *span, collect_env);
                self.collect_expr_plans(value, component_depth, collect_env);
            },
            Stmt::StateDecl {
                is_pub,
                name,
                value,
                span,
            } => {
                self.collect_state_decl(*is_pub, name, value, *span, component_depth, collect_env);
            },
            Stmt::Evolve { body, .. } => {
                self.collect_evolve_block(body, component_depth, collect_env);
            },
            Stmt::Expr { expr, .. } => self.collect_expr_plans(expr, component_depth, collect_env),
            Stmt::Return {
                value: Some(expr), ..
            } => self.collect_expr_plans(expr, component_depth, collect_env),

            Stmt::ActorDecl {
                is_pub,
                label,
                array_index,
                ty,
                positional_args,
                span,
                children,
                props,
                ..
            } => {
                self.collect_actor_decl(
                    *is_pub,
                    label,
                    array_index.is_some(),
                    ty,
                    positional_args,
                    *span,
                    children,
                    props,
                    component_depth,
                    collect_env,
                );
            },

            Stmt::ComponentDef(def, span) => {
                self.collect_component_def(def, *span, component_depth, collect_env);
            },

            Stmt::FnDecl {
                is_pub,
                name,
                params,
                return_type,
                body,
                span,
            } => {
                self.function_defs.insert(
                    name.clone(),
                    FunctionInfo {
                        name: name.clone(),
                        params: params.clone(),
                        return_type: return_type.clone(),
                        span: *span,
                        is_pub: *is_pub,
                    },
                );
                self.collect_fn_decl(*is_pub, name, params, body, component_depth, collect_env);
            },

            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                span,
                ..
            } => {
                self.collect_for_loop(
                    var,
                    index_var,
                    iterable,
                    body,
                    *span,
                    component_depth,
                    collect_env,
                );
            },

            // Recurse into blocks
            Stmt::Keyframe { body, .. }
            | Stmt::RelativeKeyframe { body, .. }
            | Stmt::RelativeEndKeyframe { body, .. }
            | Stmt::Sequence { body, .. }
            | Stmt::Stagger { body, .. }
            | Stmt::Always { body, .. } => {
                self.collect_body(body, component_depth, collect_env);
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                self.collect_body(then_branch, component_depth, collect_env);
                if let Some(else_stmts) = else_branch {
                    self.collect_body(else_stmts, component_depth, collect_env);
                }
            },
            Stmt::Match { arms, .. } => {
                for (_, body) in arms {
                    self.collect_body(body, component_depth, collect_env);
                }
            },

            Stmt::Scene {
                name, span, body, ..
            } => {
                self.collect_scene(name, *span, body, component_depth, collect_env);
            },

            Stmt::Play { .. } => {
                // No new symbols to declare, but we could track play references here.
            },

            Stmt::Import {
                path, alias, span, ..
            } => {
                self.imports.push(ImportInfo {
                    path: path.clone(),
                    alias: alias.clone(),
                    span: *span,
                });
            },

            Stmt::TypeAlias {
                is_pub: true,
                name,
                annotation,
                ..
            } => {
                self.type_aliases.insert(name.clone(), annotation.clone());
            },

            Stmt::Config { settings, span } => {
                for setting in settings {
                    if setting.name == "inputs" {
                        let mut ignored = Vec::new();
                        for decl in crate::work_inputs::parse_work_input_decls(
                            &setting.value,
                            true,
                            "inputs",
                            &mut ignored,
                        ) {
                            let inferred = decl.static_type();
                            bind_in_collect_env(collect_env, &decl.name, &inferred);
                            self.labels.entry(decl.name.clone()).or_insert(LabelInfo {
                                name: decl.name,
                                kind: LabelKind::Let,
                                line: span.map_or(0, |s| s.start_line),
                                col: span.map_or(0, |s| s.start_col),
                                span: *span,
                                ty: None,
                                inferred_type: Some(inferred),
                                is_pub: true,
                                plot_params: Vec::new(),
                            });
                        }
                    }
                }
            },

            // Actions, assignments, etc. — no symbols to extract
            _ => {},
        }
    }

    /// Register a `let` binding with its inferred type.
    fn collect_state_decl(
        &mut self,
        is_pub: bool,
        name: &str,
        value: &Expr,
        span: Option<Span>,
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        let inferred = typing::infer_expr_type(value, collect_env);
        bind_in_collect_env(collect_env, name, &inferred);
        if is_pub {
            self.labels.insert(
                name.to_string(),
                LabelInfo {
                    name: name.to_string(),
                    kind: LabelKind::State,
                    line: 0,
                    col: 0,
                    span,
                    ty: None,
                    inferred_type: Some(inferred),
                    is_pub: true,
                    plot_params: Vec::new(),
                },
            );
            if component_depth > 0 {
                self.component_internal_labels.insert(name.to_string());
            }
        }
    }

    fn collect_evolve_block(
        &mut self,
        body: &[Stmt],
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        let mut inner_env = collect_env.clone();
        for stmt in body {
            if let Stmt::StateDecl {
                is_pub,
                name,
                value,
                span,
            } = stmt
            {
                let inferred = typing::infer_expr_type(value, &inner_env);
                bind_in_collect_env(&mut inner_env, name, &inferred);
                if *is_pub {
                    bind_in_collect_env(collect_env, name, &inferred);
                    collect_env.declare_state_signal(name, inferred.clone());
                    self.labels.insert(
                        name.to_string(),
                        LabelInfo {
                            name: name.to_string(),
                            kind: LabelKind::State,
                            line: 0,
                            col: 0,
                            span: *span,
                            ty: None,
                            inferred_type: Some(inferred),
                            is_pub: true,
                            plot_params: Vec::new(),
                        },
                    );
                    if component_depth > 0 {
                        self.component_internal_labels.insert(name.to_string());
                    }
                }
            }
        }
    }

    fn collect_let_decl(
        &mut self,
        is_pub: bool,
        name: &str,
        value: &Expr,
        span: Option<Span>,
        collect_env: &mut typing::TypeEnv,
    ) {
        let inferred = typing::infer_expr_type(value, collect_env);
        bind_in_collect_env(collect_env, name, &inferred);
        self.labels.insert(
            name.to_string(),
            LabelInfo {
                name: name.to_string(),
                kind: LabelKind::Let,
                line: 0,
                col: 0,
                span,
                ty: None,
                inferred_type: Some(inferred),
                is_pub,
                plot_params: Vec::new(),
            },
        );
    }

    /// Register an actor declaration, its array/component membership, and children.
    fn collect_actor_decl(
        &mut self,
        is_pub: bool,
        label: &str,
        has_array_index: bool,
        ty: &str,
        positional_args: &[PositionalArg],
        span: Option<Span>,
        children: &[InlineItem],
        props: &[Property],
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        let (resolved_props, _) = crate::positional::resolve_actor_positional_args(
            ty,
            positional_args,
            props,
            None,
            label,
            span,
            crate::diagnostics::DiagnosticPhase::Parse,
        );
        let plot_params = crate::semantic_diagnostics::plot_runtime_params(ty, &resolved_props);
        let inferred = if self.components.contains_key(ty) {
            collect_env.declare_component_instance(label, ty);
            typing::Type::Component(ty.to_string())
        } else {
            collect_env.declare_actor(label, ty);
            typing::Type::Actor(ty.to_string())
        };
        self.register_actor_like(
            label,
            Some(ty.to_string()),
            span,
            Some(inferred),
            is_pub,
            plot_params,
        );
        if component_depth > 0 {
            // The actor is part of a component template, not a scene:
            // leave it out of unused-label reporting in the file that
            // instantiates the component.
            self.component_internal_labels.insert(label.to_string());
        }
        if has_array_index {
            self.array_labels.insert(label.to_string());
        }
        let domain = (component_depth == 0).then_some(Domain::Canvas);
        let role = role_for_type(ty);
        self.endpoint_types.register(&[], label, role, domain);
        collect_env.endpoint_types.register(&[], label, role, domain);
        let mut path = vec![label.to_owned()];
        for child in children {
            self.collect_inline_declarations(
                child,
                component_depth,
                role.child_domain().or(domain),
                role,
                &mut path,
                collect_env,
            );
        }
    }

    /// Register a component definition and recurse into its template body.
    fn collect_component_def(
        &mut self,
        def: &ComponentDef,
        span: Option<Span>,
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        self.extra_types.insert(def.name.clone());
        self.component_defs.insert(def.name.clone(), def.clone());
        let body_members =
            declared_actor_members(&def.body, &|ty| self.components.contains_key(ty));
        let mut public_props = Vec::new();
        let mut default_prop = None;
        for stmt in &def.body {
            if let Stmt::PublicProp {
                is_default,
                target,
                property,
                alias,
                ..
            } = stmt
            {
                let rel_target: Vec<String> = target
                    .iter()
                    .map(|seg| seg.label_str().to_string())
                    .skip_while(|seg| seg == "self")
                    .collect();
                let export_name = alias.clone().unwrap_or_else(|| property.clone());
                let resolved_ty = body_members.get(&rel_target.join(".")).and_then(|member_ty| {
                    let inner = match member_ty {
                        typing::Type::List(elem) => elem.as_ref(),
                        other => other,
                    };
                    match inner {
                        typing::Type::Actor(actor_ty) => typing::property_type(actor_ty, property),
                        typing::Type::Component(comp_ty) => self
                            .components
                            .get(comp_ty)
                            .and_then(|c| {
                                c.public_props
                                    .iter()
                                    .find(|p| p.export_name == *property)
                                    .and_then(|p| p.ty.clone())
                            })
                            .or_else(|| typing::property_type("Group", property)),
                        _ => None,
                    }
                });
                let info = PublicPropInfo {
                    export_name,
                    target: rel_target,
                    property: property.clone(),
                    is_default: *is_default,
                    ty: resolved_ty,
                };
                if *is_default && default_prop.is_none() {
                    default_prop = Some(info.clone());
                }
                public_props.push(info);
            }
        }
        let mut signature = component_signature(
            def.params.iter().map(|p| (p.name.as_str(), p.param_type.as_ref(), None)),
            &mut |_default| None,
        );
        signature.members = body_members;
        collect_env.register_component(&def.name, signature);
        self.components.insert(
            def.name.clone(),
            ComponentInfo {
                name: def.name.clone(),
                params: def
                    .params
                    .iter()
                    .map(|p| ParamInfo {
                        name: p.name.clone(),
                        param_type: p.param_type.clone(),
                        default: p.default.as_ref().map(crate::diag_format::format_expr),
                    })
                    .collect(),
                public_props,
                default_prop,
                line: 0,
                col: 0,
                span,
                is_pub: def.is_pub,
            },
        );

        // Recurse into the component body. Labels declared inside a
        // template are internal to it, so tracking the depth here keeps
        // the single declaration walk sufficient — no second pass over
        // component bodies is needed.
        for stmt in &def.body {
            self.collect_stmt(stmt, component_depth + 1, collect_env);
        }
    }

    /// Register a function name, its parameters, `self`, and its body labels.
    fn collect_fn_decl(
        &mut self,
        is_pub: bool,
        name: &str,
        params: &[ParamDef],
        body: &[Stmt],
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        self.has_local_fn_decls = true;
        self.extra_functions.insert(name.to_string());
        if is_pub {
            self.pub_functions.insert(name.to_string());
        }
        // Function parameters and `self` are valid labels inside the
        // function body.
        for param in params {
            let param_ty = param
                .param_type
                .as_ref()
                .map(|annotation| self.typed_resolve_annotation(annotation))
                .or_else(|| {
                    param.default.as_ref().map(|value| {
                        typing::infer_expr_type(value, &typing::TypeEnv::with_stdlib())
                    })
                });
            if let Some(ref ty) = param_ty {
                bind_in_collect_env(collect_env, &param.name, ty);
            }
            self.labels.insert(
                param.name.clone(),
                LabelInfo {
                    name: param.name.clone(),
                    kind: LabelKind::For,
                    line: 0,
                    col: 0,
                    span: None,
                    ty: None,
                    inferred_type: param_ty,
                    is_pub: false,
                    plot_params: Vec::new(),
                },
            );
        }
        // `self` is implicitly available inside timeline functions
        // when invoked target-style.
        self.labels.insert(
            "self".to_string(),
            LabelInfo {
                name: "self".to_string(),
                kind: LabelKind::Actor,
                line: 0,
                col: 0,
                span: None,
                ty: None,
                inferred_type: None,
                is_pub: false,
                plot_params: Vec::new(),
            },
        );
        for stmt in body {
            self.collect_stmt(stmt, component_depth, collect_env);
        }
    }

    /// Register a `for` loop's variables (with inferred element types) and body.
    fn collect_for_loop(
        &mut self,
        var: &LoopPattern,
        index_var: &Option<String>,
        iterable: &Expr,
        body: &[Stmt],
        span: Option<Span>,
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        let var_names: Vec<String> = match var {
            LoopPattern::Single(name) => vec![name.clone()],
            LoopPattern::Tuple(names) => names.clone(),
        };
        // Infer loop-variable types from the iterable so destructured
        // variables resolve (e.g. `for (x, y), i in {(900,320), ...}`).
        let iterable_ty = typing::infer_expr_type(iterable, collect_env);
        let element_types: Vec<typing::Type> = match &iterable_ty {
            typing::Type::List(element) => match element.as_ref() {
                typing::Type::Vec2
                | typing::Type::Vec3
                | typing::Type::Vec4
                | typing::Type::Color => {
                    vec![typing::Type::Num; var_names.len()]
                },
                typing::Type::Tuple(types) => types.clone(),
                other => vec![(*other).clone(); var_names.len()],
            },
            _ => vec![typing::Type::Any; var_names.len()],
        };
        for (index, name) in var_names.iter().enumerate() {
            let elem_ty = element_types.get(index).cloned();
            if let Some(ref ty) = elem_ty {
                bind_in_collect_env(collect_env, name, ty);
            }
            self.labels.insert(
                name.clone(),
                LabelInfo {
                    name: name.clone(),
                    kind: LabelKind::For,
                    line: 0,
                    col: 0,
                    span,
                    ty: None,
                    inferred_type: elem_ty,
                    is_pub: false,
                    plot_params: Vec::new(),
                },
            );
        }

        if let Some(iv) = index_var {
            self.labels.insert(
                iv.clone(),
                LabelInfo {
                    name: iv.clone(),
                    kind: LabelKind::For,
                    line: 0,
                    col: 0,
                    span,
                    ty: None,
                    inferred_type: None,
                    is_pub: false,
                    plot_params: Vec::new(),
                },
            );
        }

        for stmt in body {
            self.collect_stmt(stmt, component_depth, collect_env);
        }
    }

    /// Walk a body-bearing variant's statements in source order.
    fn collect_body(
        &mut self,
        body: &[Stmt],
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        for stmt in body {
            self.collect_stmt(stmt, component_depth, collect_env);
        }
    }

    fn collect_expr_plans(
        &mut self,
        expr: &Expr,
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        let mut visitor = ExprPlanCollector {
            table: self,
            component_depth,
            collect_env,
        };
        crate::visit::AstVisitor::visit_expr(&mut visitor, expr);
    }

    /// Register a scene and recurse into its body.
    fn collect_scene(
        &mut self,
        name: &str,
        span: Option<Span>,
        body: &[Stmt],
        component_depth: usize,
        collect_env: &mut typing::TypeEnv,
    ) {
        self.scenes.insert(
            name.to_string(),
            SceneInfo {
                name: name.to_string(),
                line: 0,
                col: 0,
                span,
            },
        );
        // Recurse into scene body
        for s in body {
            self.collect_stmt(s, component_depth, collect_env);
        }
    }

    /// Register the labels owned by an inline item tree.
    ///
    /// The reference half of the same tree is walked by
    /// [`Self::collect_inline_references`] in the reference pass.
    fn collect_inline_declarations(
        &mut self,
        item: &InlineItem,
        component_depth: usize,
        domain: Option<Domain>,
        owner: SpatialRole,
        path: &mut Vec<String>,
        collect_env: &mut typing::TypeEnv,
    ) {
        match item {
            InlineItem::Labeled {
                label,
                array_index,
                ty,
                children,
                ..
            } => {
                if self.components.contains_key(ty) {
                    collect_env.declare_component_instance(label, ty);
                } else {
                    collect_env.declare_actor(label, ty);
                }
                self.register_actor_like(label, Some(ty.clone()), None, None, false, Vec::new());
                if component_depth > 0 {
                    self.component_internal_labels.insert(label.clone());
                }
                // Declared types of inline children feed effect-stage
                // validation; consumers gate on `is_effect_type`, so recording
                // every label here is inert for non-effect children.
                self.inline_child_types.insert(label.clone(), ty.clone());
                if array_index.is_some() {
                    self.array_labels.insert(label.clone());
                }
                let role = role_for_type(ty);
                self.endpoint_types.register(path, label, role, domain);
                collect_env.endpoint_types.register(path, label, role, domain);
                path.push(label.clone());
                for child in children {
                    self.collect_inline_declarations(
                        child,
                        component_depth,
                        role.child_domain().or(domain),
                        role,
                        path,
                        collect_env,
                    );
                }
                path.pop();
            },
            InlineItem::Anonymous { ty, children, .. } => {
                let role = role_for_type(ty);
                for child in children {
                    self.collect_inline_declarations(
                        child,
                        component_depth,
                        role.child_domain().or(domain),
                        role,
                        path,
                        collect_env,
                    );
                }
            },
            InlineItem::ForLoop {
                var,
                index_var,
                body,
                ..
            } => {
                let var_names: Vec<String> = match var {
                    LoopPattern::Single(name) => vec![name.clone()],
                    LoopPattern::Tuple(names) => names.clone(),
                };
                for name in &var_names {
                    self.labels.insert(
                        name.clone(),
                        LabelInfo {
                            name: name.clone(),
                            kind: LabelKind::For,
                            line: 0,
                            col: 0,
                            span: None,
                            ty: None,
                            inferred_type: None,
                            is_pub: false,
                            plot_params: Vec::new(),
                        },
                    );
                }
                if let Some(iv) = index_var {
                    self.labels.insert(
                        iv.clone(),
                        LabelInfo {
                            name: iv.clone(),
                            kind: LabelKind::For,
                            line: 0,
                            col: 0,
                            span: None,
                            ty: None,
                            inferred_type: None,
                            is_pub: false,
                            plot_params: Vec::new(),
                        },
                    );
                }
                for item in body {
                    self.collect_inline_declarations(
                        item,
                        component_depth,
                        domain,
                        owner,
                        path,
                        collect_env,
                    );
                }
            },
            InlineItem::LetDecl { name, value, span } => {
                let inferred = typing::infer_expr_type(value, collect_env);
                bind_in_collect_env(collect_env, name, &inferred);
                self.labels.insert(
                    name.clone(),
                    LabelInfo {
                        name: name.clone(),
                        kind: LabelKind::Let,
                        line: 0,
                        col: 0,
                        span: *span,
                        ty: None,
                        inferred_type: Some(inferred),
                        is_pub: false,
                        plot_params: Vec::new(),
                    },
                );
            },
            InlineItem::ComponentBody(body) => {
                self.collect_body(body, component_depth, collect_env)
            },
            InlineItem::SlotMarker { .. } => {},
            InlineItem::Expr(expr, _) => {
                self.collect_expr_plans(expr, component_depth, collect_env)
            },
            InlineItem::SlotFill { slot, items, .. } => {
                let domain = if owner.face_slots().contains(&slot.as_str()) {
                    Some(Domain::Surface)
                } else {
                    domain
                };
                for item in items {
                    self.collect_inline_declarations(
                        item,
                        component_depth,
                        domain,
                        owner,
                        path,
                        collect_env,
                    );
                }
            },
        }
    }
}
