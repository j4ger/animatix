//! Vector-path sampling for cached shapes, animated bars, and procedural plots.

use super::*;

impl Timeline {
    /// Borrow static paths via `Arc`; animated bar data and procedural plots
    /// can replace them with freshly sampled paths.
    pub(super) fn evaluate_node_vector_paths(
        &self,
        node_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifier_runtime::ir::FrameOverridesRef<'_>,
        frame_env: Option<&crate::timeline::env::Environment>,
    ) -> std::sync::Arc<Vec<VelloPath>> {
        let mut vector_paths = self.world.shape_or_default(node_id).evaluate_vector_paths(
            self.world.style(node_id),
            time_ms,
            self.world.shape_epoch(),
        );
        // Rebuild bars only after a data assignment supersedes their declaration.
        if self
            .world
            .bar_data_transitions(node_id)
            .first()
            .is_some_and(|transition| transition.start_ms <= time_ms)
            && let Some(layout) = self.world.bar_layout(node_id)
        {
            let data = crate::timeline::plot::bar_data_at(
                self.world.bar_data(node_id),
                self.world.bar_data_transitions(node_id),
                time_ms,
            );
            vector_paths = std::sync::Arc::new(layout.vector_paths(&data));
        }
        // Time-dependent plots use the shared frame environment, with an on-demand fallback.
        if let Some(procedural_plot) = self.world.procedural_plot(node_id) {
            let node_overrides = overrides.get_by_id(&self.world, node_id);
            let stroke = if self.world.caps(node_id).is_plot_curve() {
                self.frame_curve_stroke(node_id, procedural_plot, time_ms, node_overrides)
            } else {
                None
            };
            let frame_domain = node_overrides
                .and_then(|values| values.get("domain").or_else(|| values.get("t_domain")))
                .and_then(|value| match value {
                    Value::Vec2(domain) if domain[0].is_finite() && domain[1].is_finite() => {
                        Some(*domain)
                    },
                    _ => None,
                });
            let transitions = self.world.func_transitions(node_id);
            let transitioning =
                transitions.iter().any(|t| time_ms >= t.start_ms && time_ms <= t.end_ms);
            // After a function transition, keep sampling its final target.
            let has_completed_transitions =
                transitions.iter().any(|t| t.is_complete_at(time_ms));
            let baked_parametric = self.env.has_baked_signals()
                && procedural_plot.plot_type
                    == crate::timeline::plot::ProceduralPlotKind::Curve(
                        crate::timeline::plot::PlotCurveKind::Parametric,
                    );

            let color_scale_dynamic = self.plot_needs_color_scale_resample(node_id, time_ms);
            if procedural_plot.is_dynamic(&self.frame_written_vars)
                || transitioning
                || has_completed_transitions
                || color_scale_dynamic
                || frame_domain.is_some()
                || baked_parametric
            {
                let fallback_env;
                let env = if let Some(env) = frame_env {
                    env
                } else {
                    fallback_env = self.build_frame_env_with_overrides_ref(
                        time_ms,
                        scene_dimensions,
                        overrides,
                        None,
                    );
                    &fallback_env
                };

                let use_presampled = transitions.is_empty()
                    && (frame_domain.is_some() || baked_parametric)
                    && procedural_plot.is_frame_invariant_parametric(
                        &self.frame_written_vars,
                        env.baked_signals.as_deref(),
                    );

                if use_presampled {
                    let [d_start, d_end] = frame_domain.unwrap_or(procedural_plot.t_domain);
                    let mut paths = if d_end <= d_start {
                        Vec::new()
                    } else {
                        let scene_duration_s = self.duration_seconds();
                        let (pre_start, pre_end) = if procedural_plot.has_authored_t_domain {
                            (
                                procedural_plot.t_domain[0].min(d_start),
                                procedural_plot.t_domain[1].max(d_end),
                            )
                        } else {
                            (0.0_f64.min(d_start), scene_duration_s.max(d_end))
                        };
                        let presampled = self.eval_caches.get_or_build_presampled_parametric(
                            node_id,
                            d_start,
                            d_end,
                            || {
                                crate::timeline::plot::build_presampled_parametric_curve(
                                    procedural_plot,
                                    env,
                                    pre_start,
                                    pre_end,
                                )
                            },
                        );
                        presampled.slice_to_paths(
                            d_start,
                            d_end,
                            procedural_plot.stroke_width,
                            procedural_plot.stroke_color,
                        )
                    };
                    if let Some(stroke) = stroke {
                        stroke.apply(&mut paths);
                    }
                    return std::sync::Arc::new(paths);
                }

                // Overlay animated parameter values without cloning the frame environment.
                let mut param_bindings = Vec::new();
                for name in &procedural_plot.param_names {
                    if let Some(param_track) = self.world.plot_param_track(node_id, name) {
                        let val = param_track.evaluate(time_ms);
                        let num_val = crate::timeline::Value::Num(val);
                        let mut key = String::new();
                        crate::timeline::env_keys::property_into(
                            &procedural_plot.actor_label,
                            name,
                            &mut key,
                        );
                        param_bindings.push((key, num_val.clone()));
                        // Expose captured names without shadowing sample arguments.
                        if !procedural_plot.func_args.contains(name) {
                            param_bindings.push((name.clone(), num_val));
                        }
                    }
                }
                let has_params = !param_bindings.is_empty();
                if has_params {
                    env.push_let_scope(param_bindings);
                }

                let color_scale = self.resolve_color_scale_for(node_id, time_ms, Some(env));
                vector_paths = std::sync::Arc::new(
                    crate::timeline::plot::sample_frame_plot_with_scale_and_domain(
                        procedural_plot,
                        env,
                        time_ms,
                        transitions,
                        Some(&self.eval_caches),
                        stroke,
                        color_scale.as_ref(),
                        frame_domain,
                    ),
                );

                if has_params {
                    env.pop_let_scope();
                }
                // Sampling errors otherwise silently leave NaN gaps, so warn once per
                // actor/frame. Failed samples are dropped before assembly; inspect the
                // empty Bézier path, not individual NaNs.
                let has_nan_gap = vector_paths
                    .iter()
                    .any(|vp| vp.path.elements().is_empty() && vp.stroke.is_some());
                if has_nan_gap {
                    self.eval_caches.runtime_diagnostics.borrow_mut().push(
                        crate::diagnostics::Diagnostic::warning(
                            crate::diagnostics::DiagnosticCode::RenderFailure,
                            crate::diagnostics::DiagnosticPhase::Render,
                            format!(
                                "plot '{}' produced non-finite samples at t={time_ms}ms; \
                                 the func closure likely failed — rendering gaps",
                                procedural_plot.actor_label
                            ),
                        ),
                    );
                }
            } else if let Some(stroke) = stroke {
                stroke.apply(std::sync::Arc::make_mut(&mut vector_paths).as_mut_slice());
            }
        }
        vector_paths
    }

    pub(super) fn frame_curve_stroke(
        &self,
        id: EntityId,
        plot: &crate::timeline::plot::ProceduralPlot,
        time_ms: u64,
        overrides: Option<crate::timeline::modifier_runtime::ir::NodeOverrides<'_>>,
    ) -> Option<crate::timeline::plot::CurveStroke> {
        use crate::primitives::styling::override_color;
        use crate::timeline::TrackAccessor;
        let style = self.world.style(id);
        let color = overrides
            .and_then(|values| {
                override_color(values, "stroke_color")
                    .or_else(|| override_color(values, "stroke"))
                    .or_else(|| override_color(values, "color"))
            })
            .unwrap_or_else(|| style.stroke_color.get(time_ms, plot.stroke_color));
        let width = overrides
            .and_then(|values| match values.get("stroke_width") {
                Some(Value::Num(width)) => Some(*width as f32),
                _ => None,
            })
            .unwrap_or_else(|| style.stroke_width.get(time_ms, plot.stroke_width));
        (color != plot.stroke_color || width != plot.stroke_width)
            .then_some(crate::timeline::plot::CurveStroke { color, width })
    }
}
