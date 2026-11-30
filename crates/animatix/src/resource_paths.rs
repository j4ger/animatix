//! Bind media paths to source files before component expansion. Only built-in
//! resource properties turn strings into paths; component parameters remain
//! ordinary values when used for anything else.

use std::path::Path;

use animatix_syntax::ast::{Expr, InlineItem, Property, Stmt};
use animatix_syntax::module::{
    LoadedProgram, ModuleError, ModuleGraph,
    resource_markers::{ARGUMENT, LIST, PATH},
};
use animatix_syntax::visit::{AstFolder, walk_fold_inline_item, walk_fold_stmt};
use url::Url;

use crate::timeline::{EvalError, Value};

/// Return the original syntax for tooling and the same program with resource
/// expressions bound to their source files for expansion and evaluation.
///
/// Native uses filesystem paths; the browser supplies the URL of the entry
/// file so the virtual module paths can be mapped to their fetch URLs.
pub fn load(
    graph: &mut ModuleGraph,
    entry: &Path,
    source: Option<&str>,
    entry_url: Option<&Url>,
) -> Result<(LoadedProgram, LoadedProgram), ModuleError> {
    graph.load_program_mapped(entry, source, |path, statements| {
        let (base, project, web) = match entry_url {
            Some(url) => (module_url(url, entry, path), url.to_string(), true),
            None => {
                let absolute = std::path::absolute(path);
                let path = absolute.as_deref().unwrap_or(path);
                (path.to_string_lossy().into_owned(), String::new(), false)
            },
        };
        Origin {
            base: Expr::Str(base),
            project: Expr::Str(project),
            web,
        }
        .fold_stmts(statements)
    })
}

fn module_url(entry_url: &Url, entry: &Path, path: &Path) -> String {
    if path == entry {
        return entry_url.to_string();
    }
    // Use the same URL joining rules as the browser's import fetcher,
    // including leading ../ and already escaped URL path segments.
    let path = path.to_string_lossy();
    entry_url.join(&path).map_or_else(|_| path.into_owned(), Into::into)
}

struct Origin {
    base: Expr,
    project: Expr,
    web: bool,
}

impl Origin {
    fn path(&self, value: Expr) -> Expr {
        Expr::call(PATH, vec![self.base.clone(), Expr::Bool(self.web), value])
    }

    fn argument(&self, value: Expr) -> Expr {
        match value {
            Expr::Str(_) => Expr::call(ARGUMENT, vec![self.base.clone(), value]),
            // An identifier forwarded from another component acquires its
            // original annotation when expansion substitutes its binding.
            _ => value,
        }
    }

    fn declaration(&self, ty: &str, properties: &mut [Property]) {
        let built_in = animatix_core::builtins::catalog::catalog_lookup(ty).is_some();
        for prop in properties.iter_mut() {
            let value = std::mem::replace(&mut prop.value, Expr::Unit);
            prop.value = match (ty, prop.name.as_str()) {
                ("Image" | "Svg", "url")
                | ("Audio" | "Video", "source")
                | ("Audio" | "Captions", "transcript") => self.path(value),
                _ if !built_in => self.argument(value),
                _ => value, // Other primitive properties are not source-relative resources.
            };
        }
        if matches!(ty, "Code" | "Typst") {
            self.project_properties(properties);
        }
    }

    fn project_properties(&self, properties: &mut [Property]) {
        if !self.web {
            return; // Native's project directory already resolves these resources.
        }
        for prop in properties {
            let value = std::mem::replace(&mut prop.value, Expr::Unit);
            prop.value = match prop.name.as_str() {
                "text_file" | "diff_file" => {
                    Expr::call(PATH, vec![self.project.clone(), Expr::Bool(true), value])
                },
                "font_files" | "typst_modules" => Expr::call(
                    LIST,
                    vec![
                        self.project.clone(),
                        value,
                        Expr::Bool(prop.name == "typst_modules"),
                    ],
                ),
                _ => value, // Not a project-relative resource.
            };
        }
    }
}

impl AstFolder for Origin {
    fn fold_stmt(&mut self, statement: Stmt) -> Stmt {
        let mut statement = walk_fold_stmt(self, statement);
        match &mut statement {
            Stmt::ActorDecl { ty, props, .. } => {
                self.declaration(ty, props);
            },
            Stmt::ComponentDef(component, _) => {
                for param in &mut component.params {
                    param.default = param.default.take().map(|value| self.argument(value));
                }
            },
            Stmt::Assignment {
                property, value, ..
            } if matches!(property.as_str(), "url" | "transcript") => {
                *value = self.path(std::mem::replace(value, Expr::Unit));
            },
            Stmt::Config { settings, .. }
            | Stmt::Scene {
                config: settings, ..
            } => {
                self.project_properties(settings);
            },
            _ => {}, // No resource properties at this node.
        }
        statement
    }

    fn fold_expr(&mut self, expr: Expr) -> Expr {
        let mut expr = animatix_syntax::visit::walk_fold_expr(self, expr);
        if let Expr::Construct(ty, props) = &mut expr
            && animatix_core::builtins::catalog::catalog_lookup(ty).is_some()
        {
            self.declaration(ty, props);
        }
        expr
    }

    fn fold_inline_item(&mut self, item: InlineItem) -> InlineItem {
        let mut item = walk_fold_inline_item(self, item);
        if let InlineItem::Labeled { ty, props, .. } | InlineItem::Anonymous { ty, props, .. } =
            &mut item
        {
            self.declaration(ty, props);
        }
        item
    }
}

pub(crate) fn resolve(base: &str, web: bool, path: &str) -> Result<String, EvalError> {
    if path.is_empty() {
        return Ok(String::new());
    }
    if web {
        return Url::parse(base)
            .and_then(|base| base.join(path))
            .map(Into::into)
            .map_err(|error| EvalError::TypeMismatch(format!("invalid asset URL: {error}")));
    }
    if path.starts_with("data:") || path.starts_with("https://") || path.starts_with("http://") {
        return Ok(path.to_owned());
    }
    Ok(Path::new(base)
        .parent()
        .unwrap_or(Path::new(""))
        .join(path)
        .to_string_lossy()
        .into_owned())
}

pub(crate) fn resolve_list(base: &str, values: &[Value], named: bool) -> Result<Value, EvalError> {
    let resolve_file = |value: &Value| {
        let Value::Str(path) = value else {
            return Err(EvalError::TypeMismatch("resource path must be a string".into()));
        };
        resolve(base, true, path).map(Value::Str)
    };
    let items = values
        .iter()
        .map(|item| {
            if !named {
                return resolve_file(item);
            }
            if let Value::List(pair) = item
                && let [name @ Value::Str(_), file] = pair.as_ref()
            {
                return Ok(Value::List(vec![name.clone(), resolve_file(file)?].into()));
            }
            Err(EvalError::TypeMismatch("expected {virtual_name, file} in typst_modules".into()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Value::List(items.into()))
}

pub(crate) fn evaluate(
    name: &str,
    args: &[(Option<String>, Value)],
) -> Option<Result<Value, EvalError>> {
    Some(match (name, args) {
        (
            PATH,
            [
                (_, Value::Str(base)),
                (_, Value::Bool(web)),
                (_, Value::Str(path)),
            ],
        ) => resolve(base, *web, path).map(Value::Str),
        (PATH, _) => Err(EvalError::TypeMismatch("resource path must be a string".into())),
        (
            LIST,
            [
                (_, Value::Str(base)),
                (_, Value::List(items)),
                (_, Value::Bool(named)),
            ],
        ) => resolve_list(base, items, *named),
        (LIST, _) => Err(EvalError::TypeMismatch("expected a resource list".into())),
        _ => return None, // Ordinary callables are dispatched by the VM.
    })
}
