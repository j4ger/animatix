//! Standard property writes and their yoyo scheduling.

use super::*;
use crate::ast::Expr;
use crate::timeline::EntityId;

impl Timeline {
    /// Write one property field, routing through the yoyo schedule when the
    /// assignment is a round trip.
    fn write_property_field_scheduled(
        &mut self,
        track_id: EntityId,
        field: crate::timeline::ActorField,
        base: crate::timeline::PropertyValue,
        target: crate::timeline::PropertyValue,
        plan: &AssignmentPlan,
        yoyo: bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if yoyo {
            let duration_ms = plan.t_end_ms.saturating_sub(plan.t_start_ms);
            let (peak_start, peak_end, end) =
                crate::timeline::utils::yoyo_schedule(plan.t_start_ms, duration_ms, plan.hold_ms);
            std::sync::Arc::make_mut(&mut self.world).write_property_field(
                track_id,
                field,
                target.clone(),
                plan.t_start_ms,
                peak_start,
                plan.easing,
                diagnostics,
            );
            if peak_end > peak_start {
                std::sync::Arc::make_mut(&mut self.world).write_property_field(
                    track_id,
                    field,
                    target,
                    peak_start,
                    peak_end,
                    Easing::Linear,
                    diagnostics,
                );
            }
            std::sync::Arc::make_mut(&mut self.world).write_property_field(
                track_id,
                field,
                base,
                peak_end,
                end,
                plan.easing.mirror(),
                diagnostics,
            );
        } else {
            std::sync::Arc::make_mut(&mut self.world).write_property_field(
                track_id,
                field,
                target,
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
                diagnostics,
            );
        }
    }

    /// Standard property write through the registry field table, including the
    /// stroke-only `color` mirror and the shape-geometry rebuild.
    pub(super) fn assign_standard_property(
        &mut self,
        plan: &AssignmentPlan,
        property: &str,
        value: &Expr,
        schema: &crate::timeline::property_registry::PropertySchema,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let stroke_only =
            plan.caps.is_plot_curve() || plan.caps.shape.is_some_and(|s| s.is_stroke_only());
        let field = schema.field_for_actor(&plan.caps);
        if matches!(
            field,
            crate::timeline::ActorField::Scale | crate::timeline::ActorField::Rotation
        ) && let Ok(val) = crate::timeline::evaluate_expr(value, &plan.eval_env)
        {
            let ids = crate::timeline::world::plan_3d_ids();
            match (field, val) {
                (crate::timeline::ActorField::Scale, Value::Vec2(v)) => {
                    let world = std::sync::Arc::make_mut(&mut self.world);
                    world.write_property_field(
                        plan.track_id,
                        field,
                        crate::timeline::property_engine::PropertyValue::F32(1.0),
                        plan.t_start_ms,
                        plan.t_end_ms,
                        plan.easing,
                        diagnostics,
                    );
                    if let Some(scale_id) = ids.scale {
                        let prop_plan = world.property_plan_mut(plan.track_id);
                        crate::timeline::property_engine::write_property_plan_slot(
                            prop_plan,
                            scale_id,
                            crate::timeline::PropertyKind::Vec2,
                            crate::timeline::property_engine::PropertyValue::Vec2([
                                v[0] as f32,
                                v[1] as f32,
                            ]),
                            plan.t_start_ms,
                            plan.t_end_ms,
                            plan.easing,
                        );
                    }
                    return;
                },
                (crate::timeline::ActorField::Scale, Value::Vec3(v)) => {
                    let world = std::sync::Arc::make_mut(&mut self.world);
                    world.write_property_field(
                        plan.track_id,
                        field,
                        crate::timeline::property_engine::PropertyValue::F32(1.0),
                        plan.t_start_ms,
                        plan.t_end_ms,
                        plan.easing,
                        diagnostics,
                    );
                    if let Some(scale_id) = ids.scale {
                        let prop_plan = world.property_plan_mut(plan.track_id);
                        crate::timeline::property_engine::write_property_plan_slot(
                            prop_plan,
                            scale_id,
                            crate::timeline::PropertyKind::Generic,
                            crate::timeline::property_engine::PropertyValue::Vec3([
                                v[0] as f32,
                                v[1] as f32,
                                v[2] as f32,
                            ]),
                            plan.t_start_ms,
                            plan.t_end_ms,
                            plan.easing,
                        );
                    }
                    return;
                },
                (crate::timeline::ActorField::Rotation, Value::Vec3(v)) => {
                    let world = std::sync::Arc::make_mut(&mut self.world);
                    world.write_property_field(
                        plan.track_id,
                        field,
                        crate::timeline::property_engine::PropertyValue::F32(v[2] as f32),
                        plan.t_start_ms,
                        plan.t_end_ms,
                        plan.easing,
                        diagnostics,
                    );
                    if let Some(rotate_id) = ids.rotate {
                        let prop_plan = world.property_plan_mut(plan.track_id);
                        crate::timeline::property_engine::write_property_plan_slot(
                            prop_plan,
                            rotate_id,
                            crate::timeline::PropertyKind::Generic,
                            crate::timeline::property_engine::PropertyValue::Vec3([
                                v[0] as f32,
                                v[1] as f32,
                                v[2] as f32,
                            ]),
                            plan.t_start_ms,
                            plan.t_end_ms,
                            plan.easing,
                        );
                    }
                    return;
                },
                (crate::timeline::ActorField::Scale, Value::Num(_)) => {
                    if let Some(scale_id) = ids.scale {
                        let has_slot =
                            self.world.property_plan(plan.track_id).get(scale_id).is_some();
                        if has_slot {
                            let world = std::sync::Arc::make_mut(&mut self.world);
                            let prop_plan = world.property_plan_mut(plan.track_id);
                            crate::timeline::property_engine::write_property_plan_slot(
                                prop_plan,
                                scale_id,
                                crate::timeline::PropertyKind::Vec2,
                                crate::timeline::property_engine::PropertyValue::Vec2([1.0, 1.0]),
                                plan.t_start_ms,
                                plan.t_end_ms,
                                plan.easing,
                            );
                        }
                    }
                },
                (crate::timeline::ActorField::Rotation, Value::Num(z)) => {
                    if let Some(rotate_id) = ids.rotate {
                        let has_slot =
                            self.world.property_plan(plan.track_id).get(rotate_id).is_some();
                        if has_slot {
                            let world = std::sync::Arc::make_mut(&mut self.world);
                            let prop_plan = world.property_plan_mut(plan.track_id);
                            crate::timeline::property_engine::write_property_plan_slot(
                                prop_plan,
                                rotate_id,
                                crate::timeline::PropertyKind::Generic,
                                crate::timeline::property_engine::PropertyValue::Vec3([
                                    0.0, 0.0, z as f32,
                                ]),
                                plan.t_start_ms,
                                plan.t_end_ms,
                                plan.easing,
                            );
                        }
                    }
                },
                _ => {},
            }
        }
        let rhs_pv = if property == "text_path" {
            let target_str =
                crate::timeline::lookup::parse_actor_ref_literal(value).or_else(|| {
                    match crate::timeline::evaluate_expr(value, &plan.eval_env) {
                        Ok(Value::ActorRef(actor)) => Some(actor.label().to_owned()),
                        Ok(Value::Str(s)) => Some(s),
                        _ => None,
                    }
                });
            let Some(target) = target_str else {
                return;
            };
            crate::timeline::property_engine::PropertyValue::String(target)
        } else {
            let Some(pv) = parse_property_value(
                schema.value_type,
                value,
                &plan.eval_env,
                diagnostics,
                &plan.subject,
            ) else {
                return;
            };
            pv
        };
        // An inherited `yoyo` is dropped for a discrete property; the explicit
        // case was already rejected before dispatch.
        let yoyo = plan.yoyo && schema.value_type.is_interpolatable();
        let base_pv =
            super::property_value_at_or_before(&self.world, plan.track_id, schema, plan.t_start_ms);
        let pv = if plan.op.is_compound() {
            let base = crate::timeline::compound_assign::property_value_to_value(&base_pv);
            let rhs = crate::timeline::compound_assign::property_value_to_value(&rhs_pv);
            let result =
                match crate::timeline::compound_assign::apply_compound_assign(plan.op, &base, &rhs)
                {
                    Ok(value) => value,
                    Err(message) => {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::InvalidCompoundAssignment,
                                DiagnosticPhase::Build,
                                message,
                            )
                            .with_subject(&plan.subject),
                        );
                        return;
                    },
                };
            let Some(value) = crate::timeline::compound_assign::value_to_property_value(
                schema.value_type,
                &result,
            ) else {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidCompoundAssignment,
                        DiagnosticPhase::Build,
                        format!(
                            "`{} {op}` produced {result:?}, which is not a {:?} value",
                            plan.property,
                            schema.value_type,
                            op = plan.op
                        ),
                    )
                    .with_subject(&plan.subject),
                );
                return;
            };
            value
        } else {
            rhs_pv
        };
        let field = schema.field_for_actor(&plan.caps);
        self.write_property_field_scheduled(
            plan.track_id,
            field,
            base_pv.clone(),
            pv.clone(),
            plan,
            yoyo,
            diagnostics,
        );
        // For stroke-only shapes, a `color` assignment also sets
        // `stroke_color` — they paint from it and nothing else.
        if property == "color" && stroke_only {
            let stroke_schema = lookup_property("stroke_color");
            let stroke_base = stroke_schema.map_or_else(
                || base_pv.clone(),
                |stroke_schema| {
                    super::property_value_at_or_before(
                        &self.world,
                        plan.track_id,
                        stroke_schema,
                        plan.t_start_ms,
                    )
                },
            );
            self.write_property_field_scheduled(
                plan.track_id,
                crate::timeline::ActorField::StrokeColor,
                stroke_base,
                pv,
                plan,
                yoyo,
                diagnostics,
            );
        }

        // If this property affects shape geometry, rebuild vector paths
        if affects_shape_geometry(property) {
            let world = std::sync::Arc::make_mut(&mut self.world);
            world.local_bounds.reset_at(plan.track_id);
            world.ensure_shape(plan.track_id);
            rebuild_vector_paths(
                plan.actor_type.as_str(),
                world.style.get(plan.track_id),
                world.geometry.get(plan.track_id),
                world.shape.get_mut(plan.track_id).expect("shape component"),
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
                diagnostics,
                plan.coordinate_frame.as_ref(),
            );
        }
    }
}
