//! Post-walk validation. Passes read the lowered timeline except for the statistics bake.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use animatix_syntax::visit::{AstVisitor, walk_expr, walk_inline_item, walk_stmt};

use super::*;
use crate::diagnostics::DiagnosticPresentation;

/// Reject frame-time inputs in build-time structure, branches, or canvas size.
pub(super) fn validate_runtime_input_uses(
    ast: &[Stmt],
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if timeline.runtime_input_names.is_empty() {
        return;
    }
    let configured: HashSet<String> = timeline.runtime_input_names.iter().cloned().collect();
    let mut invalid: BTreeMap<String, String> = BTreeMap::new();
    let mut scanner = RuntimeInputStmtScanner::new(configured, &mut invalid);
    for stmt in ast {
        scanner.visit_stmt(stmt);
    }
    for (name, context) in &invalid {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!(
                    "Runtime input '{name}' is used by {context}, which is fixed at build time; hot inputs can only drive frame-time values such as `always` expressions and plot functions."
                ),
            )
            .with_subject(name),
        );
    }
    timeline.runtime_input_names.retain(|name| !invalid.contains_key(name));
    timeline.runtime_input_specs.retain(|name, _| !invalid.contains_key(name));
}

/// After lowering, reject input names that resolve to actor labels or non-numeric values.
pub(super) fn validate_runtime_input_values(
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if timeline.runtime_input_names.is_empty() {
        return;
    }
    let mut invalid = BTreeMap::new();
    for name in &timeline.runtime_input_names {
        if timeline.world.get_id(name).is_some() {
            invalid.insert(name.clone(), "actor label".to_string());
            continue;
        }
        if let Some(value) = timeline.env.get_ref_excluding_canvas(name)
            && !matches!(value, Value::Num(_))
        {
            invalid.insert(name.clone(), format!("build-time value {value:?}"));
            continue;
        }
        if let Some(track) = timeline.variable_tracks.get(name) {
            if track.is_evolve_state() {
                invalid.insert(name.clone(), "`evolve` state variable".to_string());
                continue;
            }
            if let Some(value) =
                track.keyframes.values().find(|value| !matches!(value, Value::Num(_)))
            {
                invalid.insert(name.clone(), format!("non-numeric variable track value {value:?}"));
            }
        }
    }
    for (name, source) in &invalid {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!(
                    "Runtime input '{name}' conflicts with {source}; runtime inputs can only override numeric variables."
                ),
            )
            .with_subject(name),
        );
    }
    timeline.runtime_input_names.retain(|name| !invalid.contains_key(name));
    timeline.runtime_input_specs.retain(|name, _| !invalid.contains_key(name));
    super::walk::refresh_frame_written_vars(timeline);
    timeline.invalidate_frame_cache();
}

/// Validate declared work-level inputs (`config { inputs: { ... } }`) after lowering
/// and record resolved effective parameter values on [`Timeline`].
pub(super) fn validate_work_inputs(timeline: &mut Timeline, diagnostics: &mut Vec<Diagnostic>) {
    use crate::timeline::input_schema::OutOfBoundsPolicy;

    if timeline.work_input_schema.is_empty() {
        return;
    }

    let mut effective = BTreeMap::new();
    for spec in timeline.work_input_schema.specs() {
        if timeline.world.get_id(&spec.name).is_some() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Work input '{}' conflicts with an actor label of the same name.",
                        spec.name
                    ),
                )
                .with_subject(spec.name.as_str()),
            );
            continue;
        }
        let resolved = timeline.env.get_ref_excluding_canvas(&spec.name).cloned().or_else(|| {
            timeline
                .variable_tracks
                .get(&spec.name)
                .and_then(|track| track.keyframes.values().next().cloned())
        });
        match resolved {
            Some(value) => {
                if timeline.cli_defines.contains(&spec.name) {
                    effective.insert(spec.name.clone(), value);
                } else {
                    match crate::timeline::input_schema::validate_spec_value(
                        spec,
                        &value,
                        OutOfBoundsPolicy::Reject,
                    ) {
                        Ok(validated) => {
                            effective.insert(spec.name.clone(), validated);
                        },
                        Err(err) => {
                            diagnostics.push(
                                Diagnostic::error(
                                    DiagnosticCode::InvalidConfigValue,
                                    DiagnosticPhase::Build,
                                    err.to_string(),
                                )
                                .with_subject(spec.name.as_str()),
                            );
                        },
                    }
                }
            },
            None => {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        format!(
                            "required work input '{}' (type '{}') has no default and was not supplied",
                            spec.name,
                            spec.ty.as_str()
                        ),
                    )
                    .with_subject(spec.name.as_str()),
                );
            },
        }
    }
    timeline.effective_work_inputs = effective;
}

struct RuntimeInputExprScanner<'a> {
    configured: &'a HashSet<String>,
    shadowed: HashSet<String>,
    used: BTreeSet<String>,
}

impl RuntimeInputExprScanner<'_> {
    fn scan_plan(&mut self, statements: &[Stmt]) {
        let active: HashSet<String> = self.configured.difference(&self.shadowed).cloned().collect();
        let mut inner_invalid = BTreeMap::new();
        let mut scanner = RuntimeInputStmtScanner::new(active, &mut inner_invalid);
        for stmt in statements {
            scanner.visit_stmt(stmt);
        }
        self.used.extend(inner_invalid.into_keys());
    }
}

impl<'ast> AstVisitor<'ast> for RuntimeInputExprScanner<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Ident(name) => {
                if self.configured.contains(name) && !self.shadowed.contains(name) {
                    self.used.insert(name.clone());
                }
            },
            Expr::Path(parts) => {
                if parts.first().is_some_and(|name| {
                    self.configured.contains(name) && !self.shadowed.contains(name)
                }) {
                    self.used.insert(parts[0].clone());
                }
            },
            Expr::Timeline(plan) | Expr::Sequence(plan) => self.scan_plan(&plan.statements),
            Expr::Stagger { modifiers, plan } => {
                for modifier in modifiers {
                    self.visit_modifier(modifier);
                }
                self.scan_plan(&plan.statements);
            },
            // Closure bodies are evaluated on invocation, not at declaration.
            Expr::Closure(_, _) => {},
            Expr::LetChain(bindings, tail) => {
                let prev = self.shadowed.clone();
                for (name, value) in bindings {
                    self.visit_expr(value);
                    // Each binding shadows only later bindings and the tail.
                    self.shadowed.insert(name.clone());
                }
                self.visit_expr(tail);
                self.shadowed = prev;
            },
            _ => walk_expr(self, expr),
        }
    }
}

struct RuntimeInputStmtScanner<'a> {
    configured: HashSet<String>,
    invalid: &'a mut BTreeMap<String, String>,
    inline_context: String,
}

impl<'a> RuntimeInputStmtScanner<'a> {
    fn new(configured: HashSet<String>, invalid: &'a mut BTreeMap<String, String>) -> Self {
        Self {
            configured,
            invalid,
            inline_context: String::new(),
        }
    }

    fn scan_expr(&mut self, expr: &Expr, context: &str) {
        let mut scanner = RuntimeInputExprScanner {
            configured: &self.configured,
            shadowed: HashSet::new(),
            used: BTreeSet::new(),
        };
        scanner.visit_expr(expr);
        for name in scanner.used {
            self.invalid.entry(name).or_insert_with(|| context.to_string());
        }
    }

    fn scan_props(&mut self, props: &[crate::ast::Property], context: &str) {
        for prop in props {
            self.scan_expr(&prop.value, &format!("property `{context}.{}`", prop.name));
        }
    }

    fn scan_modifiers(&mut self, modifiers: &[crate::ast::Modifier], owner: &str) {
        for modifier in modifiers {
            let name = modifier.name.as_deref().unwrap_or("duration");
            self.scan_expr(&modifier.value, &format!("{owner} modifier `{name}`"));
        }
    }

    fn with_shadowed_loop_vars(
        &mut self,
        var: &crate::ast::LoopPattern,
        index_var: Option<&str>,
        f: impl FnOnce(&mut Self),
    ) {
        let prev = self.configured.clone();
        match var {
            crate::ast::LoopPattern::Single(name) => {
                self.configured.remove(name);
            },
            crate::ast::LoopPattern::Tuple(names) => {
                for name in names {
                    self.configured.remove(name);
                }
            },
        }
        if let Some(index_var) = index_var {
            self.configured.remove(index_var);
        }
        f(self);
        self.configured = prev;
    }

    fn scan_actor_like(
        &mut self,
        label: &str,
        modifier_owner: &str,
        positional_args: &[crate::ast::PositionalArg],
        props: &[crate::ast::Property],
        modifiers: &[crate::ast::Modifier],
        children: &[crate::ast::InlineItem],
    ) {
        for (index, arg) in positional_args.iter().enumerate() {
            self.scan_expr(&arg.value, &format!("positional argument #{} of `{label}`", index + 1));
        }
        self.scan_props(props, label);
        self.scan_modifiers(modifiers, modifier_owner);
        let prev_context = std::mem::replace(&mut self.inline_context, label.to_string());
        for child in children {
            self.visit_inline_item(child);
        }
        self.inline_context = prev_context;
    }
}

impl<'ast> AstVisitor<'ast> for RuntimeInputStmtScanner<'_> {
    fn visit_expr(&mut self, _expr: &'ast Expr) {}

    fn visit_inline_item(&mut self, item: &'ast crate::ast::InlineItem) {
        match item {
            crate::ast::InlineItem::Anonymous {
                ty,
                positional_args,
                props,
                modifiers,
                children,
            } => {
                let label = format!("{}.{ty}", self.inline_context);
                self.scan_actor_like(&label, &label, positional_args, props, modifiers, children);
            },
            crate::ast::InlineItem::Labeled {
                label,
                array_index,
                positional_args,
                props,
                modifiers,
                children,
                ..
            } => {
                if let Some(index) = array_index {
                    self.scan_expr(index, "an actor array index");
                }
                let label = format!("{}.{label}", self.inline_context);
                self.scan_actor_like(&label, &label, positional_args, props, modifiers, children);
            },
            crate::ast::InlineItem::ForLoop {
                var,
                index_var,
                iterable,
                body,
                ..
            } => {
                self.scan_expr(iterable, "a container `for` iterable");
                self.with_shadowed_loop_vars(var, index_var.as_deref(), |this| {
                    for child in body {
                        this.visit_inline_item(child);
                    }
                });
            },
            crate::ast::InlineItem::SlotFill { .. } => walk_inline_item(self, item),
            crate::ast::InlineItem::Expr(expr, _) => {
                self.scan_expr(expr, "a container timeline");
            },
            crate::ast::InlineItem::LetDecl { name, value, .. } => {
                self.scan_expr(value, &format!("`let {name}`"));
            },
            crate::ast::InlineItem::ComponentBody(_) | crate::ast::InlineItem::SlotMarker => {},
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::LetDecl { name, value, .. } => {
                self.scan_expr(value, &format!("build-time `let {name}`"));
            },
            Stmt::StateDecl { name, value, .. } => {
                self.scan_expr(value, &format!("build-time `state {name}`"));
            },
            Stmt::Evolve {
                modifiers, body, ..
            } => {
                self.scan_modifiers(modifiers, "an `evolve` block");
                for inner in body {
                    self.visit_stmt(inner);
                }
            },
            Stmt::PoseDecl { variants, .. } => {
                for v in variants {
                    for inner in &v.body {
                        self.visit_stmt(inner);
                    }
                }
            },
            Stmt::OnEvent { body, .. } => {
                for inner in body {
                    self.visit_stmt(inner);
                }
            },
            Stmt::ActorDecl {
                label,
                array_index,
                positional_args,
                props,
                modifiers,
                children,
                ..
            } => {
                if let Some(index) = array_index {
                    self.scan_expr(index, "an actor array index");
                }
                let owner = format!("actor `{label}`");
                self.scan_actor_like(label, &owner, positional_args, props, modifiers, children);
            },
            Stmt::Keyframe {
                time,
                modifiers,
                body,
                ..
            }
            | Stmt::RelativeKeyframe {
                offset: time,
                modifiers,
                body,
                ..
            } => {
                if let crate::ast::Time::Expression(expr) = time {
                    self.scan_expr(expr, "a time marker");
                }
                self.scan_modifiers(modifiers, "a keyframe header");
                for inner in body {
                    self.visit_stmt(inner);
                }
            },
            Stmt::RelativeEndKeyframe {
                offset,
                modifiers,
                body,
                ..
            } => {
                if let Some(crate::ast::Time::Expression(expr)) = offset {
                    self.scan_expr(expr, "a time marker");
                }
                self.scan_modifiers(modifiers, "a keyframe header");
                for inner in body {
                    self.visit_stmt(inner);
                }
            },
            Stmt::Sequence { .. } | Stmt::Block { .. } => walk_stmt(self, stmt),
            Stmt::Stagger { modifiers, .. } => {
                self.scan_modifiers(modifiers, "a `stagger` block");
                walk_stmt(self, stmt);
            },
            Stmt::Assignment {
                value,
                property,
                modifiers,
                ..
            } => {
                let context = format!("keyframe assignment `{property}`");
                self.scan_expr(value, &context);
                self.scan_modifiers(modifiers, &context);
            },
            Stmt::Conditional { condition, .. } => {
                self.scan_expr(condition, "a build-time `if` condition");
                walk_stmt(self, stmt);
            },
            Stmt::Match { scrutinee, .. } => {
                self.scan_expr(scrutinee, "a build-time `match` value");
                walk_stmt(self, stmt);
            },
            Stmt::ForLoop {
                var,
                index_var,
                iterable,
                body,
                modifiers,
                ..
            } => {
                self.scan_expr(iterable, "a build-time `for` iterable");
                self.scan_modifiers(modifiers, "a build-time `for` loop");
                self.with_shadowed_loop_vars(var, index_var.as_deref(), |this| {
                    for inner in body {
                        this.visit_stmt(inner);
                    }
                });
            },
            Stmt::Config { settings, .. } => {
                for setting in settings
                    .iter()
                    .filter(|setting| !matches!(setting.name.as_str(), "runtime_inputs" | "inputs"))
                {
                    self.scan_expr(&setting.value, &format!("config `{}`", setting.name));
                }
            },
            Stmt::Scene { config, body, .. } => {
                self.scan_props(config, "scene config");
                for inner in body {
                    self.visit_stmt(inner);
                }
            },
            Stmt::Expr {
                expr: value,
                modifiers,
                ..
            } => {
                self.scan_expr(value, "a build-time timeline expression");
                self.scan_modifiers(modifiers, "a build-time call modifier");
            },
            // Declaring these bodies does not evaluate their expressions.
            Stmt::Always { .. }
            | Stmt::ReactiveBinding { .. }
            | Stmt::FnDecl { .. }
            | Stmt::TypeAlias { .. }
            | Stmt::PublicProp { .. }
            | Stmt::Import { .. }
            | Stmt::ComponentDef(..)
            | Stmt::Return { .. }
            | Stmt::Play { .. }
            | Stmt::Step { .. }
            | Stmt::Integrate { .. }
            | Stmt::Comment(..) => {},
        }
    }
}

/// Warn about actors still marked `hidden_by_default` after build.
/// Entrance actions clear the flag via `lift_hidden_by_default`.
pub(super) fn validate_reveals(timeline: &Timeline, diagnostics: &mut Vec<Diagnostic>) {
    // Resolve parents from child lists, not stored back-references.
    // An ancestor reveals descendants only when opacity rises from zero.
    // A constant visible container must not mask warnings for hidden Graph children.
    let parent_of = timeline.parent_of();
    // An `always` block writing `opacity` reveals a pre-`#0s` actor at frame
    // time, where the build-time track scan cannot see it.
    let modifier_opacity =
        crate::timeline::scene_stats::ModifierOpacityWrites::collect(&timeline.modifier_programs);
    // A `hidden_by_default` actor was seeded with `0.0` at `t = 0`; an explicit
    // `#0s` keyframe with `opacity > 0` overwrites that seed and reveals it.
    // Non-hidden ancestors must still rise from zero so a constant-visible
    // container never masks warnings for hidden children.
    let opacity_reveals =
        |pt: &crate::timeline::PropertyTrack<f32>, hidden_by_default: bool| -> bool {
            let mut saw_zero_at: Option<u64> = None;
            for (t, (v, _)) in pt.keyframes.iter() {
                if *v <= 0.0 {
                    saw_zero_at.get_or_insert(*t);
                } else if hidden_by_default || saw_zero_at.is_some_and(|t0| *t > t0) {
                    return true;
                }
            }
            false
        };
    let revealed_via_ancestor = |label: &str| -> bool {
        let mut current = parent_of.get(label).copied();
        while let Some(parent) = current {
            if let Some(parent_id) = timeline.world.get_id(parent)
                && let Some(pt) = timeline.world.style(parent_id).opacity.as_ref()
                && opacity_reveals(pt, timeline.world.meta(parent_id).hidden_by_default)
            {
                return true;
            }
            current = parent_of.get(parent).copied();
        }
        false
    };
    // Generated ticks/labels inherit the parent’s entrance and cannot be targeted directly.
    let is_generated_sub = |label: &str| -> bool {
        label.contains("_tick_x_") || label.contains("_tick_y_") || label.contains("_bar_label_")
    };
    for (label, id) in timeline.world.tracks.iter() {
        if !timeline.world.meta(id).hidden_by_default {
            continue;
        }
        if is_generated_sub(label)
            || revealed_via_ancestor(label)
            || modifier_opacity.covers(label)
            || timeline
                .world
                .style(id)
                .opacity
                .as_ref()
                .is_some_and(|pt| opacity_reveals(pt, true))
        {
            continue;
        }
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::NeverRevealed,
                DiagnosticPhase::Build,
                format!(
                    "Actor `{label}` is declared before any keyframe (implicit `opacity: 0.0`) and \
                     is never revealed by an entrance action or opacity assignment, so it will \
                     remain invisible throughout playback. Add an entrance action (e.g. \
                     `fade_in(target: {label}, duration: 300ms)`), declare it inside a keyframe block, or set `opacity: 1.0` \
                     explicitly on its declaration."
                ),
            )
            .with_presentation(DiagnosticPresentation::NeverRevealed)
            .with_subject(label)
            .with_ast_span(timeline.world.decl_span(id).copied()),
        );
    }
}

/// Check duration and loop continuity.
/// Warn when authored beats are cut by an explicit duration (docs/spec.md,
/// "overrides keyframe-inferred duration").
pub(super) fn validate_duration_and_seam(
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some(declared_s) = timeline.declared_duration_s {
        let content_s = timeline.duration_seconds();
        if content_s > declared_s {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::DurationShorterThanContent,
                    DiagnosticPhase::Build,
                    format!(
                        "`config {{ duration: {declared_s}s }}` is shorter than this \
                         timeline's last keyframe at {content_s:.2}s. A declared duration \
                         overrides the inferred one, so everything after {declared_s}s is \
                         never played — raise the duration or move the animation earlier."
                    ),
                )
                .with_subject("duration"),
            );
        }
    }

    // With `seamless_loop`, check keyframed values for an end-to-start jump.
    // Frame-time `always` and plot function transitions are outside this lint.
    if !timeline.seamless_loop {
        return;
    }
    let end_ms = (timeline.duration_seconds() * 1000.0).round() as u64;
    if end_ms == 0 {
        return;
    }
    let mut broken: Vec<String> = Vec::new();
    for (label, id) in timeline.world.tracks.iter() {
        for idx in crate::timeline::property_registry::allowed_property_indices(
            &timeline.world.caps(id),
            timeline.world.actor_type(id),
        ) {
            let schema = &crate::timeline::property_registry::PROPERTY_REGISTRY[idx];
            if !timeline.world.has_keyframes_for(id, schema.name) {
                continue;
            }
            let a = timeline.world.read_property_value_or_default(id, schema, 0);
            let b = timeline.world.read_property_value_or_default(id, schema, end_ms);
            let wraps = crate::timeline::values_wrap(&a, &b);
            if !wraps {
                broken.push(format!("`{label}.{}`", schema.name));
            }
        }
    }
    // Camera values live outside actor tracks and also need a seam check.
    if timeline.camera.is_authored() {
        for (axis, first, last) in timeline.camera.seam_pairs(0, end_ms) {
            if !crate::timeline::values_wrap(&first, &last) {
                broken.push(format!("`{axis}`"));
            }
        }
    }
    // Scene variables animate outside actor property tracks: a timed
    // assignment (`phase += pi [2s]`) or `evolve` state that does not return
    // to its start value jumps the same way on replay.
    let end_s = timeline.duration_seconds();
    for (name, track) in timeline.variable_tracks.iter() {
        if !track.is_time_varying() && track.keyframes.keys().all(|time_ms| *time_ms == 0) {
            continue;
        }
        if !track.wraps_at_seconds(end_s) {
            broken.push(format!("`{name}`"));
        }
    }
    if timeline.stats_used {
        for key in [
            "scene.stats.motion",
            "scene.stats.ink",
            "scene.stats.focus_x",
            "scene.stats.focus_y",
            "scene.stats.spread_x",
            "scene.stats.spread_y",
            "scene.stats.cast",
        ] {
            if let Some(val) = timeline.env.get(key) {
                let first = crate::timeline::eval_shared::eval_builtin_fn(
                    "curve_at",
                    &[val.clone(), Value::Num(0.0)],
                );
                let last = crate::timeline::eval_shared::eval_builtin_fn(
                    "curve_at",
                    &[val.clone(), Value::Num(timeline.duration_seconds())],
                );
                if let (Ok(f), Ok(l)) = (first, last)
                    && (f.as_num() - l.as_num()).abs() > 1e-3
                {
                    broken.push(format!("`{key}`"));
                }
            }
        }
    }
    if broken.is_empty() {
        return;
    }
    let shown = if broken.len() > 6 {
        format!("{} ({} in total)", broken[..6].join(", "), broken.len())
    } else {
        broken.join(", ")
    };
    diagnostics.push(
        Diagnostic::warning(
            DiagnosticCode::LoopNotSeamless,
            DiagnosticPhase::Build,
            format!(
                "`config {{ seamless_loop: true }}` but these keyframed values \
                 differ between the first frame and the last ({shown}), so the \
                 replay jumps at the seam. Give each one the same value at both \
                 ends, or drop the declaration."
            ),
        )
        .with_subject("seamless_loop"),
    );
}

struct ModifierWriteValidator<'a> {
    timeline: &'a Timeline,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl ModifierWriteValidator<'_> {
    #[allow(clippy::too_many_arguments)]
    fn check_array_assignment_applicability(
        &mut self,
        target: &[crate::ast::TargetSegment],
        authored_target: &str,
        actor_key: &str,
        id: Option<crate::timeline::EntityId>,
        is_indexed: bool,
        property: &str,
        schema: Option<&crate::timeline::property_registry::PropertySchema>,
        span: Option<crate::ast::Span>,
        value_span: Option<crate::ast::ByteSpan>,
    ) -> bool {
        let is_inapplicable = |member_id: crate::timeline::EntityId| -> Option<&str> {
            let actor_type = self.timeline.world.actor_type(member_id);
            animatix_core::builtins::caps_for_type(actor_type)?;
            if self
                .timeline
                .world
                .public_props(member_id)
                .is_some_and(|props| props.aliases.contains_key(property))
            {
                return None;
            }
            let canonical = animatix_core::builtins::canonical_property_alias(actor_type, property);
            let descriptor = animatix_core::property::descriptor(canonical)?;
            let caps = self.timeline.world.caps(member_id);
            (!descriptor.applies_to(&caps, actor_type)).then_some(actor_type)
        };

        let is_array_target = is_indexed
            || target.iter().any(|seg| seg.as_static_str().is_some_and(|s| s.contains("__")));
        if is_array_target
            && schema.is_some()
            && let Some(id) = id
            && let Some(actor_type) = is_inapplicable(id)
        {
            self.diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InapplicableProperty,
                    DiagnosticPhase::Build,
                    format!(
                        "Always block writes `{property}` on `{authored_target}` ({actor_type}), which does not support this property."
                    ),
                )
                .with_subject(format!("{actor_key}.{property}"))
                .with_ast_span(span)
                .with_byte_span(value_span),
            );
            return true;
        }

        if id.is_none() && is_indexed {
            let members = indexed_write_targets(&self.timeline.world, target);
            let mut reported_inapplicable = std::collections::HashSet::new();
            let mut reported_not_animatable = std::collections::HashSet::new();
            for (member_label, member_id) in members {
                if let Some(actor_type) = is_inapplicable(member_id) {
                    if reported_inapplicable.insert(actor_type) {
                        self.diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::InapplicableProperty,
                                DiagnosticPhase::Build,
                                format!(
                                    "Always block writes `{property}` on `{authored_target}`, which includes `{member_label}` ({actor_type}) that does not support this property."
                                ),
                            )
                            .with_subject(format!("{member_label}.{property}"))
                            .with_ast_span(span)
                            .with_byte_span(value_span),
                        );
                    }
                    continue;
                }
                if let Some(schema) = schema {
                    let actor_type = self.timeline.world.actor_type(member_id);
                    use animatix_core::actor_query::{Access, Operation, Restriction, Support};
                    let operation = Operation::Property(property, Access::FrameWrite);
                    let denied = match self.timeline.world.supports(member_id, operation) {
                        Support::Denied(Restriction::Spatial(reason)) => Some(Some(reason)),
                        Support::Denied(Restriction::AccessMode) => Some(None),
                        Support::Allowed => None,
                        _ => (!schema.supports_frame_override(
                            actor_type,
                            self.timeline.world.caps(member_id),
                            self.timeline.world.placement_domain(member_id),
                        ))
                        .then_some(None),
                    };
                    if let Some(coordinate_reason) = denied
                        && reported_not_animatable.insert(actor_type)
                    {
                        self.diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::AlwaysWriteNotAnimatable,
                                DiagnosticPhase::Build,
                                format!(
                                    "Always block writes `{property}` on `{authored_target}` ({actor_type}){reason}.",
                                    reason = coordinate_reason.map_or_else(
                                        || "; this property does not support a per-frame override"
                                            .to_string(),
                                        |reason| format!("; {reason}"),
                                    ),
                                ),
                            )
                            .with_subject(property)
                            .with_ast_span(span)
                            .with_byte_span(value_span),
                        );
                    }
                }
            }
            return true;
        }
        false
    }

    fn check_assignment(
        &mut self,
        target: &[crate::ast::TargetSegment],
        property: &str,
        span: Option<crate::ast::Span>,
        value_span: Option<crate::ast::ByteSpan>,
    ) {
        let actor_key = crate::timeline::assignment_target_key(target);
        let is_indexed = target.iter().any(|segment| segment.as_static_str().is_none());
        let id = if is_indexed {
            None
        } else {
            let segments: Vec<_> = target.iter().filter_map(|part| part.as_static_str()).collect();
            self.timeline
                .world
                .resolve_path(&segments)
                .and_then(|label| self.timeline.world.get_id(&label))
        };
        if property == "size"
            && let Some(id) = id
            && animatix_core::spatial::role_for_type(self.timeline.world.actor_type(id))
                == animatix_core::spatial::SpatialRole::Box
            && self.timeline.world.hierarchy(id).children.iter().any(|face| {
                self.timeline.world.hierarchy(*face).children.iter().any(|child| {
                    self.timeline
                        .world
                        .geometry(*child)
                        .size_spec
                        .is_some_and(|s| s.needs_parent_box())
                })
            })
        {
            self.diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::LayoutSizeFallback,
                    DiagnosticPhase::Build,
                    "An always size override moves and clips the box faces. Use a timed Box3D.size assignment to resize their percentage or fill artwork.",
                )
                .with_subject(format!("{actor_key}.size"))
                .with_ast_span(span)
                .with_byte_span(value_span),
            );
        }
        let schema = crate::timeline::property_registry::lookup_property(property);
        let authored_target = super::target_format::format_target_segments(target);
        if self.check_array_assignment_applicability(
            target,
            &authored_target,
            &actor_key,
            id,
            is_indexed,
            property,
            schema,
            span,
            value_span,
        ) {
            return;
        }

        let unsupported = schema.and_then(|schema| {
            if let Some(id) = id {
                let actor_type = self.timeline.world.actor_type(id);
                use animatix_core::actor_query::{Access, Operation, Restriction, Support};
                let operation = Operation::Property(property, Access::FrameWrite);
                match self.timeline.world.supports(id, operation) {
                    Support::Denied(Restriction::Spatial(reason)) => {
                        return Some((actor_type, Some(reason)));
                    },
                    Support::Denied(Restriction::AccessMode) => {
                        return Some((actor_type, None));
                    },
                    Support::Allowed => return None,
                    _ => {},
                }
                let support = schema.supports_frame_override(
                    actor_type,
                    self.timeline.world.caps(id),
                    self.timeline.world.placement_domain(id),
                );
                return (!support).then_some((actor_type, None));
            }
            None
        });
        if let Some((actor_type, coordinate_reason)) = unsupported {
            self.diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::AlwaysWriteNotAnimatable,
                    DiagnosticPhase::Build,
                    format!(
                        "Always block writes `{property}` on `{authored_target}` ({actor_type}){reason}.",
                        reason = coordinate_reason.map_or_else(
                            || "; this property does not support a per-frame override".to_string(),
                            |reason| format!("; {reason}"),
                        ),
                    ),
                )
                .with_subject(property)
                .with_ast_span(span)
                .with_byte_span(value_span),
            );
        } else if let Some(id) = id
            && self.timeline.world.is_property_animated(id, property)
        {
            // Ignore constant seed keys: an `always` write does not hide animation there.
            self.diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::AlwaysOverridesKeyframes,
                    DiagnosticPhase::Build,
                    format!(
                        "Always block writes to `{}` on actor `{}`, which also has keyframe animation. The always value will silently override keyframes every frame.",
                        property, actor_key
                    ),
                )
                .with_subject(property)
                .with_ast_span(span),
            );
        }
    }
}

impl<'ast> AstVisitor<'ast> for ModifierWriteValidator<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if let crate::ast::Stmt::Assignment {
            target,
            property,
            span,
            value_span,
            ..
        } = stmt
        {
            self.check_assignment(target, property, *span, *value_span);
        }
        walk_stmt(self, stmt);
    }
}

/// Warn about unavailable primitives (often unloaded plugins), unsupported
/// frame-time writes such as `solo`, and `always` writes over animated tracks.
pub(super) fn validate_actors(timeline: &mut Timeline, diagnostics: &mut Vec<Diagnostic>) {
    for (label, id) in timeline.world.tracks.iter() {
        let actor_type = timeline.world.actor_type(id);
        if timeline.primitive_registry.find(actor_type).is_none() {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::UnknownActorType,
                    DiagnosticPhase::Build,
                    format!(
                        "Actor `{label}` is type `{actor_type}`, which is not a registered \
                         primitive; it will not render. Load the extension that provides it."
                    ),
                )
                .with_presentation(DiagnosticPresentation::UnregisteredActorType(
                    actor_type.to_string(),
                ))
                .with_subject(label),
            );
        }
    }

    validate_spatial_degradations(&timeline.world, diagnostics);

    let mut validator = ModifierWriteValidator {
        timeline,
        diagnostics,
    };
    for stmt in &timeline.modifiers {
        validator.visit_stmt(stmt);
    }
}

fn count_active_declarative_lights(
    world: &crate::timeline::World,
    node: crate::timeline::EntityId,
) -> usize {
    let mut count = 0;
    for &child in &world.hierarchy(node).children {
        if world
            .geometry(child)
            .projection
            .as_ref()
            .is_some_and(|p| p.is_active_local_light_node())
        {
            count += 1;
        }
        count += count_active_declarative_lights(world, child);
    }
    count
}

fn validate_spatial_degradations(
    world: &crate::timeline::World,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for (label, id) in world.tracks.iter() {
        let role = world.spatial_role(id);
        let Some(proj) = world.geometry(id).projection.as_ref() else {
            continue;
        };
        if role == animatix_core::spatial::SpatialRole::Box {
            let has_face_artwork = world
                .hierarchy(id)
                .children
                .iter()
                .any(|&face| !world.hierarchy(face).children.is_empty());
            if has_face_artwork {
                let bevel = proj.has_positive_bevel();
                let pattern = proj.has_active_surface_pattern();
                if bevel || pattern {
                    let what = match (bevel, pattern) {
                        (true, true) => "`bevel > 0` and `surface_pattern`",
                        (true, false) => "`bevel > 0`",
                        (false, true) => "`surface_pattern`",
                        (false, false) => unreachable!(),
                    };
                    diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::InapplicableProperty,
                            DiagnosticPhase::Build,
                            format!(
                                "Box3D `{label}` combines face slot artwork with {what}; face slot artwork renders on planar box faces without bevel rounding or 3D procedural surface patterns."
                            ),
                        )
                        .with_subject(label),
                    );
                }
            }
        } else if role == animatix_core::spatial::SpatialRole::Space {
            let total = count_active_declarative_lights(world, id);
            if total > 4 {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InapplicableProperty,
                        DiagnosticPhase::Build,
                        format!(
                            "Space3D `{label}` activates {total} Light actors, exceeding the 4-light limit; extra lights are ignored."
                        ),
                    )
                    .with_subject(label),
                );
            }
        }
    }
}

fn indexed_write_targets<'a>(
    world: &'a crate::timeline::World,
    target: &[crate::ast::TargetSegment],
) -> Vec<(&'a str, crate::timeline::EntityId)> {
    use crate::ast::TargetSegment;

    world
        .tracks
        .iter()
        .filter_map(|(label, id)| {
            let mut parts = label.split('.');
            let matches_target = target.iter().all(|segment| match (segment, parts.next()) {
                (TargetSegment::Static(expected), Some(part)) => expected == part,
                (
                    TargetSegment::Indexed { base, .. }
                    | TargetSegment::Wildcard { base }
                    | TargetSegment::Slice { base, .. },
                    Some(part),
                ) => crate::ast::is_array_member_label(part) == Some(base.as_str()),
                (_, None) => false,
            });
            (matches_target && parts.next().is_none()).then_some((label, id))
        })
        .collect()
}

pub(super) fn validate_opacity_isolation(timeline: &Timeline, diagnostics: &mut Vec<Diagnostic>) {
    let world = &timeline.world;
    for (label, id) in world.tracks.iter() {
        if world.caps(id).child_processing != animatix_core::caps::ChildProcessingKind::Backdrop {
            continue;
        }
        let mut parent = world.hierarchy(id).parent;
        while let Some(id) = parent {
            if world.geometry(id).isolate_opacity {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        "A backdrop filter composites the viewport backdrop and cannot be inside an isolated-opacity Group",
                    )
                    .with_subject(label),
                );
                break;
            }
            parent = world.hierarchy(id).parent;
        }
    }
}

/// Warn when a permanently opaque full-canvas backdrop (`std/fx` `Backdrop`,
/// `Atmosphere`, or a full-viewport opaque `Rect` present from `t = 0`) is
/// ordered after earlier foreground visual actors, permanently burying them.
pub(super) fn validate_canvas_occlusion(timeline: &Timeline, diagnostics: &mut Vec<Diagnostic>) {
    use crate::timeline::property_track::TrackAccessor;

    let dims = timeline.canvas_dimensions();
    let cw = dims.width as f64;
    let ch = dims.height as f64;
    if cw <= 0.0 || ch <= 0.0 {
        return;
    }

    let world = &timeline.world;
    let end_ms = (timeline.duration_seconds() * 1000.0).round().max(0.0) as u64;
    let modifier_opacity =
        crate::timeline::scene_stats::ModifierOpacityWrites::collect(&timeline.modifier_programs);

    let ordered_roots = timeline.ordered_siblings(
        world.root_entities(),
        0,
        crate::timeline::modifiers::FrameOverridesRef::Empty,
    );
    if ordered_roots.len() < 2 {
        return;
    }

    let rect_covers_canvas_at =
        |rect_id: crate::timeline::EntityId, rect_label: &str, t_ms: u64| -> bool {
            let geometry = world.geometry(rect_id);
            let half = geometry.size.get(t_ms, [0.0, 0.0]);
            if half[0] <= 0.0 || half[1] <= 0.0 {
                return false;
            }
            let Some(affine) = timeline.actor_world_affine(rect_label, t_ms, dims) else {
                return false;
            };
            let corners = [
                kurbo::Point::new(-half[0] as f64, -half[1] as f64),
                kurbo::Point::new(half[0] as f64, -half[1] as f64),
                kurbo::Point::new(half[0] as f64, half[1] as f64),
                kurbo::Point::new(-half[0] as f64, half[1] as f64),
            ];
            let mut min_x = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            for pt in corners {
                let p = affine * pt;
                min_x = min_x.min(p.x);
                max_x = max_x.max(p.x);
                min_y = min_y.min(p.y);
                max_y = max_y.max(p.y);
            }
            min_x <= cw * 0.01 && max_x >= cw * 0.99 && min_y <= ch * 0.01 && max_y >= ch * 0.99
        };

    let is_permanently_opaque_canvas_rect = |rect_id: crate::timeline::EntityId| -> bool {
        if world.caps(rect_id).shape != Some(animatix_core::caps::ShapeKind::Rect) {
            return false;
        }
        let Some(rect_label) = world.label(rect_id) else {
            return false;
        };
        let style = world.style(rect_id);
        if style.extras().is_some_and(|extras| extras.fill_gradient.is_some()) {
            return false;
        }
        // Check blend mode: non-normal blend modes (multiply/screen/overlay) let lower layers show through.
        if world
            .read_property_value(rect_id, crate::timeline::ActorField::Tagged("blend"), 0)
            .and_then(|v| match v {
                crate::timeline::PropertyValue::String(s)
                | crate::timeline::PropertyValue::Enum(s) => Some(s),
                _ => None,
            })
            .is_some_and(|mode| mode != "normal")
        {
            return false;
        }

        // Collect ancestor chain up to root; reject masked or 3D-projected descendants
        // or nodes that appear after t = 0 (`first_seen_ms > 0`).
        let mut chain = Vec::new();
        let mut cur = Some(rect_id);
        while let Some(id) = cur {
            let caps = world.caps(id);
            if caps.child_processing == animatix_core::caps::ChildProcessingKind::Mask
                || caps.child_processing == animatix_core::caps::ChildProcessingKind::Backdrop
                || world.geometry(id).projection.is_some()
            {
                return false;
            }
            if world.meta(id).first_seen_ms > 0 {
                return false;
            }
            if let Some(lbl) = world.label(id)
                && modifier_opacity.covers(lbl)
            {
                return false;
            }
            chain.push(id);
            cur = world.hierarchy(id).parent;
        }

        // Sample t = 0, midpoint, end_ms, and every authored opacity/fill_opacity/color keyframe time.
        let mut sample_times = BTreeSet::from([0u64, end_ms / 2, end_ms]);
        for &anc_id in &chain {
            let anc_style = world.style(anc_id);
            if let Some(pt) = anc_style.opacity.as_ref() {
                sample_times.extend(pt.keyframes.keys().copied());
            }
        }
        if let Some(pt) = style.fill_opacity.as_ref() {
            sample_times.extend(pt.keyframes.keys().copied());
        }
        if let Some(pt) = style.color.as_ref() {
            sample_times.extend(pt.keyframes.keys().copied());
        }

        for t in sample_times {
            let mut alpha =
                style.fill_opacity.get(t, 1.0) * style.color.get(t, [1.0, 1.0, 1.0, 1.0])[3];
            for &anc_id in &chain {
                alpha *= world.style(anc_id).opacity.get(t, 1.0);
            }
            if alpha < 0.99 {
                return false;
            }
        }

        rect_covers_canvas_at(rect_id, rect_label, 0)
            && (end_ms == 0 || rect_covers_canvas_at(rect_id, rect_label, end_ms))
    };

    fn find_opaque_rect_in_subtree(
        world: &crate::timeline::World,
        node_id: crate::timeline::EntityId,
        pred: &impl Fn(crate::timeline::EntityId) -> bool,
    ) -> Option<crate::timeline::EntityId> {
        if pred(node_id) {
            return Some(node_id);
        }
        for &child in &world.hierarchy(node_id).children {
            if let Some(hit) = find_opaque_rect_in_subtree(world, child, pred) {
                return Some(hit);
            }
        }
        None
    }

    fn has_visual_foreground_in_subtree(
        timeline: &Timeline,
        node_id: crate::timeline::EntityId,
    ) -> bool {
        let caps = timeline.world.caps(node_id);
        if caps.renders_visual_content()
            || timeline.world.geometry(node_id).projection.is_some()
            || (caps.is_layout_container()
                && crate::timeline::actions::container_has_own_backdrop(timeline, node_id))
        {
            return true;
        }
        for &child in &timeline.world.hierarchy(node_id).children {
            if has_visual_foreground_in_subtree(timeline, child) {
                return true;
            }
        }
        false
    }

    // Track earlier foreground visual roots (excluding earlier full-canvas backdrop roots
    // so stacking `Backdrop` + `Atmosphere` at the top of a scene does not warn).
    let mut earlier_foreground_roots: Vec<(crate::timeline::EntityId, &str, i32)> = Vec::new();
    for &root_id in ordered_roots.iter() {
        let Some(root_label) = world.label(root_id) else {
            continue;
        };
        let root_z0 = timeline.effective_z_index(
            root_id,
            0,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
        );
        let root_z_end = timeline.effective_z_index(
            root_id,
            end_ms,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
        );

        if let Some(occluder_rect_id) =
            find_opaque_rect_in_subtree(world, root_id, &is_permanently_opaque_canvas_rect)
        {
            let occluded: Vec<&str> = earlier_foreground_roots
                .iter()
                .filter(|&&(prev_id, _, prev_z0)| {
                    let prev_z_end = timeline.effective_z_index(
                        prev_id,
                        end_ms,
                        crate::timeline::modifiers::FrameOverridesRef::Empty,
                    );
                    prev_z0 <= root_z0
                        && prev_z_end <= root_z_end
                        && !timeline.modifier_programs.iter().any(|p| p.writes_z_index())
                })
                .map(|&(_, lbl, _)| lbl)
                .collect();

            if let Some(&first_occluded) = occluded.first() {
                let extra = if occluded.len() > 1 {
                    format!(" and {} other earlier layer(s)", occluded.len() - 1)
                } else {
                    String::new()
                };
                let span =
                    world.decl_span(root_id).or_else(|| world.decl_span(occluder_rect_id)).copied();
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::OccludedByBackdrop,
                        DiagnosticPhase::Build,
                        format!(
                            concat!(
                                "Full-canvas opaque backdrop `{root_label}` is ordered after `{first_occluded}`{extra}, ",
                                "so its opaque floor permanently covers earlier layers in paint order. ",
                                "Declare `{root_label}` at the very top of the scene (before any pre-`#0s` or foreground actors), ",
                                "or assign `z_index: -1` (required when earlier actors are carried forward via `persist`)."
                            ),
                            root_label = root_label,
                            first_occluded = first_occluded,
                            extra = extra,
                        ),
                    )
                    .with_subject(root_label)
                    .with_ast_span(span),
                );
            }
            continue;
        }

        if has_visual_foreground_in_subtree(timeline, root_id) {
            earlier_foreground_roots.push((root_id, root_label, root_z0));
        }
    }
}

#[cfg(test)]
#[path = "validate_tests.rs"]
mod runtime_input_structure_tests;
