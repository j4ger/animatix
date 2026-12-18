//! Scalar/vector field sampling and the VectorField, Heatmap and ContourSet
//! path and raster builders.

use smallvec::SmallVec;

use super::PlotActorProps;
use super::field_eval::{
    FastScalarField, FastVectorField, eval_scalar_field_source, eval_vec2_field_source,
    math_to_screen, sample_contour_data_range, sample_vector_field_data_range,
    shift_contour_source,
};
use super::*;
use crate::timeline::modifier_runtime::ir::numeric_closure::{
    FastScalarPlan, compile_fast_scalar_plan_2,
};
use crate::timeline::plot::{
    ColorDomainSpec, FuncSource, OutOfRangePolicy, ProceduralPlot, ResolvedColorScale,
    build_implicit_plot_path_from_source, resolve_domain,
};

fn rgba_to_peniko(rgba: [f32; 4], alpha_mul: f32) -> peniko::Color {
    let a = (rgba[3] * alpha_mul).clamp(0.0, 1.0);
    peniko::Color::from_rgba8(
        (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (a * 255.0).round() as u8,
    )
}

/// Pre-compiled 2-argument `(x, y)` scalar plan set across `FuncSource` blend leaves.
struct CompiledHeatmapField {
    leaves: Vec<(f64, FastScalarPlan)>,
    scratch: SmallVec<[f64; 16]>,
}

impl CompiledHeatmapField {
    fn compile(source: &FuncSource, env: &Environment) -> Option<Self> {
        let mut leaves = Vec::with_capacity(2);
        Self::collect_leaves(source, 1.0, env, &mut leaves)?;
        Some(Self {
            leaves,
            scratch: SmallVec::new(),
        })
    }

    fn collect_leaves(
        source: &FuncSource,
        weight: f64,
        env: &Environment,
        out: &mut Vec<(f64, FastScalarPlan)>,
    ) -> Option<()> {
        match source {
            FuncSource::Compiled(args, body, captures) => {
                let x_arg = args.first().map(String::as_str).unwrap_or("x");
                let y_arg = args.get(1).map(String::as_str).unwrap_or("y");
                let plan = compile_fast_scalar_plan_2(body, x_arg, y_arg, env, Some(captures))?;
                out.push((weight, plan));
                Some(())
            },
            FuncSource::Blend {
                from,
                to,
                frozen_progress,
            } => {
                Self::collect_leaves(from, weight * (1.0 - frozen_progress), env, out)?;
                Self::collect_leaves(to, weight * frozen_progress, env, out)
            },
        }
    }

    #[inline]
    fn eval(&mut self, x: f64, y: f64) -> f64 {
        let mut sum = 0.0;
        for (weight, plan) in &self.leaves {
            sum += *weight * plan.eval_2(x, y, &mut self.scratch);
        }
        sum
    }
}

fn sample_heatmap_grid_values_readonly(
    env: &Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    res: usize,
) -> (Vec<f64>, f64, f64) {
    let x_step = (x_domain[1] - x_domain[0]) / res as f64;
    let y_step = (y_domain[1] - y_domain[0]) / res as f64;
    let mut values = vec![0.0_f64; res * res];
    let mut min_val = f64::MAX;
    let mut max_val = f64::MIN;

    if let Some(mut fast_plan) = CompiledHeatmapField::compile(source, env) {
        for yi in 0..res {
            let math_y = y_domain[0] + (yi as f64 + 0.5) * y_step;
            let row_base = yi * res;
            for xi in 0..res {
                let math_x = x_domain[0] + (xi as f64 + 0.5) * x_step;
                let val = fast_plan.eval(math_x, math_y);
                values[row_base + xi] = val;
                if val.is_finite() {
                    min_val = min_val.min(val);
                    max_val = max_val.max(val);
                }
            }
        }
        return (values, min_val, max_val);
    }

    let mut fallback_env = env.clone();
    sample_heatmap_grid_values_fallback(
        &mut fallback_env,
        source,
        x_domain,
        y_domain,
        res,
        &mut values,
        &mut min_val,
        &mut max_val,
    );
    (values, min_val, max_val)
}

#[allow(clippy::too_many_arguments)]
fn sample_heatmap_grid_values_fallback(
    env: &mut Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    res: usize,
    values: &mut [f64],
    min_val: &mut f64,
    max_val: &mut f64,
) {
    let x_step = (x_domain[1] - x_domain[0]) / res as f64;
    let y_step = (y_domain[1] - y_domain[0]) / res as f64;
    let mut fast = FastScalarField::compile(source, env);
    crate::timeline::utils::disable_eval_cache();
    for yi in 0..res {
        let math_y = y_domain[0] + (yi as f64 + 0.5) * y_step;
        let row_base = yi * res;
        for xi in 0..res {
            let math_x = x_domain[0] + (xi as f64 + 0.5) * x_step;
            let val = match fast.as_mut() {
                Some(field) => field.eval(math_x, math_y),
                None => eval_scalar_field_source(source, env, math_x, math_y),
            };
            values[row_base + xi] = val;
            if val.is_finite() {
                *min_val = min_val.min(val);
                *max_val = max_val.max(val);
            }
        }
    }
    crate::timeline::utils::enable_eval_cache();
}

fn append_vector_arrow(
    path: &mut kurbo::BezPath,
    sx: f64,
    sy: f64,
    dx: f64,
    dy: f64,
    base_scale: f64,
) {
    let mag = (dx * dx + dy * dy).sqrt();
    let denom = dx.abs().max(dy.abs()).max(1.0);
    let scale = base_scale / denom;

    // Screen direction: dy is inverted because screen Y points down.
    let vx = dx * scale;
    let vy = -dy * scale;
    let len = (vx * vx + vy * vy).sqrt();

    let end_x = sx + vx;
    let end_y = sy + vy;
    path.move_to((sx, sy));
    path.line_to((end_x, end_y));

    if len > 2.0 && mag > 1e-4 {
        let arrow_len = (len * 0.35).min(base_scale * 0.35).max(2.5);
        let u_x = vx / len;
        let u_y = vy / len;
        let perp_x = -u_y;
        let perp_y = u_x;

        let arrow_w = arrow_len * 0.5;
        let left_x = end_x - u_x * arrow_len + perp_x * arrow_w;
        let left_y = end_y - u_y * arrow_len + perp_y * arrow_w;
        let right_x = end_x - u_x * arrow_len - perp_x * arrow_w;
        let right_y = end_y - u_y * arrow_len - perp_y * arrow_w;

        path.move_to((end_x, end_y));
        path.line_to((left_x, left_y));
        path.move_to((end_x, end_y));
        path.line_to((right_x, right_y));
    }
}

/// Sample a vector on each point of the `density × density` domain grid,
/// coloring arrows by magnitude when `color_scale` is provided or using the
/// legacy single-stroke color when `None`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_vector_field_paths_with_scale(
    env: &mut Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    full_size: [f64; 2],
    density: usize,
    stroke_color: [f32; 4],
    stroke_width: f32,
    color_scale: Option<&ResolvedColorScale>,
) -> Vec<VelloPath> {
    let dx_domain = x_domain[1] - x_domain[0];
    let dy_domain = y_domain[1] - y_domain[0];
    let cell_w = full_size[0] / density as f64;
    let cell_h = full_size[1] / density as f64;
    let base_scale = cell_w.min(cell_h) * 0.4;
    let mut fast = FastVectorField::compile(source, env);

    if let Some(scale) = color_scale {
        let mut paths = Vec::with_capacity(density * density);
        for yi in 0..density {
            for xi in 0..density {
                let x_frac = (xi as f64 + 0.5) / density as f64;
                let y_frac = (yi as f64 + 0.5) / density as f64;
                let math_x = x_domain[0] + x_frac * dx_domain;
                let math_y = y_domain[0] + y_frac * dy_domain;

                let [dx, dy] = match fast.as_mut() {
                    Some(field) => field.eval(math_x, math_y),
                    None => eval_vec2_field_source(source, env, math_x, math_y),
                };
                let mag = (dx * dx + dy * dy).sqrt();
                let Some(mapped) = scale.map_value(mag) else {
                    continue;
                };
                let (sx, sy) = math_to_screen(math_x, math_y, x_domain, y_domain, full_size);
                let mut arrow = kurbo::BezPath::new();
                append_vector_arrow(&mut arrow, sx, sy, dx, dy, base_scale);
                let c = rgba_to_peniko(mapped, stroke_color[3]);
                paths.push(VelloPath {
                    path: std::sync::Arc::new(arrow),
                    fill: None,
                    stroke: if stroke_width > 0.0 {
                        Some((c, stroke_width))
                    } else {
                        None
                    },
                    line_cap: 0,
                    line_join: 0,
                    dash_pattern: None,
                    dash_offset: 0.0,
                    fill_gradient: None,
                    stroke_gradient: None,
                });
            }
        }
        return paths;
    }

    let mut path = kurbo::BezPath::new();
    for yi in 0..density {
        for xi in 0..density {
            let x_frac = (xi as f64 + 0.5) / density as f64;
            let y_frac = (yi as f64 + 0.5) / density as f64;
            let math_x = x_domain[0] + x_frac * dx_domain;
            let math_y = y_domain[0] + y_frac * dy_domain;

            let [dx, dy] = match fast.as_mut() {
                Some(field) => field.eval(math_x, math_y),
                None => eval_vec2_field_source(source, env, math_x, math_y),
            };
            let (sx, sy) = math_to_screen(math_x, math_y, x_domain, y_domain, full_size);
            append_vector_arrow(&mut path, sx, sy, dx, dy, base_scale);
        }
    }

    let c = peniko::Color::from_rgba8(
        (stroke_color[0] * 255.0) as u8,
        (stroke_color[1] * 255.0) as u8,
        (stroke_color[2] * 255.0) as u8,
        (stroke_color[3] * 255.0) as u8,
    );

    vec![VelloPath {
        path: std::sync::Arc::new(path),
        fill: None,
        stroke: if stroke_width > 0.0 {
            Some((c, stroke_width))
        } else {
            None
        },
        line_cap: 0,
        line_join: 0,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: None,
        stroke_gradient: None,
    }]
}

/// Sample a `resolution × resolution` heatmap grid into per-cell vector rects
/// (used for build-time geometry and debug `SceneItem` inspection).
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_heatmap_paths_with_scale(
    env: &mut Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    full_size: [f64; 2],
    resolution: usize,
    color: [f32; 4],
    color_scale: Option<&ResolvedColorScale>,
) -> Vec<VelloPath> {
    let res = resolution.max(2);
    let (values, min_val, max_val) =
        sample_heatmap_grid_values_readonly(env, source, x_domain, y_domain, res);
    heatmap_paths_from_grid(&values, min_val, max_val, res, full_size, color, color_scale)
}

fn heatmap_paths_from_grid(
    values: &[f64],
    min_val: f64,
    max_val: f64,
    res: usize,
    full_size: [f64; 2],
    color: [f32; 4],
    color_scale: Option<&ResolvedColorScale>,
) -> Vec<VelloPath> {
    let mut vello_paths = Vec::with_capacity(res * res);
    let cr = (color[0] * 255.0) as u8;
    let cg = (color[1] * 255.0) as u8;
    let cb = (color[2] * 255.0) as u8;
    let alpha_mul = color[3].clamp(0.0, 1.0);

    for yi in 0..res {
        for xi in 0..res {
            let val = values[yi * res + xi];
            let fill = if let Some(scale) = color_scale {
                let Some(mapped) = scale.map_value(val) else {
                    continue;
                };
                rgba_to_peniko(mapped, alpha_mul)
            } else {
                let normalized = heatmap_intensity(val, min_val, max_val);
                let alpha = (normalized * f64::from(alpha_mul) * 255.0) as u8;
                peniko::Color::from_rgba8(cr, cg, cb, alpha)
            };

            let sx0 = -(full_size[0] / 2.0) + full_size[0] * xi as f64 / res as f64;
            let sx1 = -(full_size[0] / 2.0) + full_size[0] * (xi as f64 + 1.0) / res as f64;
            let sy0 = (full_size[1] / 2.0) - full_size[1] * (yi as f64 + 1.0) / res as f64;
            let sy1 = (full_size[1] / 2.0) - full_size[1] * yi as f64 / res as f64;

            let mut bp = kurbo::BezPath::new();
            bp.move_to(kurbo::Point::new(sx0, sy0));
            bp.line_to(kurbo::Point::new(sx1, sy0));
            bp.line_to(kurbo::Point::new(sx1, sy1));
            bp.line_to(kurbo::Point::new(sx0, sy1));
            bp.close_path();

            vello_paths.push(VelloPath {
                path: std::sync::Arc::new(bp),
                fill: Some(fill),
                stroke: None,
                line_cap: 0,
                line_join: 0,
                dash_pattern: None,
                dash_offset: 0.0,
                fill_gradient: None,
                stroke_gradient: None,
            });
        }
    }

    vello_paths
}

/// Sample a `resolution × resolution` heatmap grid directly into a single RGBA8
/// `peniko::ImageData` buffer (`col = xi`, `row = res - 1 - yi`) stretched onto
/// `[-full_size/2 .. +full_size/2]` with nearest-neighbor sampling.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_heatmap_raster_with_scale(
    env: &Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    full_size: [f64; 2],
    resolution: usize,
    color: [f32; 4],
    color_scale: Option<&ResolvedColorScale>,
) -> (std::sync::Arc<peniko::ImageData>, kurbo::Rect) {
    let res = resolution.max(2);
    let (values, min_val, max_val) =
        sample_heatmap_grid_values_readonly(env, source, x_domain, y_domain, res);

    let mut pixels = vec![0u8; res * res * 4];
    let cr = (color[0] * 255.0) as u8;
    let cg = (color[1] * 255.0) as u8;
    let cb = (color[2] * 255.0) as u8;
    let alpha_mul = color[3].clamp(0.0, 1.0);

    for yi in 0..res {
        let row = res - 1 - yi;
        for xi in 0..res {
            let val = values[yi * res + xi];
            let rgba = if let Some(scale) = color_scale {
                let Some(mapped) = scale.map_value(val) else {
                    continue;
                };
                let c = rgba_to_peniko(mapped, alpha_mul).to_rgba8();
                [c.r, c.g, c.b, c.a]
            } else {
                let normalized = heatmap_intensity(val, min_val, max_val);
                let alpha = (normalized * f64::from(alpha_mul) * 255.0) as u8;
                if alpha == 0 {
                    continue;
                }
                [cr, cg, cb, alpha]
            };
            let idx = (row * res + xi) * 4;
            pixels[idx..idx + 4].copy_from_slice(&rgba);
        }
    }

    let image = std::sync::Arc::new(peniko::ImageData {
        data: pixels.into(),
        format: peniko::ImageFormat::Rgba8,
        alpha_type: peniko::ImageAlphaType::Alpha,
        width: res as u32,
        height: res as u32,
    });
    let rect = kurbo::Rect::new(
        -full_size[0] * 0.5,
        -full_size[1] * 0.5,
        full_size[0] * 0.5,
        full_size[1] * 0.5,
    );
    (image, rect)
}

impl ProceduralPlot {
    pub(crate) fn sample_heatmap_raster(
        &self,
        env: &Environment,
        source: &FuncSource,
        resolution: usize,
        color: [f32; 4],
        color_scale: Option<&ResolvedColorScale>,
    ) -> (std::sync::Arc<peniko::ImageData>, kurbo::Rect) {
        let full_size = [self.p_size[0] * 2.0, self.p_size[1] * 2.0];
        build_heatmap_raster_with_scale(
            env,
            source,
            self.p_x_domain,
            self.p_y_domain,
            full_size,
            resolution,
            color,
            color_scale,
        )
    }
}

#[cfg(test)]
pub(crate) fn build_heatmap_paths(
    env: &mut Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    full_size: [f64; 2],
    resolution: usize,
    color: [f32; 4],
) -> Vec<VelloPath> {
    build_heatmap_paths_with_scale(
        env, source, x_domain, y_domain, full_size, resolution, color, None,
    )
}

/// Normalize finite samples without losing tiny ranges or overflowing large ones.
fn heatmap_intensity(value: f64, min: f64, max: f64) -> f64 {
    if !value.is_finite() {
        return 0.0; // Invalid/missing field samples deliberately paint transparent cells.
    }
    if min == max {
        return 0.5;
    }
    let range = max - min;
    if range.is_finite() {
        ((value - min) / range).clamp(0.0, 1.0)
    } else {
        // Opposite finite extremes can overflow the subtraction, even though
        // their normalized positions are well defined.
        ((value * 0.5 - min * 0.5) / (max * 0.5 - min * 0.5)).clamp(0.0, 1.0)
    }
}

/// Trace one stroked contour per level by solving `func(x, y) - level = 0`,
/// coloring levels via `color_scale` when provided or using `stroke_color`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_contour_set_paths_with_scale(
    env: &mut Environment,
    source: &FuncSource,
    levels: &[f64],
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    full_size: [f64; 2],
    resolution: usize,
    stroke_color: [f32; 4],
    stroke_width: f32,
    color_scale: Option<&ResolvedColorScale>,
) -> Vec<VelloPath> {
    let default_color = peniko::Color::from_rgba8(
        (stroke_color[0] * 255.0) as u8,
        (stroke_color[1] * 255.0) as u8,
        (stroke_color[2] * 255.0) as u8,
        (stroke_color[3] * 255.0) as u8,
    );
    let mut paths = Vec::new();

    for &level in levels {
        let level_color = if let Some(scale) = color_scale {
            let Some(mapped) = scale.map_value(level) else {
                continue;
            };
            rgba_to_peniko(mapped, stroke_color[3])
        } else {
            default_color
        };

        let level_source = shift_contour_source(source, level);
        let bez_path = build_implicit_plot_path_from_source(
            env,
            &level_source,
            &x_domain,
            &y_domain,
            &full_size,
            resolution,
            &[0.0; 4],
        );

        if !bez_path.elements().is_empty() {
            paths.push(VelloPath {
                path: std::sync::Arc::new(bez_path),
                fill: None,
                stroke: if stroke_width > 0.0 {
                    Some((level_color, stroke_width))
                } else {
                    None
                },
                line_cap: 0,
                line_join: 0,
                dash_pattern: None,
                dash_offset: 0.0,
                fill_gradient: None,
                stroke_gradient: None,
            });
        }
    }

    paths
}

impl Timeline {
    fn resolve_initial_field_color_scale(
        &self,
        parent_label: Option<&str>,
        parsed: &PlotActorProps,
        time_ms: u64,
        data_range: Option<[f64; 2]>,
    ) -> Option<ResolvedColorScale> {
        let parent_cfg = parent_label
            .and_then(|p| self.world.get_id(p))
            .map(|pid| self.own_color_scale_config(pid, time_ms))
            .unwrap_or_default();
        let palette = parsed.color_scale.palette.clone().or(parent_cfg.palette)?;
        let domain_spec =
            parsed.color_scale.domain.or(parent_cfg.domain).unwrap_or(ColorDomainSpec::Auto);
        let out_of_range = parsed
            .color_scale
            .out_of_range
            .or(parent_cfg.out_of_range)
            .unwrap_or(OutOfRangePolicy::Clamp);
        let is_diverging = palette.is_diverging();
        let domain = resolve_domain(domain_spec, data_range, is_diverging);
        Some(ResolvedColorScale {
            palette,
            domain,
            out_of_range,
            is_diverging,
        })
    }

    /// Build the sampled paths for a VectorField/Heatmap/ContourSet and their
    /// frame-time `ProceduralPlot` when the declaration carries a func.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_field_plot_paths(
        &self,
        is_vector_field: bool,
        is_heatmap: bool,
        is_contour_set: bool,
        label: &str,
        parent_label: Option<&str>,
        props: &[crate::ast::Property],
        parsed: &PlotActorProps,
        size: [f32; 2],
        time_ms: f64,
        plot_params: &[(String, f64)],
    ) -> (Vec<VelloPath>, Option<ProceduralPlot>) {
        let has_x_domain = props.iter().any(|p| p.name == "x_domain");
        let has_y_domain = props.iter().any(|p| p.name == "y_domain");
        let has_size = props.iter().any(|p| p.name == "size" || p.name == "radius");

        let mut x_domain = parsed.x_domain;
        let mut y_domain = parsed.y_domain;
        let mut full_size = [size[0] as f64 * 2.0, size[1] as f64 * 2.0];
        let mut padding = [0.0; 4];

        if let Some(parent) = parent_label
            && let Some(frame) = self.coordinate_frame_for(parent)
        {
            if !has_x_domain {
                x_domain = frame.x_domain;
            }
            if !has_y_domain {
                y_domain = frame.y_domain;
            }
            padding = frame.padding;
            if !has_size && let Some(host_size) = self.graph_host_full_size(parent) {
                full_size = host_size;
            }
        }

        let func = &parsed.func;
        let mut vello_paths = vec![];
        if is_vector_field {
            let mut eval_env = self.build_eval_env(time_ms as u64);
            if let Some((args, body, captures)) = func.as_ref() {
                let mut scaled_density = parsed.density.max(2.0).round() as usize;
                let mut _max_depth = 0usize;
                let mut _tolerance = 0.0f64;
                self.build_quality.scale_plot_params(
                    &mut _tolerance,
                    &mut _max_depth,
                    &mut scaled_density,
                );
                let grid = scaled_density.max(2);
                let source = FuncSource::Compiled(
                    args.clone(),
                    Box::new((**body).clone()),
                    captures.clone(),
                );
                let data_range = sample_vector_field_data_range(
                    &mut eval_env,
                    &source,
                    x_domain,
                    y_domain,
                    grid,
                );
                let scale = self.resolve_initial_field_color_scale(
                    parent_label,
                    parsed,
                    time_ms as u64,
                    data_range,
                );
                vello_paths = build_vector_field_paths_with_scale(
                    &mut eval_env,
                    &source,
                    x_domain,
                    y_domain,
                    full_size,
                    grid,
                    parsed.stroke_color,
                    parsed.stroke_width,
                    scale.as_ref(),
                );
            }
        } else if is_heatmap {
            let eval_env = self.build_eval_env(time_ms as u64);
            if let Some((args, body, captures)) = func.as_ref() {
                let mut scaled_res = parsed.resolution.max(2.0).round() as usize;
                let mut _max_depth = 0usize;
                let mut _tolerance = 0.0f64;
                self.build_quality.scale_plot_params(
                    &mut _tolerance,
                    &mut _max_depth,
                    &mut scaled_res,
                );
                let res = scaled_res.max(2);
                let source = FuncSource::Compiled(
                    args.clone(),
                    Box::new((**body).clone()),
                    captures.clone(),
                );
                let (values, min_val, max_val) = sample_heatmap_grid_values_readonly(
                    &eval_env, &source, x_domain, y_domain, res,
                );
                let data_range = (min_val <= max_val).then_some([min_val, max_val]);
                let scale = self.resolve_initial_field_color_scale(
                    parent_label,
                    parsed,
                    time_ms as u64,
                    data_range,
                );
                vello_paths = heatmap_paths_from_grid(
                    &values,
                    min_val,
                    max_val,
                    res,
                    full_size,
                    parsed.color,
                    scale.as_ref(),
                );
            }
        } else if is_contour_set {
            let mut eval_env = self.build_eval_env(time_ms as u64);
            if let Some((args, body, captures)) = func.as_ref() {
                let mut scaled_res = parsed.resolution.max(2.0).round() as usize;
                let mut _max_depth = 0usize;
                let mut _tolerance = 0.0f64;
                self.build_quality.scale_plot_params(
                    &mut _tolerance,
                    &mut _max_depth,
                    &mut scaled_res,
                );
                let res = scaled_res.max(2);
                let source = FuncSource::Compiled(
                    args.clone(),
                    Box::new((**body).clone()),
                    captures.clone(),
                );
                let data_range = sample_contour_data_range(&parsed.levels);
                let scale = self.resolve_initial_field_color_scale(
                    parent_label,
                    parsed,
                    time_ms as u64,
                    data_range,
                );
                vello_paths = build_contour_set_paths_with_scale(
                    &mut eval_env,
                    &source,
                    &parsed.levels,
                    x_domain,
                    y_domain,
                    full_size,
                    res,
                    parsed.stroke_color,
                    parsed.stroke_width,
                    scale.as_ref(),
                );
            }
        }

        let mut procedural_plot = None;
        if (is_vector_field || is_heatmap || is_contour_set)
            && let Some((args, body, captures)) = func.as_ref()
        {
            let plot_type = if is_vector_field {
                crate::timeline::plot::ProceduralPlotKind::VectorField
            } else if is_heatmap {
                crate::timeline::plot::ProceduralPlotKind::Heatmap
            } else {
                crate::timeline::plot::ProceduralPlotKind::ContourSet
            };
            let param_names: Vec<String> = plot_params.iter().map(|(n, _)| n.clone()).collect();

            procedural_plot = Some(ProceduralPlot {
                plot_type,
                kind: parsed.kind,
                func_args: args.clone(),
                func_body: (**body).clone(),
                actor_label: label.to_string(),
                param_names,
                p_x_domain: x_domain,
                p_y_domain: y_domain,
                p_size: [full_size[0] * 0.5, full_size[1] * 0.5],
                padding,
                t_domain: parsed.t_domain,
                has_authored_t_domain: false,
                tolerance: parsed.tolerance,
                max_depth: parsed.max_depth as usize,
                resolution: parsed.resolution as usize,
                density: parsed.density as usize,
                levels: parsed.levels.clone(),
                stroke_width: parsed.stroke_width,
                stroke_color: parsed.stroke_color,
                fill_color: parsed.color,
                params: plot_params.to_vec(),
                extra_captures: captures.clone(),
            });
        }

        (vello_paths, procedural_plot)
    }
}

#[cfg(test)]
mod fast_field_tests {
    use super::*;
    use crate::ast::Expr;
    use crate::timeline::env::CapturedEnv;
    use crate::timeline::modifier_runtime::ir::compile_expr;
    use crate::timeline::plot::color_palettes::ColorPalette;

    fn source_for(expr: Expr) -> FuncSource {
        FuncSource::Compiled(
            vec!["x".to_string(), "y".to_string()],
            Box::new(compile_expr(&expr).expect("compile field body")),
            CapturedEnv::default(),
        )
    }

    #[test]
    fn heatmap_constant_fields_are_visible_and_respect_color_alpha() {
        for value in [-7.0, 0.0, 1.0] {
            let paths = build_heatmap_paths(
                &mut Environment::new(),
                &source_for(Expr::Num(value)),
                [-1.0, 1.0],
                [-1.0, 1.0],
                [100.0, 100.0],
                2,
                [1.0, 0.0, 0.0, 0.8],
            );
            assert_eq!(paths.len(), 4);
            assert!(
                paths
                    .iter()
                    .all(|path| { path.fill == Some(peniko::Color::from_rgba8(255, 0, 0, 102)) })
            );
        }
    }

    #[test]
    fn heatmap_missing_samples_stay_transparent() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let paths = build_heatmap_paths(
                &mut Environment::new(),
                &source_for(Expr::Num(value)),
                [-1.0, 1.0],
                [-1.0, 1.0],
                [100.0, 100.0],
                2,
                [1.0, 0.0, 0.0, 1.0],
            );
            assert!(
                paths
                    .iter()
                    .all(|path| { path.fill == Some(peniko::Color::from_rgba8(255, 0, 0, 0)) })
            );
        }
    }

    #[test]
    fn heatmap_invalid_cells_do_not_change_the_finite_color_range() {
        for (invalid, finite, expected_alpha) in [
            (f64::INFINITY, Expr::Ident("x".into()), [0, 0, 255]),
            (f64::NAN, Expr::Num(1.0), [127, 0, 127]),
        ] {
            let body = Expr::Conditional(
                Box::new(Expr::Binary(
                    Box::new(Expr::Ident("x".into())),
                    crate::ast::BinaryOp::Eq,
                    Box::new(Expr::Num(0.0)),
                )),
                Box::new(Expr::Num(invalid)),
                Box::new(finite),
            );
            let paths = build_heatmap_paths(
                &mut Environment::new(),
                &source_for(body),
                [-1.5, 1.5],
                [-1.5, 1.5],
                [100.0, 100.0],
                3,
                [1.0, 0.0, 0.0, 1.0],
            );
            assert_eq!(paths.len(), 9);
            for (index, path) in paths.iter().enumerate() {
                assert_eq!(
                    path.fill,
                    Some(peniko::Color::from_rgba8(255, 0, 0, expected_alpha[index % 3]))
                );
            }
        }
    }

    #[test]
    fn heatmap_normalization_preserves_small_and_extreme_ranges() {
        for (min, max) in [(0.0, 1.0), (0.0, 1e-100), (-f64::MAX, f64::MAX)] {
            assert_eq!(heatmap_intensity(min, min, max), 0.0);
            assert_eq!(heatmap_intensity(max, min, max), 1.0);
            let midpoint = min * 0.5 + max * 0.5;
            assert!((heatmap_intensity(midpoint, min, max) - 0.5).abs() < 1e-12);
            assert_eq!(heatmap_intensity(f64::NAN, min, max), 0.0);
            assert_eq!(heatmap_intensity(f64::INFINITY, min, max), 0.0);
        }
    }

    #[test]
    fn fast_vector_field_matches_generic_evaluator() {
        let source = source_for(Expr::Tuple(vec![
            Expr::Binary(
                Box::new(Expr::Ident("x".to_string())),
                crate::ast::BinaryOp::Add,
                Box::new(Expr::Ident("y".to_string())),
            ),
            Expr::Binary(
                Box::new(Expr::Ident("x".to_string())),
                crate::ast::BinaryOp::Sub,
                Box::new(Expr::Ident("y".to_string())),
            ),
        ]));
        let env = Environment::new();
        let mut fast = FastVectorField::compile(&source, &env).expect("fast vector field");
        let mut slow_env = env.clone();
        for (x, y) in [(0.0, 0.0), (1.5, -2.0), (-3.25, 4.5)] {
            let fast_value = fast.eval(x, y);
            let slow_value = eval_vec2_field_source(&source, &mut slow_env, x, y);
            assert_eq!(fast_value, slow_value);
        }
    }

    #[test]
    fn fast_scalar_field_matches_generic_evaluator() {
        let source = source_for(Expr::Binary(
            Box::new(Expr::Ident("x".to_string())),
            crate::ast::BinaryOp::Mul,
            Box::new(Expr::Ident("y".to_string())),
        ));
        let env = Environment::new();
        let mut fast = FastScalarField::compile(&source, &env).expect("fast scalar field");
        let mut slow_env = env.clone();
        for (x, y) in [(0.0, 0.0), (1.5, -2.0), (-3.25, 4.5)] {
            let fast_value = fast.eval(x, y);
            let slow_value = eval_scalar_field_source(&source, &mut slow_env, x, y);
            assert_eq!(fast_value, slow_value);
        }
    }

    #[test]
    fn heatmap_raster_quadrant_orientation_matches_cell_paths_exactly() {
        use kurbo::Shape as _;

        // Asymmetric field: func(x, y) = x + 10 * y on [0, 2] × [0, 2] (2×2 grid).
        // Cell centers:
        //   (xi=0, yi=0): (0.5, 0.5) -> 5.5   => screen bottom-left  (x<0, y>0) => raster (row=1, col=0)
        //   (xi=1, yi=0): (1.5, 0.5) -> 6.5   => screen bottom-right (x>0, y>0) => raster (row=1, col=1)
        //   (xi=0, yi=1): (0.5, 1.5) -> 15.5  => screen top-left     (x<0, y<0) => raster (row=0, col=0)
        //   (xi=1, yi=1): (1.5, 1.5) -> 16.5  => screen top-right    (x>0, y<0) => raster (row=0, col=1)
        let expr = Expr::Binary(
            Box::new(Expr::Ident("x".to_string())),
            crate::ast::BinaryOp::Add,
            Box::new(Expr::Binary(
                Box::new(Expr::Num(10.0)),
                crate::ast::BinaryOp::Mul,
                Box::new(Expr::Ident("y".to_string())),
            )),
        );
        let source = source_for(expr);
        let scale = ResolvedColorScale {
            palette: ColorPalette::from_name("viridis").expect("viridis"),
            domain: [5.5, 16.5],
            out_of_range: OutOfRangePolicy::Clamp,
            is_diverging: false,
        };

        let mut env = Environment::new();
        let paths = build_heatmap_paths_with_scale(
            &mut env,
            &source,
            [0.0, 2.0],
            [0.0, 2.0],
            [200.0, 120.0],
            2,
            [1.0, 1.0, 1.0, 0.85],
            Some(&scale),
        );
        let (image, rect) = build_heatmap_raster_with_scale(
            &env,
            &source,
            [0.0, 2.0],
            [0.0, 2.0],
            [200.0, 120.0],
            2,
            [1.0, 1.0, 1.0, 0.85],
            Some(&scale),
        );

        assert_eq!(rect, kurbo::Rect::new(-100.0, -60.0, 100.0, 60.0));
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(paths.len(), 4);

        let raw = image.data.as_ref();
        for vp in &paths {
            let bbox = vp.path.bounding_box();
            let col = usize::from(bbox.center().x > 0.0);
            let row = usize::from(bbox.center().y > 0.0);
            let idx = (row * 2 + col) * 4;
            let expected = vp.fill.expect("cell fill").to_rgba8();
            assert_eq!(
                &raw[idx..idx + 4],
                &[expected.r, expected.g, expected.b, expected.a],
                "mismatch at quadrant (row={row}, col={col}) bbox={bbox:?}"
            );
        }
        // Verify all 4 quadrants produced distinct RGBA colors so row/col swaps cannot alias.
        let q00 = &raw[0..4];
        let q01 = &raw[4..8];
        let q10 = &raw[8..12];
        let q11 = &raw[12..16];
        assert_ne!(q00, q01);
        assert_ne!(q00, q10);
        assert_ne!(q01, q10);
        assert_ne!(q10, q11);
    }
}
