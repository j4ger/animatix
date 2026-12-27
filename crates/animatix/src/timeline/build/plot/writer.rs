//! Plot declaration parsing and the `Timeline::process_plot_actor` lowering
//! entry point.

use super::super::property::PlotPropBag;
use super::super::*;
use super::{
    BarChartLayout, PlotActorProps, ProcessedPlotActor, TickLabelData, build_number_plane_paths,
    curves, ticks,
};
use crate::ast::{InlineItem, Property};
use crate::timeline::plot::PlotCurveKind;

/// Apply the declaration's non-bag plot property overrides onto `result`, whose
/// fields already hold the declaration and track defaults.
fn apply_plot_props(
    primitive: &PrimitiveFamilyDescriptor,
    props: &[Property],
    initial_eval_env: &Environment,
    label: &str,
    diagnostics: &mut Vec<Diagnostic>,
    result: &mut PlotActorProps,
) {
    for prop in props {
        if PlotPropBag::handles(&prop.name) {
            continue; // parsed once above into the bag
        }
        let prop_subject = format!("{}.{}", label, prop.name);
        match prop.name.as_str() {
            "color" => {
                // Resolve colorscheme tokens and tuples as well as named colors.
                if let Ok(Some(c)) = resolve_color_in_env(&prop.value, initial_eval_env) {
                    result.color = c;
                    // Match the generic actor pipeline: `color:` paints the curve's stroke.
                    if primitive.is_plot_curve() {
                        result.stroke_color = c;
                    }
                }
            },
            "stroke" | "stroke_color" => {
                if let Ok(Some(c)) = resolve_color_in_env(&prop.value, initial_eval_env) {
                    result.stroke_color = c;
                }
            },
            "stroke_width" | "width" => {
                let v = plot_prop_value(prop, initial_eval_env, diagnostics, &prop_subject)
                    .unwrap_or(Value::Num(0.0));
                result.stroke_width = v.as_num() as f32;
            },
            "stroke_progress" => {
                let v = plot_prop_value(prop, initial_eval_env, diagnostics, &prop_subject)
                    .unwrap_or(Value::Num(1.0));
                if let Value::Num(n) = v {
                    result.stroke_progress = n.clamp(0.0, 1.0) as f32;
                }
            },
            "density" => {
                let v = plot_prop_value(prop, initial_eval_env, diagnostics, &prop_subject)
                    .unwrap_or(Value::Num(16.0));
                let raw = v.as_num();
                if !raw.is_finite() || raw < 2.0 {
                    diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::InvalidPropertyValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Property 'density' on '{label}' must be at least 2 (got {raw}); clamping to 2."
                            ),
                        )
                        .with_subject(&prop_subject),
                    );
                    result.density = 2.0;
                } else {
                    result.density = raw.round();
                }
            },
            "levels" => {
                let v = plot_prop_value(prop, initial_eval_env, diagnostics, &prop_subject)
                    .unwrap_or(Value::Num(0.0));
                match v {
                    Value::List(items) => {
                        result.levels = items.iter().map(|item| item.as_num()).collect();
                    },
                    Value::Num(n) => {
                        result.levels.push(n);
                    },
                    _ => {
                        tracing::warn!(
                            "{}: 'levels' expects a number or list of numbers, got {:?}",
                            prop_subject,
                            v
                        );
                    },
                }
            },
            "grid" => {
                let v = plot_prop_value(prop, initial_eval_env, diagnostics, &prop_subject)
                    .unwrap_or(Value::Num(0.0));
                result.grid = v.as_bool();
            },
            "ticks" => {
                let v = plot_prop_value(prop, initial_eval_env, diagnostics, &prop_subject)
                    .unwrap_or(Value::Num(0.0));
                result.ticks = v.as_bool();
            },
            "tick_labels" => {
                result.tick_labels =
                    parse_tick_labels_prop(prop, initial_eval_env, diagnostics, &prop_subject);
            },
            "x_range" => {
                match plot_prop_value(prop, initial_eval_env, diagnostics, &prop_subject) {
                    Some(Value::Vec3([min, max, step])) => result.x_range = [min, max, step],
                    Some(v) => tracing::warn!(
                        "{}: 'x_range' expects a (min, max, step) triple, got {:?}",
                        prop_subject,
                        v
                    ),
                    None => {}, // eval error already reported as a diagnostic
                }
            },
            "y_range" => {
                match plot_prop_value(prop, initial_eval_env, diagnostics, &prop_subject) {
                    Some(Value::Vec3([min, max, step])) => result.y_range = [min, max, step],
                    Some(v) => tracing::warn!(
                        "{}: 'y_range' expects a (min, max, step) triple, got {:?}",
                        prop_subject,
                        v
                    ),
                    None => {}, // eval error already reported as a diagnostic
                }
            },
            "padding" if primitive.is_graph_host() => {
                // Graph padding is pre-computed above; skip here to prevent
                // falling through to the custom plot-param collector.
            },
            "x_scale" if primitive.is_graph_host() => {
                if let Some(v) = crate::timeline::lookup::eval_enum_prop(
                    "x_scale",
                    &prop.value,
                    initial_eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    result.x_scale = super::super::utils::ScaleType::from_str(&v);
                }
            },
            "y_scale" if primitive.is_graph_host() => {
                if let Some(v) = crate::timeline::lookup::eval_enum_prop(
                    "y_scale",
                    &prop.value,
                    initial_eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    result.y_scale = super::super::utils::ScaleType::from_str(&v);
                }
            },
            "palette" => {
                if let Some(palette) = crate::timeline::plot::parse_palette_expr(
                    &prop.value,
                    initial_eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    result.color_scale.palette = Some(palette);
                }
            },
            "color_domain" => {
                if let Some(domain) = crate::timeline::plot::parse_color_domain_expr(
                    &prop.value,
                    initial_eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    result.color_scale.domain = Some(domain);
                }
            },
            "out_of_range" => {
                if let Some(policy) = crate::timeline::plot::parse_out_of_range_expr(
                    &prop.value,
                    initial_eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    result.color_scale.out_of_range = Some(policy);
                }
            },
            // Plot-builder-specific keys only: the shared bag and the generic
            // actor pipeline own everything else.
            _ => {},
        }
    }
}

/// Evaluate a plot declaration property, keeping the lookup diagnostic internal.
fn plot_prop_value(
    prop: &Property,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<Value> {
    evaluate_expr_with_lookup_diagnostic(&prop.value, env, diagnostics, subject)
}

/// Convert a parsed [`ColorScaleConfig`] into initial `ColorScaleTracks` at `t0`.
fn build_color_scale_tracks(
    config: &crate::timeline::plot::ColorScaleConfig,
    t0: u64,
) -> Option<Box<crate::timeline::plot::ColorScaleTracks>> {
    if !config.is_active() {
        return None;
    }
    let mut tracks = crate::timeline::plot::ColorScaleTracks::default();
    if let Some(palette) = config.palette.clone() {
        let mut tr = crate::timeline::PropertyTrack::new(palette.clone());
        tr.add_keyframe(t0, palette, crate::easing::Easing::Linear);
        tracks.palette = Some(tr);
    }
    if let Some(domain) = config.domain {
        let mut tr = crate::timeline::PropertyTrack::new(domain);
        tr.add_keyframe(t0, domain, crate::easing::Easing::Linear);
        tracks.domain = Some(tr);
    }
    if let Some(oor) = config.out_of_range {
        let mut tr = crate::timeline::PropertyTrack::new(oor);
        tr.add_keyframe(t0, oor, crate::easing::Easing::Linear);
        tracks.out_of_range = Some(tr);
    }
    Some(Box::new(tracks))
}

impl Timeline {
    /// Parse the declaration's plot properties into [`PlotActorProps`].
    fn parse_plot_props(
        &self,
        primitive: &PrimitiveFamilyDescriptor,
        ty: &str,
        label: &str,
        props: &[Property],
        initial_eval_env: &Environment,
        existing_track_id: EntityId,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> PlotActorProps {
        let PlotPropBag {
            initial_size,
            numeric_size_axes: _,
            x_domain,
            y_domain,
            t_domain,
            func,
            tolerance,
            max_depth,
            resolution,
            kind,
        } = PlotPropBag::from_props(
            props,
            label,
            primitive.caps.stroke_primary,
            initial_eval_env,
            diagnostics,
        );
        let kind = kind.unwrap_or(PlotCurveKind::Cartesian);
        const MAX_PLOT_RESOLUTION: f64 = 4096.0;
        let has_resolution_prop = props.iter().any(|p| p.name == "resolution");
        let resolution = if has_resolution_prop && (!resolution.is_finite() || resolution < 2.0) {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Property 'resolution' on '{label}' must be at least 2 (got {resolution}); clamping to 2."
                    ),
                )
                .with_subject(format!("{label}.resolution")),
            );
            2.0
        } else if has_resolution_prop && resolution > MAX_PLOT_RESOLUTION {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Property 'resolution' on '{label}' exceeds maximum {MAX_PLOT_RESOLUTION} (got {resolution}); clamping to {MAX_PLOT_RESOLUTION}."
                    ),
                )
                .with_subject(format!("{label}.resolution")),
            );
            MAX_PLOT_RESOLUTION
        } else {
            resolution.clamp(2.0, MAX_PLOT_RESOLUTION)
        };

        let previous_frame = self.world.coordinate_frame(existing_track_id);
        // Resolve graph padding before parsing the remaining plot properties.
        let graph_padding: [f64; 4] = if primitive.is_graph_host() {
            props
                .iter()
                .find(|p| p.name == "padding")
                .and_then(|p| {
                    match crate::timeline::utils::evaluate_expr(&p.value, initial_eval_env) {
                        Ok(Value::Vec4([l, r, t, b])) => Some([l, r, t, b]),
                        Ok(Value::Num(n)) => Some([n, n, n, n]),
                        _ => None,
                    }
                })
                .unwrap_or_else(|| {
                    if let Some(padding) = self.style_preset.graph_padding() {
                        previous_frame.map_or_else(
                            || {
                                let limit = f64::from(initial_size[0].min(initial_size[1])) * 0.4;
                                let edge = padding.min(limit);
                                let bottom = if self.style_preset.graph_labels_at_edge() {
                                    let label_pad =
                                        self.style_preset.graph_label_size().unwrap_or(16.0)
                                            * self.style_scale();
                                    (padding + label_pad).min(limit)
                                } else {
                                    edge
                                };
                                [edge, edge, edge, bottom]
                            },
                            |frame| frame.padding,
                        )
                    } else {
                        [0.0; 4]
                    }
                })
        } else {
            [0.0; 4]
        };

        let caps = self.world.caps(existing_track_id);
        let style = self.world.style(existing_track_id);
        let color = style.color.last(DEFAULT_WHITE);
        let default_stroke = caps.default_stroke_width();
        let stroke_width = style.stroke_width.last(default_stroke);
        let mut stroke_color = style.stroke_color.last(DEFAULT_WHITE);
        let stroke_progress = style.stroke_progress.last(1.0);

        // If stroke_color was not explicitly set on track, check colorscheme's default stroke
        if stroke_color == DEFAULT_WHITE
            && let Some(primitive_info) = self.primitive_registry.find(ty)
            && let Some(scheme_stroke) = self.get_default_color(primitive_info, &caps, "stroke")
        {
            stroke_color = scheme_stroke;
        }

        let mut result = PlotActorProps {
            x_domain,
            y_domain,
            t_domain,
            func,
            initial_size,
            tolerance,
            max_depth,
            resolution,
            kind,
            density: 16.0,
            levels: vec![],
            grid: false,
            ticks: false,
            tick_labels: String::from("auto"),
            axis_options: if primitive.is_graph_host() {
                let x_ticks = ticks::parse_tick_values(
                    props,
                    "x_ticks",
                    initial_eval_env,
                    label,
                    diagnostics,
                )
                .or_else(|| previous_frame.and_then(|frame| frame.axis_options.x_ticks.clone()));
                let y_ticks = ticks::parse_tick_values(
                    props,
                    "y_ticks",
                    initial_eval_env,
                    label,
                    diagnostics,
                )
                .or_else(|| previous_frame.and_then(|frame| frame.axis_options.y_ticks.clone()));
                let x_tick_labels = ticks::parse_tick_labels(
                    props,
                    "x_tick_labels",
                    initial_eval_env,
                    label,
                    diagnostics,
                )
                .or_else(|| {
                    previous_frame.and_then(|frame| frame.axis_options.x_tick_labels.clone())
                });
                let y_tick_labels = ticks::parse_tick_labels(
                    props,
                    "y_tick_labels",
                    initial_eval_env,
                    label,
                    diagnostics,
                )
                .or_else(|| {
                    previous_frame.and_then(|frame| frame.axis_options.y_tick_labels.clone())
                });
                for (ticks_opt, labels_opt, ticks_key, labels_key) in [
                    (&x_ticks, &x_tick_labels, "x_ticks", "x_tick_labels"),
                    (&y_ticks, &y_tick_labels, "y_ticks", "y_tick_labels"),
                ] {
                    match (ticks_opt, labels_opt) {
                        (
                            Some(crate::timeline::components::AxisTicks::Values(vals)),
                            Some(lbls),
                        ) if vals.len() != lbls.len() => {
                            diagnostics.push(
                                Diagnostic::warning(
                                    DiagnosticCode::InvalidPropertyValue,
                                    DiagnosticPhase::Build,
                                    format!(
                                        "'{label}': '{labels_key}' has {} labels, but '{ticks_key}' has {} values.",
                                        lbls.len(),
                                        vals.len()
                                    ),
                                )
                                .with_subject(label),
                            );
                        },
                        (
                            Some(crate::timeline::components::AxisTicks::Count(count)),
                            Some(lbls),
                        ) if *count != lbls.len() => {
                            diagnostics.push(
                                Diagnostic::warning(
                                    DiagnosticCode::InvalidPropertyValue,
                                    DiagnosticPhase::Build,
                                    format!(
                                        "'{label}': '{labels_key}' has {} labels, but '{ticks_key}' requests {count} ticks.",
                                        lbls.len()
                                    ),
                                )
                                .with_subject(label),
                            );
                        },
                        _ => {},
                    }
                }
                crate::timeline::GraphAxisOptions {
                    label_size: self
                        .style_preset
                        .graph_label_size()
                        .map(|size| size * self.style_scale()),
                    label_x_at_edge: self.style_preset.graph_labels_at_edge(),
                    x_ticks,
                    y_ticks,
                    x_tick_labels,
                    y_tick_labels,
                }
            } else {
                Default::default()
            },
            x_scale: super::super::utils::ScaleType::Linear,
            y_scale: super::super::utils::ScaleType::Linear,
            x_range: [-10.0, 10.0, 2.0],
            y_range: [-10.0, 10.0, 2.0],
            graph_padding,
            color,
            stroke_width,
            stroke_color,
            stroke_progress,
            color_scale: crate::timeline::plot::ColorScaleConfig::default(),
        };

        apply_plot_props(primitive, props, initial_eval_env, label, diagnostics, &mut result);

        result
    }

    /// Collect custom numeric properties as frame-time plot parameters.
    fn collect_plot_params(
        &self,
        ty: &str,
        props: &[Property],
        time_ms: f64,
        has_func: bool,
    ) -> Vec<(String, f64)> {
        // Keyframeable params need a procedural plot even if `func` never reads `t`.
        let mut plot_params: Vec<(String, f64)> = Vec::new();
        if has_func {
            let caps = animatix_core::builtins::caps_for_type(ty).unwrap_or_default();
            let own_props = animatix_core::builtins::catalog_lookup(ty)
                .map_or(&[][..], |info| info.own_properties);
            for prop in props {
                if crate::timeline::property_registry::lookup_property(&prop.name).is_some_and(
                    |schema| {
                        schema.applicable.includes(&caps, ty)
                            || own_props.contains(&prop.name.as_str())
                    },
                ) {
                    continue;
                }
                match prop.name.as_str() {
                    "kind" | "func" | "x_domain" | "y_domain" | "domain" | "t_domain"
                    | "tolerance" | "max_depth" | "resolution" | "density" | "levels" | "grid"
                    | "ticks" | "role" | "tick_labels" | "x_ticks" | "y_ticks"
                    | "x_tick_labels" | "y_tick_labels" | "x_range" | "y_range" | "size" | "at"
                    | "position" | "color" | "opacity" | "stroke" | "stroke_width"
                    | "stroke_progress" | "fill_opacity" | "radius_x" | "radius_y" | "from"
                    | "to" | "head_size" | "text" | "code" | "font_size" | "font_family"
                    | "url" | "source" | "volume" | "anchor" | "offset" | "rotation" | "scale"
                    | "transform" | "blur" | "brightness" | "contrast" | "saturate"
                    | "hue_rotate" | "sepia" | "gap" | "padding" | "align" | "cols" | "data"
                    | "bar_width" | "bar_colors" | "direction" | "max_value" | "show_axis"
                    | "show_labels" | "palette" | "color_domain" | "out_of_range" | "coord"
                    | "child_coord" => {},
                    _ => {
                        let eval_env = self.build_eval_env(time_ms as u64);
                        if let Ok(Value::Num(n)) = evaluate_expr(&prop.value, &eval_env) {
                            plot_params.push((prop.name.clone(), n));
                        }
                    },
                }
            }
        }
        plot_params
    }

    pub(in crate::timeline::build) fn process_plot_actor(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        time_ms: f64,
        parent_label: Option<&str>,
        children: &[InlineItem],
        diagnostics: &mut Vec<Diagnostic>,
        existing_track_id: EntityId,
    ) -> Option<ProcessedPlotActor> {
        let primitive = self
            .primitive_registry
            .info_of(ty)
            .map(PrimitiveFamilyDescriptor::from_info)
            .unwrap_or_default();
        if !primitive.is_graph_host() && !primitive.is_plot() {
            return None;
        }

        use animatix_core::caps::PlotKind;
        let is_number_plane = primitive.plot == Some(PlotKind::NumberPlane);
        let initial_eval_env = self.build_eval_env(time_ms as u64);
        let parsed = self.parse_plot_props(
            &primitive,
            ty,
            label,
            props,
            &initial_eval_env,
            existing_track_id,
            diagnostics,
        );

        curves::validate_plot_func(
            &primitive,
            ty,
            label,
            &parsed.func,
            parsed.kind,
            &initial_eval_env,
            diagnostics,
        );

        let color_scale_tracks = build_color_scale_tracks(&parsed.color_scale, time_ms as u64);

        if primitive.is_graph_host() {
            self.register_graph_host_env(label, &parsed);
            if let Some(tracks) = color_scale_tracks.clone() {
                std::sync::Arc::make_mut(&mut self.world)
                    .ensure_plot_payload(existing_track_id)
                    .color_scale = Some(tracks);
            }
        }

        self.process_inline_items(time_ms, children, label, diagnostics);

        let default_size = DEFAULT_LAYOUT_HALF_SIZE;
        let default_arc = [0.0, std::f32::consts::PI];
        // A first declaration's track still has the default half-size. Use the
        // parsed size then; otherwise reuse the established track size.
        let existing_size = self.world.geometry(existing_track_id).size.last(default_size);
        let has_explicit_size = props.iter().any(|p| p.name == "size" || p.name == "radius");
        let inherited_host_half_size = if !primitive.is_graph_host() && !has_explicit_size {
            parent_label
                .and_then(|parent| self.graph_host_full_size(parent))
                .map(|[w, h]| [(w * 0.5) as f32, (h * 0.5) as f32])
        } else {
            None
        };
        let size = if let Some(host_half) = inherited_host_half_size {
            host_half
        } else if existing_size != default_size {
            existing_size
        } else {
            parsed.initial_size
        };
        let existing_shape = self
            .world
            .get_id(label)
            .map(|id| self.world.shape_or_default(id))
            .cloned()
            .unwrap_or_default();
        let line_from = existing_shape.line_from.last([-50.0, 0.0]);
        let line_to = existing_shape.line_to.last([50.0, 0.0]);
        let arc_angles = existing_shape.arc_angles.last(default_arc);
        let shape_type = shape_type_for_actor(ty).unwrap_or(ShapeType::Rect);
        let fill_opacity = 0.0f32;

        let mut vello_paths = vec![];
        let mut procedural_plot = None;
        let mut tick_label_data = TickLabelData::default();
        let mut bar_layout: Option<BarChartLayout> = None;
        let mut bar_data: Vec<(String, f32)> = Vec::new();

        let plot_params = self.collect_plot_params(ty, props, time_ms, parsed.func.is_some());

        let is_vector_field = primitive.plot == Some(PlotKind::VectorField);
        let is_heatmap = primitive.plot == Some(PlotKind::Heatmap);
        let is_contour_set = primitive.plot == Some(PlotKind::ContourSet);
        let is_bar_chart = primitive.plot == Some(PlotKind::BarChart);
        let is_scatter_plot = primitive.plot == Some(PlotKind::ScatterPlot);

        if primitive.is_graph_host() {
            let frame = parsed.coordinate_frame();
            vello_paths = build_graph_axis_paths(size, parsed.stroke_color, &frame);

            tick_label_data = ticks::compute_graph_tick_labels(size, &frame);
        } else if is_vector_field || is_heatmap || is_contour_set {
            let (paths, procedural) = self.build_field_plot_paths(
                is_vector_field,
                is_heatmap,
                is_contour_set,
                label,
                parent_label,
                props,
                &parsed,
                size,
                time_ms,
                &plot_params,
            );
            vello_paths = paths;
            procedural_plot = procedural;
        } else if is_number_plane {
            vello_paths = build_number_plane_paths(
                size,
                parsed.x_domain,
                parsed.y_domain,
                parsed.x_range,
                parsed.y_range,
                parsed.stroke_color,
            );
        } else if is_bar_chart {
            let (layout, data, paths, bar_labels) = self.build_bar_chart_plot(
                label,
                parent_label,
                props,
                &parsed,
                size,
                &initial_eval_env,
                diagnostics,
            );
            bar_layout = Some(layout);
            bar_data = data;
            vello_paths = paths;
            tick_label_data.bar_labels = bar_labels;
        } else if is_scatter_plot {
            vello_paths = self.build_scatter_plot_paths(
                parent_label,
                props,
                &parsed,
                size,
                fill_opacity,
                &initial_eval_env,
            );
        } else if primitive.is_plot_curve() {
            let (paths, procedural) = self.build_curve_plot_paths(
                label,
                parent_label,
                props,
                &parsed,
                size,
                &plot_params,
                time_ms,
                diagnostics,
            );
            vello_paths = paths;
            procedural_plot = procedural;
        }

        Some(ProcessedPlotActor {
            initial_size: inherited_host_half_size.unwrap_or(parsed.initial_size),
            line_from,
            line_to,
            arc_angles,
            color: parsed.color,
            stroke_width: parsed.stroke_width,
            stroke_color: parsed.stroke_color,
            stroke_progress: parsed.stroke_progress,
            fill_opacity,
            shape_type,
            vello_paths,
            procedural_plot,
            bar_layout,
            bar_data,
            tick_label_data: if (primitive.is_graph_host()
                || primitive.plot == Some(animatix_core::caps::PlotKind::BarChart))
                && (!tick_label_data.x_labels.is_empty()
                    || !tick_label_data.y_labels.is_empty()
                    || !tick_label_data.bar_labels.is_empty())
            {
                Some(tick_label_data)
            } else {
                None
            },
            color_scale: color_scale_tracks,
        })
    }

    /// Resolve the full pixel dimensions of a host `Graph` if `parent` has a
    /// coordinate frame, preferring its registered side-channel size and falling
    /// back to its geometry track (no hardcoded 500x500 fallback).
    pub(super) fn graph_host_full_size(&self, parent: &str) -> Option<[f64; 2]> {
        self.coordinate_frame_for(parent)?;
        let size_key = crate::timeline::env_keys::side_channel(parent, "size");
        if let Some(Value::Vec2(sz)) = self.env.get(size_key.as_str()) {
            return Some(sz);
        }
        self.world.tracks.get_id(parent).map(|parent_id| {
            let half = self.world.geometry(parent_id).size.last(DEFAULT_LAYOUT_HALF_SIZE);
            [f64::from(half[0]) * 2.0, f64::from(half[1]) * 2.0]
        })
    }
}

fn parse_tick_labels_prop(
    prop: &animatix_syntax::ast::Property,
    initial_eval_env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    prop_subject: &str,
) -> String {
    match &prop.value {
        Expr::Bool(true) => "both".to_string(),
        Expr::Bool(false) => "none".to_string(),
        _ => {
            if let Some(s) = crate::timeline::lookup::extract_enum_ident_or_str(
                "tick_labels",
                &prop.value,
                initial_eval_env,
            ) {
                return s.to_lowercase();
            }
            match plot_prop_value(prop, initial_eval_env, diagnostics, prop_subject) {
                Some(Value::Bool(true)) => "both".to_string(),
                Some(Value::Bool(false)) => "none".to_string(),
                Some(v) => v.as_str().to_lowercase(),
                None => "auto".to_string(),
            }
        },
    }
}
