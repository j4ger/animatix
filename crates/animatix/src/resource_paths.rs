//! Bind media paths to source files before component expansion. Only built-in
//! resource properties turn strings into paths; component parameters remain
//! ordinary values when used for anything else.

use std::path::Path;

use animatix_syntax::ast::{Expr, InlineItem, Property, Stmt};
use animatix_syntax::module::{
    LoadedProgram, ModuleError, ModuleGraph,
    resource_markers::{ARGUMENT, LIST, PATH, PROJECT_PATH},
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

/// Authored resource properties, shared by path binding and Web prefetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    /// Raster image URL.
    Image,
    /// Vector image URL.
    Svg,
    /// Video source URL.
    Video,
    /// Static model source URL.
    Model,
    /// Audio source URL, handled by the host transport.
    Audio,
    /// Narration or caption source, relative to its declaration.
    Transcript,
    /// A Fluent catalog, relative to its declaration.
    FluentResources,
    /// Code, diff, or Typst text file relative to the project entry.
    SourceText,
    /// List of project-entry-relative font files.
    FontList,
    /// Pairs of virtual names and project-entry-relative Typst files.
    TypstModules,
}

/// Classify an actor property, or a scene/config setting when `actor` is None.
pub fn resource_kind(actor: Option<&str>, property: &str) -> Option<ResourceKind> {
    use ResourceKind::*;
    Some(match (actor, property) {
        (Some("Image"), "url") => Image,
        (Some("Svg"), "url") => Svg,
        (Some("Video"), "source") => Video,
        (Some("Mesh3D"), "source") => Model,
        (Some("Mesh3D"), "texture") => Image,
        (Some("Audio"), "source") => Audio,
        (Some("Audio" | "Captions"), "transcript") => Transcript,
        (Some("FluentResources"), "source") => FluentResources,
        (Some("Code" | "Typst"), "text_file") | (Some("Code"), "diff_file") => SourceText,
        (Some("Typst"), "typst_modules") => TypstModules,
        (None, "font_files") => FontList,
        _ => return None,
    })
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
        self.properties(Some(ty), properties, !built_in);
    }

    fn properties(&self, ty: Option<&str>, properties: &mut [Property], arguments: bool) {
        for prop in properties {
            let value = std::mem::replace(&mut prop.value, Expr::Unit);
            prop.value = match resource_kind(ty, &prop.name) {
                Some(
                    ResourceKind::Image
                    | ResourceKind::Svg
                    | ResourceKind::Video
                    | ResourceKind::Model
                    | ResourceKind::Audio
                    | ResourceKind::Transcript
                    | ResourceKind::FluentResources,
                ) => self.path(value),
                Some(ResourceKind::SourceText) if self.web => {
                    Expr::call(PROJECT_PATH, vec![self.project.clone(), value])
                },
                Some(kind @ (ResourceKind::FontList | ResourceKind::TypstModules)) if self.web => {
                    Expr::call(
                        LIST,
                        vec![
                            self.project.clone(),
                            value,
                            Expr::Bool(kind == ResourceKind::TypstModules),
                        ],
                    )
                },
                _ if arguments => self.argument(value),
                _ => value, // Native resolves project files through the project loader.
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
                self.properties(None, settings, false);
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

/// Recover the declaring file for a bound path whose relative value must
/// first be expanded by the resource consumer.
pub(crate) fn path_origin(expr: &Expr) -> (Option<(&str, bool)>, &Expr) {
    if let Expr::Call(callee, args) = expr
        && matches!(callee.as_ref(), Expr::Ident(name) if name == PATH)
        && let [base, web, source] = args.as_slice()
        && let (Expr::Str(base), Expr::Bool(web)) = (&base.value, &web.value)
    {
        (Some((base, *web)), &source.value)
    } else {
        (None, expr)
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
        (PROJECT_PATH, [(_, Value::Str(base)), (_, Value::Str(path))]) => {
            resolve(base, true, path).map(Value::Str)
        },
        (PATH | PROJECT_PATH, _) => {
            Err(EvalError::TypeMismatch("resource path must be a string".into()))
        },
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
