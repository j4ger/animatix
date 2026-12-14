use super::super::*;
use crate::ast::{Expr, Modifier};
use crate::timeline::EntityId;

impl Timeline {
    /// Resolve an assignment target path that may traverse the scene hierarchy.
    ///
    /// Delegates to [`crate::timeline::World::resolve_path`], the single
    /// dotted-path resolver shared with action targeting: a direct track named
    /// `"g.vec"` wins, otherwise the path walks the scene hierarchy.
    pub(in crate::timeline) fn resolve_hierarchical_target(
        &self,
        target: &[TargetSegment],
    ) -> Option<String> {
        let segments: Vec<&str> = target.iter().map(TargetSegment::label_str).collect();
        self.world.resolve_path(&segments)
    }

    /// Resolve everything the per-property steps need before a mutable track
    /// borrow: normalized target segments, timing, the special-case dispatch,
    /// the hierarchy-resolved track key, and the actor context (caps, type,
    /// child labels, coordinate frame).
    ///
    /// `None` means the statement was consumed by a special case or rejected
    /// with a diagnostic.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_assignment(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        op: crate::ast::AssignOp,
        value: &Expr,
        modifiers: &[Modifier],
        explicit_easing: Option<Easing>,
        time_ms: f64,
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<AssignmentPlan> {
        let eval_env = self.build_eval_env(time_ms as u64);
        // Resolve `name[expr]` segments against the build environment before
        // walking the scene hierarchy (loop variables and `let` bindings are
        // constants at build time). Frame-time `always` assignments never pass
        // through here — they are lowered to `AssignIndexed` IR instead.
        let target = if target.iter().any(|s| matches!(s, TargetSegment::Indexed { .. })) {
            self.resolve_indexed_assignment_target(target, &eval_env, span, diagnostics)
        } else {
            let key = target.iter().map(TargetSegment::label_str).collect::<Vec<_>>().join(".");
            match eval_env.get_path(&key) {
                Some(Value::ActorRef(actor)) => actor
                    .label()
                    .split('.')
                    .map(|part| TargetSegment::Static(part.to_string()))
                    .collect(),
                _ if target.len() >= 2
                    && target.last().is_some_and(|s| s.label_str() == "view") =>
                {
                    let prefix_key = target[..target.len() - 1]
                        .iter()
                        .map(TargetSegment::label_str)
                        .collect::<Vec<_>>()
                        .join(".");
                    match eval_env.get_path(&prefix_key) {
                        Some(Value::ActorRef(actor)) => actor
                            .label()
                            .split('.')
                            .map(|part| TargetSegment::Static(part.to_string()))
                            .chain(std::iter::once(TargetSegment::Static("view".to_string())))
                            .collect(),
                        _ => target.to_vec(),
                    }
                },
                _ => target.to_vec(),
            }
        };
        let is_direct = property.is_empty();
        let assignment_subject = if is_direct {
            assignment_target_key(&target)
        } else {
            format!("{}.{}", assignment_target_key(&target), property)
        };
        if self.compiling_particle_clip
            && ((!is_direct && !crate::timeline::particles::local_property(property))
                || self.resolve_hierarchical_target(&target).is_none())
        {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!("particle_animation can only write component-local appearance properties, found {assignment_subject}"),
            ).with_ast_span(span));
            return None;
        }
        let ParsedTimingModifiers {
            duration_ms,
            delay_ms,
            easing,
            func_blend_mode,
            yoyo,
            yoyo_authored,
            hold_ms,
            ..
        } = self.resolve_timing_modifiers(
            modifiers,
            ModifierHost::Assignment,
            Some(&assignment_subject),
            explicit_easing,
            diagnostics,
        );

        let end_ms = time_ms + delay_ms + duration_ms;
        let t_start_ms = (time_ms + delay_ms) as u64;
        let t_end_ms = end_ms as u64;
        let instant_delayed = delay_ms > 0.0 && duration_ms == 0.0;

        if !is_direct
            && self.assign_effect_or_scene(
                &target,
                property,
                value,
                &eval_env,
                t_start_ms,
                t_end_ms,
                duration_ms,
                instant_delayed,
                easing,
                yoyo,
                hold_ms,
                diagnostics,
                &assignment_subject,
            )
        {
            self.record_block_end_ms(end_ms);
            return None;
        }
        if !is_direct
            && self.assign_variable_or_camera(
                &target,
                property,
                value,
                modifiers,
                &eval_env,
                time_ms,
                t_start_ms,
                t_end_ms,
                easing,
                span,
                diagnostics,
                &assignment_subject,
            )
        {
            self.record_block_end_ms(end_ms);
            return None;
        }
        let (track_id, target_key, actor_type, resolved_property) = self
            .resolve_assignment_entity_and_property(
                &target,
                property,
                is_direct,
                span,
                &assignment_subject,
                diagnostics,
            )?;
        let property = resolved_property.as_str();

        // The target was resolved above, so its track must exist; never create
        // one with no primitive identity. Child labels are collected before the
        // mutable borrow because the Graph size path rewrites child tracks.
        let is_size_property = matches!(property, "size" | "radius_x" | "radius_y")
            || (property == "radius" && actor_type == "Ellipse");
        let child_labels: Vec<String> = if is_size_property {
            self.child_labels(&target_key).map(str::to_string).collect()
        } else {
            Vec::new()
        };
        // Resolve coordinate frame and capabilities before mutable track borrows.
        let coordinate_frame = (is_size_property || affects_shape_geometry(property))
            .then(|| self.coordinate_frame_for(&target_key).cloned())
            .flatten();
        let caps = self.world.caps(track_id);
        self.record_block_end_ms(end_ms);

        Some(AssignmentPlan {
            target_key,
            op,
            property: resolved_property,
            subject: assignment_subject,
            eval_env,
            time_ms: time_ms as u64,
            func_blend_mode,
            t_start_ms,
            t_end_ms,
            duration_ms,
            instant_delayed,
            easing,
            yoyo,
            yoyo_authored,
            hold_ms,
            is_size_property,
            child_labels,
            coordinate_frame,
            caps,
            actor_type,
            track_id,
        })
    }

    fn resolve_assignment_entity_and_property(
        &self,
        target: &[TargetSegment],
        property: &str,
        is_direct: bool,
        span: Option<crate::ast::Span>,
        assignment_subject: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<(EntityId, String, String, String)> {
        let target_key = match self.resolve_hierarchical_target(target) {
            Some(key) => key,
            None => {
                if !is_direct
                    && target.len() >= 2
                    && matches!(target.last(), Some(TargetSegment::Static(s)) if s == "view")
                    && let Some(space_key) =
                        self.resolve_hierarchical_target(&target[..target.len() - 1])
                    && let Some(space_id) = self.world.get_id(&space_key)
                {
                    let actor_type = self.world.actor_type(space_id).to_string();
                    if actor_type != "Space3D" {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::InvalidPropertyValue,
                                DiagnosticPhase::Build,
                                format!(
                                    "view.{property} requires a Space3D actor, found {actor_type}"
                                ),
                            )
                            .with_subject(assignment_subject)
                            .with_ast_span(span),
                        );
                        return None;
                    }
                    if !matches!(property, "azimuth_deg" | "pitch_deg" | "distance") {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::InvalidPropertyValue,
                                DiagnosticPhase::Build,
                                format!(
                                    "Space3D.view has no sub-field '{property}'; expected azimuth_deg, pitch_deg, or distance"
                                ),
                            )
                            .with_subject(assignment_subject)
                            .with_ast_span(span),
                        );
                        return None;
                    }
                    return Some((space_id, space_key, actor_type, format!("view.{property}")));
                }
                let suggestion =
                    best_path_suggestion(&assignment_target_key(target), self.world.tracks.keys());
                push_unknown_target_path_diagnostic(
                    diagnostics,
                    assignment_subject,
                    &assignment_target_key(target),
                    suggestion,
                    span,
                );
                return None;
            },
        };
        let Some(initial_id) = self.world.get_id(&target_key) else {
            tracing::warn!("assignment target '{target_key}' has no track; skipping");
            return None;
        };
        let (track_id, target_key, resolved_property) = if is_direct {
            self.resolve_direct_assignment_target(
                initial_id,
                target_key,
                span,
                assignment_subject,
                diagnostics,
            )?
        } else {
            self.resolve_public_prop_alias(
                initial_id,
                target_key,
                property,
                span,
                assignment_subject,
                diagnostics,
            )?
        };
        let actor_type = self.world.actor_type(track_id).to_string();
        let canonical =
            animatix_core::builtins::canonical_property_alias(&actor_type, &resolved_property)
                .to_string();
        if self.compiling_particle_clip && !crate::timeline::particles::local_property(&canonical) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "particle_animation can only write component-local appearance properties, found {assignment_subject}"
                    ),
                )
                .with_ast_span(span),
            );
            return None;
        }
        Some((track_id, target_key, actor_type, canonical))
    }

    pub(in crate::timeline) fn resolve_direct_assignment_target(
        &self,
        initial_id: EntityId,
        initial_key: String,
        span: Option<crate::ast::Span>,
        subject: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<(EntityId, String, String)> {
        if let Some(public_props) = self.world.public_props(initial_id)
            && let Some((next_id, next_prop)) = &public_props.default_prop
        {
            let next_label = self.world.label(*next_id)?.to_string();
            return self.resolve_public_prop_alias(
                *next_id,
                next_label,
                next_prop,
                span,
                subject,
                diagnostics,
            );
        }
        let actor_type = self.world.actor_type(initial_id);
        if let Some(value_prop) = animatix_core::builtins::value_prop_for_type(actor_type) {
            return Some((initial_id, initial_key, value_prop.to_string()));
        }
        let is_component = self.world.public_props(initial_id).is_some()
            || self.world.method_table_id(initial_id).is_some();
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidAssignmentTarget,
                DiagnosticPhase::Build,
                animatix_syntax::positional::direct_assign_unsupported_message(
                    subject,
                    is_component,
                ),
            )
            .with_subject(subject)
            .with_ast_span(span),
        );
        None
    }

    pub(in crate::timeline) fn resolve_public_prop_alias(
        &self,
        initial_id: EntityId,
        initial_key: String,
        initial_property: &str,
        span: Option<crate::ast::Span>,
        subject: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<(EntityId, String, String)> {
        let mut current_id = initial_id;
        let mut current_key = initial_key;
        let mut current_prop = initial_property.to_string();
        let mut visited: Vec<(EntityId, String)> = Vec::new();
        while let Some(public_props) = self.world.public_props(current_id)
            && let Some((next_id, next_prop)) = public_props.aliases.get(&current_prop)
        {
            if visited.iter().any(|(id, prop)| *id == current_id && prop == &current_prop) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidAssignmentTarget,
                        DiagnosticPhase::Build,
                        format!("Cyclic public property alias '{subject}'"),
                    )
                    .with_subject(subject)
                    .with_ast_span(span),
                );
                return None;
            }
            visited.push((current_id, current_prop));
            let next_label = self.world.label(*next_id)?;
            current_id = *next_id;
            current_key = next_label.to_string();
            current_prop = next_prop.clone();
        }
        Some((current_id, current_key, current_prop))
    }

    /// Resolve indexed source path segments to concrete actor labels. If the
    /// ActorRef already contains the preceding source path (for example the
    /// `row` prefix in `row.b[i]`), replace that consumed prefix instead of
    /// joining it twice. ActorRefs without that prefix remain children of the
    /// authored path, as in a flattened `row.b__i` hierarchy.
    pub(in crate::timeline) fn resolve_indexed_assignment_target(
        &self,
        target: &[TargetSegment],
        eval_env: &Environment,
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<TargetSegment> {
        let mut resolved = Vec::with_capacity(target.len());
        for segment in target {
            match segment {
                TargetSegment::Static(label) => {
                    resolved.push(TargetSegment::Static(label.clone()));
                },
                TargetSegment::Wildcard { base } | TargetSegment::Slice { base, .. } => {
                    // Broadcast targets are expanded into concrete element labels
                    // by `build::process::broadcast` before the assignment
                    // pipeline runs; keep the base label rather than dropping it.
                    resolved.push(TargetSegment::Static(base.clone()));
                },
                TargetSegment::Indexed { base, index } => {
                    let index = match evaluate_expr(index, eval_env) {
                        Ok(Value::Num(index))
                            if index.is_finite() && index >= 0.0 && index == index.floor() =>
                        {
                            index as usize
                        },
                        Ok(Value::Num(index)) => {
                            diagnostics.push(
                                Diagnostic::warning(
                                    DiagnosticCode::InvalidPropertyValue,
                                    DiagnosticPhase::Build,
                                    format!(
                                        "Assignment target index for '{}' must be a non-negative integer, got {}",
                                        base, index
                                    ),
                                )
                                .with_ast_span(span),
                            );
                            resolved.push(TargetSegment::Static(base.clone()));
                            continue;
                        },
                        _ => {
                            diagnostics.push(
                                Diagnostic::warning(
                                    DiagnosticCode::InvalidPropertyValue,
                                    DiagnosticPhase::Build,
                                    format!(
                                        "Failed to evaluate assignment target index for '{}' at build time",
                                        base
                                    ),
                                )
                                .with_ast_span(span),
                            );
                            resolved.push(TargetSegment::Static(base.clone()));
                            continue;
                        },
                    };
                    let indexed_actor = match eval_env.get_path(base) {
                        Some(Value::ActorRef(actor)) => Some(actor.indexed(index)),
                        Some(Value::List(items)) => items.get(index).and_then(|item| match item {
                            Value::ActorRef(actor) => Some(actor.clone()),
                            _ => None,
                        }),
                        _ => None,
                    };
                    if let Some(actor) = indexed_actor {
                        let authored_prefix = resolved
                            .iter()
                            .map(TargetSegment::label_str)
                            .collect::<Vec<_>>()
                            .join(".");
                        if !authored_prefix.is_empty()
                            && actor
                                .label()
                                .strip_prefix(&authored_prefix)
                                .is_some_and(|suffix| suffix.starts_with('.'))
                        {
                            resolved.clear();
                        }
                        resolved.extend(
                            actor
                                .label()
                                .split('.')
                                .map(|part| TargetSegment::Static(part.to_string())),
                        );
                    } else {
                        resolved.push(TargetSegment::Static(crate::ast::array_actor_label(
                            base, index,
                        )));
                    }
                },
            }
        }
        resolved
    }
}
