//! Assignment statement execution: the per-property dispatch that turns a
//! resolved [`AssignmentPlan`] into component writes.

use super::*;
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

    pub(in crate::timeline) fn process_assignment_statement(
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
    ) {
        if target.iter().any(TargetSegment::is_broadcast) {
            return self.process_broadcast_assignment(
                target,
                property,
                op,
                value,
                modifiers,
                explicit_easing,
                time_ms,
                span,
                diagnostics,
            );
        }
        if self.reject_unassignable_target(target, property, span, diagnostics) {
            return;
        }
        // Resolve the target, timing and the special-case dispatch
        // (effect/scene, variable/camera) that must precede track resolution.
        let Some(plan) = self.prepare_assignment(
            target,
            property,
            op,
            value,
            modifiers,
            explicit_easing,
            time_ms,
            span,
            diagnostics,
        ) else {
            return;
        };
        let property = plan.property.as_str();

        // A `yoyo` written on a discrete property cannot show a round trip.
        // Reject an explicit request; an inherited block-header `yoyo` is
        // dropped silently by the write paths so the assignment still runs.
        if plan.yoyo
            && plan.yoyo_authored
            && lookup_property(property)
                .is_some_and(|schema| !schema.value_type.is_interpolatable())
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidModifierValue,
                    DiagnosticPhase::Build,
                    format!(
                        "`yoyo` is only supported on continuously interpolatable property assignments and variable tracks; '{}' is not interpolatable.",
                        plan.subject
                    ),
                )
                .with_subject(&plan.subject)
                .with_ast_span(span),
            );
            return;
        }

        let plan_caps = self.world.caps(plan.track_id);
        if plan_caps.spatial == animatix_core::spatial::SpatialRole::Space
            && matches!(property, "source" | "hide")
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Space3D {property} is fixed at declaration"),
                )
                .with_subject(&plan.subject)
                .with_ast_span(span),
            );
            return;
        }
        if plan_caps.snapshot_host && matches!(property, "source" | "relative_to") {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Snapshot {property} is fixed at declaration"),
                )
                .with_subject(&plan.subject)
                .with_ast_span(span),
            );
            return;
        }
        if self.write_spatial_assignment(
            plan.track_id,
            property,
            plan.op,
            value,
            &plan.eval_env,
            plan.t_start_ms,
            plan.t_end_ms,
            plan.easing,
            plan.yoyo,
            plan.hold_ms,
            plan.func_blend_mode,
            &plan.subject,
            span,
            diagnostics,
        ) {
            return;
        }
        if plan_caps.is_particle_emitter()
            && crate::timeline::particles::set_rate(
                self,
                plan.track_id,
                property,
                value,
                &plan.eval_env,
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
                diagnostics,
            )
        {
            return;
        }

        if plan_caps.is_video() && crate::timeline::video::is_clip_property(property) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::VideoClipFailure,
                    DiagnosticPhase::Build,
                    format!("Video.{property} is set at declaration time"),
                )
                .with_subject(&plan.subject)
                .with_ast_span(span),
            );
            return;
        }

        // Position/offset/relative-layout need compound-binding handling, then
        // the actor's primitive gets first refusal on the property, and the
        // registry engine handles everything else.
        if matches!(property, "position" | "at") {
            self.assign_position(&plan, value, diagnostics);
            return;
        }
        if let Some(edge) = crate::timeline::RelativeEdge::from_prop_name(property) {
            self.assign_relative_position(&plan, edge, value, span, diagnostics);
            return;
        }
        if property == "offset" {
            self.assign_offset(&plan, value, diagnostics);
            return;
        }
        if property == "gap" && self.assign_relative_gap(&plan, value, diagnostics) {
            return;
        }
        if matches!(
            plan.caps.shape,
            Some(crate::timeline::ShapeKind::Line | crate::timeline::ShapeKind::Arrow)
        ) && let Some(id) = self.world.get_id(&plan.target_key)
            && self.write_line_endpoint(
                id,
                property,
                value,
                &plan.eval_env,
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
                diagnostics,
                &plan.subject,
            )
        {
            return;
        }
        if self.assign_primitive(&plan, property, value, diagnostics) {
            return;
        }
        self.assign_generic(&plan, property, value, diagnostics);
    }

    /// Reject an assignment target that can never be written: an empty path or
    /// a read-only `FluentResources` bundle. `true` when the statement is
    /// already resolved (rejected) and the caller must return.
    fn reject_unassignable_target(
        &self,
        target: &[TargetSegment],
        property: &str,
        span: Option<crate::ast::Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        if target.is_empty() {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidAssignmentTarget,
                DiagnosticPhase::Build,
                format!("Assignment '{property} = ...' must include an actor label.",),
            ));
            return true;
        }
        if let Some(label) = target[0].as_static_str()
            && matches!(self.env.get(label), Some(Value::FluentResources(_)))
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!("FluentResources '{label}' is read-only"),
                )
                .with_ast_span(span)
                .with_subject(label),
            );
            return true;
        }
        false
    }

    /// Resolve everything the per-property steps need before a mutable track
    /// borrow: normalized target segments, timing, the special-case dispatch,
    /// the hierarchy-resolved track key, and the actor context (caps, type,
    /// child labels, coordinate frame).
    ///
    /// `None` means the statement was consumed by a special case or rejected
    /// with a diagnostic.
    fn prepare_assignment(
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
            && ((!is_direct && !super::super::particles::local_property(property))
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
        let (track_id, target_key, actor_type, mut resolved_property) = self
            .resolve_assignment_entity_and_property(
                &target,
                property,
                is_direct,
                span,
                &assignment_subject,
                diagnostics,
            )?;
        let caps = self.world.caps(track_id);
        if resolved_property == "width" && caps.stroke_primary {
            resolved_property = "stroke_width".to_string();
        }
        let property = resolved_property.as_str();

        // The target was resolved above, so its track must exist; never create
        // one with no primitive identity. Child labels are collected before the
        // mutable borrow because the Graph size path rewrites child tracks.
        let is_size_property = matches!(property, "size" | "radius_x" | "radius_y")
            || (!caps.stroke_primary
                && matches!(property, "width" | "height")
                && caps.spatial != animatix_core::spatial::SpatialRole::Cylinder)
            || (property == "radius"
                && caps.shape == Some(animatix_core::caps::ShapeKind::Ellipse));
        let child_labels: Vec<String> = if is_size_property {
            self.child_labels(&target_key).map(str::to_string).collect()
        } else {
            Vec::new()
        };
        // Resolve coordinate frame and capabilities before mutable track borrows.
        let coordinate_frame = (is_size_property || affects_shape_geometry(property))
            .then(|| self.coordinate_frame_for(&target_key).cloned())
            .flatten();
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
                    if self.world.spatial_role(space_id)
                        != animatix_core::spatial::SpatialRole::Space
                    {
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
        if self.compiling_particle_clip && !super::super::particles::local_property(&canonical) {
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

    /// Let the actor's primitive handle its own special cases. `true` when the
    /// primitive recognized and consumed the property.
    fn assign_primitive(
        &mut self,
        plan: &AssignmentPlan,
        property: &str,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let primitive = self.primitive_registry.find(&plan.actor_type);
        let Some(primitive) = primitive else {
            return false;
        };
        let mut payload = self
            .world
            .payload(plan.track_id)
            .unwrap_or(crate::primitives::PrimitivePayload::None);
        let world = std::sync::Arc::make_mut(&mut self.world);
        let mut ctx =
            AssignmentCtx {
                t_start_ms: plan.t_start_ms,
                time_ms: plan.time_ms,
                func_blend_mode: Some(plan.func_blend_mode),
                label: &plan.target_key,
                t_end_ms: plan.t_end_ms,
                easing: plan.easing,
                instant_delayed: plan.instant_delayed,
                duration_ms: plan.duration_ms,
                font_context: self.font_context.as_ref(),
                text_compiler: &mut self.text_compiler.borrow_mut(),
                asset_cache: std::sync::Arc::make_mut(&mut self.asset_cache),
                highlight: world.highlight.get_mut(plan.track_id),
                style: world.style.try_get_mut(plan.track_id),
                caps: plan.caps,
                geometry: world.geometry.try_get_mut(plan.track_id),
                shape: world.shape.get_mut(plan.track_id),
                text: world.text.get_mut(plan.track_id),
                property_plan: Some(world.property_plan.get_or_insert_with(
                    plan.track_id,
                    crate::timeline::plan::PropertyPlan::default,
                )),
                payload: Some(&mut payload),
            };
        if primitive.handle_assignment(
            property,
            value,
            &mut ctx,
            &plan.eval_env,
            diagnostics,
            &plan.subject,
        ) {
            if !matches!(payload, crate::primitives::PrimitivePayload::None) {
                std::sync::Arc::make_mut(&mut self.world).set_payload(plan.track_id, payload);
            }
            return true;
        }
        false
    }

    /// Schema-registry dispatch: size/geometry special cases, the standard
    /// property-field write, then extension properties and the unknown-property
    /// diagnostic.
    fn assign_generic(
        &mut self,
        plan: &AssignmentPlan,
        property: &str,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if self
            .extensions
            .as_ref()
            .is_some_and(|ctx| ctx.property_spec(&plan.actor_type, property).is_some())
        {
            self.assign_extension_property(plan, property, value, diagnostics);
            return;
        }
        let schema = lookup_property(property);
        if let Some(schema) = schema {
            // Check if the property is assignable
            if !schema.flags.contains(PropertyFlags::ASSIGNABLE) {
                push_unsupported_assignment_property_diagnostic(
                    diagnostics,
                    &plan.subject,
                    &plan.target_key,
                    property,
                );
                return;
            }
            // Special handling for properties that write to size + layout_size together
            if plan.is_size_property {
                self.assign_size_property(plan, property, value, diagnostics);
                return;
            }
            self.assign_standard_property(plan, property, value, schema, diagnostics);
        } else {
            self.assign_extension_property(plan, property, value, diagnostics);
        }
    }

    /// `size` / `radius_x` / `radius_y`: write both the geometry and shape
    /// halves, then rescale a `Graph`'s plot-curve and tick-label children.
    fn assign_size_property(
        &mut self,
        plan: &AssignmentPlan,
        property: &str,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        // Save parent's old size before assignment (for scaling children)
        let old_half_size =
            self.world.geometry.get(plan.track_id).size.last(DEFAULT_LAYOUT_HALF_SIZE);

        let world = std::sync::Arc::make_mut(&mut self.world);
        world.local_bounds.reset_at(plan.track_id);
        world.ensure_shape(plan.track_id);
        let new_half_size = handle_size_assignment(
            &plan.actor_type,
            world.style.get(plan.track_id),
            world.geometry.get_mut(plan.track_id),
            world.shape.get_mut(plan.track_id).expect("shape component"),
            property,
            plan.op,
            value,
            &plan.eval_env,
            &plan.subject,
            plan.t_start_ms,
            plan.t_end_ms,
            plan.easing,
            plan.instant_delayed,
            plan.yoyo,
            plan.hold_ms,
            diagnostics,
            plan.coordinate_frame.as_ref(),
        );

        // For Graph actors, also rebuild PlotCurve children whose paths
        // depend on the parent's size (p_size), and scale tick label positions
        // to match the new axis positions.
        let shape_type =
            self.world.shape_or_default(plan.track_id).shape_type.last(ShapeType::Rect);
        if shape_type != ShapeType::Graph || old_half_size == new_half_size {
            return;
        }
        let scale_x = new_half_size[0] / old_half_size[0];
        let scale_y = new_half_size[1] / old_half_size[1];
        for child_label in &plan.child_labels {
            // Capabilities are a `World` projection, not a track field.
            let Some(child_id) = self.world.get_id(child_label) else {
                continue;
            };
            let child_caps = self.world.caps(child_id);
            // Scale PlotCurve paths
            if child_caps.plot_geometry {
                let world = std::sync::Arc::make_mut(&mut self.world);
                world.ensure_shape(child_id);
                scale_plot_curve_paths(
                    world.style.get(child_id),
                    world.shape.get_mut(child_id).expect("shape component"),
                    scale_x,
                    scale_y,
                    plan.t_start_ms,
                    plan.t_end_ms,
                    plan.easing,
                );
            }
            // Scale tick label positions (Text children named {label}_tick_x_N /
            // _tick_y_N)
            if child_caps.text.is_some()
                && (child_label.contains("_tick_x_") || child_label.contains("_tick_y_"))
            {
                let child_geometry =
                    std::sync::Arc::make_mut(&mut self.world).geometry.get_mut(child_id);
                let old_pos = child_geometry.position.last([0.0, 0.0]);
                let new_pos = [old_pos[0] * scale_x, old_pos[1] * scale_y];
                let child_has_duration = plan.t_end_ms > plan.t_start_ms;
                if child_has_duration {
                    let start_pos = child_geometry.position.get(plan.t_start_ms, [0.0, 0.0]);
                    child_geometry.position.ensure([0.0, 0.0]).add_keyframe(
                        plan.t_start_ms,
                        start_pos,
                        Easing::Linear,
                    );
                } else if plan.instant_delayed {
                    preserve_instant_delayed_value(&mut child_geometry.position, plan.t_start_ms);
                }
                child_geometry.position.ensure([0.0, 0.0]).add_keyframe(
                    plan.t_end_ms,
                    new_pos,
                    plan.easing,
                );
            }
        }
    }

    /// Extension properties registered on this actor type, or the unknown
    /// property diagnostic when neither the registry nor an extension owns it.
    fn assign_extension_property(
        &mut self,
        plan: &AssignmentPlan,
        property: &str,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Some(ctx) = self.extensions.clone() {
            let spec = ctx.property_spec(&plan.actor_type, property).cloned();
            if let Some(spec) = spec {
                if let Some(pv) = crate::timeline::property_engine::parse_extension_property_value(
                    spec.kind,
                    spec.ty.as_ref(),
                    value,
                    &plan.eval_env,
                    diagnostics,
                    &plan.subject,
                ) {
                    crate::timeline::property_engine::write_extension_property_slot(
                        std::sync::Arc::make_mut(&mut self.world).property_plan_mut(plan.track_id),
                        &ctx,
                        &spec.actor_type,
                        property,
                        pv,
                        plan.t_start_ms,
                        plan.t_end_ms,
                        plan.easing,
                    );
                }
                return;
            }
        }

        // Unknown property — report diagnostic
        push_unsupported_assignment_property_diagnostic(
            diagnostics,
            &plan.subject,
            &plan.target_key,
            property,
        );
    }
}
