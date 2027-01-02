//! Seed build inputs and lower speech-anchored keys before the statement walk.

use super::*;

/// What the seeding phase hands to the statement walk.
pub(super) struct SeededBuild<'a> {
    /// The input AST with speech-anchored keyframe times lowered.
    ///
    /// Borrows the caller's AST when no speech lowering or declaration
    /// filtering changed anything.
    pub ast: std::borrow::Cow<'a, [Stmt]>,
}

/// Seed the build environment and return the AST the statement walk consumes.
pub(super) fn seed_environment<'a>(
    timeline: &mut Timeline,
    ast: &'a [Stmt],
    namespaces: &std::collections::HashMap<String, crate::module::Namespace>,
    options: &BuildOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> SeededBuild<'a> {
    // Inject only actors referenced by expressions; see `build::referenced_roots` for safety.
    let scan = super::referenced_roots::scan_references(ast);
    timeline.referenced_roots = Some(std::sync::Arc::new(scan.roots));
    timeline.eval_caches.build_lookup_index.replace(Some(Default::default()));
    timeline.stats_used = scan.stats_used;
    timeline.is_animating_used = scan.is_animating_used;
    timeline.faces_referenced = scan.faces_referenced || options.force_synthesize_faces;
    timeline.wildcard_actors = std::sync::Arc::new(scan.wildcard_actors);
    timeline.frame_wildcard_actors = std::sync::Arc::new(scan.frame_wildcard_actors);
    timeline.has_opaque_frame_calls = scan.has_opaque_frame_calls;
    timeline.referenced_properties = std::sync::Arc::new(scan.referenced_properties);
    timeline.build_quality = options.quality.unwrap_or(crate::timeline::BuildQuality::Production);
    timeline.extensions = options.extensions.clone();
    timeline.theme_catalog = options.theme_catalog.clone();
    if let Some(registry) = options.selected_primitive_registry() {
        timeline.primitive_registry = registry;
    }
    // Keep the build-time primitive registry and render behavior table in sync.
    timeline.sync_extension_behaviors();
    if let Some(cache) = options.asset_cache.clone() {
        timeline.asset_cache = cache;
    }
    if options.asset_cache.is_some() || options.observe_disk_sources {
        let assets = std::sync::Arc::make_mut(&mut timeline.asset_cache);
        assets.invalidate_changed_assets();
        assets.set_disk_source_observation(options.observe_disk_sources);
    }
    if let Some(source_path) = options.function_scope {
        timeline
            .env
            .set_source_path(Some(std::sync::Arc::new(source_path.to_path_buf())));
        std::sync::Arc::make_mut(&mut timeline.asset_cache).set_document_dir(source_path.parent());
    }
    load_standard_library(&mut timeline.env);
    if let Some(ctx) = timeline.extensions.as_ref() {
        ctx.install_functions(&mut timeline.env);
    }
    // Seed functions independently of their return annotation.
    let local_functions = super::fn_eval::collect_user_fns(ast);
    let needs_fallback_context = !local_functions.is_empty()
        || options.instance_methods.is_some_and(|methods| !methods.is_empty())
        || options
            .scene_methods
            .is_some_and(|scenes| scenes.values().any(|methods| !methods.is_empty()))
        || namespaces.values().any(namespace_has_functions);
    let fallback_context = (options.function_context.is_none() && needs_fallback_context)
        .then(|| super::fn_eval::context_from_ast_at(ast, namespaces, options.function_scope));
    let function_context = options
        .function_context
        .map(|context| std::sync::Arc::new(context.clone()))
        .or_else(|| fallback_context.as_ref().map(|(context, _)| context.clone()));
    if !timeline.faces_referenced
        && let Some(context) = function_context.as_deref()
    {
        for module in context.modules.values() {
            if super::referenced_roots::scan_references(&module.statements).faces_referenced {
                timeline.faces_referenced = true;
                break;
            }
        }
    }
    timeline.env.set_function_context(function_context.clone());
    if let Some(instance_methods) = options.instance_methods {
        crate::timeline::build::install_input_methods(
            &mut timeline.env,
            instance_methods,
            function_context.as_deref(),
        );
    }
    if let Some(component_origins) = options.component_origins {
        timeline.deferred_build.component_origins = component_origins.clone();
    }
    let function_scope = options
        .function_scope
        .or_else(|| fallback_context.as_ref().map(|(_, path)| path.as_path()));
    let mut seeded_functions = std::collections::HashSet::new();
    if let (Some(context), Some(scope_path)) = (&function_context, function_scope) {
        if let Some(module) = context.modules.get(scope_path) {
            for (name, template) in &module.visible_functions {
                timeline.env.set(
                    name,
                    super::fn_eval::user_function_value(name, template, Some(context.clone())),
                );
                seeded_functions.insert(name.clone());
            }
            for (alias, namespace) in &module.namespaces {
                seed_namespace_functions(
                    &mut timeline.env,
                    &format!("{alias}::"),
                    namespace,
                    context,
                    &mut seeded_functions,
                );
            }
        }
    } else if let Some(context) = &function_context {
        for (name, template) in context.visible.iter() {
            timeline.env.set(
                name,
                super::fn_eval::user_function_value(name, template, Some(context.clone())),
            );
            seeded_functions.insert(name.clone());
        }
    }
    if let Some(context) = &function_context {
        for (alias, namespace) in namespaces {
            seed_namespace_functions(
                &mut timeline.env,
                &format!("{alias}::"),
                namespace,
                context,
                &mut seeded_functions,
            );
        }
    }
    for (name, params, return_type, body) in local_functions {
        if seeded_functions.contains(&name) {
            continue;
        }
        let definition_path = function_scope.map(std::path::Path::to_path_buf);
        timeline.env.set(
            &name,
            Value::UserFn {
                name: name.clone(),
                params: std::sync::Arc::new(params),
                return_type,
                body: std::sync::Arc::new(body),
                function_context: function_context.clone(),
                definition_path,
                component_scope: None,
            },
        );
        seeded_functions.insert(name);
    }
    seed_host_actor_references(&mut timeline.env, ast);
    timeline.seed_default_colorscheme(BuiltInTheme::Studio.resolved(Appearance::Dark));
    // Seed default canvas globals before namespace exports, then evaluate
    // configured `canvas_size` expressions once namespace bindings are live.
    let default_canvas = timeline.canvas_dimensions();
    seed_canvas_globals(&mut timeline.env, default_canvas.width, default_canvas.height);

    timeline.seed_role_values();

    for (alias, namespace) in namespaces {
        seed_namespace_exports(timeline, diagnostics, alias, namespace);
    }

    timeline.canvas_size = options.canvas_override.or_else(|| {
        super::config::evaluate_configured_canvas_size(ast, &timeline.env, diagnostics)
    });
    let canvas = timeline.canvas_dimensions();
    seed_canvas_globals(&mut timeline.env, canvas.width, canvas.height);

    for stmt in ast {
        if let Stmt::Config { settings, .. } = stmt {
            timeline.apply_config_settings(settings, diagnostics);
        }
    }
    apply_cli_theme_overrides(timeline, options, diagnostics);
    super::project_fonts::apply(timeline, ast, diagnostics);

    timeline.seed_style_values();

    // Inject carry before the walk so declarations and writes can see it.
    if let Some(carry) = options.carry {
        timeline.inject_carry_bag(
            carry.bag,
            carry.source_timeline,
            carry.source_duration_ms,
            carry.dims,
            diagnostics,
        );
    }

    seed_cli_defines(timeline, options, diagnostics);
    crate::timeline::messages::seed(timeline, ast, diagnostics);

    let ast = lower_speech_inputs(timeline, ast, options, diagnostics);

    SeededBuild { ast }
}

/// Pre-scan speech transcripts, lower speech-anchored keyframes, and drop
/// `FluentResources` declarations the build does not need.
fn lower_speech_inputs<'a>(
    timeline: &mut Timeline,
    ast: &'a [Stmt],
    options: &BuildOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> std::borrow::Cow<'a, [Stmt]> {
    // Pre-scan transcripts for speech keys. Actor declarations later attach the
    // components using their resolved labels.
    let mut transcripts = std::collections::HashMap::new();
    if super::speech::needs_speech_transcript_prepass(ast) {
        let mut transcript_env = timeline.env.clone();
        let overridden = timeline.cli_defines.clone();
        let beat_ms = timeline.beat_duration_ms();
        super::speech::collect_transcripts_from_ast(
            ast,
            std::sync::Arc::make_mut(&mut timeline.asset_cache),
            &mut transcripts,
            &mut transcript_env,
            &overridden,
            beat_ms,
        );
    }

    let ast = super::speech::lower_speech_keyframes(
        ast,
        &transcripts,
        timeline.build_quality,
        options.draft_cue_times,
        diagnostics,
    );

    let drop_fluent = |stmt: &Stmt| matches!(stmt, Stmt::ActorDecl { ty, .. } if ty == animatix_core::builtins::FLUENT_RESOURCES_TYPE);
    match ast {
        std::borrow::Cow::Borrowed(ast) => {
            if ast.iter().any(drop_fluent) {
                let mut owned = ast.to_vec();
                owned.retain(|stmt| !drop_fluent(stmt));
                std::borrow::Cow::Owned(owned)
            } else {
                std::borrow::Cow::Borrowed(ast)
            }
        },
        std::borrow::Cow::Owned(mut owned) => {
            owned.retain(|stmt| !drop_fluent(stmt));
            std::borrow::Cow::Owned(owned)
        },
    }
}

fn seed_canvas_globals(env: &mut Environment, width: u32, height: u32) {
    env.set_host_global("scene_width", Value::Num(f64::from(width)));
    env.set_host_global("scene_height", Value::Num(f64::from(height)));
    env.set_canvas_defaults(width, height);
}

fn namespace_has_functions(namespace: &crate::module::Namespace) -> bool {
    !namespace.function_exports.is_empty()
        || namespace.namespaces.values().any(namespace_has_functions)
}

/// Apply any `--theme` or `--appearance` (`--set ...`) overrides before style
/// defaults are seeded so one `.amx` source can render multiple themes or
/// polarities.
fn apply_cli_theme_overrides(
    timeline: &mut Timeline,
    options: &BuildOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let raw_overrides: Vec<(String, String)> = options
        .defines
        .iter()
        .filter(|(name, _)| matches!(name.as_str(), "theme" | "appearance"))
        .cloned()
        .collect();
    if raw_overrides.is_empty() {
        return;
    }
    let parsed = super::defines::parse_defines(&raw_overrides, diagnostics);
    let mut theme_override = None;
    let mut appearance_override = None;
    for define in &parsed {
        match define.name.as_str() {
            "theme" => theme_override = Some(&define.value),
            "appearance" => appearance_override = Some(&define.value),
            _ => {},
        }
    }
    let mut theme_touched = false;
    if let Some(expr) = theme_override
        && timeline.apply_theme_config(expr, diagnostics)
    {
        theme_touched = true;
    }
    if let Some(expr) = appearance_override
        && timeline.apply_appearance_config(expr, diagnostics)
    {
        theme_touched = true;
    }
    if theme_touched {
        timeline.apply_active_theme();
    }
}

/// Apply typed work-input values and command-line bindings after namespace exports and carry inputs exist.
fn seed_cli_defines(
    timeline: &mut Timeline,
    options: &BuildOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    use crate::timeline::input_schema::{OutOfBoundsPolicy, WorkInputType};

    if let Some(input_values) = options.input_values {
        for (name, raw_value) in input_values {
            if !timeline.work_input_schema.is_empty() {
                match timeline.work_input_schema.validate_value(
                    name,
                    raw_value,
                    OutOfBoundsPolicy::Reject,
                ) {
                    Ok(validated) => {
                        timeline.cli_defines.insert(name.clone());
                        timeline.env.set_host_global(name, validated);
                    },
                    Err(err) => {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::InvalidConfigValue,
                                DiagnosticPhase::Build,
                                err.to_string(),
                            )
                            .with_subject(name.as_str()),
                        );
                    },
                }
            } else {
                timeline.cli_defines.insert(name.clone());
                timeline.env.set_host_global(name, raw_value.clone());
            }
        }
    }

    // Overrides may read the colorscheme, exports, and carried values. Same-name
    // authored `let` declarations are defaults (see `process_body`).
    let cli_defines = super::defines::parse_defines(options.defines, diagnostics);
    for define in &cli_defines {
        let is_builtin_host_flag =
            matches!(define.name.as_str(), "theme" | "appearance" | "locale");
        if define.name == "appearance"
            && !timeline.work_input_schema.contains("appearance")
            && let crate::ast::Expr::Ident(name) = &define.value
        {
            timeline.cli_defines.insert(define.name.clone());
            timeline.env.set_host_global(&define.name, Value::Str(name.clone()));
            continue;
        }

        let evaluated = if let Some(spec) = timeline.work_input_schema.get(&define.name)
            && matches!(spec.ty, WorkInputType::Enum | WorkInputType::Str)
            && let crate::ast::Expr::Ident(ident) = &define.value
            && timeline.env.get_ref_excluding_canvas(ident).is_none()
        {
            Ok(Value::Str(ident.clone()))
        } else {
            crate::timeline::evaluate_expr(&define.value, &timeline.env)
        };

        match evaluated {
            Ok(value) => {
                if !timeline.work_input_schema.is_empty()
                    && (!is_builtin_host_flag || timeline.work_input_schema.contains(&define.name))
                {
                    match timeline.work_input_schema.validate_value(
                        &define.name,
                        &value,
                        OutOfBoundsPolicy::Reject,
                    ) {
                        Ok(validated) => {
                            timeline.cli_defines.insert(define.name.clone());
                            timeline.env.set_host_global(&define.name, validated);
                        },
                        Err(err) => {
                            diagnostics.push(
                                Diagnostic::error(
                                    DiagnosticCode::InvalidConfigValue,
                                    DiagnosticPhase::Build,
                                    err.to_string(),
                                )
                                .with_subject(define.name.as_str()),
                            );
                        },
                    }
                } else {
                    timeline.cli_defines.insert(define.name.clone());
                    timeline.env.set_host_global(&define.name, value);
                }
            },
            Err(err) => {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "`--set {}`: the value is not evaluable at build time ({err:?}).",
                            define.name
                        ),
                    )
                    .with_subject(define.name.as_str()),
                );
            },
        }
    }
}

fn seed_namespace_functions(
    env: &mut Environment,
    prefix: &str,
    namespace: &crate::module::Namespace,
    context: &std::sync::Arc<crate::module::FunctionContext>,
    seeded: &mut std::collections::HashSet<String>,
) {
    for (name, template) in &namespace.function_exports {
        let qualified = format!("{prefix}{name}");
        env.set(
            &qualified,
            super::fn_eval::user_function_value(name, template, Some(context.clone())),
        );
        seeded.insert(qualified);
    }
    for (alias, nested) in &namespace.namespaces {
        seed_namespace_functions(env, &format!("{prefix}{alias}::"), nested, context, seeded);
    }
}

fn seed_host_actor_references(env: &mut Environment, ast: &[Stmt]) {
    fn inline_labels(
        items: &[crate::ast::InlineItem],
        parent: &str,
        labels: &mut Vec<String>,
        aliases: &mut std::collections::HashMap<String, Option<String>>,
    ) {
        for item in items {
            match item {
                crate::ast::InlineItem::Labeled {
                    label,
                    array_index,
                    children,
                    ..
                } => {
                    let path = crate::timeline::build::process::qualify_child(label, parent);
                    labels.push(path.clone());
                    if array_index.is_some() {
                        aliases
                            .entry(label.clone())
                            .and_modify(|existing| {
                                if existing.as_deref() != Some(path.as_str()) {
                                    *existing = None;
                                }
                            })
                            .or_insert_with(|| Some(path.clone()));
                    }
                    inline_labels(children, &path, labels, aliases);
                },
                crate::ast::InlineItem::ComponentBody(body) => {
                    walk(body, Some(parent), labels, aliases);
                },
                crate::ast::InlineItem::SlotMarker { .. } => {},
                crate::ast::InlineItem::SlotFill { items, .. }
                | crate::ast::InlineItem::ForLoop { body: items, .. }
                | crate::ast::InlineItem::Anonymous {
                    children: items, ..
                } => {
                    inline_labels(items, parent, labels, aliases);
                },
                crate::ast::InlineItem::Expr(..) | crate::ast::InlineItem::LetDecl { .. } => {},
            }
        }
    }

    fn walk(
        statements: &[Stmt],
        parent: Option<&str>,
        labels: &mut Vec<String>,
        aliases: &mut std::collections::HashMap<String, Option<String>>,
    ) {
        for statement in statements {
            match statement {
                Stmt::ActorDecl {
                    label,
                    array_index,
                    children,
                    ..
                } => {
                    let path = match parent {
                        Some(p) => crate::timeline::build::process::qualify_child(label, p),
                        None => label.clone(),
                    };
                    labels.push(path.clone());
                    if array_index.is_some() {
                        aliases
                            .entry(label.clone())
                            .and_modify(|existing| {
                                if existing.as_deref() != Some(path.as_str()) {
                                    *existing = None;
                                }
                            })
                            .or_insert_with(|| Some(path.clone()));
                    }
                    inline_labels(children, &path, labels, aliases);
                },
                Stmt::Keyframe { body, .. }
                | Stmt::RelativeKeyframe { body, .. }
                | Stmt::RelativeEndKeyframe { body, .. }
                | Stmt::Always { body, .. }
                | Stmt::ForLoop { body, .. }
                | Stmt::Scene { body, .. }
                | Stmt::Block { body, .. } => walk(body, parent, labels, aliases),
                Stmt::Conditional {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    walk(then_branch, parent, labels, aliases);
                    if let Some(else_branch) = else_branch {
                        walk(else_branch, parent, labels, aliases);
                    }
                },
                Stmt::Match { arms, .. } => {
                    for (_, body) in arms {
                        walk(body, parent, labels, aliases);
                    }
                },
                // Sequence/stagger expression bodies are private plan scopes.
                Stmt::Sequence { .. }
                | Stmt::Stagger { .. }
                | Stmt::FnDecl { .. }
                | Stmt::Expr {
                    expr: crate::ast::Expr::Timeline(_),
                    ..
                }
                | Stmt::Expr {
                    expr: crate::ast::Expr::Sequence(_),
                    ..
                }
                | Stmt::Expr {
                    expr: crate::ast::Expr::Stagger { .. },
                    ..
                } => {},
                _ => {},
            }
        }
    }

    let mut labels = Vec::new();
    let mut aliases = std::collections::HashMap::new();
    walk(ast, None, &mut labels, &mut aliases);
    labels.sort();
    labels.dedup();
    let mut actors = crate::timeline::env::EnvMap::default();
    for label in &labels {
        actors.insert(
            label.clone(),
            Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(label.clone())),
        );
    }
    for (alias, target) in aliases {
        let Some(target) = target else {
            continue;
        };
        if !actors.contains_key(&alias) && env.get(&alias).is_none() {
            actors.insert(
                alias,
                Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(target)),
            );
        }
    }
    env.share_seeded_actors(actors);
}
