//! Collect first-pass scenes, resolve `play` edges, then build playback timing.
//! See [`collect_scenes`], [`collect_cross_file_scenes`], [`super::edges`], and [`super::timing`].

use animatix_syntax::visit::AstVisitor;

use super::edges::resolve_namespace;
use super::*;

#[derive(Clone, Copy)]
pub(super) struct StandalonePlayMarker {
    pub span: Option<crate::ast::Span>,
    pub negative_relative_end: bool,
}

pub(super) struct PlayTarget {
    pub name: String,
    pub transition: Option<Transition>,
    pub play_span: Option<crate::ast::Span>,
    pub marker_s: f64,
    /// An empty time header immediately before `play` schedules the cut or transition start.
    pub standalone_marker: Option<StandalonePlayMarker>,
}

/// Report a compile error when a `play` statement appears inside a keyframe body.
struct NestedPlayVisitor<'a> {
    scene_name: &'a str,
    in_keyframe: bool,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'ast> AstVisitor<'ast> for NestedPlayVisitor<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if self.in_keyframe {
            if let Stmt::Play { span, .. } = stmt {
                self.diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::PlayInsideKeyframe,
                        DiagnosticPhase::Build,
                        format!(
                            "Scene '{}' has a `play` inside a keyframe body. \
                             Write a standalone `#<time>` marker followed by a top-level `play` statement instead.",
                            self.scene_name
                        ),
                    )
                    .with_ast_span(*span)
                    .with_subject(self.scene_name),
                );
                return;
            }
            animatix_syntax::visit::walk_stmt(self, stmt);
            return;
        }
        if let Stmt::Keyframe { body: kf_body, .. }
        | Stmt::RelativeKeyframe { body: kf_body, .. }
        | Stmt::RelativeEndKeyframe { body: kf_body, .. } = stmt
        {
            self.in_keyframe = true;
            for inner in kf_body {
                self.visit_stmt(inner);
            }
            self.in_keyframe = false;
        }
    }
}

/// Walk top-level scene statements to track the active keyframe marker and extract
/// the first `play` transition target.
struct PlayTargetVisitor<'a> {
    scene_name: &'a str,
    timeline: &'a Timeline,
    diagnostics: &'a mut Vec<Diagnostic>,
    result: Option<PlayTarget>,
    // Track the preceding keyframe: `#4s` and `play Next` parse as siblings.
    current_time: f64,
    prev_block_max_end_s: f64,
    standalone_marker: Option<StandalonePlayMarker>,
}

impl PlayTargetVisitor<'_> {
    fn resolve_time_s(
        &self,
        time: &crate::ast::Time,
        span: Option<crate::ast::Span>,
    ) -> Option<f64> {
        match time {
            crate::ast::Time::SpeechMarker { offset_ms, .. }
            | crate::ast::Time::SpeechWord { offset_ms, .. } => Some(*offset_ms as f64 / 1000.0),
            _ => {
                let mut ignored = Vec::new();
                self.timeline
                    .resolve_marker_time(time, span, &mut ignored)
                    .map(|ms| ms / 1000.0)
            },
        }
    }

    fn update_block_end(&mut self, modifiers: &[crate::ast::Modifier], body: &[Stmt]) {
        self.prev_block_max_end_s = crate::timeline::plan_lowerer::estimate_block_end_ms(
            self.current_time * 1000.0,
            modifiers,
            body,
            &self.timeline.env,
        )
        .map(|ms| ms / 1000.0)
        .unwrap_or(self.current_time);
    }

    fn emit_unresolved_marker(&mut self, span: Option<crate::ast::Span>) {
        self.diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidModifierValue,
                DiagnosticPhase::Build,
                "Cannot resolve the timeline marker preceding play.",
            )
            .with_subject(self.scene_name)
            .with_ast_span(span),
        );
    }
}

impl<'ast> AstVisitor<'ast> for PlayTargetVisitor<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if matches!(stmt, Stmt::Comment(..)) {
            return;
        }
        let preceding_marker = self.standalone_marker.take();
        match stmt {
            stmt if stmt.is_cue_only_keyframe() => {},
            Stmt::Keyframe {
                time: crate::ast::Time::SpeechMarker { marker, .. },
                body,
                ..
            } if body.is_empty() && animatix_syntax::narration::is_implicit_anchor(marker) => {},
            Stmt::Keyframe {
                time,
                modifiers,
                body,
                span,
                cue_group,
                ..
            }
            | Stmt::RelativeKeyframe {
                offset: time,
                modifiers,
                body,
                span,
                cue_group,
                ..
            } => {
                if cue_group.is_none() && body.iter().all(|s| matches!(s, Stmt::Comment(..))) {
                    self.standalone_marker = Some(StandalonePlayMarker {
                        span: *span,
                        negative_relative_end: false,
                    });
                }
                if let Some(resolved) = span.and_then(|span| self.timeline.marker_time(span)) {
                    self.current_time = resolved / 1000.0;
                } else {
                    let Some(value) = self.resolve_time_s(time, *span) else {
                        self.emit_unresolved_marker(*span);
                        return;
                    };
                    self.current_time = if matches!(stmt, Stmt::RelativeKeyframe { .. }) {
                        self.current_time + value
                    } else {
                        value
                    };
                }
                self.update_block_end(modifiers, body);
            },
            Stmt::RelativeEndKeyframe {
                offset,
                negative,
                modifiers,
                body,
                span,
                cue_group,
                ..
            } => {
                if cue_group.is_none() && body.iter().all(|s| matches!(s, Stmt::Comment(..))) {
                    self.standalone_marker = Some(StandalonePlayMarker {
                        span: *span,
                        negative_relative_end: *negative,
                    });
                }
                if let Some(resolved) = span.and_then(|span| self.timeline.marker_time(span)) {
                    self.current_time = resolved / 1000.0;
                } else {
                    let offset_s = match offset {
                        None => 0.0,
                        Some(time) => match self.resolve_time_s(time, *span) {
                            Some(value) => value,
                            None => {
                                self.emit_unresolved_marker(*span);
                                return;
                            },
                        },
                    };
                    self.current_time = if *negative {
                        (self.prev_block_max_end_s - offset_s).max(0.0)
                    } else {
                        self.prev_block_max_end_s + offset_s
                    };
                }
                self.update_block_end(modifiers, body);
            },
            Stmt::Play {
                scene_name: target,
                transition,
                span,
            } => {
                if let Some(ref prev_target) = self.result {
                    self.diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::MultiplePlayTargets,
                            DiagnosticPhase::Build,
                            format!(
                                "Scene '{}' has multiple `play` statements; only the first target '{}' is used.",
                                self.scene_name, prev_target.name,
                            ),
                        )
                        .with_ast_span(*span)
                        .with_subject(self.scene_name),
                    );
                } else {
                    self.result = Some(PlayTarget {
                        name: target.clone(),
                        transition: transition.clone(),
                        play_span: *span,
                        marker_s: self.current_time,
                        standalone_marker: preceding_marker,
                    });
                }
            },
            _ => {},
        }
    }
}

/// Mutable state accumulated while a composition is assembled.
pub(super) struct SceneCollection {
    pub diagnostics: Vec<Diagnostic>,
    pub scenes: BTreeMap<String, CompositionScene>,
    pub declaration_order: Vec<String>,
    pub edges: BTreeMap<String, SceneEdge>,
    pub shared_prelude: Vec<Stmt>,
    pub play_targets: BTreeMap<String, PlayTarget>,
    /// Merged AST bodies, cached for the carry-aware rebuild.
    pub merged_bodies: BTreeMap<String, Vec<Stmt>>,
    pub scene_sources: BTreeMap<String, std::path::PathBuf>,
    /// Compiler method scopes retained for the carry-aware build pass.
    pub scene_instance_methods: BTreeMap<String, crate::module::InstanceFnRegistry>,
    /// Component template origins retained per scene.
    pub scene_component_origins: BTreeMap<String, crate::module::ComponentOriginRegistry>,
    /// Expanded lexical definitions used by independently imported scenes.
    pub scene_function_contexts: BTreeMap<String, crate::module::FunctionContext>,
    /// Playback order computed from the edges (declaration order when there
    /// are none).
    pub walk_order: Vec<String>,
    /// Scheduled local cut limits (in seconds) for scenes with standalone timed `play`.
    pub scheduled_cut_limits: BTreeMap<String, f64>,
}

impl SceneCollection {
    fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            scenes: BTreeMap::new(),
            declaration_order: Vec::new(),
            edges: BTreeMap::new(),
            shared_prelude: Vec::new(),
            play_targets: BTreeMap::new(),
            merged_bodies: BTreeMap::new(),
            scene_sources: BTreeMap::new(),
            scene_instance_methods: BTreeMap::new(),
            scene_component_origins: BTreeMap::new(),
            scene_function_contexts: BTreeMap::new(),
            walk_order: Vec::new(),
            scheduled_cut_limits: BTreeMap::new(),
        }
    }
}

fn namespace_references_faces(ns: &Namespace) -> bool {
    ns.scenes.values().any(|scene| {
        crate::timeline::statements_reference_faces(&scene.body)
            || crate::timeline::statements_reference_faces(&scene.file_prelude)
    }) || ns.namespaces.values().any(namespace_references_faces)
}

impl Composition {
    /// Build scenes with one shared font context and the caller's build-time
    /// `defines` (each scene is built with an isolated environment seeded from
    /// the shared prelude and `defines`).
    pub(crate) fn build_with_options(
        statements: &[Stmt],
        namespaces: &std::collections::HashMap<String, Namespace>,
        options: BuildOptions<'_>,
    ) -> BuildReport<Self> {
        let force_synthesize_faces = options.force_synthesize_faces
            || crate::timeline::statements_reference_faces(statements)
            || namespaces.values().any(namespace_references_faces);
        let options =
            BuildOptions {
                font_context: Some(options.font_context.clone().unwrap_or_else(|| {
                    std::sync::Arc::new(crate::renderer::text::FontContext::new())
                })),
                force_synthesize_faces,
                ..options
            };

        let mut state = SceneCollection::new();
        collect_scenes(statements, namespaces, &options, &mut state);
        collect_cross_file_scenes(namespaces, &options, &mut state);
        edges::resolve_edges(namespaces, &mut state);
        timing::resolve_timing(namespaces, &options, &mut state);

        // Keep the single-scene hot-input API out of composition timelines, even after carry.
        for scene in state.scenes.values_mut() {
            scene.timeline.runtime_input_names.clear();
            scene.timeline.runtime_input_specs.clear();
        }

        let SceneCollection {
            scenes,
            walk_order,
            declaration_order,
            edges,
            scheduled_cut_limits,
            shared_prelude,
            mut diagnostics,
            ..
        } = state;
        let (input_schema, effective_inputs) = declaration_order
            .first()
            .and_then(|first| scenes.get(first))
            .or_else(|| scenes.values().next())
            .map(|scene| {
                (
                    scene.timeline.work_input_schema().clone(),
                    scene.timeline.effective_work_inputs().clone(),
                )
            })
            .unwrap_or_else(|| {
                let mut schema = crate::timeline::WorkInputSchema::default();
                let env = crate::timeline::Environment::new();
                for stmt in &shared_prelude {
                    if let Stmt::Config { settings, .. } = stmt {
                        for setting in settings {
                            if setting.name == "inputs" {
                                schema = crate::timeline::parse_work_input_schema_standalone(
                                    &setting.value,
                                    &schema,
                                    &env,
                                    &mut diagnostics,
                                );
                            }
                        }
                    }
                }
                let mut effective = std::collections::BTreeMap::new();
                for spec in schema.specs() {
                    if let Some(val) = &spec.default {
                        effective.insert(spec.name.clone(), val.clone());
                    }
                }
                (schema, effective)
            });
        let composition = timing::finalize_global_timeline(
            scenes,
            &walk_order,
            &declaration_order,
            &edges,
            scheduled_cut_limits,
            input_schema,
            effective_inputs,
        );

        // Keep failures from distinct imported source files, even when their
        // component names and instance chains are identical.
        let mut unique = Vec::new();
        for diagnostic in diagnostics {
            if !unique.contains(&diagnostic) {
                unique.push(diagnostic);
            }
        }
        BuildReport {
            output: composition,
            diagnostics: unique,
        }
    }

    /// Extract the first `play` statement from a scene body.
    /// Emits a diagnostic if multiple `play` statements are found (only the first is used).
    fn extract_play_stmt(
        body: &[Stmt],
        scene_name: &str,
        timeline: &Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<PlayTarget> {
        // Only top-level `play` creates an edge; diagnose nested calls.
        let mut nested = NestedPlayVisitor {
            scene_name,
            in_keyframe: false,
            diagnostics,
        };
        for stmt in body {
            nested.visit_stmt(stmt);
        }
        let mut extractor = PlayTargetVisitor {
            scene_name,
            timeline,
            diagnostics,
            result: None,
            current_time: 0.0,
            prev_block_max_end_s: 0.0,
            standalone_marker: None,
        };
        for stmt in body {
            extractor.visit_stmt(stmt);
        }
        extractor.result
    }

    /// Read explicit scene duration in seconds.
    fn extract_duration_from_config(config: &[Property]) -> Option<f64> {
        for prop in config {
            if prop.name == "duration"
                && let Expr::Num(val) | Expr::Duration(val) = prop.value
                && val.is_finite()
                && val > 0.0
            {
                return Some(val);
            }
        }
        None
    }

    /// Only `theme`, `appearance`, and `duration` override the prelude per scene.
    fn validate_scene_config(
        config: &[Property],
        scene_name: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let scene_scoped_keys = animatix_syntax::config_keys::scene_scoped_config_key_names();

        for prop in config {
            if let Some(diagnostic) =
                animatix_syntax::config_keys::scene_canvas_diagnostic(prop, scene_name)
            {
                diagnostics.push(diagnostic);
                continue;
            }
            if animatix_syntax::config_keys::ConfigKey::from_name(&prop.name)
                == Some(animatix_syntax::config_keys::ConfigKey::RuntimeInputs)
            {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        "`runtime_inputs` is currently supported only by single-scene builds."
                            .to_string(),
                    )
                    .with_subject(scene_name),
                );
                continue;
            }
            if scene_scoped_keys.contains(&prop.name.as_str()) {
                continue;
            }
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Config key '{}' in scene '{}' is composition-scoped and will be ignored; set it in the top-level config block instead.",
                        prop.name, scene_name,
                    ),
                )
                .with_subject(scene_name),
            );
        }
    }
}

/// Build entry-file scenes with the shared prelude. The first pass provides
/// durations, carry sources, and diagnostics for scenes not rebuilt by
/// [`super::timing::resolve_timing`].
fn collect_scenes(
    statements: &[Stmt],
    namespaces: &std::collections::HashMap<String, Namespace>,
    options: &BuildOptions<'_>,
    state: &mut SceneCollection,
) {
    let mut in_scene = false;

    for stmt in statements {
        match stmt {
            Stmt::Scene {
                name,
                config,
                body,
                span,
            } => {
                if state.scenes.contains_key(name) {
                    state.diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::DuplicateSceneName,
                            DiagnosticPhase::Build,
                            format!("Duplicate scene name '{}'.", name),
                        )
                        .with_subject(name),
                    );
                    continue;
                }

                Composition::validate_scene_config(config, name, &mut state.diagnostics);

                let mut merged_body = state.shared_prelude.clone();
                merged_body.push(Stmt::Config {
                    settings: config
                        .iter()
                        .filter(|prop| {
                            animatix_syntax::config_keys::scene_canvas_diagnostic(prop, name)
                                .is_none()
                                && !matches!(
                                    animatix_syntax::config_keys::ConfigKey::from_name(&prop.name),
                                    Some(
                                        animatix_syntax::config_keys::ConfigKey::FontFiles
                                            | animatix_syntax::config_keys::ConfigKey::FontFilesOnly
                                            | animatix_syntax::config_keys::ConfigKey::Inputs
                                    )
                                )
                        })
                        .cloned()
                        .collect(),
                    span: None,
                });
                merged_body.extend(body.clone());
                state.merged_bodies.insert(name.clone(), merged_body.clone());

                let source =
                    options.function_context.and_then(|context| context.scene_paths.get(name));
                let mut scene_options =
                    source_options(options, source.map(std::path::PathBuf::as_path));
                scene_options.draft_cue_times = options.draft_cue_times.for_scene(name);
                let methods = options
                    .scene_methods
                    .and_then(|scenes| scenes.get(name))
                    .cloned()
                    .unwrap_or_default();
                state.scene_instance_methods.insert(name.clone(), methods);
                scene_options.instance_methods = state.scene_instance_methods.get(name);
                let mut origins = options.component_origins.cloned().unwrap_or_default();
                if let Some(scene_origins) =
                    options.scene_component_origins.and_then(|scenes| scenes.get(name))
                {
                    origins.extend(scene_origins.iter().map(|(k, v)| (k.clone(), v.clone())));
                }
                state.scene_component_origins.insert(name.clone(), origins);
                scene_options.component_origins = state.scene_component_origins.get(name);
                if let Some(source) = source {
                    state.scene_sources.insert(name.clone(), source.clone());
                }
                let build_report =
                    Timeline::build_with_options(&merged_body, namespaces, scene_options);
                state
                    .diagnostics
                    .extend(build_report.diagnostics.into_iter().map(|d| d.with_scene(name)));
                let mut timeline = build_report.output;
                let play_target =
                    Composition::extract_play_stmt(body, name, &timeline, &mut state.diagnostics);
                // Hot inputs belong to single scenes, not the composition clock.
                timeline.runtime_input_names.clear();
                timeline.runtime_input_specs.clear();
                let explicit_duration_s = Composition::extract_duration_from_config(config);
                let duration_s =
                    explicit_duration_s.unwrap_or_else(|| timeline.playback_duration_seconds());
                if let Some(target) = play_target {
                    state.play_targets.insert(name.clone(), target);
                }

                state.scenes.insert(
                    name.clone(),
                    CompositionScene {
                        name: name.clone(),
                        config: config.clone(),
                        timeline,
                        duration_s,
                        explicit_duration_s,
                        source_span: *span,
                        source_path: source.cloned(),
                    },
                );

                state.declaration_order.push(name.clone());
                in_scene = true;
            },
            other => {
                if !in_scene {
                    match other {
                        Stmt::Import { .. }
                        | Stmt::TypeAlias { .. }
                        | Stmt::LetDecl { .. }
                        | Stmt::FnDecl { .. }
                        | Stmt::ComponentDef(..)
                        | Stmt::Comment(..) => {
                            state.shared_prelude.push(other.clone());
                        },
                        Stmt::ActorDecl { ty, .. }
                            if ty == animatix_core::builtins::FLUENT_RESOURCES_TYPE =>
                        {
                            state.shared_prelude.push(other.clone());
                        },
                        Stmt::Config { settings, .. } => {
                            if settings.iter().any(|setting| setting.name == "runtime_inputs") {
                                state.diagnostics.push(
                                    Diagnostic::error(
                                        DiagnosticCode::InvalidConfigValue,
                                        DiagnosticPhase::Build,
                                        "`runtime_inputs` is currently supported only by single-scene builds."
                                            .to_string(),
                                    )
                                    .with_subject("runtime_inputs"),
                                );
                            }
                            state.shared_prelude.push(other.clone());
                        },
                        _ => {
                            // Preserve unusual prelude statements but warn.
                        },
                    }
                }
            },
        }
    }
}

/// Follow imported play targets transitively, e.g.
/// `Hub -> logo::Logo -> slogan::Slogan -> ...`.
fn collect_cross_file_scenes(
    namespaces: &std::collections::HashMap<String, Namespace>,
    options: &BuildOptions<'_>,
    state: &mut SceneCollection,
) {
    let mut cross_queue: Vec<String> = state
        .play_targets
        .values()
        .map(|target| target.name.clone())
        .filter(|t| t.contains("::") && !state.scenes.contains_key(t))
        .collect();
    let mut queued: std::collections::HashSet<String> = cross_queue.iter().cloned().collect();
    while let Some(target) = cross_queue.pop() {
        let parts: Vec<&str> = target.split("::").collect();
        if parts.len() < 2 {
            continue;
        }
        let (namespace_parts, scene_name) = parts.split_at(parts.len() - 1);
        let scene_name = scene_name[0];
        let Some(ns) = resolve_namespace(namespaces, namespace_parts) else {
            state.diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::PlayTargetNotFound,
                    DiagnosticPhase::Build,
                    format!(
                        "Play target '{target}' references namespace '{}' which was not found; \
                         the scene is skipped.",
                        namespace_parts.join("::")
                    ),
                )
                .with_subject(&target),
            );
            continue;
        };
        if !ns.scenes.contains_key(scene_name) {
            state.diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::PlayTargetNotFound,
                    DiagnosticPhase::Build,
                    format!(
                        "Play target '{target}' references scene '{scene_name}' which the \
                         imported module does not declare; the scene is skipped."
                    ),
                )
                .with_subject(&target),
            );
            continue;
        }
        let Some(scene_data) = ns.scenes.get(scene_name) else {
            continue;
        };
        {
            // Prepend the entry prelude to imported scenes too, so shared theme definitions register.
            let expanded = match expand_imported_scene(scene_data, ns, options.function_context) {
                Ok(expanded) => expanded,
                Err(error) => {
                    state.diagnostics.extend(error.diagnostics);
                    continue;
                },
            };
            let mut merged = state.shared_prelude.clone();
            merged.extend(expanded.statements);
            state.scene_instance_methods.insert(target.clone(), expanded.instance_methods);
            state.scene_component_origins.insert(target.clone(), expanded.component_origins);
            if let Some(context) = expanded.expanded_function_context {
                state.scene_function_contexts.insert(target.clone(), context);
            }
            if merged.iter().any(|stmt| match stmt {
                Stmt::Config { settings, .. } => {
                    settings.iter().any(|setting| setting.name == "runtime_inputs")
                },
                _ => false,
            }) {
                state.diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        "`runtime_inputs` is currently supported only by single-scene builds."
                            .to_string(),
                    )
                    .with_subject(&target),
                );
            }
            state.merged_bodies.insert(target.clone(), merged.clone());
            let mut scene_options = source_options(options, Some(&scene_data.definition_path));
            scene_options.draft_cue_times = Default::default();
            scene_options.instance_methods = state.scene_instance_methods.get(&target);
            scene_options.component_origins = state.scene_component_origins.get(&target);
            if let Some(context) = state.scene_function_contexts.get(&target) {
                scene_options.function_context = Some(context);
            }
            state.scene_sources.insert(target.clone(), scene_data.definition_path.clone());
            let build_report = Timeline::build_with_options(&merged, namespaces, scene_options);
            state
                .diagnostics
                .extend(build_report.diagnostics.into_iter().map(|d| d.with_scene(&target)));
            let timeline = build_report.output;
            // Imported file-level duration lives in that file’s prelude.
            let explicit_duration_s = Composition::extract_duration_from_config(&scene_data.config)
                .or_else(|| {
                    scene_data.file_prelude.iter().find_map(|s| match s {
                        Stmt::Config { settings, .. } => {
                            Composition::extract_duration_from_config(settings)
                        },
                        _ => None,
                    })
                });
            let next_play = Composition::extract_play_stmt(
                &scene_data.body,
                &target,
                &timeline,
                &mut state.diagnostics,
            );
            let duration_s =
                explicit_duration_s.unwrap_or_else(|| timeline.playback_duration_seconds());
            state.scenes.insert(
                target.clone(),
                CompositionScene {
                    name: target.clone(),
                    config: scene_data.config.clone(),
                    timeline,
                    duration_s,
                    explicit_duration_s,
                    source_span: scene_data.span,
                    source_path: Some(scene_data.definition_path.clone()),
                },
            );
            state.declaration_order.push(target.clone());

            if let Some(next) = next_play {
                if next.name.contains("::")
                    && !state.scenes.contains_key(&next.name)
                    && queued.insert(next.name.clone())
                {
                    cross_queue.push(next.name.clone());
                }
                state.play_targets.insert(target, next);
            }
        }
    }
}

/// Carry rebuilds and first-pass builds must use the same defining module and
/// asset base, while keeping the host's scene options and shared caches.
pub(super) fn source_options<'a>(
    options: &BuildOptions<'a>,
    source: Option<&'a std::path::Path>,
) -> BuildOptions<'a> {
    let mut options = options.clone();
    if let Some(source) = source.filter(|path| !path.as_os_str().is_empty()) {
        options = options.with_function_scope(source);
        let mut cache = options.asset_cache.as_deref().cloned().unwrap_or_default();
        cache.set_document_dir(source.parent());
        options.asset_cache = Some(std::sync::Arc::new(cache));
    }
    options
}

/// Expand native AST namespaces through the same component compiler as loaded
/// modules. Loaded source modules provide their exact private lexical scope.
fn expand_imported_scene(
    scene: &crate::module::SceneData,
    namespace: &Namespace,
    context: Option<&crate::module::FunctionContext>,
) -> Result<crate::module::ExpandedProgram, crate::module::ExpansionError> {
    if let Some(context) = context {
        return context.expand_scene(scene);
    }
    let mut definitions =
        animatix_syntax::module::discovery::collect_component_defs(&scene.file_prelude)
            .into_iter()
            .map(|definition| (definition.name.clone(), definition))
            .collect::<std::collections::HashMap<_, _>>();
    definitions.extend(namespace.component_exports.clone());
    let components = definitions
        .into_iter()
        .map(|(name, definition)| {
            let methods = animatix_syntax::module::discovery::collect_component_functions(
                &definition,
                &scene.definition_path,
            );
            (
                name,
                crate::module::ComponentEntry {
                    definition,
                    source_path: scene.definition_path.clone(),
                    methods,
                },
            )
        })
        .collect();
    let mut statements = scene.file_prelude.clone();
    statements.push(Stmt::Config {
        settings: scene.config.clone(),
        span: scene.span,
    });
    statements.extend(scene.body.clone());
    crate::module::LoadedProgram {
        statements,
        components,
        ..Default::default()
    }
    .expand_components()
}
