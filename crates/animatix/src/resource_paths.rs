//! Bind media paths to source files before component expansion. Only built-in
//! resource properties turn strings into paths; component parameters remain
//! ordinary values when used for anything else.

use std::collections::HashSet;
use std::path::Path;

use animatix_syntax::ast::{Expr, InlineItem, PositionalArg, Property, Stmt};
use animatix_syntax::module::{
    LoadedProgram, ModuleError, ModuleGraph,
    resource_markers::{ARGUMENT, LIST, PATH, PROJECT_PATH},
};
use animatix_syntax::visit::{
    AstFolder, AstVisitor, walk_expr, walk_fold_inline_item, walk_fold_stmt, walk_inline_item,
    walk_stmt,
};
use animatix_syntax::walk::{walk_inline_items, walk_stmts};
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
) -> Result<(LoadedProgram, Option<LoadedProgram>), ModuleError> {
    let web = entry_url.is_some();
    graph.load_program_mapped(
        entry,
        source,
        |statements| has_resource_sink(statements, web),
        |path, statements| {
            let (base, project, web) = match entry_url {
                Some(url) => (module_url(url, entry, path), url.to_string(), true),
                None => {
                    let absolute = std::path::absolute(path);
                    let path = absolute.as_deref().unwrap_or(path);
                    (path.to_string_lossy().into_owned(), String::new(), false)
                },
            };
            let url_actors = collect_url_actors(&statements);
            Origin {
                base: Expr::Str(base),
                project: Expr::Str(project),
                web,
                url_actors,
            }
            .fold_stmts(statements)
        },
    )
}

fn binds_resource(ty: Option<&str>, name: &str, web: bool) -> bool {
    match resource_kind(ty, name) {
        Some(
            ResourceKind::Image
            | ResourceKind::Svg
            | ResourceKind::Video
            | ResourceKind::Model
            | ResourceKind::Audio
            | ResourceKind::Transcript
            | ResourceKind::FluentResources,
        ) => true,
        Some(ResourceKind::SourceText | ResourceKind::FontList) => web,
        None => false,
    }
}

fn declaration_has_sink(
    ty: &str,
    positional_args: &[PositionalArg],
    props: &[Property],
    web: bool,
) -> bool {
    if is_url_media_type(ty) {
        return true;
    }
    if props.iter().any(|prop| binds_resource(Some(ty), &prop.name, web)) {
        return true;
    }
    if animatix_core::builtins::catalog::catalog_lookup(ty).is_some()
        && let Some(keys) = animatix_core::builtins::positional_keys_for_type(ty)
    {
        return positional_args
            .iter()
            .enumerate()
            .any(|(idx, _)| keys.get(idx).is_some_and(|key| binds_resource(Some(ty), key, web)));
    }
    false
}

struct ResourceSinkScanner {
    web: bool,
    found: bool,
}

impl<'ast> AstVisitor<'ast> for ResourceSinkScanner {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if self.found {
            return;
        }
        match stmt {
            Stmt::ActorDecl {
                ty,
                positional_args,
                props,
                ..
            } if declaration_has_sink(ty, positional_args, props, self.web) => {
                self.found = true;
                return;
            },
            Stmt::Assignment { property, .. }
                if matches!(property.as_str(), "source" | "src" | "transcript") =>
            {
                self.found = true;
                return;
            },
            Stmt::Config { settings, .. }
            | Stmt::Scene {
                config: settings, ..
            } if settings.iter().any(|prop| binds_resource(None, &prop.name, self.web)) => {
                self.found = true;
                return;
            },
            _ => {}, // Descend through the shared AST visitor.
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if self.found {
            return;
        }
        if let Expr::Construct(ty, props) = expr
            && animatix_core::builtins::catalog::catalog_lookup(ty).is_some()
            && props.iter().any(|prop| binds_resource(Some(ty), &prop.name, self.web))
        {
            self.found = true;
            return;
        }
        walk_expr(self, expr);
    }

    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        if self.found {
            return;
        }
        if let InlineItem::Labeled {
            ty,
            positional_args,
            props,
            ..
        }
        | InlineItem::Anonymous {
            ty,
            positional_args,
            props,
            ..
        } = item
            && declaration_has_sink(ty, positional_args, props, self.web)
        {
            self.found = true;
            return;
        }
        walk_inline_item(self, item);
    }
}

fn has_resource_sink(statements: &[Stmt], web: bool) -> bool {
    let mut scanner = ResourceSinkScanner { web, found: false };
    for stmt in statements {
        scanner.visit_stmt(stmt);
        if scanner.found {
            return true;
        }
    }
    false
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
    /// Code or diff text file relative to the project entry.
    SourceText,
    /// List of project-entry-relative font files.
    FontList,
}

/// Classify an actor property, or a scene/config setting when `actor` is None.
pub fn resource_kind(actor: Option<&str>, property: &str) -> Option<ResourceKind> {
    use ResourceKind::*;
    use animatix_core::caps::{MediaKind, TextKind};
    use animatix_core::spatial::SpatialRole;

    let Some(actor_ty) = actor else {
        return (property == "font_files").then_some(FontList);
    };
    if actor_ty == animatix_core::builtins::FLUENT_RESOURCES_TYPE && property == "source" {
        return Some(FluentResources);
    }
    let caps = animatix_core::builtins::caps_for_type(actor_ty)?;
    match property {
        "src" => match caps.media {
            Some(MediaKind::Image) => Some(Image),
            Some(MediaKind::Svg) => Some(Svg),
            _ => None,
        },
        "source" => match (caps.media, caps.spatial, caps.text) {
            (Some(MediaKind::Image), _, _) => Some(Image),
            (Some(MediaKind::Svg), _, _) => Some(Svg),
            (Some(MediaKind::Video), _, _) => Some(Video),
            (Some(MediaKind::Audio), _, _) => Some(Audio),
            (_, SpatialRole::Mesh, _) => Some(Model),
            (_, _, Some(TextKind::Code)) => Some(SourceText),
            _ => None,
        },
        "texture" if caps.spatial == SpatialRole::Mesh => Some(Image),
        "transcript" if caps.transcript => Some(Transcript),
        "diff_file" if caps.text == Some(TextKind::Code) => Some(SourceText),
        _ => None,
    }
}

fn is_url_media_type(ty: &str) -> bool {
    animatix_core::builtins::caps_for_type(ty).is_some_and(|c| c.is_url_media())
}

fn collect_url_actors(statements: &[Stmt]) -> HashSet<String> {
    let mut url_actors = HashSet::new();
    walk_stmts(statements, &mut |stmt| {
        if let Stmt::ActorDecl {
            label,
            ty,
            children,
            ..
        } = stmt
        {
            if is_url_media_type(ty) {
                url_actors.insert(label.clone());
            }
            collect_inline_url_actors(children, label, &mut url_actors);
        }
    });
    url_actors
}

fn collect_inline_url_actors(items: &[InlineItem], parent: &str, url_actors: &mut HashSet<String>) {
    walk_inline_items(items, &mut |item| {
        if let InlineItem::Labeled { label, ty, .. } = item
            && is_url_media_type(ty)
        {
            url_actors.insert(label.clone());
            url_actors.insert(format!("{parent}.{label}"));
        }
    });
}

struct Origin {
    base: Expr,
    project: Expr,
    web: bool,
    url_actors: HashSet<String>,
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

    fn bind_resource_value(
        &self,
        ty: Option<&str>,
        name: &str,
        value: Expr,
        arguments: bool,
    ) -> Expr {
        match resource_kind(ty, name) {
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
            Some(ResourceKind::FontList) if self.web => {
                Expr::call(LIST, vec![self.project.clone(), value, Expr::Bool(false)])
            },
            _ if arguments => self.argument(value),
            _ => value, // Native resolves project files through the project loader.
        }
    }

    fn declaration(&self, ty: &str, properties: &mut [Property]) {
        let built_in = animatix_core::builtins::catalog::catalog_lookup(ty).is_some();
        self.properties(Some(ty), properties, !built_in);
    }

    fn declaration_with_positional(
        &self,
        ty: &str,
        positional_args: &mut [PositionalArg],
        properties: &mut [Property],
    ) {
        let built_in = animatix_core::builtins::catalog::catalog_lookup(ty).is_some();
        if built_in {
            if let Some(keys) = animatix_core::builtins::positional_keys_for_type(ty) {
                for (idx, arg) in positional_args.iter_mut().enumerate() {
                    if let Some(&key) = keys.get(idx) {
                        let value = std::mem::replace(&mut arg.value, Expr::Unit);
                        arg.value = self.bind_resource_value(Some(ty), key, value, false);
                    }
                }
            }
        } else {
            for arg in positional_args {
                let value = std::mem::replace(&mut arg.value, Expr::Unit);
                arg.value = self.argument(value);
            }
        }
        self.properties(Some(ty), properties, !built_in);
    }

    fn properties(&self, ty: Option<&str>, properties: &mut [Property], arguments: bool) {
        for prop in properties {
            let value = std::mem::replace(&mut prop.value, Expr::Unit);
            prop.value = self.bind_resource_value(ty, &prop.name, value, arguments);
        }
    }

    fn is_direct_url_assignment(
        &self,
        target: &[animatix_syntax::ast::TargetSegment],
        property: &str,
    ) -> bool {
        if target.is_empty() {
            return self.url_actors.contains(property);
        }
        if !property.is_empty() {
            return false;
        }
        let full_target = target
            .iter()
            .map(animatix_syntax::ast::TargetSegment::label_str)
            .collect::<Vec<_>>()
            .join(".");
        self.url_actors.contains(&full_target)
            || target.last().is_some_and(|seg| self.url_actors.contains(seg.label_str()))
    }
}

impl AstFolder for Origin {
    fn fold_stmt(&mut self, statement: Stmt) -> Stmt {
        let mut statement = walk_fold_stmt(self, statement);
        match &mut statement {
            Stmt::ActorDecl {
                ty,
                positional_args,
                props,
                ..
            } => {
                self.declaration_with_positional(ty, positional_args, props);
            },
            Stmt::ComponentDef(component, _) => {
                for param in &mut component.params {
                    param.default = param.default.take().map(|value| self.argument(value));
                }
            },
            Stmt::Assignment {
                target,
                property,
                value,
                ..
            } if matches!(property.as_str(), "source" | "src" | "transcript")
                || self.is_direct_url_assignment(target, property) =>
            {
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
        if let InlineItem::Labeled {
            ty,
            positional_args,
            props,
            ..
        }
        | InlineItem::Anonymous {
            ty,
            positional_args,
            props,
            ..
        } = &mut item
        {
            self.declaration_with_positional(ty, positional_args, props);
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
            Err(EvalError::TypeMismatch("expected {name, file} resource pair".into()))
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
