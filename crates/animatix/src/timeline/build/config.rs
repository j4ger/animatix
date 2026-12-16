//! Top-level `config { ... }` evaluation shared by timeline seeding and input preparation.

use animatix_syntax::diagnostics::DiagnosticPresentation;

use super::*;

fn removed_resolution_message() -> &'static str {
    "Config key 'resolution' has been removed. Use 'canvas_size' for the logical canvas."
}

fn positive_u32_dimension(n: f64) -> Option<u32> {
    if n.is_finite() && (1.0..=f64::from(u32::MAX)).contains(&n) && n.fract() == 0.0 {
        Some(n as u32)
    } else {
        None
    }
}

fn evaluate_canvas_size_expr(expr: &Expr, env: &Environment) -> Option<(u32, u32)> {
    match crate::timeline::utils::evaluate_expr(expr, env).ok()? {
        Value::Vec2([w, h]) => Some((positive_u32_dimension(w)?, positive_u32_dimension(h)?)),
        Value::List(items) if items.len() == 2 => {
            let (Value::Num(w), Value::Num(h)) = (&items[0], &items[1]) else {
                return None;
            };
            Some((positive_u32_dimension(*w)?, positive_u32_dimension(*h)?))
        },
        _ => None,
    }
}

/// Evaluate the top-level `canvas_size` / `canvas` configuration declaration,
/// resolving constant expressions and prior top-level `let` bindings against `base_env`.
pub(super) fn evaluate_configured_canvas_size(
    statements: &[Stmt],
    base_env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<(u32, u32)> {
    let mut eval_env = base_env.clone();
    let mut size = None;
    let mut seen = false;

    for stmt in statements {
        match stmt {
            Stmt::LetDecl { name, value, .. } => {
                if let Ok(evaluated) = crate::timeline::utils::evaluate_expr(value, &eval_env) {
                    eval_env.set(name, evaluated);
                }
            },
            Stmt::Config { settings, span } => {
                for property in settings {
                    let (message, presentation) = match property.name.as_str() {
                        "resolution" => (
                            removed_resolution_message(),
                            DiagnosticPresentation::RemovedResolution,
                        ),
                        "canvas_size" | "canvas" if seen => (
                            "Declare 'canvas_size' only once per document.",
                            DiagnosticPresentation::DuplicateCanvasSize,
                        ),
                        "canvas_size" | "canvas" => {
                            seen = true;
                            size = evaluate_canvas_size_expr(&property.value, &eval_env);
                            if size.is_some() {
                                continue;
                            }
                            (
                                "'canvas_size' expects two positive integers (width, height).",
                                DiagnosticPresentation::InvalidCanvasSize,
                            )
                        },
                        _ => continue,
                    };
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            message,
                        )
                        .with_presentation(presentation)
                        .with_subject(&property.name)
                        .with_ast_span(*span)
                        .with_byte_span(property.value_span),
                    );
                }
            },
            _ => {},
        }
    }

    size
}
