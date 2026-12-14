use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use animatix_syntax::ast::Expr;

use super::component_methods::seed_component_methods;
use super::ident_refs::{referenced_expr_names, referenced_names};

use crate::ast::Stmt;
use crate::timeline::env::{Environment, Value};
use crate::timeline::{EvalError, utils};

pub(super) fn function_module_environment(
    context: &Arc<crate::module::FunctionContext>,
    path: &Path,
    caller_env: &Environment,
    params: &[crate::ast::ParamDef],
    body: &[Stmt],
    component_scope: Option<&Arc<crate::timeline::env::ComponentMethodScope>>,
) -> Result<Environment, EvalError> {
    let module = context.modules.get(path).ok_or_else(|| {
        EvalError::UnsupportedConstruct(format!(
            "function source module '{}' is missing from its loaded context",
            path.display()
        ))
    })?;
    let mut env = crate::timeline::builtins::standard_environment();
    env.inherit_native_callables_from(caller_env);
    if path != Path::new("<animatix-memory-root>") {
        env.set_source_path(Some(Arc::new(path.to_path_buf())));
    }
    crate::timeline::BuiltInColorscheme::DefaultDark
        .resolved()
        .seed_environment(&mut env);
    for (name, template) in &module.visible_functions {
        env.set(name, user_function_value(name, template, Some(Arc::clone(context))));
    }
    env.inherit_host_context_from(caller_env);
    env.set_function_context(Some(Arc::clone(context)));
    // Only the namespaces this function body (or a module `let` it pulls in)
    // actually references need to be seeded. Re-evaluating every namespace
    // export — in particular the shared `Colorscheme`s — on every call is the
    // dominant build-time cost for small component methods.
    let needed = needed_module_references(module, params, body);
    for (alias, namespace) in &module.namespaces {
        let prefix = format!("{alias}::");
        if namespace_needed(&needed, &prefix) {
            seed_module_namespace(&mut env, &prefix, namespace, context, &needed)?;
        }
    }
    let dims = crate::timeline::SceneDimensions::default();
    if !env.has_host_global("scene_width") {
        env.set_host_global("scene_width", Value::Num(dims.width as f64));
    }
    if !env.has_host_global("scene_height") {
        env.set_host_global("scene_height", Value::Num(dims.height as f64));
    }
    if env.canvas_defaults.is_none() {
        env.set_canvas_defaults(dims.width, dims.height);
    }
    seed_component_methods(&mut env, component_scope, Some(Arc::clone(context)));
    env.set_active_component_scope(component_scope.cloned());
    seed_referenced_module_lets(module, &mut env, &needed)?;
    Ok(env)
}

fn module_lets(module: &crate::module::FunctionModule) -> HashMap<String, &Expr> {
    module
        .statements
        .iter()
        .filter_map(|statement| match statement {
            Stmt::LetDecl { name, value, .. } => Some((name.clone(), value)),
            _ => None,
        })
        .collect()
}

/// Identifiers a function body reads, transitively extended through the
/// module-level `let`s those identifiers name, and minus bound parameters.
fn needed_module_references(
    module: &crate::module::FunctionModule,
    params: &[crate::ast::ParamDef],
    body: &[Stmt],
) -> HashSet<String> {
    let module_lets = module_lets(module);
    let mut needed = referenced_names(body);
    for param in params {
        if let Some(default) = &param.default {
            needed.extend(referenced_expr_names(default));
        }
    }
    for param in params {
        needed.remove(&param.name);
    }
    // A module `let` may itself read namespaces or other lets; pull those in so
    // the namespace and let seeding below stays complete.
    let mut stack = needed.iter().cloned().collect::<Vec<_>>();
    while let Some(name) = stack.pop() {
        let Some(expression) = module_lets.get(&name) else {
            continue;
        };
        for dependency in referenced_expr_names(expression) {
            if needed.insert(dependency.clone()) {
                stack.push(dependency);
            }
        }
    }
    needed
}

/// Whether any needed identifier addresses an export under `prefix` (e.g.
/// `palette::`), including a bare module-path reference to the namespace itself.
fn namespace_needed(needed: &HashSet<String>, prefix: &str) -> bool {
    let alias = prefix.trim_end_matches("::").rsplit("::").next().unwrap_or(prefix);
    needed.iter().any(|name| {
        name.starts_with(prefix) || name == alias || name.ends_with(&format!("::{alias}"))
    })
}

fn seed_referenced_module_lets(
    module: &crate::module::FunctionModule,
    env: &mut Environment,
    needed: &HashSet<String>,
) -> Result<(), EvalError> {
    let module_lets = module_lets(module);
    let mut loaded = HashSet::new();
    let mut visiting = HashSet::new();
    for name in needed {
        if module_lets.contains_key(name) {
            seed_module_let(name, &module_lets, env, &mut loaded, &mut visiting)?;
        }
    }
    Ok(())
}

fn seed_module_let(
    name: &str,
    module_lets: &HashMap<String, &Expr>,
    env: &mut Environment,
    loaded: &mut HashSet<String>,
    visiting: &mut HashSet<String>,
) -> Result<(), EvalError> {
    if env.has_host_global(name) {
        loaded.insert(name.to_string());
        return Ok(());
    }
    if loaded.contains(name) {
        return Ok(());
    }
    if !visiting.insert(name.to_string()) {
        return Err(EvalError::UnsupportedConstruct(format!(
            "cyclic module-level let dependency involving '{name}'"
        )));
    }
    let expression = module_lets[name];
    for dependency in referenced_expr_names(expression) {
        if module_lets.contains_key(&dependency) {
            seed_module_let(&dependency, module_lets, env, loaded, visiting)?;
        }
    }
    let value = utils::evaluate_expr(expression, env)?;
    if name == "t" {
        env.set_authored_t(value);
    } else {
        env.set(name, value);
    }
    visiting.remove(name);
    loaded.insert(name.to_string());
    Ok(())
}

fn seed_module_namespace(
    env: &mut Environment,
    prefix: &str,
    namespace: &crate::module::Namespace,
    context: &Arc<crate::module::FunctionContext>,
    needed: &HashSet<String>,
) -> Result<(), EvalError> {
    for (name, template) in &namespace.function_exports {
        env.set(
            &format!("{prefix}{name}"),
            user_function_value(name, template, Some(Arc::clone(context))),
        );
    }
    for (name, expression) in &namespace.exports {
        let value = utils::evaluate_expr(expression, env)?;
        env.set(&format!("{prefix}{name}"), value);
    }
    for (alias, nested) in &namespace.namespaces {
        let nested_prefix = format!("{prefix}{alias}::");
        if namespace_needed(needed, &nested_prefix) {
            seed_module_namespace(env, &nested_prefix, nested, context, needed)?;
        }
    }
    Ok(())
}

pub(crate) fn user_function_value(
    name: &str,
    template: &crate::module::FnTemplate,
    function_context: Option<Arc<crate::module::FunctionContext>>,
) -> Value {
    Value::UserFn {
        name: name.to_string(),
        params: Arc::new(template.params.clone()),
        return_type: template.return_type.clone(),
        body: Arc::new(template.body.clone()),
        function_context,
        definition_path: Some(template.definition_path.clone()),
        component_scope: None,
    }
}

/// Collect pure function declarations from the AST so the build environment
/// can seed them as callable [`Value::UserFn`] values.
type UserFnSeed =
    (String, Vec<crate::ast::ParamDef>, Option<crate::ast::TypeAnnotation>, Vec<Stmt>);

pub(crate) fn collect_user_fns(ast: &[Stmt]) -> Vec<UserFnSeed> {
    let mut fns = Vec::new();
    for stmt in ast {
        if let Stmt::FnDecl {
            name,
            params,
            return_type,
            body,
            ..
        } = stmt
        {
            fns.push((name.clone(), params.clone(), return_type.clone(), body.clone()));
        }
    }
    fns
}

/// Build a lexical function context for public AST-only build APIs that do
/// not receive a ModuleGraph. This keeps sibling functions and top-level lets
/// tied to their source body instead of accidentally capturing caller locals.
pub(crate) fn context_from_ast(
    ast: &[Stmt],
    namespaces: &std::collections::HashMap<String, crate::module::Namespace>,
) -> (Arc<crate::module::FunctionContext>, std::path::PathBuf) {
    context_from_ast_at(ast, namespaces, None)
}

/// Build the AST-only context while retaining an optional file identity for
/// source-relative assets.
pub(crate) fn context_from_ast_at(
    ast: &[Stmt],
    namespaces: &std::collections::HashMap<String, crate::module::Namespace>,
    source_path: Option<&Path>,
) -> (Arc<crate::module::FunctionContext>, std::path::PathBuf) {
    let path = source_path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::path::PathBuf::from("<animatix-memory-root>"));
    let mut functions = std::collections::HashMap::new();
    for statement in ast {
        if let Stmt::FnDecl {
            is_pub,
            name,
            params,
            return_type,
            body,
            span,
        } = statement
        {
            functions.insert(
                name.clone(),
                crate::module::FnTemplate {
                    params: params.clone(),
                    return_type: return_type.clone(),
                    body: body.clone(),
                    is_pub: *is_pub,
                    definition_path: path.clone(),
                    span: *span,
                    instance_index: None,
                    component_captures: Vec::new(),
                },
            );
        }
    }
    let module = crate::module::FunctionModule {
        statements: ast.to_vec(),
        functions: functions.clone(),
        visible_functions: functions.clone(),
        components: Default::default(),
        namespaces: namespaces.clone(),
    };
    let context = crate::module::FunctionContext {
        visible: Arc::new(functions),
        modules: Arc::new(std::collections::HashMap::from([(path.clone(), module)])),
        ..Default::default()
    };
    (Arc::new(context), path)
}
