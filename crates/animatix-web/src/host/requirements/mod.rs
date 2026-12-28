//! Evaluate resource requirements with the shared expression VM, never a build.

mod assets;
mod visitor;

use std::collections::{BTreeMap, HashMap, HashSet};

use animatix::timeline::{
    Environment, Value, evaluate_expr, prepare_input_environment_with_inputs,
};
use animatix_syntax::ast::{Expr, LoopPattern, Stmt, TargetSegment, array_actor_label};
use animatix_syntax::module::{
    ExpandedProgram, FunctionContext, InstanceFnRegistry, Namespace, SceneData,
};
use animatix_syntax::visit::AstVisitor;

use super::prepare::{AnalysisDto, error_diagnostic};

struct Requirements<'a> {
    env: Environment,
    function_context: &'a FunctionContext,
    scene_methods: &'a HashMap<String, InstanceFnRegistry>,
    plan_depth: usize,
    overrides: HashSet<&'a str>,
    validated_inputs: BTreeMap<String, Value>,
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

pub(super) fn collect<'a>(
    expanded: &ExpandedProgram,
    namespaces: &HashMap<String, Namespace>,
    function_context: &'a FunctionContext,
    vars: &'a [(String, String)],
    input_values: &'a BTreeMap<String, Value>,
    analysis: &'a mut AnalysisDto,
) {
    let statements = &expanded.statements;
    let (env, diagnostics) = prepare_input_environment_with_inputs(
        statements,
        namespaces,
        vars,
        input_values,
        Some(function_context),
        Some(&expanded.instance_methods),
        None,
    );
    analysis
        .diagnostics
        .extend(diagnostics.iter().map(crate::dto::DiagnosticDto::from_diagnostic));
    let mut overrides: HashSet<&'a str> = HashSet::new();
    let mut validated_inputs = BTreeMap::new();
    for name in input_values
        .keys()
        .map(String::as_str)
        .chain(vars.iter().map(|(n, _)| n.as_str()))
    {
        if let Some(val) = env.get(name) {
            overrides.insert(name);
            validated_inputs.insert(name.to_owned(), val);
        }
    }
    let mut visitor = Requirements {
        env,
        function_context,
        scene_methods: &expanded.scene_methods,
        plan_depth: 0,
        overrides,
        validated_inputs,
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
    visitor.flush_transcripts();
    if visitor.has_legend_host {
        for text in std::mem::take(&mut visitor.legend_text) {
            visitor.analysis.fonts.text.push_str(&text);
            visitor.analysis.fonts.text.push('\n');
        }
        visitor.analysis.fonts.dynamic |= visitor.dynamic_legend_text;
    }
}

impl Requirements<'_> {
    fn flush_transcripts(&mut self) {
        let transcripts = std::mem::take(&mut self.transcripts);
        let caption_sources = std::mem::take(&mut self.caption_sources);
        let dynamic_caption_source = std::mem::take(&mut self.dynamic_caption_source);
        for (actor, ids) in transcripts {
            if dynamic_caption_source || caption_sources.contains(&actor) {
                for id in ids {
                    push_unique(&mut self.analysis.fonts.transcript_ids, id);
                }
            }
        }
    }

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
                    let ty = self.actors.get(actor.label()).cloned();
                    let is_captions_source = property == "source"
                        && ty
                            .as_deref()
                            .and_then(animatix_core::builtins::caps_for_type)
                            .is_some_and(|c| c.is_captions());
                    let is_resource = match ty.as_deref() {
                        Some(actor_ty) => {
                            animatix::resource_paths::resource_kind(Some(actor_ty), property)
                                .is_some()
                                || is_captions_source
                        },
                        None => {
                            matches!(property.as_str(), "source" | "url" | "src" | "transcript")
                        },
                    };
                    if is_resource {
                        if let Value::Str(path) = value {
                            self.resource_property(
                                ty.as_deref(),
                                actor.label(),
                                property,
                                &Expr::Str(path.clone()),
                            );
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
            let saved_actors = std::mem::take(&mut self.actors);
            let saved_children = std::mem::take(&mut self.children);
            let saved_inline_parent = self.inline_parent.take();
            let saved_transcripts = std::mem::take(&mut self.transcripts);
            let saved_caption_sources = std::mem::take(&mut self.caption_sources);
            let saved_dynamic_caption = std::mem::take(&mut self.dynamic_caption_source);
            let expanded = match self.function_context.expand_scene(scene) {
                Ok(expanded) => expanded,
                Err(error) => {
                    self.analysis.diagnostics.extend(
                        error.diagnostics.iter().map(crate::dto::DiagnosticDto::from_diagnostic),
                    );
                    self.deferred_lets = saved_deferred;
                    self.fluent_bindings = saved_fluent;
                    self.actors = saved_actors;
                    self.children = saved_children;
                    self.inline_parent = saved_inline_parent;
                    self.transcripts = saved_transcripts;
                    self.caption_sources = saved_caption_sources;
                    self.dynamic_caption_source = saved_dynamic_caption;
                    continue;
                },
            };
            let mut scoped = self.function_context.clone();
            if let Some(module) = scoped.modules.get(&scene.definition_path) {
                scoped.visible = module.visible_functions.clone().into();
            }
            let (env, diagnostics) = prepare_input_environment_with_inputs(
                &expanded.statements,
                &namespace.namespaces,
                &[],
                &self.validated_inputs,
                Some(&scoped),
                Some(&expanded.instance_methods),
                None,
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
            self.flush_transcripts();
            self.env = saved;
            self.deferred_lets = saved_deferred;
            self.fluent_bindings = saved_fluent;
            self.actors = saved_actors;
            self.children = saved_children;
            self.inline_parent = saved_inline_parent;
            self.transcripts = saved_transcripts;
            self.caption_sources = saved_caption_sources;
            self.dynamic_caption_source = saved_dynamic_caption;
            if let Some(target) = first_play_target(&scene.body) {
                pending.push(target);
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

fn push_unique<T: PartialEq>(values: &mut Vec<T>, value: T) {
    if !values.contains(&value) {
        values.push(value);
    }
}
