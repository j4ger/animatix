//! Input evaluation shared with resource preparation, without a Timeline.

use super::*;

/// Bind a preparation-time loop exactly as the timeline builder does, including
/// tuple, vector and color destructuring and its arity diagnostics.
pub fn bind_input_loop(
    env: &mut Environment,
    pattern: &crate::ast::LoopPattern,
    value: Value,
    index: usize,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    process::bind_loop_var(env, pattern, value, index, &mut diagnostics);
    diagnostics
}

/// Seed the standard expression environment, namespace exports and overrides.
///
/// Resource preparation uses the same parsers and VM as timeline construction;
/// callers then walk authored `let` declarations, skipping overridden names.
pub fn prepare_input_environment(
    statements: &[Stmt],
    namespaces: &std::collections::HashMap<String, crate::module::Namespace>,
    overrides: &[(String, String)],
    function_context: Option<&crate::module::FunctionContext>,
    instance_methods: Option<&crate::module::InstanceFnRegistry>,
) -> (Environment, Vec<Diagnostic>) {
    prepare_input_environment_with_themes(
        statements,
        namespaces,
        overrides,
        function_context,
        instance_methods,
        None,
    )
}

/// Like [`prepare_input_environment`], also resolving custom themes from `theme_catalog`.
pub fn prepare_input_environment_with_themes(
    statements: &[Stmt],
    namespaces: &std::collections::HashMap<String, crate::module::Namespace>,
    overrides: &[(String, String)],
    function_context: Option<&crate::module::FunctionContext>,
    instance_methods: Option<&crate::module::InstanceFnRegistry>,
    theme_catalog: Option<&ThemeCatalog>,
) -> (Environment, Vec<Diagnostic>) {
    prepare_input_environment_with_inputs(
        statements,
        namespaces,
        overrides,
        &std::collections::BTreeMap::new(),
        function_context,
        instance_methods,
        theme_catalog,
    )
}

struct PreInputEnv {
    env: Environment,
    work_schema: crate::timeline::WorkInputSchema,
    selected_theme: Option<ActiveTheme>,
    selected_appearance: Option<Appearance>,
    diagnostics: Vec<Diagnostic>,
}

fn prepare_pre_input_environment(
    statements: &[Stmt],
    namespaces: &std::collections::HashMap<String, crate::module::Namespace>,
    function_context: Option<&crate::module::FunctionContext>,
    instance_methods: Option<&crate::module::InstanceFnRegistry>,
    theme_catalog: Option<&ThemeCatalog>,
) -> PreInputEnv {
    let mut env = crate::timeline::builtins::standard_environment();
    let mut diagnostics = Vec::new();
    let fallback_context = function_context
        .is_none()
        .then(|| fn_eval::context_from_ast(statements, namespaces));
    let function_context = function_context
        .map(|context| std::sync::Arc::new(context.clone()))
        .or_else(|| fallback_context.as_ref().map(|(context, _)| context.clone()));
    env.set_function_context(function_context.clone());
    if let Some(methods) = instance_methods {
        install_input_methods(&mut env, methods, function_context.as_deref());
    }
    let fallback_path = fallback_context.as_ref().map(|(_, path)| path.clone());
    let mut seeded = std::collections::HashSet::new();
    if let Some(context) = &function_context {
        for (name, template) in context.visible.iter() {
            env.set(name, fn_eval::user_function_value(name, template, Some(context.clone())));
            seeded.insert(name.clone());
        }
        for (alias, namespace) in namespaces {
            seed_input_namespace_functions(
                &mut env,
                &format!("{alias}::"),
                namespace,
                context,
                &mut seeded,
            );
        }
    }
    for (name, params, return_type, body) in fn_eval::collect_user_fns(statements) {
        if seeded.contains(&name) {
            continue;
        }
        env.set(
            &name,
            Value::UserFn {
                name: name.clone(),
                params: std::sync::Arc::new(params),
                return_type,
                body: std::sync::Arc::new(body),
                function_context: function_context.clone(),
                definition_path: fallback_path.clone(),
                component_scope: None,
            },
        );
        seeded.insert(name);
    }
    BuiltInTheme::Studio.resolved(Appearance::Dark).seed_environment(&mut env);
    let default_dims = SceneDimensions::default();
    env.set_host_global("scene_width", Value::Num(default_dims.width as f64));
    env.set_host_global("scene_height", Value::Num(default_dims.height as f64));
    env.set_canvas_defaults(default_dims.width, default_dims.height);
    for (alias, namespace) in namespaces {
        post::seed_namespace_environment(&mut env, &mut diagnostics, alias, namespace);
    }
    let dims = config::evaluate_configured_canvas_size(statements, &env, &mut diagnostics)
        .map_or_else(SceneDimensions::default, |(width, height)| SceneDimensions { width, height });
    env.set_host_global("scene_width", Value::Num(dims.width as f64));
    env.set_host_global("scene_height", Value::Num(dims.height as f64));
    env.set_canvas_defaults(dims.width, dims.height);
    let resolve_theme = |name: &str| -> Option<ActiveTheme> {
        theme_catalog
            .and_then(|catalog| catalog.resolve(name))
            .or_else(|| BuiltInTheme::from_name(name).map(ActiveTheme::BuiltIn))
    };
    let mut selected_theme: Option<ActiveTheme> = None;
    let mut selected_appearance: Option<Appearance> = None;
    for statement in statements {
        if matches!(statement, Stmt::Scene { .. }) {
            break;
        }
        let Stmt::Config { settings, .. } = statement else {
            continue;
        };
        for setting in settings {
            match setting.name.as_str() {
                "theme" => {
                    if let Some(name) = config_string_value(&setting.value)
                        && let Some(theme) = resolve_theme(&name)
                    {
                        selected_theme = Some(theme);
                    }
                },
                "appearance" => {
                    if let Expr::Ident(name) = &setting.value
                        && let Some(appearance) = Appearance::from_name(name)
                    {
                        selected_appearance = Some(appearance);
                    }
                },
                _ => {},
            }
        }
    }
    if selected_theme.is_some() || selected_appearance.is_some() {
        let theme = selected_theme.clone().unwrap_or(ActiveTheme::BuiltIn(BuiltInTheme::Studio));
        let appearance = selected_appearance.unwrap_or(Appearance::Auto);
        theme.resolved(appearance).seed_environment(&mut env);
    }
    let mut work_schema = crate::timeline::WorkInputSchema::default();
    let mut ignored_schema_diags = Vec::new();
    for statement in statements {
        if matches!(statement, Stmt::Scene { .. }) {
            break;
        }
        if let Stmt::Config { settings, .. } = statement {
            for setting in settings {
                if setting.name == "inputs" {
                    work_schema = runtime_input_config::parse_work_input_schema(
                        &setting.value,
                        &work_schema,
                        &env,
                        &mut ignored_schema_diags,
                    );
                } else if setting.name == "runtime_inputs" {
                    let (_, specs) = runtime_input_config::parse_runtime_input_specs(
                        &setting.value,
                        &env,
                        &mut ignored_schema_diags,
                    );
                    for spec in specs.values() {
                        if let Some(val) = &spec.default {
                            env.set_host_global(&spec.name, val.clone());
                        }
                    }
                }
            }
        }
    }
    PreInputEnv {
        env,
        work_schema,
        selected_theme,
        selected_appearance,
        diagnostics,
    }
}

/// Like [`prepare_input_environment`], also resolving custom themes and validating
/// structured `input_values` against any declared [`WorkInputSchema`].
///
/// When a work declares `config { inputs: { ... } }`, invalid or out-of-bounds
/// `input_values` or `overrides` leave the declared default seeded during resource
/// preparation so preflight font/asset discovery stays bounded and deterministic
/// while `Timeline::build_with_options` reports the authoritative
/// `InvalidConfigValue` diagnostic.
pub fn prepare_input_environment_with_inputs(
    statements: &[Stmt],
    namespaces: &std::collections::HashMap<String, crate::module::Namespace>,
    overrides: &[(String, String)],
    input_values: &std::collections::BTreeMap<String, Value>,
    function_context: Option<&crate::module::FunctionContext>,
    instance_methods: Option<&crate::module::InstanceFnRegistry>,
    theme_catalog: Option<&ThemeCatalog>,
) -> (Environment, Vec<Diagnostic>) {
    use crate::timeline::input_schema::OutOfBoundsPolicy;

    let PreInputEnv {
        mut env,
        work_schema,
        mut selected_theme,
        mut selected_appearance,
        mut diagnostics,
    } = prepare_pre_input_environment(
        statements,
        namespaces,
        function_context,
        instance_methods,
        theme_catalog,
    );
    let resolve_theme = |name: &str| -> Option<ActiveTheme> {
        theme_catalog
            .and_then(|catalog| catalog.resolve(name))
            .or_else(|| BuiltInTheme::from_name(name).map(ActiveTheme::BuiltIn))
    };
    for spec in work_schema.specs() {
        if let Some(val) = &spec.default {
            env.set_host_global(&spec.name, val.clone());
        }
    }
    let mut override_theme_touched = false;
    for (name, raw_value) in input_values {
        let accepted = if !work_schema.is_empty() {
            let is_builtin_host_flag = matches!(name.as_str(), "theme" | "appearance" | "locale");
            if is_builtin_host_flag && !work_schema.contains(name) {
                Some(raw_value.clone())
            } else {
                work_schema.validate_value(name, raw_value, OutOfBoundsPolicy::Reject).ok()
            }
        } else {
            Some(raw_value.clone())
        };
        if let Some(val) = accepted {
            match (name.as_str(), &val) {
                ("theme", Value::Str(theme_name)) => {
                    if let Some(theme) = resolve_theme(theme_name) {
                        selected_theme = Some(theme);
                        override_theme_touched = true;
                    }
                },
                ("appearance", Value::Str(app_name)) => {
                    if let Some(appearance) = Appearance::from_name(app_name) {
                        selected_appearance = Some(appearance);
                        override_theme_touched = true;
                    }
                },
                _ => {},
            }
            env.set_host_global(name, val);
        }
    }
    let parsed_defines = defines::parse_defines(overrides, &mut diagnostics);
    for define in &parsed_defines {
        match define.name.as_str() {
            "theme" => {
                if let Some(name) = config_string_value(&define.value)
                    && let Some(theme) = resolve_theme(&name)
                {
                    selected_theme = Some(theme);
                    override_theme_touched = true;
                }
            },
            "appearance" => {
                if let Expr::Ident(name) = &define.value
                    && let Some(appearance) = Appearance::from_name(name)
                {
                    selected_appearance = Some(appearance);
                    override_theme_touched = true;
                }
            },
            _ => {},
        }
    }
    if override_theme_touched {
        let theme = selected_theme.unwrap_or(ActiveTheme::BuiltIn(BuiltInTheme::Studio));
        let appearance = selected_appearance.unwrap_or(Appearance::Auto);
        theme.resolved(appearance).seed_environment(&mut env);
    }
    for define in parsed_defines {
        let is_builtin_host_flag =
            matches!(define.name.as_str(), "theme" | "appearance" | "locale");
        if define.name == "appearance"
            && !work_schema.contains("appearance")
            && let Expr::Ident(name) = &define.value
        {
            env.set_host_global(&define.name, Value::Str(name.clone()));
            continue;
        }
        let evaluated = if let Some(spec) = work_schema.get(&define.name)
            && matches!(
                spec.ty,
                crate::timeline::WorkInputType::Enum | crate::timeline::WorkInputType::Str
            )
            && let Expr::Ident(ident) = &define.value
            && env.get_ref_excluding_canvas(ident).is_none()
        {
            Ok(Value::Str(ident.clone()))
        } else {
            evaluate_expr(&define.value, &env)
        };
        match evaluated {
            Ok(value) => {
                if !work_schema.is_empty()
                    && (!is_builtin_host_flag || work_schema.contains(&define.name))
                {
                    if let Ok(validated) =
                        work_schema.validate_value(&define.name, &value, OutOfBoundsPolicy::Reject)
                    {
                        env.set_host_global(&define.name, validated);
                    }
                } else {
                    env.set_host_global(&define.name, value);
                }
            },
            Err(error) => diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!("override '{}': {error}", define.name),
            )),
        }
    }
    (env, diagnostics)
}

/// Extract the declared top-level [`WorkInputSchema`] from expanded statements without
/// running a full timeline build (used by Studio to prune/clamp stale preview overrides
/// after buffer edits before `BuildTarget::build_with_options`).
pub fn extract_work_input_schema(
    statements: &[Stmt],
    namespaces: &std::collections::HashMap<String, crate::module::Namespace>,
    theme_catalog: Option<&ThemeCatalog>,
) -> crate::timeline::WorkInputSchema {
    prepare_pre_input_environment(statements, namespaces, None, None, theme_catalog).work_schema
}

/// Install per-instance component methods into a preparation environment.
/// The table is callable-resolution metadata for resource discovery only; it
/// is not stored in the timeline ECS or frame actor state.
pub fn install_input_methods(
    env: &mut Environment,
    methods: &crate::module::InstanceFnRegistry,
    function_context: Option<&crate::module::FunctionContext>,
) {
    env.clear_component_methods();
    extend_input_methods(env, methods, function_context);
}

/// Add one lexical method registry over the current scope. Timeline-plan
/// mounting uses this to overlay its private local labels temporarily.
pub(crate) fn extend_input_methods(
    env: &mut Environment,
    methods: &crate::module::InstanceFnRegistry,
    function_context: Option<&crate::module::FunctionContext>,
) {
    let function_context = function_context.map(|context| std::sync::Arc::new(context.clone()));
    for (instance_label, templates) in methods {
        let has_private_actor_identity = matches!(
            env.get(instance_label),
            Some(Value::ActorRef(actor)) if !actor.is_caller()
        );
        if !has_private_actor_identity {
            env.set(
                instance_label,
                Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(
                    instance_label.clone(),
                )),
            );
        }
        let scope = fn_eval::component_method_scope(instance_label, templates);
        for (name, template) in templates {
            env.set_component_method(
                instance_label,
                name,
                fn_eval::component_user_function_value(
                    name,
                    template,
                    function_context.clone(),
                    std::sync::Arc::clone(&scope),
                ),
            );
        }
    }
}

fn seed_input_namespace_functions(
    env: &mut Environment,
    prefix: &str,
    namespace: &crate::module::Namespace,
    context: &std::sync::Arc<crate::module::FunctionContext>,
    seeded: &mut std::collections::HashSet<String>,
) {
    for (name, template) in &namespace.function_exports {
        let qualified = format!("{prefix}{name}");
        env.set(&qualified, fn_eval::user_function_value(name, template, Some(context.clone())));
        seeded.insert(qualified);
    }
    for (alias, nested) in &namespace.namespaces {
        seed_input_namespace_functions(env, &format!("{prefix}{alias}::"), nested, context, seeded);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BinaryOp, Expr, LoopPattern};

    fn parse(source: &str) -> Vec<Stmt> {
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        ast.expect("parsed source")
    }

    fn color_at(env: &Environment, path: &[&str]) -> [f64; 4] {
        let value =
            evaluate_expr(&Expr::Path(path.iter().map(|part| (*part).to_string()).collect()), env)
                .expect("palette color resolves");
        let Value::Color(color) = value else {
            panic!("expected palette color, got {value:?}");
        };
        color
    }

    #[test]
    fn prepared_inputs_seed_overrides_namespaces_pure_functions_and_native_palette() {
        let source = r#"
fn add_one(value: Num) -> Num { return value + 1 }
config { theme: "paper", appearance: dark }
"#;
        let ast = parse(source);
        let mut namespace = crate::module::Namespace::default();
        namespace.exports.insert("factor".to_string(), Expr::Num(2.0));
        let namespaces = std::collections::HashMap::from([("kit".to_string(), namespace)]);
        let overrides = vec![("gain".to_string(), "4".to_string())];

        let (prepared_env, diagnostics) =
            prepare_input_environment(&ast, &namespaces, &overrides, None, None);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let expression = Expr::Binary(
            Box::new(Expr::call("add_one", vec![Expr::Ident("gain".to_string())])),
            BinaryOp::Add,
            Box::new(Expr::QualifiedPath(vec!["kit".to_string(), "factor".to_string()])),
        );
        assert!(matches!(evaluate_expr(&expression, &prepared_env), Ok(Value::Num(7.0))));

        let native = Timeline::build_with_diagnostics(&ast, &namespaces);
        assert!(native.diagnostics.is_empty(), "{:?}", native.diagnostics);
        assert_eq!(
            color_at(&prepared_env, &["theme", "color", "accent"]),
            color_at(&native.output.env, &["theme", "color", "accent"])
        );
        assert_eq!(
            color_at(&prepared_env, &["theme", "color", "ink"]),
            color_at(&native.output.env, &["theme", "color", "ink"])
        );
    }

    #[test]
    fn preparation_loop_binding_matches_native_vec2_and_color_destructuring() {
        let (mut env, diagnostics) =
            prepare_input_environment(&[], &Default::default(), &[], None, None);
        assert!(diagnostics.is_empty());
        let names = |suffix: &str, count: usize| {
            LoopPattern::Tuple((0..count).map(|index| format!("{suffix}{index}")).collect())
        };

        assert!(bind_input_loop(&mut env, &names("v", 2), Value::Vec2([3.0, 5.0]), 0,).is_empty());
        assert!(matches!(env.get("v0"), Some(Value::Num(3.0))));
        assert!(matches!(env.get("v1"), Some(Value::Num(5.0))));

        assert_eq!(
            bind_input_loop(&mut env, &names("c", 4), Value::Color([0.1, 0.2, 0.3, 1.0]), 1,).len(),
            0
        );
        assert!(matches!(env.get("c0"), Some(Value::Num(0.1))));
        assert!(matches!(env.get("c1"), Some(Value::Num(0.2))));
        assert!(matches!(env.get("c2"), Some(Value::Num(0.3))));
        assert!(matches!(env.get("c3"), Some(Value::Num(1.0))));
    }

    #[test]
    fn prepare_input_environment_with_inputs_validates_schema_and_reseeds_theme_overrides() {
        let source = r##"
config {
  theme: "studio",
  appearance: dark,
  inputs: {
    bars(type: int, default: 3, min: 1, max: 6),
    tint(type: color, default: "#112233"),
    title(type: str, default: "Default")
  }
}
"##;
        let ast = parse(source);
        let mut inputs = std::collections::BTreeMap::new();
        inputs.insert("bars".to_string(), Value::Num(99.0)); // out-of-bounds -> keeps default 3
        inputs.insert("tint".to_string(), Value::Str("#ff0088".to_string())); // coerced to Color
        inputs.insert("title".to_string(), Value::Str("FromInputs".to_string()));
        inputs.insert("rogue".to_string(), Value::Str("ignored".to_string())); // undeclared -> rejected
        inputs.insert("theme".to_string(), Value::Str("paper".to_string()));
        inputs.insert("appearance".to_string(), Value::Str("light".to_string()));

        let defines = vec![("title".to_string(), "\"FromSet\"".to_string())];
        let (env, diags) = prepare_input_environment_with_inputs(
            &ast,
            &Default::default(),
            &defines,
            &inputs,
            None,
            None,
            None,
        );
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(env.get("bars"), Some(Value::Num(3.0)));
        assert!(matches!(env.get("tint"), Some(Value::Color([1.0, 0.0, _, 1.0]))));
        assert_eq!(env.get("title"), Some(Value::Str("FromSet".to_string())));
        assert!(env.get("rogue").is_none());

        let expected_paper_light = BuiltInTheme::Paper.resolved(Appearance::Light);
        let mut expected_env = crate::timeline::builtins::standard_environment();
        expected_paper_light.seed_environment(&mut expected_env);
        assert_eq!(
            color_at(&env, &["theme", "color", "ink"]),
            color_at(&expected_env, &["theme", "color", "ink"])
        );
    }
}
