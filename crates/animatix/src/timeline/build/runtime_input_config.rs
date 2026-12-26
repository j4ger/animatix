//! Parsing and validating `config { runtime_inputs: ... }` and
//! `config { inputs: ... }` declarations into [`InputSpec`] and [`WorkInputSchema`].

use std::collections::{BTreeMap, BTreeSet};

use animatix_syntax::work_inputs::{ParsedWorkInputDecl, parse_work_input_decls};

use super::*;
use crate::timeline::input_schema::{
    InputSpec, OutOfBoundsPolicy, WorkInputSchema, validate_spec_value,
};

pub(super) fn parse_runtime_input_specs(
    value: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
) -> (Vec<String>, BTreeMap<String, InputSpec>) {
    let decls = parse_work_input_decls(value, false, "runtime_inputs", diagnostics);
    let mut names = BTreeSet::new();
    let mut specs = BTreeMap::new();

    for decl in decls {
        if env.get_ref_excluding_canvas(&decl.name).is_some() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "'{}' already names a built-in or seeded value and cannot be declared as a runtime input.",
                        decl.name
                    ),
                )
                .with_subject(decl.name.as_str()),
            );
            continue;
        }
        if let Some(spec) = lower_input_decl(decl, env, "runtime_inputs", diagnostics) {
            names.insert(spec.name.clone());
            specs.insert(spec.name.clone(), spec);
        }
    }

    (names.into_iter().collect(), specs)
}

pub(crate) fn parse_work_input_schema(
    value: &Expr,
    existing: &WorkInputSchema,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
) -> WorkInputSchema {
    let decls = parse_work_input_decls(value, true, "inputs", diagnostics);
    let mut merged: Vec<InputSpec> = existing.specs().to_vec();

    for decl in decls {
        if merged.iter().any(|s| s.name == decl.name) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!("Config key 'inputs' repeats '{}'.", decl.name),
                )
                .with_subject(decl.name.as_str()),
            );
            continue;
        }
        if env.get_ref_excluding_canvas(&decl.name).is_some() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "'{}' already names a built-in or seeded value and cannot be declared as a work input.",
                        decl.name
                    ),
                )
                .with_subject(decl.name.as_str()),
            );
            continue;
        }
        if let Some(spec) = lower_input_decl(decl, env, "inputs", diagnostics) {
            merged.push(spec);
        }
    }

    WorkInputSchema::new(merged)
}

fn lower_input_decl(
    decl: ParsedWorkInputDecl,
    env: &Environment,
    key_name: &'static str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<InputSpec> {
    let provisional = InputSpec {
        name: decl.name.clone(),
        ty: decl.ty,
        default: None,
        min: decl.min,
        max: decl.max,
        options: decl.options,
        description: decl.description,
    };

    let default = match &decl.default_expr {
        Some(expr) => {
            let evaluated = match evaluate_input_default_expr(&provisional, expr, env) {
                Ok(val) => val,
                Err(err) => {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Input '{}' in '{key_name}' has non-evaluable `default`: {err:?}.",
                                decl.name
                            ),
                        )
                        .with_subject(decl.name.as_str()),
                    );
                    return None;
                },
            };
            match validate_spec_value(&provisional, &evaluated, OutOfBoundsPolicy::Reject) {
                Ok(coerced) => Some(coerced),
                Err(err) => {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Input '{}' in '{key_name}' has invalid `default`: {err}.",
                                decl.name
                            ),
                        )
                        .with_subject(decl.name.as_str()),
                    );
                    return None;
                },
            }
        },
        None => None,
    };

    Some(InputSpec {
        default,
        ..provisional
    })
}

fn evaluate_input_default_expr(
    spec: &InputSpec,
    expr: &Expr,
    env: &Environment,
) -> Result<Value, crate::timeline::EvalError> {
    if matches!(
        spec.ty,
        crate::timeline::WorkInputType::Enum | crate::timeline::WorkInputType::Str
    ) && let Expr::Ident(ident) = expr
        && env.get_ref_excluding_canvas(ident).is_none()
    {
        return Ok(Value::Str(ident.clone()));
    }
    crate::timeline::evaluate_expr(expr, env)
}
