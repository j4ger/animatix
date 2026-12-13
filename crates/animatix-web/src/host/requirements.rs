//! Evaluate resource requirements with the shared expression VM, never a build.

use std::collections::{HashMap, HashSet};

use animatix::timeline::legend::default_legend_label;
use animatix::timeline::{Environment, Value, evaluate_expr, prepare_input_environment};
use animatix_core::builtins::catalog::catalog_lookup;
use animatix_core::features::FeatureMask;
use animatix_syntax::ast::{
    Expr, InlineItem, LoopPattern, Property, Stmt, TargetSegment, array_actor_label,
};
use animatix_syntax::module::{
    ExpandedProgram, FunctionContext, InstanceFnRegistry, Namespace, SceneData,
};
use animatix_syntax::visit::{AstVisitor, walk_inline_item, walk_stmt};

use super::prepare::{AnalysisDto, AssetRequirement, error_diagnostic};

struct Requirements<'a> {
    env: Environment,
    function_context: &'a FunctionContext,
    scene_methods: &'a HashMap<String, InstanceFnRegistry>,
    plan_depth: usize,
    overrides: HashSet<&'a str>,
    actors: HashMap<String, String>,
    children: HashMap<String, HashSet<String>>,
    inline_parent: Option<String>,
    legend_text: Vec<String>,
    has_legend_host: bool,
    dynamic_legend_text: bool,
    transcripts: HashMap<String, Vec<String>>,
    caption_sources: HashSet<String>,
    dynamic_caption_source: bool,
    fluent_bindings: HashSet<String>,
    deferred_lets: HashMap<String, Expr>,
    analysis: &'a mut AnalysisDto,
}

pub(super) fn collect(
    expanded: &ExpandedProgram,
    namespaces: &HashMap<String, Namespace>,
    function_context: &FunctionContext,
    vars: &[(String, String)],
    analysis: &mut AnalysisDto,
) {
    let statements = &expanded.statements;
    let locale_overrides: Vec<_>;
    let vars = if statements.iter().any(|stmt| matches!(stmt, Stmt::Scene { .. })) {
        locale_overrides = vars.iter().filter(|(name, _)| name == "locale").cloned().collect();
        &locale_overrides[..]
    } else {
        vars
    };
    let (env, diagnostics) = prepare_input_environment(
        statements,
        namespaces,
        vars,
        Some(function_context),
        Some(&expanded.instance_methods),
    );
    analysis
        .diagnostics
        .extend(diagnostics.iter().map(crate::dto::DiagnosticDto::from_diagnostic));
    let overrides = vars.iter().map(|(name, _)| name.as_str()).collect();
    let mut visitor = Requirements {
        env,
        function_context,
        scene_methods: &expanded.scene_methods,
        plan_depth: 0,
        overrides,
        actors: HashMap::new(),
        children: HashMap::new(),
        inline_parent: None,
        legend_text: Vec::new(),
        has_legend_host: false,
        dynamic_legend_text: false,
        transcripts: HashMap::new(),
        caption_sources: HashSet::new(),
        dynamic_caption_source: false,
        fluent_bindings: HashSet::new(),
        deferred_lets: HashMap::new(),
        analysis,
    };
    for statement in statements {
        visitor.visit_stmt(statement);
    }
    visitor.namespace_scenes(namespaces, reachable_play_targets(statements));
    for (actor, ids) in &visitor.transcripts {
        if visitor.dynamic_caption_source || visitor.caption_sources.contains(actor) {
            for id in ids {
                push_unique(&mut visitor.analysis.fonts.transcript_ids, id.clone());
            }
        }
    }
    if visitor.has_legend_host {
        for text in std::mem::take(&mut visitor.legend_text) {
            visitor.analysis.fonts.text.push_str(&text);
            visitor.analysis.fonts.text.push('\n');
        }
        visitor.analysis.fonts.dynamic |= visitor.dynamic_legend_text;
    }
}

impl Requirements<'_> {
    fn mounted_expression(&mut self, expression: &Expr) {
        match evaluate_expr(expression, &self.env) {
            Ok(Value::TimelinePlan(plan)) => self.plan(&plan),
            Ok(_) => {}, // Unit and ordinary calculation statements declare no assets.
            Err(error) => self.analysis.diagnostics.push(error_diagnostic(
                "plan-requirements",
                &format!("cannot resolve timeline requirements: {error}"),
                None,
            )),
        }
    }

    fn plan(&mut self, plan: &animatix::timeline::TimelinePlan) {
        use animatix::timeline::PlanOp;
        let saved = self.env.clone();
        let saved_deferred = self.deferred_lets.clone();
        plan.captures().merge_into(&mut self.env);
        self.plan_depth += 1;
        for operation in plan.ops() {
            match operation {
                PlanOp::Statements(statements) => {
                    for statement in statements.iter() {
                        self.visit_stmt(statement);
                    }
                },
                PlanOp::Sequence(children) | PlanOp::Stagger { children, .. } => {
                    for child in children.iter() {
                        self.plan(child);
                    }
                },
                PlanOp::Retimed { plan, .. } => self.plan(plan),
                PlanOp::Property {
                    actor,
                    property,
                    value,
                    ..
                } => {
                    if matches!(property.as_str(), "source" | "url") {
                        if let Value::Str(path) = value {
                            if let Some(ty) = self.actors.get(actor.label()).cloned() {
                                self.actor(
                                    &ty,
                                    actor.label(),
                                    &[Property::new(property, Expr::Str(path.clone()))],
                                );
                            }
                        } else {
                            self.analysis.diagnostics.push(error_diagnostic(
                                "plan-requirements",
                                "resource property cannot be resolved from a plan value",
                                Some(actor.label()),
                            ));
                        }
                    }
                },
                PlanOp::Builtin(_) => {}, // Standard motion operations do not introduce resources.
            }
        }
        self.plan_depth -= 1;
        self.env = saved;
        self.deferred_lets = saved_deferred;
    }

    fn loop_values(&self, iterable: &Expr) -> Option<Vec<Value>> {
        const MAX_ITERATIONS: usize = 100_000;
        match evaluate_expr(iterable, &self.env) {
            Ok(Value::List(values)) if values.len() <= MAX_ITERATIONS => Some(values.to_vec()),
            Ok(Value::List(_)) => None,
            Ok(Value::Vec2([start, end])) => {
                let start = start as i64;
                let end = end as i64;
                let len = end.saturating_sub(start);
                (len >= 0 && len as usize <= MAX_ITERATIONS)
                    .then(|| (start..end).map(|index| Value::Num(index as f64)).collect())
            },
            Ok(Value::Vec3(values)) => Some(values.into_iter().map(Value::Num).collect()),
            Ok(Value::Vec4(values)) => Some(values.into_iter().map(Value::Num).collect()),
            Ok(value) => Some(vec![value]),
            Err(error) => {
                tracing::debug!("unresolved inline resource-analysis loop: {error}");
                None
            },
        }
    }

    fn visit_conservative_branches(&mut self, branches: &[&[Stmt]]) {
        let saved_env = self.env.clone();
        let saved_deferred = self.deferred_lets.clone();
        for branch in branches {
            self.env = saved_env.clone();
            self.deferred_lets = saved_deferred.clone();
            for statement in *branch {
                self.visit_stmt(statement);
            }
        }
        self.env = saved_env;
        self.deferred_lets = saved_deferred;
    }

    fn visit_conditional(
        &mut self,
        condition: &Expr,
        then_branch: &[Stmt],
        else_branch: Option<&[Stmt]>,
    ) {
        match evaluate_expr(condition, &self.env) {
            Ok(value) if value.is_truthy() => {
                for statement in then_branch {
                    self.visit_stmt(statement);
                }
            },
            Ok(_) => {
                if let Some(branch) = else_branch {
                    for statement in branch {
                        self.visit_stmt(statement);
                    }
                }
            },
            Err(_) => {
                let mut branches = vec![then_branch];
                if let Some(branch) = else_branch {
                    branches.push(branch);
                }
                self.visit_conservative_branches(&branches);
            },
        }
    }

    fn visit_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[(animatix_syntax::ast::MatchPattern, Vec<Stmt>)],
    ) {
        let selector = Expr::Match(
            Box::new(scrutinee.clone()),
            arms.iter()
                .enumerate()
                .map(|(index, (pattern, _))| (pattern.clone(), Box::new(Expr::Num(index as f64))))
                .chain(std::iter::once((
                    animatix_syntax::ast::MatchPattern::Wildcard,
                    Box::new(Expr::Num(-1.0)),
                )))
                .collect(),
        );
        match evaluate_expr(&selector, &self.env) {
            Ok(Value::Num(index)) if index >= 0.0 && index == index.floor() => {
                if let Some((_, branch)) = arms.get(index as usize) {
                    for statement in branch {
                        self.visit_stmt(statement);
                    }
                }
            },
            Ok(Value::Num(-1.0)) => {},
            _ => {
                let branches: Vec<_> = arms.iter().map(|(_, branch)| branch.as_slice()).collect();
                self.visit_conservative_branches(&branches);
            },
        }
    }

    fn actor_type(&self, path: &str) -> Option<&str> {
        if let Some(ty) = self.actors.get(path) {
            return Some(ty);
        }
        let mut segments = path.split('.');
        let mut current = segments.next()?;
        for segment in segments {
            current = self.children.get(current)?.get(segment)?;
        }
        self.actors.get(current).map(String::as_str)
    }

    fn indexed_label(&self, base: &str, index: Option<&Expr>) -> Result<String, String> {
        let Some(index) = index else {
            return Ok(base.to_string());
        };
        match evaluate_expr(index, &self.env) {
            Ok(Value::Num(index)) if index >= 0.0 && index == index.floor() => {
                Ok(array_actor_label(base, index as usize))
            },
            Ok(Value::Num(index)) => {
                Err(format!("array index for '{base}' must be a non-negative integer, got {index}"))
            },
            Ok(value) => Err(format!("array index for '{base}' must be a number, got {value:?}")),
            Err(error) => Err(format!("array index for '{base}' could not be evaluated: {error}")),
        }
    }

    fn assignment_label(&self, target: &[TargetSegment]) -> Result<String, String> {
        target
            .iter()
            .map(|segment| match segment {
                TargetSegment::Static(label) => Ok(label.clone()),
                TargetSegment::Indexed { base, index } => self.indexed_label(base, Some(index)),
                // Requirements collection only needs the array root; broadcast
                // expands to element labels the engine resolves at build time.
                TargetSegment::Wildcard { base } | TargetSegment::Slice { base, .. } => {
                    Ok(base.clone())
                },
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|segments| segments.join("."))
    }

    fn namespace_scenes(
        &mut self,
        namespaces: &HashMap<String, Namespace>,
        mut pending: Vec<String>,
    ) {
        let mut visited = HashSet::new();
        while let Some(target) = pending.pop() {
            if !visited.insert(target.clone()) {
                continue;
            }
            let Some((namespace, scene)) = resolve_namespace_scene(namespaces, &target) else {
                continue;
            };
            let saved = self.env.clone();
            let saved_deferred = std::mem::take(&mut self.deferred_lets);
            let saved_fluent = std::mem::take(&mut self.fluent_bindings);
            let expanded = match self.function_context.expand_scene(scene) {
                Ok(expanded) => expanded,
                Err(error) => {
                    self.analysis.diagnostics.extend(
                        error.diagnostics.iter().map(crate::dto::DiagnosticDto::from_diagnostic),
                    );
                    self.deferred_lets = saved_deferred;
                    self.fluent_bindings = saved_fluent;
                    continue;
                },
            };
            let mut scoped = self.function_context.clone();
            if let Some(module) = scoped.modules.get(&scene.definition_path) {
                scoped.visible = module.visible_functions.clone().into();
            }
            let (env, diagnostics) = prepare_input_environment(
                &expanded.statements,
                &namespace.namespaces,
                &[],
                Some(&scoped),
                Some(&expanded.instance_methods),
            );
            self.analysis
                .diagnostics
                .extend(diagnostics.iter().map(crate::dto::DiagnosticDto::from_diagnostic));
            self.env = env;
            if let Some(locale) = saved.get("locale") {
                self.env.set_host_global("locale", locale);
            }
            for statement in &expanded.statements {
                self.visit_stmt(statement);
            }
            self.env = saved;
            self.deferred_lets = saved_deferred;
            self.fluent_bindings = saved_fluent;
            if let Some(target) = first_play_target(&scene.body) {
                pending.push(target);
            }
        }
    }
    fn text_value(&mut self, property: &Property) {
        let is_font_meta =
            matches!(property.name.as_str(), "font_family" | "font_weight" | "font_style");
        let eval_result =
            if super::font_expr::references_deferred(&property.value, &self.deferred_lets) {
                None
            } else {
                Some(evaluate_expr(&property.value, &self.env))
            };
        match eval_result {
            Some(Ok(Value::Str(text))) => match property.name.as_str() {
                "font_family" => push_unique(&mut self.analysis.fonts.families, text),
                "font_style" => push_unique(&mut self.analysis.fonts.styles, text),
                "font_weight" => {
                    let weight = animatix::renderer::text::parse_font_weight(&text);
                    push_unique(&mut self.analysis.fonts.weights, weight);
                },
                _ => {
                    self.analysis.fonts.text.push_str(&text);
                    self.analysis.fonts.text.push('\n');
                },
            },
            Some(Ok(Value::Num(weight))) if property.name == "font_weight" => {
                push_unique(&mut self.analysis.fonts.weights, weight as f32);
            },
            Some(Ok(_)) if is_font_meta => {
                self.analysis.fonts.dynamic = true;
            },
            Some(Err(error)) if is_font_meta => {
                tracing::debug!("dynamic font requirement '{}': {error}", property.name);
                self.analysis.fonts.dynamic = true;
            },
            None if is_font_meta => {
                tracing::debug!(
                    "dynamic font requirement '{}': references deferred binding",
                    property.name
                );
                self.analysis.fonts.dynamic = true;
            },
            Some(Ok(_)) | Some(Err(_)) | None => {
                if !super::font_expr::collect_static_text(
                    &property.value,
                    &self.env,
                    &self.fluent_bindings,
                    &self.deferred_lets,
                    &mut self.analysis.fonts.text,
                ) {
                    if let Some(Err(error)) = eval_result {
                        tracing::debug!("dynamic font requirement '{}': {error}", property.name);
                    } else {
                        tracing::debug!(
                            "dynamic font requirement '{}': non-static text expression",
                            property.name
                        );
                    }
                    self.analysis.fonts.dynamic = true;
                }
            },
        }
    }

    fn legend_value(&mut self, property: &Property, actor_label: &str) {
        match evaluate_expr(&property.value, &self.env) {
            Ok(Value::Str(text)) if text == "auto" => {
                self.legend_text.push(default_legend_label(actor_label));
            },
            Ok(Value::Str(text)) if text != "hidden" => {
                self.legend_text.push(text);
            },
            Ok(Value::Bool(true)) => {
                self.legend_text.push(default_legend_label(actor_label));
            },
            Ok(Value::Str(_) | Value::Bool(false)) => {},
            Ok(_) | Err(_) => self.dynamic_legend_text = true,
        }
    }

    fn asset(&mut self, kind: &str, value: &Expr, label: &str) -> Option<String> {
        match evaluate_expr(value, &self.env) {
            Ok(Value::Str(url)) if !url.is_empty() => {
                if self.analysis.assets.iter().any(|asset| asset.id == url && asset.kind != kind) {
                    self.analysis.diagnostics.push(error_diagnostic(
                        "asset-kind-collision",
                        "one resource URL cannot have different decoding kinds",
                        Some(label),
                    ));
                    return None;
                }
                if !self.analysis.assets.iter().any(|asset| asset.id == url && asset.kind == kind) {
                    self.analysis.assets.push(AssetRequirement {
                        id: url.clone(),
                        url: url.clone(),
                        kind: kind.to_string(),
                    });
                }
                Some(url)
            },
            result => {
                self.analysis.diagnostics.push(error_diagnostic(
                    "dynamic-asset",
                    &format!("asset URL must be determinable before playback: {result:?}"),
                    Some(label),
                ));
                None
            },
        }
    }

    fn transcript(&mut self, value: &Expr, label: &str) {
        if let Some(id) = self.asset("text", value, label) {
            push_unique(self.transcripts.entry(label.to_string()).or_default(), id);
        }
    }

    fn asset_list(&mut self, kind: &str, value: &Expr, label: &str, named: bool) {
        let Ok(Value::List(items)) = evaluate_expr(value, &self.env) else {
            self.analysis.diagnostics.push(error_diagnostic(
                "dynamic-asset",
                "resource list must be determined before playback",
                Some(label),
            ));
            return;
        };
        for item in items.iter() {
            let path = match item {
                Value::Str(path) if !named => Some(path),
                Value::List(pair) if named => match pair.as_ref() {
                    [Value::Str(_), Value::Str(path)] => Some(path),
                    _ => None,
                },
                _ => None,
            };
            if let Some(path) = path {
                self.asset(kind, &Expr::Str(path.clone()), label);
            } else {
                self.analysis.diagnostics.push(error_diagnostic(
                    "invalid-resource",
                    "resource list has an invalid entry",
                    Some(label),
                ));
            }
        }
    }

    fn caption_source(&mut self, value: &Expr) {
        match evaluate_expr(value, &self.env) {
            Ok(Value::Str(actor)) => {
                self.caption_sources.insert(actor);
            },
            result => {
                tracing::debug!("dynamic Captions source in font preparation: {result:?}");
                self.dynamic_caption_source = true;
            },
        }
    }

    fn actor(&mut self, ty: &str, label: &str, props: &[Property]) {
        if ty == "FluentResources" {
            match animatix::timeline::FluentResourcePaths::resolve(props, &self.env) {
                Ok(paths) => {
                    self.fluent_bindings.insert(label.to_string());
                    if paths.source != paths.fallback {
                        self.asset("source-text", &Expr::Str(paths.source), label);
                    }
                    self.asset("source-text", &Expr::Str(paths.fallback), label);
                },
                Err(error) => self.analysis.diagnostics.push(error_diagnostic(
                    "messages-resource",
                    &error.to_string(),
                    Some(label),
                )),
            }
            return;
        }
        self.actors.insert(label.to_string(), ty.to_string());
        self.env
            .set(label, Value::ActorRef(animatix::timeline::ActorRef::caller(label)));
        if let Some(parent) = &self.inline_parent {
            self.children.entry(parent.clone()).or_default().insert(label.to_string());
        }
        let Some(info) = catalog_lookup(ty) else {
            if !animatix_core::builtins::is_effect(ty) {
                self.analysis.required_features |= FeatureMask::UNKNOWN.bits();
                self.analysis.diagnostics.push(error_diagnostic(
                    "unknown-actor-type",
                    &format!("actor type '{ty}' is unavailable in the web runtime"),
                    Some(label),
                ));
            }
            return;
        };
        self.analysis.required_features |= info.required_features.bits();
        self.has_legend_host |= info.capabilities.legend_host;
        if ty == "Captions" {
            self.caption_sources.insert(label.to_string());
        }
        use animatix::resource_paths::{ResourceKind, resource_kind};
        for prop in props {
            match resource_kind(Some(ty), &prop.name) {
                Some(ResourceKind::Transcript) => self.transcript(&prop.value, label),
                Some(
                    kind @ (ResourceKind::Image
                    | ResourceKind::Svg
                    | ResourceKind::Video
                    | ResourceKind::Model
                    | ResourceKind::SourceText),
                ) => {
                    let kind = match kind {
                        ResourceKind::Image => "image",
                        ResourceKind::Svg => "svg",
                        ResourceKind::Video => "video",
                        ResourceKind::Model => "model",
                        _ => "source-text",
                    };
                    self.asset(kind, &prop.value, label);
                },
                Some(ResourceKind::FontList) => self.asset_list("font", &prop.value, label, false),
                _ if ty == "Captions" && prop.name == "source" => self.caption_source(&prop.value),
                _ if ty == "Code" && prop.name == "diff_from" => self.text_value(prop),
                _ => {}, // Audio transport is browser-managed; other properties name no file.
            }
        }
        if ty == "Math" {
            push_unique(&mut self.analysis.fonts.families, "Fira Math".to_string());
        }
        if ty == "Code" {
            push_unique(
                &mut self.analysis.fonts.families,
                animatix::renderer::text::DEFAULT_CODE_FONT_FAMILY.to_string(),
            );
        }
        if info.capabilities.text_paths
            || info.capabilities.plot_geometry
            || info.capabilities.plot_host
            || info.capabilities.legend_host
            || info.capabilities.callout
            || matches!(ty, "Captions" | "Counter" | "Legend")
        {
            push_unique(&mut self.analysis.fonts.families, "Open Sans".to_string());
            push_unique(&mut self.analysis.fonts.weights, 400.0);
            push_unique(&mut self.analysis.fonts.styles, "normal".to_string());
            for prop in props.iter().filter(|prop| is_text_property(&prop.name)) {
                self.text_value(prop);
            }
            if ty == "Counter" || info.capabilities.plot_host || info.capabilities.plot_geometry {
                self.analysis.fonts.text.push_str("0123456789.-+e");
            }
        }
        if is_legend_candidate(&info.capabilities) {
            if let Some(prop) = props.iter().find(|prop| prop.name == "legend") {
                self.legend_value(prop, label);
            } else {
                self.legend_text.push(default_legend_label(label));
            }
        }
    }

    fn locate_new_diagnostics(&mut self, from: usize, span: Option<animatix_syntax::ast::Span>) {
        if let Some(span) = span {
            for diagnostic in &mut self.analysis.diagnostics[from..] {
                diagnostic.line = Some(span.start_line);
                diagnostic.column = Some(span.start_col);
            }
        }
    }

    fn bind_loop(&mut self, pattern: &LoopPattern, value: Value, index: usize) {
        let diagnostics = animatix::timeline::bind_input_loop(&mut self.env, pattern, value, index);
        self.analysis
            .diagnostics
            .extend(diagnostics.iter().map(crate::dto::DiagnosticDto::from_diagnostic));
    }

    fn clear_loop_deferred(&mut self, pattern: &LoopPattern, index_var: Option<&String>) {
        match pattern {
            LoopPattern::Single(name) => {
                self.deferred_lets.remove(name);
            },
            LoopPattern::Tuple(names) => {
                for name in names {
                    self.deferred_lets.remove(name);
                }
            },
        }
        if let Some(name) = index_var {
            self.deferred_lets.remove(name);
        }
    }
}

fn reachable_play_targets(statements: &[Stmt]) -> Vec<String> {
    let mut targets = Vec::new();
    let mut has_scenes = false;
    for statement in statements {
        match statement {
            Stmt::Scene { body, .. } => {
                has_scenes = true;
                if let Some(target) = first_play_target(body) {
                    targets.push(target);
                }
            },
            Stmt::Play { scene_name, .. } if !has_scenes => targets.push(scene_name.clone()),
            _ => {},
        }
    }
    targets
}

fn first_play_target(statements: &[Stmt]) -> Option<String> {
    statements.iter().find_map(|statement| match statement {
        Stmt::Play { scene_name, .. } => Some(scene_name.clone()),
        _ => None,
    })
}

fn resolve_namespace_scene<'a>(
    namespaces: &'a HashMap<String, Namespace>,
    target: &str,
) -> Option<(&'a Namespace, &'a SceneData)> {
    let parts: Vec<_> = target.split("::").collect();
    if parts.len() < 2 || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    let mut namespace = namespaces.get(parts[0])?;
    for part in &parts[1..parts.len() - 1] {
        namespace = namespace.namespaces.get(*part)?;
    }
    let scene = namespace.scenes.get(*parts.last()?)?;
    Some((namespace, scene))
}

impl<'ast> AstVisitor<'ast> for Requirements<'_> {
    fn visit_expr(&mut self, _expr: &'ast Expr) {
        // Expressions are evaluated at their consuming statement. An inert
        // plan stored in a let and an unused function require no resources.
    }

    fn visit_stmt(&mut self, statement: &'ast Stmt) {
        match statement {
            Stmt::Scene { name, body, .. } => {
                let saved = self.env.clone();
                let saved_deferred = self.deferred_lets.clone();
                let empty = InstanceFnRegistry::new();
                animatix::timeline::install_input_methods(
                    &mut self.env,
                    self.scene_methods.get(name).unwrap_or(&empty),
                    Some(self.function_context),
                );
                for statement in body {
                    self.visit_stmt(statement);
                }
                self.env = saved;
                self.deferred_lets = saved_deferred;
                return;
            },
            Stmt::FnDecl { .. } => return, // Definitions are inert until called.
            Stmt::Expr {
                expr: expression, ..
            } => {
                self.mounted_expression(expression);
                return;
            },
            Stmt::Config { settings, .. } => {
                for prop in settings {
                    if animatix::resource_paths::resource_kind(None, &prop.name)
                        == Some(animatix::resource_paths::ResourceKind::FontList)
                    {
                        self.asset_list("font", &prop.value, "font_files", false);
                    }
                    if prop.name == "font_files_only"
                        && let Expr::Bool(value) = prop.value
                    {
                        self.analysis.fonts.project_only = value;
                    }
                }
            },
            Stmt::LetDecl { name, value, .. }
                if self.plan_depth > 0 || !self.overrides.contains(name.as_str()) =>
            {
                if super::font_expr::references_deferred(value, &self.deferred_lets) {
                    tracing::debug!(
                        "deferred let '{name}' in resource analysis: references deferred binding"
                    );
                    self.deferred_lets.insert(name.clone(), value.clone());
                } else {
                    match evaluate_expr(value, &self.env) {
                        Ok(value) => {
                            self.deferred_lets.remove(name);
                            self.env.set(name, value);
                        },
                        Err(error) => {
                            tracing::debug!("deferred let '{name}' in resource analysis: {error}");
                            self.deferred_lets.insert(name.clone(), value.clone());
                        },
                    }
                }
            },
            Stmt::ActorDecl {
                ty,
                label,
                array_index,
                props,
                span,
                ..
            } => {
                let before = self.analysis.diagnostics.len();
                let resolved = self.indexed_label(label, array_index.as_ref());
                match &resolved {
                    Ok(label) => self.actor(ty, label, props),
                    Err(error) => self.analysis.diagnostics.push(error_diagnostic(
                        "array-index",
                        error,
                        Some(label),
                    )),
                }
                let saved_parent = self.inline_parent.clone();
                if let Ok(label) = resolved {
                    self.inline_parent = Some(label);
                }
                walk_stmt(self, statement);
                self.inline_parent = saved_parent;
                self.locate_new_diagnostics(before, *span);
                return;
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.visit_conditional(condition, then_branch, else_branch.as_deref());
                return;
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                self.visit_match(scrutinee, arms);
                return;
            },
            Stmt::Assignment {
                target,
                property,
                value,
                span,
                ..
            } => {
                let before = self.analysis.diagnostics.len();
                let label = self.assignment_label(target);
                if let Err(error) = &label {
                    self.analysis.diagnostics.push(error_diagnostic(
                        "array-index",
                        error,
                        target.first().map(TargetSegment::label_str),
                    ));
                }
                if let Ok(label) = label {
                    if property == "url" {
                        let kind = if self.actor_type(&label).is_some_and(|ty| ty == "Svg") {
                            "svg"
                        } else {
                            "image"
                        };
                        // Errors are recorded in analysis; no text closure for images.
                        let _ = self.asset(kind, value, &label);
                    } else if property == "transcript" {
                        self.transcript(value, &label);
                    } else if property == "source"
                        && self.actor_type(&label).is_some_and(|ty| ty == "Captions")
                    {
                        self.caption_source(value);
                    } else if is_text_property(property) {
                        self.text_value(&Property::new(property.clone(), value.clone()));
                    } else if property == "legend"
                        && self.actor_type(&label).is_some_and(|ty| {
                            catalog_lookup(ty)
                                .is_some_and(|info| is_legend_candidate(&info.capabilities))
                        })
                    {
                        self.legend_value(&Property::new(property.clone(), value.clone()), &label);
                    }
                }
                self.locate_new_diagnostics(before, *span);
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                ..
            } => {
                if let Some(values) = self.loop_values(iterable) {
                    for (index, value) in values.iter().enumerate() {
                        let saved = self.env.clone();
                        let saved_deferred = self.deferred_lets.clone();
                        self.bind_loop(var, value.clone(), index);
                        if let Some(name) = index_var {
                            self.env.set(name, Value::Num(index as f64));
                        }
                        self.clear_loop_deferred(var, index_var.as_ref());
                        for child in body {
                            self.visit_stmt(child);
                        }
                        self.env = saved;
                        self.deferred_lets = saved_deferred;
                    }
                    return;
                }
                tracing::debug!(
                    "unresolved resource-analysis loop; visiting its body conservatively"
                );
            },
            Stmt::Block { body, .. } => {
                let saved = self.env.clone();
                let saved_deferred = self.deferred_lets.clone();
                for child in body {
                    self.visit_stmt(child);
                }
                self.env = saved;
                self.deferred_lets = saved_deferred;
                return;
            },
            _ => {}, // The shared AST walker covers remaining statement bodies.
        }
        walk_stmt(self, statement);
    }

    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        if let InlineItem::Expr(expression, _) = item {
            self.mounted_expression(expression);
            return;
        }
        if let InlineItem::ForLoop {
            var,
            index_var,
            iterable,
            body,
        } = item
        {
            match self.loop_values(iterable) {
                Some(values) => {
                    for (index, value) in values.iter().enumerate() {
                        let saved = self.env.clone();
                        let saved_deferred = self.deferred_lets.clone();
                        self.bind_loop(var, value.clone(), index);
                        if let Some(name) = index_var {
                            self.env.set(name, Value::Num(index as f64));
                        }
                        self.clear_loop_deferred(var, index_var.as_ref());
                        for child in body {
                            self.visit_inline_item(child);
                        }
                        self.env = saved;
                        self.deferred_lets = saved_deferred;
                    }
                },
                None => {
                    tracing::debug!(
                        "visiting unresolved inline resource-analysis loop body conservatively"
                    );
                    for child in body {
                        self.visit_inline_item(child);
                    }
                },
            }
            return;
        }
        let saved_parent = self.inline_parent.clone();
        match item {
            InlineItem::Anonymous { ty, props, .. } => self.actor(ty, "anonymous", props),
            InlineItem::Labeled {
                label,
                array_index,
                ty,
                props,
                ..
            } => match self.indexed_label(label, array_index.as_ref()) {
                Ok(label) => {
                    self.actor(ty, &label, props);
                    self.inline_parent = Some(label);
                },
                Err(error) => self.analysis.diagnostics.push(error_diagnostic(
                    "array-index",
                    &error,
                    Some(label),
                )),
            },
            _ => {}, // Shared traversal visits nested inline containers.
        }
        walk_inline_item(self, item);
        self.inline_parent = saved_parent;
    }
}

fn is_text_property(name: &str) -> bool {
    matches!(
        name,
        "text"
            | "content"
            | "math"
            | "code"
            | "font_family"
            | "font_weight"
            | "font_style"
            | "label"
            | "title"
            | "prefix"
            | "suffix"
    )
}

fn is_legend_candidate(capabilities: &animatix_core::caps::PrimitiveCapabilities) -> bool {
    capabilities.is_shape || capabilities.plot_geometry
}

fn push_unique<T: PartialEq>(values: &mut Vec<T>, value: T) {
    if !values.contains(&value) {
        values.push(value);
    }
}
