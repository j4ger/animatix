//! Lower individual `PlanOp` operations, property writes, and built-in calls
//! into the host timeline.

use super::*;

impl Timeline {
    /// Lower operations while the placement's captures and methods are installed.
    pub(super) fn mount_plan_operations(
        &mut self,
        placement: PlanPlacement<'_>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<f64> {
        let PlanPlacement {
            plan,
            mount_id,
            qualified_labels,
            origin_ms,
            parent_label,
            inherited_rate,
            span,
        } = placement;
        let mut local_end = plan.extent().map(PlanDuration::milliseconds);
        for op in plan.ops() {
            if self.compiling_particle_clip
                && let Err(msg) = crate::timeline::particles::validate_op(op, self)
            {
                diagnostics.push(plan_timing_error(&msg, span));
                return None;
            }
            let end = match op {
                PlanOp::Builtin(call) => {
                    let remapped = remap_builtin_call(call, plan.id(), mount_id, qualified_labels);
                    if remapped.name == "persist"
                        && remapped.args.iter().any(|(_, value)| {
                            matches!(value, Value::ActorRef(actor)
                            if !actor.is_caller()
                                || self.world.get_id(actor.label()).is_some_and(|entity| {
                                    self.world.plan_ownership(entity).is_some()
                                }))
                        })
                    {
                        diagnostics.push(plan_timing_error(
                            "persist cannot target a plan-local actor owned by a reusable plan",
                            span,
                        ));
                        continue;
                    }
                    let mounted_ms = self.lower_builtin_call(
                        &remapped,
                        origin_ms,
                        inherited_rate,
                        span,
                        diagnostics,
                    );
                    let fallback_ms = builtin_extent_ms(call);
                    let local_ms = if inherited_rate > 0.0 {
                        (mounted_ms / inherited_rate).max(fallback_ms)
                    } else {
                        fallback_ms
                    };
                    Some(local_ms)
                },
                PlanOp::Property {
                    actor,
                    property,
                    value,
                    start,
                    duration,
                    easing,
                } => {
                    let actor = remap_value(
                        &Value::ActorRef(actor.clone()),
                        plan.id(),
                        mount_id,
                        qualified_labels,
                    );
                    let Value::ActorRef(actor) = actor else {
                        diagnostics.push(plan_timing_error(
                            "property plan lost its actor reference while mounting",
                            span,
                        ));
                        continue;
                    };
                    self.lower_property_op(
                        &actor,
                        property,
                        value,
                        *start,
                        *duration,
                        *easing,
                        origin_ms,
                        inherited_rate,
                        span,
                        diagnostics,
                    );
                    Some(start.milliseconds() + duration.milliseconds())
                },
                PlanOp::Statements(body) => {
                    let remapped = remap_statements(body, qualified_labels, qualified_labels);
                    self.merge_plan_references(&remapped);
                    baseline::anchor_external_property_writes(
                        self,
                        &remapped,
                        origin_ms,
                        qualified_labels,
                        span,
                        diagnostics,
                    );
                    self.mount_statements(
                        &remapped,
                        origin_ms,
                        inherited_rate,
                        local_end,
                        parent_label,
                        diagnostics,
                    )
                },
                PlanOp::Sequence(children) => {
                    let mut local_cursor = 0.0;
                    let mut complete = true;
                    for child in children.iter() {
                        let extent = child.extent().map(PlanDuration::milliseconds);
                        self.mount_plan(
                            child,
                            origin_ms + local_cursor * inherited_rate,
                            parent_label,
                            inherited_rate,
                            span,
                            diagnostics,
                        );
                        if let Some(extent) = extent {
                            local_cursor += extent;
                        } else {
                            complete = false;
                            diagnostics.push(plan_timing_error(
                                "sequence child has no finite build-time extent",
                                span,
                            ));
                        }
                    }
                    complete.then_some(local_cursor)
                },
                PlanOp::Stagger { interval, children } => {
                    let mut end = 0.0f64;
                    for (index, child) in children.iter().enumerate() {
                        let offset = interval.milliseconds() * index as f64;
                        self.mount_plan(
                            child,
                            origin_ms + offset * inherited_rate,
                            parent_label,
                            inherited_rate,
                            span,
                            diagnostics,
                        );
                        if let Some(extent) = child.extent() {
                            end = end.max(offset + extent.milliseconds());
                        }
                    }
                    Some(end)
                },
                PlanOp::Retimed {
                    plan: child,
                    factor,
                    fit_duration,
                } => {
                    let factor = if let Some(requested) = fit_duration {
                        match child.extent() {
                            Some(extent) if extent.seconds() > 0.0 => {
                                requested.seconds() / extent.seconds()
                            },
                            _ => {
                                diagnostics.push(plan_timing_error(
                                    "fit_duration needs a child plan with a positive finite extent",
                                    span,
                                ));
                                continue;
                            },
                        }
                    } else {
                        *factor
                    };
                    self.mount_plan(
                        child,
                        origin_ms,
                        parent_label,
                        inherited_rate * factor,
                        span,
                        diagnostics,
                    );
                    child.extent().map(|extent| extent.milliseconds() * factor)
                },
            };
            if let Some(end) = end {
                local_end = Some(local_end.unwrap_or(0.0).max(end));
            }
        }

        local_end
    }

    fn mount_statements(
        &mut self,
        body: &[Stmt],
        origin_ms: f64,
        rate: f64,
        local_extent_ms: Option<f64>,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<f64> {
        self.mount_statements_from(
            body,
            origin_ms,
            rate,
            local_extent_ms,
            parent_label,
            0.0,
            diagnostics,
        )
    }

    fn merge_plan_references(&mut self, body: &[Stmt]) {
        let scan = crate::timeline::build::referenced_roots::scan_references(body);
        self.merge_reference_scan(scan);
    }

    fn lower_property_op(
        &mut self,
        actor: &ActorRef,
        property: &str,
        value: &Value,
        start: PlanDuration,
        duration: PlanDuration,
        easing: Option<crate::easing::Easing>,
        origin_ms: f64,
        rate: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(value) = crate::timeline::value_parser::value_to_expr(value) else {
            diagnostics.push(plan_timing_error(
                &format!(
                    "property plan value for '{property}' cannot be lowered to the property backend"
                ),
                span,
            ));
            return;
        };
        let target = [TargetSegment::Static(actor.label().to_string())];
        self.process_assignment_statement(
            &target,
            property,
            crate::ast::AssignOp::Set,
            &value,
            &[
                Modifier {
                    name: Some("delay".into()),
                    value: Expr::Duration(start.seconds() * rate),
                },
                Modifier {
                    name: None,
                    value: Expr::Duration(duration.seconds() * rate),
                },
            ],
            easing,
            origin_ms,
            span,
            diagnostics,
        );
    }

    pub(super) fn lower_builtin_call(
        &mut self,
        call: &BoundBuiltinCall,
        time_ms: f64,
        rate: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> f64 {
        let Some(mut action) = builtin_invocation(call, rate, diagnostics, span) else {
            return 0.0;
        };
        if self.compiling_particle_clip
            && action.targets.iter().any(|target| self.world.get_id(target).is_none())
        {
            diagnostics.push(plan_timing_error(
                "particle_animation actions require component-local targets",
                span,
            ));
            return 0.0;
        }
        let targets_plan_owned = action.targets.iter().any(|label| {
            self.world
                .get_id(label)
                .is_some_and(|entity| self.world.plan_ownership(entity).is_some())
        });
        if action.verb == "persist"
            && (targets_plan_owned
                || call.args.iter().any(|(_, value)| contains_private_actor(value)))
        {
            diagnostics
                .push(plan_timing_error("plan-local actors cannot escape through `persist`", span));
            return 0.0;
        }
        let descriptor = animatix_core::builtins::callable::callable(&action.verb);
        if let Some(signature) = descriptor {
            crate::timeline::actions::apply_action_timing_defaults(self, &mut action, signature);
        }
        let timing = parse_timing_modifiers(
            &action.modifiers,
            ModifierHost::Action,
            Some(&action.verb),
            diagnostics,
        );
        let duration_ms = timing.duration_ms as u64;
        let category = match descriptor.map(|entry| entry.category.as_str()) {
            Some("Entrance") => ActionCategory::Entrance,
            Some("Exit") => ActionCategory::Exit,
            Some("Effects") => ActionCategory::Effect,
            Some("Reorder") => ActionCategory::Reorder,
            Some("Reveal") => ActionCategory::Reveal,
            _ => ActionCategory::Motion,
        };
        for target in &action.targets {
            self.action_events.push(ActionEvent {
                verb: action.verb.clone(),
                targets: vec![target.clone()],
                start_time_ms: time_ms.max(0.0) as u64,
                duration_ms,
                easing: timing.easing,
                category,
            });
        }
        crate::timeline::actions::process_action(&action, time_ms, self, diagnostics, span);
        timing.delay_ms + timing.duration_ms
    }
}
