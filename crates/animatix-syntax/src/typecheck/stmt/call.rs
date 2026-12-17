use animatix_core::callable::{ArgumentParameter, ArgumentSlot};

use crate::ast::{CallArgument, Expr, ParamDef};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typecheck::{CallableParamType, TypeEnv};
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
        &self,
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
        &self,
        callee: &Expr,
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let name = callee.callable_name();
        let display_name = name.as_deref();
        let function_name = name
            .as_deref()
            .map(|name| self.function_aliases.get(name).map(String::as_str).unwrap_or(name));
        let has_user_function = function_name.is_some_and(|name| {
            self.module_fns.contains_key(name) || self.namespace_fns.contains_key(name)
        });
        if !has_user_function
            && let Some(name) = function_name
            && self.typed.lookup_state_signal(name).is_some()
        {
            self.check_state_signal_call(display_name.unwrap_or(name), args, diagnostics);
            return;
        }
        if !has_user_function && let Some(name) = function_name {
            if let Some(descriptor) = self.callables.get(name) {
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
                if matches!(name, "prev" | "std::prev") {
                    self.check_prev_call(args, diagnostics);
                    return;
                }
                if matches!(name, "face" | "std::face") {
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
                    display_name.unwrap_or(name),
                    &signature.params,
                    &signature.binding_params,
                    args,
                    diagnostics,
                );
                return;
            }
        }

        if let Some(name) = function_name
            && let Some(template) =
                self.module_fns.get(name).or_else(|| self.namespace_fns.get(name))
        {
            let mut params = self.param_types_from_defs(&template.params);
            self.widen_timeline_actor_target(name, &mut params);
            self.check_call_arguments(name, &params, args, diagnostics);
            return;
        }

        if let Expr::Field(receiver, method) = callee
            && let TypedType::Component(component) = typing::infer_expr_type(receiver, &self.typed)
            && let Some(template) =
                self.components.get(&component).and_then(|entry| entry.methods.get(method))
        {
            let params = self.param_types_from_defs(&template.params);
            self.check_call_arguments(method, &params, args, diagnostics);
            return;
        }

        if let Expr::Field(receiver, member) = callee {
            let receiver_type = typing::infer_expr_type(receiver, &self.typed);
            // Actor handles supply the first parameter to standard timeline callables.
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
            if self
                .typed
                .lookup_property(&receiver_type, member)
                .is_some_and(|ty| !matches!(ty, TypedType::Any | TypedType::Function { .. }))
            {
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
    }

    fn check_call_arguments(
        &self,
        name: &str,
        params: &[CallableParamType<'_>],
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let binding_params = params
            .iter()
            .map(|param| ArgumentParameter {
                name: param.name,
                variadic: param.variadic,
            })
            .collect::<Vec<_>>();
        self.check_call_arguments_with_binding(name, params, &binding_params, args, diagnostics);
    }

    fn check_call_arguments_with_binding(
        &self,
        name: &str,
        params: &[CallableParamType<'_>],
        binding_params: &[ArgumentParameter<'_>],
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let bound = animatix_core::callable::bind_arguments(
            name,
            binding_params,
            args.iter().map(|argument| (argument.name.clone(), argument)),
        );
        let slots = match bound {
            Ok(slots) => slots,
            Err(error) => {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::TypeMismatch,
                        DiagnosticPhase::Build,
                        format!("Invalid arguments for function '{name}': {error}"),
                    )
                    .with_subject(name.to_string()),
                );
                return;
            },
        };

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
                    continue;
                },
                ArgumentSlot::Variadic(arguments) => arguments,
            };

            for argument in arguments {
                let actual = typing::infer_expr_type(&argument.value, &self.typed);
                if !typing::is_subtype(&actual, &param.ty) {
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
        }
    }

    fn check_state_signal_call(
        &self,
        name: &str,
        args: &[CallArgument],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if args.len() != 1 {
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
        let actual = typing::infer_expr_type(&arg.value, &self.typed);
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
