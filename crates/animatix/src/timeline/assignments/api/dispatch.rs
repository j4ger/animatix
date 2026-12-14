use super::super::*;
use crate::ast::Expr;

impl Timeline {
    /// Let the actor's primitive handle its own special cases. `true` when the
    /// primitive recognized and consumed the property.
    pub(super) fn assign_primitive(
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
                highlight: self.world.highlight.get_mut(plan.track_id),
                style: self.world.style.try_get_mut(plan.track_id),
                caps: plan.caps,
                geometry: self.world.geometry.try_get_mut(plan.track_id),
                shape: self.world.shape.get_mut(plan.track_id),
                text: self.world.text.get_mut(plan.track_id),
                property_plan: Some(self.world.property_plan.get_or_insert_with(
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
                self.world.set_payload(plan.track_id, payload);
            }
            return true;
        }
        false
    }

    /// Schema-registry dispatch: size/geometry special cases, the standard
    /// property-field write, then extension properties and the unknown-property
    /// diagnostic.
    pub(super) fn assign_generic(
        &mut self,
        plan: &AssignmentPlan,
        property: &str,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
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

        self.world.local_bounds.reset_at(plan.track_id);
        self.world.ensure_shape(plan.track_id);
        let new_half_size = handle_size_assignment(
            &plan.actor_type,
            self.world.style.get(plan.track_id),
            self.world.geometry.get_mut(plan.track_id),
            self.world.shape.get_mut(plan.track_id).expect("shape component"),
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
                self.world.ensure_shape(child_id);
                scale_plot_curve_paths(
                    self.world.style.get(child_id),
                    self.world.shape.get_mut(child_id).expect("shape component"),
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
                let child_geometry = self.world.geometry.get_mut(child_id);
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
                        self.world.property_plan_mut(plan.track_id),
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
