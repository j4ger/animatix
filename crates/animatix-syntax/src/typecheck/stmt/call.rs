use animatix_core::callable::{ArgumentParameter, ArgumentSlot};

use crate::ast::{CallArgument, Expr, ParamDef};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typecheck::{CallableParamType, MAX_MONOMORPHIZATIONS_PER_FN, MonomorphizedFn, TypeEnv};
use crate::typing::{self, Type as TypedType};

impl<'a> TypeEnv<'a> {
    /// Auto-lift a leading single-`Actor` parameter of a user timeline function
    /// so an actor list (`{note, point_a}`) is accepted as one call that
    /// expands to per-actor invocations at runtime. A function that explicitly
    /// declares `List<Actor>` already typechecks without this widening.
    fn widen_timeline_actor_target(&self, name: &str, params: &mut [CallableParamType<'_>]) {
        if self.typed.function_return_type(name) != Some(TypedType::Timeline) {
            return;
        }
        let Some(first) = params.first_mut() else {
            return;
        };
        let TypedType::Actor(label) = &first.ty else {
            return;
        };
        let actor = TypedType::Actor(label.clone());
        first.ty = TypedType::Union(vec![actor.clone(), TypedType::List(Box::new(actor))]);
    }

    fn param_types_from_defs<'p>(&self, params: &'p [ParamDef]) -> Vec<CallableParamType<'p>> {
        params
            .iter()
            .map(|param| {
                let ty = param
                    .param_type
                    .as_ref()
                    .map(|annotation| self.typed.resolve_annotation(annotation))
                    .or_else(|| {
                        param
                            .default
                            .as_ref()
                            .map(|value| typing::infer_expr_type(value, &self.typed))
                    })
                    .unwrap_or(TypedType::Any);
                CallableParamType {
                    name: param.name.as_str(),
                    ty,
                    optional: param.default.is_some(),
                    variadic: false,
                }
            })
            .collect()
    }

    fn check_actor_receiver_call(
        &mut self,
        member: &str,
        receiver_type: &TypedType,
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        if member == "face"
            || !matches!(receiver_type, TypedType::Actor(_) | TypedType::Component(_))
        {
            return false;
        }
        let Some(signature) = crate::typecheck::standard_callable_signature(member) else {
            return false;
        };
        if !signature
            .params
            .first()
            .is_some_and(|param| typing::type_accepts_single_actor(&param.ty))
        {
            return false;
        }
        self.check_call_arguments_with_binding(
            member,
            &signature.params[1..],
            &signature.binding_params[1..],
            args,
            diagnostics,
        );
        true
    }

    pub(in crate::typecheck) fn check_call(
        &mut self,
        callee: &Expr,
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let name = callee.callable_name();
        let display_name = name.as_deref();
        let function_name = name.as_deref().map(|name| {
            self.function_aliases.get(name).cloned().unwrap_or_else(|| name.to_string())
        });
        let has_user_function = function_name
            .as_deref()
            .is_some_and(|name| self.lookup_fn_template(name).is_some());
        let has_local_binding = matches!(
            callee,
            Expr::Ident(ident)
                if self.local_vars.contains(ident) || self.typed.lookup_ident(ident).is_some()
        );
        if !has_user_function
            && let Some(ref name) = function_name
            && self.typed.lookup_state_signal(name).is_some()
        {
            self.check_state_signal_call(display_name.unwrap_or(name), args, diagnostics);
            return;
        }
        if !has_user_function
            && !has_local_binding
            && let Some(ref name) = function_name
        {
            if let Some(descriptor) = self.callables.get(name).cloned() {
                let params = descriptor
                    .params
                    .iter()
                    .map(|param| CallableParamType {
                        name: param.name.as_str(),
                        ty: TypedType::from_callable_type(&param.ty),
                        optional: param.optional || param.default.is_some(),
                        variadic: param.variadic,
                    })
                    .collect::<Vec<_>>();
                self.check_call_arguments(display_name.unwrap_or(name), &params, args, diagnostics);
                return;
            }
            if let Some(signature) = crate::typecheck::standard_callable_signature(name) {
                self.check_standard_callable(
                    display_name.unwrap_or(name),
                    name,
                    signature,
                    args,
                    diagnostics,
                );
                return;
            }
        }

        if let Some(ref name) = function_name
            && let Some(template) = self.lookup_fn_template(name).cloned()
        {
            self.check_user_function_call(name, &template, args, diagnostics);
            return;
        }

        if let Expr::Field(receiver, method) = callee
            && let TypedType::Component(component) = typing::infer_expr_type(receiver, &self.typed)
            && let Some(template) = self
                .components
                .get(&component)
                .and_then(|entry| entry.methods.get(method))
                .cloned()
        {
            let params = self.param_types_from_defs(&template.params);
            self.check_call_arguments(method, &params, args, diagnostics);
            return;
        }

        if let Expr::Field(receiver, member) = callee {
            let receiver_type = typing::infer_expr_type(receiver, &self.typed);
            if self.check_actor_receiver_call(member, &receiver_type, args, diagnostics) {
                return;
            }
            if member == "face"
                && let TypedType::Actor(actor_type) = &receiver_type
                && !animatix_core::spatial::role_for_type(actor_type).face_slots().is_empty()
                && let Some(signature) = crate::typecheck::standard_callable_signature("face")
            {
                self.check_call_arguments_with_binding(
                    "face",
                    &signature.params[1..],
                    &signature.binding_params[1..],
                    args,
                    diagnostics,
                );
                if let Some(arg) = args
                    .iter()
                    .find(|arg| arg.name.as_deref() == Some("name"))
                    .or_else(|| args.first().filter(|arg| arg.name.is_none()))
                {
                    self.check_face_literal(receiver, &arg.value, diagnostics);
                }
                return;
            }
            if self.typed.lookup_property(&receiver_type, member).is_some_and(|ty| {
                !matches!(ty, TypedType::Any | TypedType::Error | TypedType::Function { .. })
            }) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::TypeMismatch,
                        DiagnosticPhase::Build,
                        format!("'{member}' is a property; read it without parentheses"),
                    )
                    .with_subject(member.clone()),
                );
            }
        }

        for arg in args {
            self.check_expr_calls(&arg.value, diagnostics);
        }
    }

    fn check_standard_callable(
        &mut self,
        display_name: &str,
        canonical_name: &str,
        signature: &crate::typecheck::standard_callables::StandardCallableSignature,
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if matches!(canonical_name, "prev" | "std::prev") {
            for arg in args {
                self.check_expr_calls(&arg.value, diagnostics);
            }
            self.check_prev_call(args, diagnostics);
            return;
        }
        if matches!(canonical_name, "face" | "std::face") {
            let get = |key: &str, index: usize| {
                args.iter()
                    .find(|arg| arg.name.as_deref() == Some(key))
                    .or_else(|| args.get(index).filter(|arg| arg.name.is_none()))
                    .map(|arg| &arg.value)
            };
            if let (Some(receiver), Some(face)) = (get("box", 0), get("name", 1)) {
                self.check_face_literal(receiver, face, diagnostics);
            }
        }
        self.check_call_arguments_with_binding(
            display_name,
            &signature.params,
            &signature.binding_params,
            args,
            diagnostics,
        );
        if matches!(canonical_name, "format" | "std::format") {
            self.check_format_args(args, diagnostics);
        }
    }

    fn check_format_args(&mut self, args: &[CallArgument], diagnostics: &mut Vec<Diagnostic>) {
        let mut positional_idx = 0usize;
        for arg in args {
            let is_template = match arg.name.as_deref() {
                Some("template") => true,
                Some(_) => false,
                None => {
                    let first = positional_idx == 0;
                    positional_idx += 1;
                    first
                },
            };
            if is_template {
                continue;
            }
            let arg_ty = typing::infer_expr_type(&arg.value, &self.typed);
            if !is_printable_static_type(&arg_ty) {
                self.has_errors = true;
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::TypeMismatch,
                        DiagnosticPhase::Build,
                        format!(
                            "Argument to `format` has non-printable type {arg_ty} (from {})",
                            crate::typecheck::expr::expr_summary(&arg.value)
                        ),
                    )
                    .with_subject("format")
                    .with_byte_span(arg.byte_span),
                );
            }
        }
    }

    fn check_user_function_call(
        &mut self,
        name: &str,
        template: &crate::module::FnTemplate,
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut params = self.param_types_from_defs(&template.params);
        self.widen_timeline_actor_target(name, &mut params);
        let bound_types =
            self.check_call_arguments_returning_types(name, &params, args, diagnostics);
        let needs_monomorph =
            !template.is_pub && template.params.iter().any(|param| param.param_type.is_none());
        if needs_monomorph && let Some(arg_types) = bound_types {
            self.monomorphize_fn_call(name, template, arg_types, diagnostics);
        }
    }

    fn monomorphize_fn_call(
        &mut self,
        name: &str,
        template: &crate::module::FnTemplate,
        arg_types: Vec<TypedType>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if arg_types.iter().any(|ty| matches!(ty, TypedType::Any | TypedType::Error)) {
            return;
        }
        let key = (name.to_string(), arg_types.clone());
        if self.monomorphized_fns.contains_key(&key) || self.monomorphizing.contains(&key) {
            return;
        }
        let existing_count =
            self.monomorphized_fns.keys().filter(|(fn_name, _)| fn_name == name).count();
        if existing_count >= MAX_MONOMORPHIZATIONS_PER_FN {
            self.has_errors = true;
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::TypeMismatch,
                    DiagnosticPhase::Build,
                    format!(
                        "Function '{name}' exceeded maximum of {MAX_MONOMORPHIZATIONS_PER_FN} monomorphized instantiations; add explicit parameter type annotations"
                    ),
                )
                .with_ast_span(template.span)
                .with_subject(name.to_string()),
            );
            return;
        }
        self.monomorphizing.insert(key.clone());
        self.typed.push_scope();
        self.begin_scope();
        for (param, ty) in template.params.iter().zip(&arg_types) {
            self.typed.bind(&param.name, ty.clone());
            self.mark_local(param.name.clone());
        }
        self.function_depth += 1;
        for stmt in &template.body {
            self.check_stmt(stmt, diagnostics);
        }
        let (ret_ty, _) = super::infer_function_result(&template.body, &self.typed);
        if let Some(annotation) = &template.return_type {
            self.check_fn_result(name, annotation, &template.body, diagnostics);
        } else {
            self.check_fn_result_union_annotation(name, &template.body, diagnostics);
        }
        self.function_depth = self.function_depth.saturating_sub(1);
        self.typed.pop_scope();
        self.end_scope();
        self.monomorphizing.remove(&key);

        if ret_ty == TypedType::Error {
            self.has_errors = true;
        }
        self.typed
            .register_monomorphized_return(name, arg_types.clone(), ret_ty.clone());
        self.monomorphized_fns.insert(
            key,
            MonomorphizedFn {
                name: name.to_string(),
                param_types: arg_types,
                return_type: ret_ty,
            },
        );
    }

    fn check_call_arguments(
        &mut self,
        name: &str,
        params: &[CallableParamType<'_>],
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let _ = self.check_call_arguments_returning_types(name, params, args, diagnostics);
    }

    fn check_call_arguments_returning_types(
        &mut self,
        name: &str,
        params: &[CallableParamType<'_>],
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<Vec<TypedType>> {
        let binding_params = params
            .iter()
            .map(|param| ArgumentParameter {
                name: param.name,
                variadic: param.variadic,
            })
            .collect::<Vec<_>>();
        self.check_call_arguments_with_binding(name, params, &binding_params, args, diagnostics)
    }

    fn check_call_arguments_with_binding(
        &mut self,
        name: &str,
        params: &[CallableParamType<'_>],
        binding_params: &[ArgumentParameter<'_>],
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<Vec<TypedType>> {
        let bound = animatix_core::callable::bind_arguments(
            name,
            binding_params,
            args.iter().map(|argument| (argument.name.clone(), argument)),
        );
        let slots = match bound {
            Ok(slots) => slots,
            Err(error) => {
                for arg in args {
                    self.check_expr_calls(&arg.value, diagnostics);
                }
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::TypeMismatch,
                        DiagnosticPhase::Build,
                        format!("Invalid arguments for function '{name}': {error}"),
                    )
                    .with_subject(name.to_string()),
                );
                return None;
            },
        };

        let mut bound_types = Vec::with_capacity(params.len());
        for (param, slot) in params.iter().zip(slots) {
            let param_name = param.name;
            let arguments = match slot {
                ArgumentSlot::Single(Some(argument)) => vec![argument],
                ArgumentSlot::Single(None) => {
                    if !param.optional && !param.variadic {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::TypeMismatch,
                                DiagnosticPhase::Build,
                                format!("Missing required parameter '{param_name}' for function '{name}'"),
                            )
                            .with_subject(format!("{name}.{param_name}")),
                        );
                    }
                    bound_types.push(param.ty.clone());
                    continue;
                },
                ArgumentSlot::Variadic(arguments) => arguments,
            };

            let mut slot_ty = param.ty.clone();
            for argument in arguments {
                let enum_error = self.check_enum_expr(
                    &format!("Function '{name}' parameter '{param_name}'"),
                    &format!("{name}.{param_name}"),
                    &argument.value,
                    argument.byte_span,
                    &param.ty,
                    DiagnosticCode::TypeMismatch,
                    diagnostics,
                );
                let actual =
                    self.check_expr_with_expected(&argument.value, Some(&param.ty), diagnostics);
                slot_ty = actual.clone();
                if !enum_error && !typing::is_subtype(&actual, &param.ty) {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::TypeMismatch,
                            DiagnosticPhase::Build,
                            format!(
                                "Type mismatch: function '{}' parameter '{}' expects {}, got {} (from {})",
                                name,
                                param_name,
                                param.ty,
                                actual,
                                crate::typecheck::expr::expr_summary(&argument.value)
                            ),
                        )
                        .with_subject(format!("{name}.{param_name}"))
                        .with_byte_span(argument.byte_span),
                    );
                }
            }
            bound_types.push(slot_ty);
        }
        Some(bound_types)
    }

    fn check_state_signal_call(
        &mut self,
        name: &str,
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if args.len() != 1 {
            for arg in args {
                self.check_expr_calls(&arg.value, diagnostics);
            }
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::TypeMismatch,
                    DiagnosticPhase::Build,
                    format!(
                        "State variable '{name}' expects 1 time argument (Num or Duration), got {}",
                        args.len()
                    ),
                )
                .with_subject(name.to_string()),
            );
            return;
        }
        let arg = &args[0];
        let actual = self.check_expr_calls(&arg.value, diagnostics);
        if let Some(arg_name) = arg.name.as_deref()
            && !matches!(arg_name, "t" | "time")
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::TypeMismatch,
                    DiagnosticPhase::Build,
                    format!("State variable '{name}' does not accept named argument '{arg_name}'"),
                )
                .with_subject(format!("{name}.{arg_name}"))
                .with_byte_span(arg.byte_span),
            );
            return;
        }
        let expected = TypedType::Union(vec![TypedType::Num, TypedType::Duration]);
        if !typing::is_subtype(&actual, &expected) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::TypeMismatch,
                    DiagnosticPhase::Build,
                    format!(
                        "Type mismatch: state variable '{name}' expects Num or Duration time argument, got {actual} (from {})",
                        crate::typecheck::expr::expr_summary(&arg.value)
                    ),
                )
                .with_subject(name.to_string())
                .with_byte_span(arg.byte_span),
            );
        }
    }
}

fn is_printable_static_type(ty: &TypedType) -> bool {
    match ty {
        TypedType::Num
        | TypedType::Str
        | TypedType::Bool
        | TypedType::Duration
        | TypedType::Vec2
        | TypedType::Vec3
        | TypedType::Vec4
        | TypedType::Color
        | TypedType::Easing
        | TypedType::Enum(_)
        | TypedType::Any
        | TypedType::Error => true,
        TypedType::List(inner) => is_printable_static_type(inner),
        TypedType::Tuple(items) | TypedType::Union(items) => {
            items.iter().all(is_printable_static_type)
        },
        TypedType::Timeline
        | TypedType::Unit
        | TypedType::Actor(_)
        | TypedType::FaceSet(_)
        | TypedType::Component(_)
        | TypedType::Scene
        | TypedType::Function { .. } => false,
    }
}
