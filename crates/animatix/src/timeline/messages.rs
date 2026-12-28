//! Read-only Fluent resources in the shared scene environment.

use std::sync::Arc;

use animatix_i18n::{Catalog, FluentArgs, normalize_locale};

use crate::ast::{Property, Stmt};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};

use super::{Environment, EvalError, Timeline, Value, evaluate_expr};

/// Resolved paths and locale tags for a FluentResources declaration.
pub struct FluentResourcePaths {
    /// Selected locale, or the declaration's default.
    pub locale: String,
    /// Path to the selected catalog.
    pub source: String,
    /// Default locale used for missing keys.
    pub default_locale: String,
    /// Path to the default catalog.
    pub fallback: String,
}

impl FluentResourcePaths {
    /// Resolve the same source paths for native evaluation and Web prefetch.
    pub fn resolve(props: &[Property], env: &Environment) -> Result<Self, EvalError> {
        let mut catalog = None;
        let mut default_locale = "en".to_owned();
        for prop in props {
            match prop.name.as_str() {
                "source" => {
                    let (origin, expression) = crate::resource_paths::path_origin(&prop.value);
                    let Value::Str(file) = evaluate_expr(expression, env)? else {
                        return Err(invalid("FluentResources.source must be a string"));
                    };
                    if !file.ends_with(".ftl")
                        || file.contains(['\\', ':', '?', '#', '%'])
                        || file.split('/').any(|part| matches!(part, "" | "." | ".."))
                    {
                        return Err(invalid(format!(
                            "FluentResources.source expects a relative .ftl path inside the locale directory, got '{file}'"
                        )));
                    }
                    catalog = Some((origin, file));
                },
                "default_locale" => {
                    let Value::Str(locale) = evaluate_expr(&prop.value, env)? else {
                        return Err(invalid("FluentResources.default_locale must be a string"));
                    };
                    default_locale = normalize_locale(&locale).map_err(invalid)?;
                },
                name => return Err(invalid(format!("unknown FluentResources property '{name}'"))),
            }
        }
        let (origin, file) =
            catalog.ok_or_else(|| invalid("FluentResources requires a source path"))?;
        let locale = match env.get("locale") {
            Some(Value::Str(locale)) => normalize_locale(&locale).map_err(invalid)?,
            Some(_) => return Err(invalid("locale must be a string")),
            None => default_locale.clone(),
        };
        let path_for = |locale: &str| {
            let path = format!("locales/{locale}/{file}");
            match origin {
                Some((base, web)) => crate::resource_paths::resolve(base, web, &path),
                None => Ok(path),
            }
        };
        Ok(Self {
            source: path_for(&locale)?,
            fallback: path_for(&default_locale)?,
            locale,
            default_locale,
        })
    }
}

/// A document-scoped namespace of read-only Fluent message values.
pub struct FluentResources {
    label: String,
    fallback: Catalog,
    primary: Option<Catalog>,
}

impl FluentResources {
    pub(crate) fn format(
        &self,
        key: &str,
        arguments: &[(Option<String>, Value)],
    ) -> Result<Value, EvalError> {
        let mut args = FluentArgs::new();
        for (name, value) in arguments {
            let Some(name) = name else {
                return Err(invalid(format!("{}.{} requires named arguments", self.label, key)));
            };
            if args.get(name).is_some() {
                return Err(invalid(format!(
                    "{}.{} has duplicate argument '{name}'",
                    self.label, key
                )));
            }
            match value {
                Value::Num(number) if number.is_finite() => args.set(name.as_str(), *number),
                Value::Str(text) => args.set(name.as_str(), text.as_str()),
                _ => {
                    return Err(invalid(format!(
                        "{}.{} argument '{name}' must be a string or finite number",
                        self.label, key
                    )));
                },
            }
        }
        self.primary
            .as_ref()
            .and_then(|catalog| catalog.format(key, Some(&args)))
            .or_else(|| self.fallback.format(key, Some(&args)))
            .ok_or_else(|| {
                invalid(format!("FluentResources '{}': unknown message '{key}'", self.label))
            })?
            .map(Value::Str)
            .map_err(|error| {
                invalid(format!("FluentResources '{}': cannot format '{key}': {error}", self.label))
            })
    }
}

fn invalid(message: impl Into<String>) -> EvalError {
    EvalError::Message(message.into())
}

pub(crate) fn seed(timeline: &mut Timeline, ast: &[Stmt], diagnostics: &mut Vec<Diagnostic>) {
    let mut seen = std::collections::HashSet::new();
    for statement in ast {
        let Stmt::ActorDecl {
            label,
            ty,
            props,
            array_index,
            children,
            modifiers,
            is_anonymous,
            span,
            ..
        } = statement
        else {
            continue;
        };
        if ty != animatix_core::builtins::FLUENT_RESOURCES_TYPE {
            continue;
        }
        let diagnostic = |message| {
            Diagnostic::error(DiagnosticCode::InvalidPropertyValue, DiagnosticPhase::Build, message)
                .with_ast_span(*span)
                .with_subject(label)
        };
        if *is_anonymous || array_index.is_some() || !children.is_empty() || !modifiers.is_empty() {
            diagnostics.push(diagnostic(
                "FluentResources requires a named declaration without children, an index or modifiers"
                    .into(),
            ));
            continue;
        }
        if !seen.insert(label) {
            diagnostics
                .push(diagnostic(format!("duplicate FluentResources declaration '{label}'")));
            continue;
        }
        let result = FluentResourcePaths::resolve(props, &timeline.env)
            .map_err(|error| error.to_string())
            .and_then(|paths| load(timeline, label, paths, diagnostics));
        match result {
            Ok(messages) => {
                timeline.env.set_host_global(label, Value::FluentResources(Arc::new(messages)))
            },
            Err(error) => {
                diagnostics.push(diagnostic(format!("FluentResources '{label}': {error}")))
            },
        }
    }
}

fn load(
    timeline: &mut Timeline,
    label: &str,
    paths: FluentResourcePaths,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<FluentResources, String> {
    let assets = Arc::make_mut(&mut timeline.asset_cache);
    let mut read = |locale: &str, path: &str| {
        let source = assets.load_text_source(path)?;
        Catalog::load(locale, &source).map_err(|error| format!("{path}: {error}"))
    };
    let fallback = read(&paths.default_locale, &paths.fallback)?;
    let primary = if paths.source != paths.fallback {
        let primary = read(&paths.locale, &paths.source)?;
        for key in fallback.keys().filter(|key| !primary.contains(key)) {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "FluentResources '{label}': '{}' has no '{key}'; using '{}'",
                        paths.locale, paths.default_locale
                    ),
                )
                .with_subject(label),
            );
        }
        Some(primary)
    } else {
        None
    };
    Ok(FluentResources {
        label: label.to_owned(),
        fallback,
        primary,
    })
}
