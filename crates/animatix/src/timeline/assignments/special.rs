use super::*;
use crate::ast::{Expr, Modifier};
use crate::timeline::Environment;

impl Timeline {
    /// Handle effect-stage and scene-level assignments; returns whether handled.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn assign_effect_or_scene(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        value: &Expr,
        eval_env: &Environment,
        t_start_ms: u64,
        t_end_ms: u64,
        duration_ms: f64,
        instant_delayed: bool,
        easing: Easing,
        diagnostics: &mut Vec<Diagnostic>,
        assignment_subject: &str,
    ) -> bool {
        // ── Effect stage parameter: `scope.stage.param = value` ──
        //
        // Effects are not actors, so the target resolves as `[scope, stage]`
        // rather than to a track. Handle it before the generic target walk.
        if target.len() == 1 {
            // Bare stage form (`pix.size = 16`): the stage label must be
            // unique across all `Filter` scopes; otherwise it is ambiguous
            // and reported instead of guessed.
            let stage_label = target[0].label_str();
            let mut owners: Vec<String> = self
                .world
                .tracks
                .iter()
                .filter(|(_, id)| self.world.caps(*id).is_effect_scope())
                .filter(|(_, id)| {
                    self.world.effects(*id).and_then(|chain| chain.stage(stage_label)).is_some()
                })
                .map(|(label, _)| label.clone())
                .collect();
            if owners.len() > 1 {
                owners.sort();
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidAssignmentTarget,
                        DiagnosticPhase::Build,
                        format!(
                            "Effect stage '{stage_label}' is declared in multiple Filter scopes ({}); qualify it as `scope.{stage_label}.<param>`",
                            owners.join(", ")
                        ),
                    )
                    .with_subject(assignment_subject),
                );
                return true;
            }
            if let Some(scope_label) = owners.pop() {
                let stage_kind = self
                    .world
                    .get_id(&scope_label)
                    .and_then(|id| self.world.effects(id))
                    .and_then(|chain| chain.stage(stage_label))
                    .map(|stage| stage.kind.clone());
                if let Some(kind) = stage_kind {
                    write_effect_stage_param(
                        self,
                        &scope_label,
                        stage_label,
                        kind,
                        property,
                        value,
                        eval_env,
                        t_start_ms,
                        t_end_ms,
                        duration_ms,
                        easing,
                        diagnostics,
                        assignment_subject,
                    );
                    return true;
                }
            }
        }
        if target.len() == 2 {
            let scope_label = target[0].label_str();
            let stage_label = target[1].label_str();
            let stage_kind = self
                .world
                .get_id(scope_label)
                .filter(|id| self.world.caps(*id).is_effect_scope())
                .and_then(|id| self.world.effects(id))
                .and_then(|chain| chain.stage(stage_label))
                .map(|stage| stage.kind.clone());
            if let Some(kind) = stage_kind {
                write_effect_stage_param(
                    self,
                    scope_label,
                    stage_label,
                    kind,
                    property,
                    value,
                    eval_env,
                    t_start_ms,
                    t_end_ms,
                    duration_ms,
                    easing,
                    diagnostics,
                    assignment_subject,
                );
                return true;
            }
        }

        // ── Scene-level property (background_color) ──
        if target.len() == 1 && target[0].label_str() == "scene" {
            if property == "background_color" {
                let Some(target_color) = parse_color_in_env_with_lookup_diagnostic(
                    "scene",
                    "background_color",
                    value,
                    eval_env,
                    diagnostics,
                    assignment_subject,
                ) else {
                    return true;
                };
                if duration_ms > 0.0 {
                    self.background_color.seed_keyframe(t_start_ms);
                } else if instant_delayed
                    && t_start_ms > 0
                    && !self.background_color.keyframes.contains_key(&(t_start_ms - 1))
                {
                    let prev_val = self.background_color.evaluate(t_start_ms - 1);
                    self.background_color.add_keyframe(t_start_ms - 1, prev_val, Easing::Linear);
                }
                self.background_color.add_keyframe(t_end_ms, target_color, easing);
            }
            return true;
        }
        false
    }

    fn assign_object_field(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        value: &Expr,
        eval_env: &Environment,
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        if target.len() == 1 {
            let var_name = target[0].label_str();
            // Check if this variable exists as a variable track holding an Object value
            if let Some(current) = self
                .variable_tracks
                .get(var_name)
                .and_then(|track| track.evaluate(time_ms as u64))
                && matches!(current, Value::Object(_, _))
            {
                // Evaluate the assignment value
                let eval_val = match evaluate_expr(value, eval_env) {
                    Ok(v) => v,
                    Err(e) => {
                        diagnostics.push(Diagnostic::error(
                            DiagnosticCode::InvalidAssignmentTarget,
                            DiagnosticPhase::Build,
                            format!(
                                "Failed to evaluate value for '{}.{}': {}",
                                var_name, property, e
                            ),
                        ));
                        return true;
                    },
                };
                // Update the Object's field (immutable update via with_field)
                let new_obj = current.with_field(property, eval_val);
                self.variable_tracks
                    .entry(var_name.to_string())
                    .or_default()
                    .keyframes
                    .insert(time_ms as u64, new_obj);
                return true;
            }
        }
        false
    }

    /// Handle variable-field and camera assignments; returns whether handled.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn assign_variable_or_camera(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        value: &Expr,
        modifiers: &[Modifier],
        eval_env: &Environment,
        time_ms: f64,
        t_start_ms: u64,
        t_end_ms: u64,
        easing: Easing,
        diagnostics: &mut Vec<Diagnostic>,
        assignment_subject: &str,
    ) -> bool {
        if self.assign_object_field(target, property, value, eval_env, time_ms, diagnostics) {
            return true;
        }

        // The scene camera is addressed by a reserved name, not by a track, so
        // it is matched before target resolution — there is no actor called
        // `camera` to look up. See `timeline::camera`.
        if target
            .first()
            .is_some_and(|segment| segment.label_str() == crate::timeline::camera::CAMERA_TARGET)
        {
            if !validate_direct_camera_target(target, assignment_subject, diagnostics) {
                return true;
            }
            if matches!(property, "follow" | "frame") {
                if let Err(diagnostic) = self.bind_camera_shot(
                    property, value, modifiers, eval_env, t_start_ms, t_end_ms, easing,
                ) {
                    diagnostics.push(*diagnostic);
                }
                return true;
            }
            if crate::timeline::camera::is_focus(property) {
                let target_label = match evaluate_expr_with_lookup_diagnostic(
                    value,
                    eval_env,
                    diagnostics,
                    assignment_subject,
                ) {
                    Some(Value::ActorRef(actor)) => Some(actor.label().to_owned()),
                    Some(Value::Str(s)) => Some(s),
                    _ => crate::timeline::lookup::parse_actor_ref_literal(value),
                };
                let Some(label) = target_label else {
                    diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::InvalidPropertyValue,
                            DiagnosticPhase::Build,
                            format!("`camera.{property}` expects an actor name, got {value:?}"),
                        )
                        .with_subject(assignment_subject),
                    );
                    return true;
                };

                let dimensions = self.canvas_dimensions();
                let padding =
                    match crate::timeline::camera::framing_padding(modifiers, eval_env, dimensions)
                    {
                        Ok(value) => value,
                        Err(message) => {
                            diagnostics.push(
                                Diagnostic::error(
                                    DiagnosticCode::InvalidPropertyValue,
                                    DiagnosticPhase::Build,
                                    message,
                                )
                                .with_subject(assignment_subject),
                            );
                            return true;
                        },
                    };
                let overrides = Default::default();
                let frame = Self::point_query_frame(t_start_ms, dimensions, &overrides);
                if let Some((id, bounds)) = self.world.get_id(&label).and_then(|id| {
                    self.actor_point_geometry(id, &frame, false).map(|(bounds, _)| (id, bounds))
                }) {
                    let weight = self.camera_weight(id);
                    if weight == 0.0 {
                        diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::InvalidAssignmentTarget,
                                DiagnosticPhase::Build,
                                format!(
                                    "Cannot frame '{label}': its root is fixed to the viewport"
                                ),
                            )
                            .with_subject(assignment_subject),
                        );
                        return true;
                    }
                    let (pan, target_zoom) =
                        self.camera.fit_bounds(bounds, dimensions, padding, t_end_ms, weight);

                    self.camera.assign(
                        "pan",
                        &Value::Vec2([pan.x, pan.y]),
                        t_start_ms,
                        t_end_ms,
                        easing,
                    );
                    self.camera.assign(
                        "zoom",
                        &Value::Num(target_zoom),
                        t_start_ms,
                        t_end_ms,
                        easing,
                    );
                    self.camera_used.set(true);
                } else {
                    diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::UnknownTargetPath,
                            DiagnosticPhase::Build,
                            format!("`camera.{property}`: target actor '{label}' not found"),
                        )
                        .with_subject(assignment_subject),
                    );
                }
                return true;
            }

            let Some(evaluated) = evaluate_expr_with_lookup_diagnostic(
                value,
                eval_env,
                diagnostics,
                assignment_subject,
            ) else {
                // The expression itself failed; that diagnostic is already filed.
                return true;
            };
            if !crate::timeline::camera::is_camera_property(property) {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "`camera` has no property '{property}'; it takes {}",
                            crate::timeline::camera::CAMERA_PROPERTIES
                        ),
                    )
                    .with_subject(assignment_subject),
                );
            } else if !self.camera.assign(property, &evaluated, t_start_ms, t_end_ms, easing) {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "`camera.{property}` expects {}, got {evaluated:?}",
                            if crate::timeline::camera::is_pan(property) {
                                "an (x, y) pan in pixels"
                            } else {
                                "a number"
                            }
                        ),
                    )
                    .with_subject(assignment_subject),
                );
            }
            return true;
        }

        false
    }
}

fn validate_direct_camera_target(
    target: &[TargetSegment],
    subject: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    if matches!(target, [TargetSegment::Static(_)]) {
        return true;
    }
    diagnostics.push(
        Diagnostic::warning(
            DiagnosticCode::UnknownTargetPath,
            DiagnosticPhase::Build,
            "`camera` has no child targets or indices; use a direct camera axis",
        )
        .with_subject(subject),
    );
    false
}
