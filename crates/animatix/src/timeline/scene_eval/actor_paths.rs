//! Vector-path sampling for cached shapes, animated bars, and procedural plots.

use super::*;

/// Evaluated node vector paths or pre-rasterized `Heatmap` commands.
pub(super) enum EvaluatedNodePaths {
    Paths(std::sync::Arc<Vec<VelloPath>>),
    HeatmapCommands(Vec<crate::primitives::RenderCommand>),
}

impl Timeline {
    /// Borrow static paths via `Arc`; animated bar data and procedural plots
    /// can replace them with freshly sampled paths or direct `RasterGrid`
    /// commands for `Heatmap` presentation frames.
    pub(super) fn evaluate_node_vector_paths(
        &self,
        node_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        frame_env: Option<&crate::timeline::env::Environment>,
    ) -> EvaluatedNodePaths {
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
            let transitions = self.world.func_transitions(node_id);
            let transitioning =
                transitions.iter().any(|t| time_ms >= t.start_ms && time_ms <= t.end_ms);
            // After a function transition, keep sampling its final target.
            let has_completed_transitions = transitions.iter().any(|t| t.is_complete_at(time_ms));
            let color_scale_dynamic = self.plot_needs_color_scale_resample(node_id, time_ms);

            if !self.eval_caches.collecting_items.get()
                && procedural_plot.plot_type == crate::timeline::plot::ProceduralPlotKind::Heatmap
            {
                return self.evaluate_heatmap_raster_handoff(
                    node_id,
                    procedural_plot,
                    time_ms,
                    scene_dimensions,
                    overrides,
                    node_overrides,
                    frame_env,
                    transitions,
                    transitioning || has_completed_transitions || color_scale_dynamic,
                );
            }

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
            let baked_parametric = self.env.has_baked_signals()
                && procedural_plot.plot_type
                    == crate::timeline::plot::ProceduralPlotKind::Curve(
                        crate::timeline::plot::PlotCurveKind::Parametric,
                    );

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
                    return EvaluatedNodePaths::Paths(std::sync::Arc::new(paths));
                }

                let param_bindings =
                    self.collect_plot_param_bindings(node_id, procedural_plot, time_ms);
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
        EvaluatedNodePaths::Paths(vector_paths)
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_heatmap_raster_handoff(
        &self,
        node_id: EntityId,
        procedural_plot: &crate::timeline::plot::ProceduralPlot,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        node_overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
        frame_env: Option<&crate::timeline::env::Environment>,
        transitions: &[crate::timeline::plot::FuncTransition],
        has_live_state: bool,
    ) -> EvaluatedNodePaths {
        let fill_color =
            self.frame_heatmap_fill_color(node_id, procedural_plot, time_ms, node_overrides);
        let is_live = has_live_state
            || procedural_plot.is_dynamic(&self.frame_written_vars)
            || fill_color != procedural_plot.fill_color
            || frame_env.is_some_and(|e| e.runtime_inputs.is_some());

        let sample_commands = || {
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
            let param_bindings =
                self.collect_plot_param_bindings(node_id, procedural_plot, time_ms);
            let has_params = !param_bindings.is_empty();
            if has_params {
                env.push_let_scope(param_bindings);
            }
            let color_scale = self.resolve_color_scale_for(node_id, time_ms, Some(env));
            let cmds = crate::timeline::plot::procedural::sample_frame_heatmap_raster(
                procedural_plot,
                env,
                time_ms,
                transitions,
                fill_color,
                color_scale.as_ref(),
            );
            if has_params {
                env.pop_let_scope();
            }
            cmds
        };

        let commands = if is_live {
            sample_commands()
        } else {
            let key = crate::timeline::plot::procedural::StaticHeatmapRasterKey {
                instance_id: self.eval_caches.instance_id.get(),
                shape_epoch: self.world.shape_epoch(),
                node_id,
                fill_color_bits: fill_color.map(f32::to_bits),
            };
            crate::timeline::plot::procedural::get_or_build_static_heatmap_raster(
                key,
                sample_commands,
            )
        };

        EvaluatedNodePaths::HeatmapCommands(commands)
    }

    pub(crate) fn collect_plot_param_bindings(
        &self,
        node_id: EntityId,
        procedural_plot: &crate::timeline::plot::ProceduralPlot,
        time_ms: u64,
    ) -> Vec<(String, Value)> {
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
        param_bindings
    }

    fn frame_heatmap_fill_color(
        &self,
        id: EntityId,
        plot: &crate::timeline::plot::ProceduralPlot,
        time_ms: u64,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> [f32; 4] {
        use crate::primitives::styling::override_color;
        use crate::timeline::TrackAccessor;
        let style = self.world.style(id);
        overrides
            .and_then(|values| {
                override_color(values, "color")
                    .or_else(|| override_color(values, "fill_color"))
                    .or_else(|| override_color(values, "fill"))
            })
            .unwrap_or_else(|| style.color.get(time_ms, plot.fill_color))
    }

    pub(super) fn frame_curve_stroke(
        &self,
        id: EntityId,
        plot: &crate::timeline::plot::ProceduralPlot,
        time_ms: u64,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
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
