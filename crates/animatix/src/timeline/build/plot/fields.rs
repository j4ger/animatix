//! Scalar/vector field sampling and the VectorField, Heatmap and ContourSet
//! path and raster builders.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use smallvec::SmallVec;

use super::PlotActorProps;
use super::field_eval::{
    FastScalarField, FastVectorField, eval_fast_scalar_grid_rows, eval_scalar_field_source,
    eval_vec2_field_source, math_to_screen, sample_contour_data_range,
};
use super::*;
use crate::timeline::evolve::BakedSeries;
use crate::timeline::plot::{
    ColorDomainSpec, FuncSource, OutOfRangePolicy, ProceduralPlot, ResolvedColorScale,
    resolve_domain,
};

const SCALAR_GRID_CACHE_CAP: usize = 32;

#[derive(Debug)]
struct SampledScalarGrid {
    values: Vec<f64>,
    min_val: f64,
    max_val: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ScalarGridCacheKey {
    plan_fingerprint: Vec<u64>,
    x_domain_bits: [u64; 2],
    y_domain_bits: [u64; 2],
    resolution: usize,
}

struct ScalarGridCacheEntry {
    stamp: u64,
    key: ScalarGridCacheKey,
    grid: Arc<SampledScalarGrid>,
    /// Keep referenced `BakedSeries` backing buffers alive while cached so
    /// pointer-based `content_identity()` keys can never suffer ABA reuse.
    _pinned_series: Vec<Arc<BakedSeries>>,
}

static SCALAR_GRID_CACHE: OnceLock<Mutex<Vec<ScalarGridCacheEntry>>> = OnceLock::new();
static SCALAR_GRID_STAMP: AtomicU64 = AtomicU64::new(1);

fn scalar_grid_cache() -> &'static Mutex<Vec<ScalarGridCacheEntry>> {
    SCALAR_GRID_CACHE.get_or_init(|| Mutex::new(Vec::with_capacity(SCALAR_GRID_CACHE_CAP)))
}

fn build_scalar_grid_cache_key(
    field: &FastScalarField,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    resolution: usize,
) -> (ScalarGridCacheKey, Vec<Arc<BakedSeries>>) {
    let mut plan_fingerprint = Vec::with_capacity(64);
    let mut pinned = Vec::new();
    field.append_fingerprint(&mut plan_fingerprint, &mut pinned);
    let key = ScalarGridCacheKey {
        plan_fingerprint,
        x_domain_bits: x_domain.map(f64::to_bits),
        y_domain_bits: y_domain.map(f64::to_bits),
        resolution,
    };
    (key, pinned)
}

fn lookup_cached_scalar_grid(key: &ScalarGridCacheKey) -> Option<Arc<SampledScalarGrid>> {
    let mut guard = scalar_grid_cache().lock().ok()?;
    let entry = guard.iter_mut().find(|e| e.key == *key)?;
    entry.stamp = SCALAR_GRID_STAMP.fetch_add(1, Ordering::Relaxed);
    Some(Arc::clone(&entry.grid))
}

fn store_cached_scalar_grid(
    key: ScalarGridCacheKey,
    grid: &Arc<SampledScalarGrid>,
    pinned_series: Vec<Arc<BakedSeries>>,
) {
    let Ok(mut guard) = scalar_grid_cache().lock() else {
        return;
    };
    let stamp = SCALAR_GRID_STAMP.fetch_add(1, Ordering::Relaxed);
    if let Some(existing) = guard.iter_mut().find(|e| e.key == key) {
        existing.stamp = stamp;
        existing.grid = Arc::clone(grid);
        existing._pinned_series = pinned_series;
        return;
    }
    let entry = ScalarGridCacheEntry {
        stamp,
        key,
        grid: Arc::clone(grid),
        _pinned_series: pinned_series,
    };
    if guard.len() >= SCALAR_GRID_CACHE_CAP {
        if let Some((evict_idx, _)) =
            guard.iter().enumerate().min_by_key(|(_, existing)| existing.stamp)
        {
            guard[evict_idx] = entry;
        }
    } else {
        guard.push(entry);
    }
}

fn rgba_to_peniko(rgba: [f32; 4], alpha_mul: f32) -> peniko::Color {
    let a = (rgba[3] * alpha_mul).clamp(0.0, 1.0);
    peniko::Color::from_rgba8(
        (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (a * 255.0).round() as u8,
    )
}

fn sample_heatmap_grid_values_readonly(
    env: &Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    res: usize,
) -> Arc<SampledScalarGrid> {
    if let Some(mut fast_plan) = FastScalarField::compile(source, env) {
        let (key, pinned) = build_scalar_grid_cache_key(&fast_plan, x_domain, y_domain, res);
        if let Some(cached) = lookup_cached_scalar_grid(&key) {
            return cached;
        }
        let res = res.clamp(2, 4096);
        let cell_count = res.checked_mul(res).unwrap_or(0);
        let x_step = (x_domain[1] - x_domain[0]) / res as f64;
        let y_step = (y_domain[1] - y_domain[0]) / res as f64;
        let mut values = vec![0.0_f64; cell_count];
        let (min_val, max_val) = eval_fast_scalar_grid_rows(
            &mut fast_plan,
            x_domain,
            y_domain,
            x_step,
            y_step,
            res,
            &mut values,
        );
        let grid = Arc::new(SampledScalarGrid {
            values,
            min_val,
            max_val,
        });
        store_cached_scalar_grid(key, &grid, pinned);
        return grid;
    }

    let res = res.clamp(2, 4096);
    let cell_count = res.checked_mul(res).unwrap_or(0);
    let mut values = vec![0.0_f64; cell_count];
    let mut min_val = f64::MAX;
    let mut max_val = f64::MIN;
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
    if min_val > max_val {
        min_val = 0.0;
        max_val = 0.0;
    }
    Arc::new(SampledScalarGrid {
        values,
        min_val,
        max_val,
    })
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
    crate::timeline::utils::disable_eval_cache();
    for yi in 0..res {
        let math_y = y_domain[0] + (yi as f64 + 0.5) * y_step;
        let row_base = yi * res;
        for xi in 0..res {
            let math_x = x_domain[0] + (xi as f64 + 0.5) * x_step;
            let val = eval_scalar_field_source(source, env, math_x, math_y);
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

/// Sample a `grid × grid` vector field once, returning the row-major vectors
/// and the finite `[min_mag, max_mag]` magnitude range.
fn sample_vector_field_grid(
    env: &mut Environment,
    source: &FuncSource,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    grid: usize,
) -> (Vec<[f64; 2]>, Option<[f64; 2]>) {
    let dx_domain = x_domain[1] - x_domain[0];
    let dy_domain = y_domain[1] - y_domain[0];
    let mut vectors = Vec::with_capacity(grid * grid);
    let mut min_mag = f64::INFINITY;
    let mut max_mag = f64::NEG_INFINITY;
    let mut fast = FastVectorField::compile(source, env);

    if let Some(ref mut field) = fast {
        let mut scratch4 = SmallVec::<[[f64; 4]; 32]>::new();
        for yi in 0..grid {
            let y_frac = (yi as f64 + 0.5) / grid as f64;
            let math_y = y_domain[0] + y_frac * dy_domain;
            let ys = [math_y; 4];
            let mut xi = 0;
            while xi + 4 <= grid {
                let xs = [
                    x_domain[0] + ((xi as f64 + 0.5) / grid as f64) * dx_domain,
                    x_domain[0] + (((xi + 1) as f64 + 0.5) / grid as f64) * dx_domain,
                    x_domain[0] + (((xi + 2) as f64 + 0.5) / grid as f64) * dx_domain,
                    x_domain[0] + (((xi + 3) as f64 + 0.5) / grid as f64) * dx_domain,
                ];
                let batch = field.eval_batch4(xs, ys, &mut scratch4);
                for v in batch {
                    let mag = (v[0] * v[0] + v[1] * v[1]).sqrt();
                    if mag.is_finite() {
                        min_mag = min_mag.min(mag);
                        max_mag = max_mag.max(mag);
                    }
                    vectors.push(v);
                }
                xi += 4;
            }
            while xi < grid {
                let x_frac = (xi as f64 + 0.5) / grid as f64;
                let math_x = x_domain[0] + x_frac * dx_domain;
                let v = field.eval(math_x, math_y);
                let mag = (v[0] * v[0] + v[1] * v[1]).sqrt();
                if mag.is_finite() {
                    min_mag = min_mag.min(mag);
                    max_mag = max_mag.max(mag);
                }
                vectors.push(v);
                xi += 1;
            }
        }
    } else {
        for yi in 0..grid {
            let y_frac = (yi as f64 + 0.5) / grid as f64;
            let math_y = y_domain[0] + y_frac * dy_domain;
            for xi in 0..grid {
                let x_frac = (xi as f64 + 0.5) / grid as f64;
                let math_x = x_domain[0] + x_frac * dx_domain;
                let v = eval_vec2_field_source(source, env, math_x, math_y);
                let mag = (v[0] * v[0] + v[1] * v[1]).sqrt();
                if mag.is_finite() {
                    min_mag = min_mag.min(mag);
                    max_mag = max_mag.max(mag);
                }
                vectors.push(v);
            }
        }
    }

    let range = (min_mag.is_finite() && max_mag.is_finite()).then_some([min_mag, max_mag]);
    (vectors, range)
}

#[allow(clippy::too_many_arguments)]
fn vector_field_paths_from_grid(
    vectors: &[[f64; 2]],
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

    if let Some(scale) = color_scale {
        let mut paths = Vec::with_capacity(density * density);
        for yi in 0..density {
            let y_frac = (yi as f64 + 0.5) / density as f64;
            let math_y = y_domain[0] + y_frac * dy_domain;
            let row_base = yi * density;
            for xi in 0..density {
                let x_frac = (xi as f64 + 0.5) / density as f64;
                let math_x = x_domain[0] + x_frac * dx_domain;
                let [dx, dy] = vectors[row_base + xi];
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
        let y_frac = (yi as f64 + 0.5) / density as f64;
        let math_y = y_domain[0] + y_frac * dy_domain;
        let row_base = yi * density;
        for xi in 0..density {
            let x_frac = (xi as f64 + 0.5) / density as f64;
            let math_x = x_domain[0] + x_frac * dx_domain;
            let [dx, dy] = vectors[row_base + xi];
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
    let (vectors, _) = sample_vector_field_grid(env, source, x_domain, y_domain, density);
    vector_field_paths_from_grid(
        &vectors,
        x_domain,
        y_domain,
        full_size,
        density,
        stroke_color,
        stroke_width,
        color_scale,
    )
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
    let grid = sample_heatmap_grid_values_readonly(env, source, x_domain, y_domain, res);
    heatmap_paths_from_grid(
        &grid.values,
        grid.min_val,
        grid.max_val,
        res,
        full_size,
        color,
        color_scale,
    )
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
    let mut vello_paths = Vec::with_capacity(res.checked_mul(res).unwrap_or(0));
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

            // Overlap internal cell boundaries by a sub-pixel epsilon so Vello
            // analytical AA coverage does not leak dark background grid hairlines,
            // while keeping outer plot borders exact.
            let opaque = fill.components[3] >= 0.999;
            let pad_l = if opaque && xi > 0 { 0.55 } else { 0.0 };
            let pad_r = if opaque && xi + 1 < res { 0.55 } else { 0.0 };
            let pad_t = if opaque && yi + 1 < res { 0.55 } else { 0.0 };
            let pad_b = if opaque && yi > 0 { 0.55 } else { 0.0 };
            let sx0 = -(full_size[0] / 2.0) + full_size[0] * xi as f64 / res as f64 - pad_l;
            let sx1 = -(full_size[0] / 2.0) + full_size[0] * (xi as f64 + 1.0) / res as f64 + pad_r;
            let sy0 = (full_size[1] / 2.0) - full_size[1] * (yi as f64 + 1.0) / res as f64 - pad_t;
            let sy1 = (full_size[1] / 2.0) - full_size[1] * yi as f64 / res as f64 + pad_b;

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
    let res = resolution.clamp(2, 4096);
    let grid = sample_heatmap_grid_values_readonly(env, source, x_domain, y_domain, res);

    let byte_len = res.checked_mul(res).and_then(|n| n.checked_mul(4)).unwrap_or(0);
    let mut pixels = vec![0u8; byte_len];
    let cr = (color[0] * 255.0) as u8;
    let cg = (color[1] * 255.0) as u8;
    let cb = (color[2] * 255.0) as u8;
    let alpha_mul = color[3].clamp(0.0, 1.0);
    let color_lut = color_scale.map(|scale| scale.build_rgba8_lut(alpha_mul));

    for yi in 0..res {
        let row = res - 1 - yi;
        for xi in 0..res {
            let val = grid.values[yi * res + xi];
            let rgba = if let Some(lut) = &color_lut {
                let Some(mapped) = lut.map_value_rgba8(val) else {
                    continue;
                };
                mapped
            } else {
                let normalized = heatmap_intensity(val, grid.min_val, grid.max_val);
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

#[inline]
fn contour_edge_point(
    p0: (f64, f64, f64),
    p1: (f64, f64, f64),
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    full_size: [f64; 2],
) -> kurbo::Point {
    let (x0, y0, v0) = p0;
    let (x1, y1, v1) = p1;
    let t = if (v1 - v0).abs() <= f64::EPSILON {
        0.5
    } else {
        (-v0 / (v1 - v0)).clamp(0.0, 1.0)
    };
    let x = x0 + (x1 - x0) * t;
    let y = y0 + (y1 - y0) * t;
    let (sx, sy) = math_to_screen(x, y, x_domain, y_domain, full_size);
    kurbo::Point::new(sx, sy)
}

fn extract_contour_level_from_grid(
    grid: &SampledScalarGrid,
    level: f64,
    res: usize,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    full_size: [f64; 2],
) -> kurbo::BezPath {
    let mut path = kurbo::BezPath::new();
    if !level.is_finite()
        || res < 2
        || (grid.min_val <= grid.max_val && (level < grid.min_val || level > grid.max_val))
    {
        return path;
    }

    let x_step = (x_domain[1] - x_domain[0]) / res as f64;
    let y_step = (y_domain[1] - y_domain[0]) / res as f64;
    let cells = res - 1;

    for yi in 0..cells {
        let y0 = y_domain[0] + (yi as f64 + 0.5) * y_step;
        let y1 = y0 + y_step;
        let row0 = yi * res;
        let row1 = (yi + 1) * res;
        for xi in 0..cells {
            let x0 = x_domain[0] + (xi as f64 + 0.5) * x_step;
            let x1 = x0 + x_step;

            let v_bl = grid.values[row0 + xi] - level;
            let v_br = grid.values[row0 + xi + 1] - level;
            let v_tr = grid.values[row1 + xi + 1] - level;
            let v_tl = grid.values[row1 + xi] - level;

            if !(v_bl.is_finite() && v_br.is_finite() && v_tr.is_finite() && v_tl.is_finite()) {
                continue;
            }

            let bl_in = v_bl >= 0.0;
            let br_in = v_br >= 0.0;
            let tr_in = v_tr >= 0.0;
            let tl_in = v_tl >= 0.0;

            let bl = (x0, y0, v_bl);
            let br = (x1, y0, v_br);
            let tr = (x1, y1, v_tr);
            let tl = (x0, y1, v_tl);

            let mut intersections = SmallVec::<[(u8, kurbo::Point); 4]>::new();
            if bl_in != br_in {
                intersections.push((0, contour_edge_point(bl, br, x_domain, y_domain, full_size)));
            }
            if br_in != tr_in {
                intersections.push((1, contour_edge_point(br, tr, x_domain, y_domain, full_size)));
            }
            if tr_in != tl_in {
                intersections.push((2, contour_edge_point(tr, tl, x_domain, y_domain, full_size)));
            }
            if tl_in != bl_in {
                intersections.push((3, contour_edge_point(tl, bl, x_domain, y_domain, full_size)));
            }

            match intersections.len() {
                2 => {
                    path.move_to(intersections[0].1);
                    path.line_to(intersections[1].1);
                },
                4 if bl_in == tr_in && br_in == tl_in => {
                    let center_positive = 0.25 * (v_bl + v_br + v_tr + v_tl) >= 0.0;
                    let edge = |idx: u8| {
                        intersections
                            .iter()
                            .find(|(edge_idx, _)| *edge_idx == idx)
                            .map(|(_, pt)| *pt)
                    };
                    let (first_pair, second_pair) = if center_positive == bl_in {
                        ((0, 3), (1, 2))
                    } else {
                        ((0, 1), (2, 3))
                    };
                    if let (Some(a), Some(b)) = (edge(first_pair.0), edge(first_pair.1)) {
                        path.move_to(a);
                        path.line_to(b);
                    }
                    if let (Some(a), Some(b)) = (edge(second_pair.0), edge(second_pair.1)) {
                        path.move_to(a);
                        path.line_to(b);
                    }
                },
                _ => {},
            }
        }
    }

    path
}

/// Trace one stroked contour per level by sampling the scalar field once
/// (sharing cached `Arc<SampledScalarGrid>` with `Heatmap` when plan, domain,
/// and resolution match) and extracting level sets directly from the grid.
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
    let res = resolution.max(2);
    let grid = sample_heatmap_grid_values_readonly(env, source, x_domain, y_domain, res);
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

        let bez_path =
            extract_contour_level_from_grid(&grid, level, res, x_domain, y_domain, full_size);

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
        allow_parent_palette: bool,
    ) -> Option<ResolvedColorScale> {
        let parent_cfg = parent_label
            .and_then(|p| self.world.get_id(p))
            .map(|pid| self.own_color_scale_config(pid, time_ms))
            .unwrap_or_default();
        let palette = parsed
            .color_scale
            .palette
            .clone()
            .or_else(|| allow_parent_palette.then_some(parent_cfg.palette).flatten())?;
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
        let has_authored_stroke =
            props.iter().any(|p| matches!(p.name.as_str(), "stroke" | "stroke_color"));
        let allow_parent_palette = !((is_contour_set || is_vector_field) && has_authored_stroke);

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
                    std::sync::Arc::clone(body),
                    captures.clone(),
                );
                let (vectors, data_range) =
                    sample_vector_field_grid(&mut eval_env, &source, x_domain, y_domain, grid);
                let scale = self.resolve_initial_field_color_scale(
                    parent_label,
                    parsed,
                    time_ms as u64,
                    data_range,
                    allow_parent_palette,
                );
                vello_paths = vector_field_paths_from_grid(
                    &vectors,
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
                    std::sync::Arc::clone(body),
                    captures.clone(),
                );
                let grid = sample_heatmap_grid_values_readonly(
                    &eval_env, &source, x_domain, y_domain, res,
                );
                let data_range =
                    (grid.min_val <= grid.max_val).then_some([grid.min_val, grid.max_val]);
                let scale = self.resolve_initial_field_color_scale(
                    parent_label,
                    parsed,
                    time_ms as u64,
                    data_range,
                    allow_parent_palette,
                );
                vello_paths = heatmap_paths_from_grid(
                    &grid.values,
                    grid.min_val,
                    grid.max_val,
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
                    std::sync::Arc::clone(body),
                    captures.clone(),
                );
                let data_range = sample_contour_data_range(&parsed.levels);
                let scale = self.resolve_initial_field_color_scale(
                    parent_label,
                    parsed,
                    time_ms as u64,
                    data_range,
                    allow_parent_palette,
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
                has_authored_stroke,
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
    use std::collections::HashMap;

    use super::*;
    use crate::ast::{Expr, Stmt};
    use crate::test_support::parse;
    use crate::timeline::builtins::standard_environment;
    use crate::timeline::env::CapturedEnv;
    use crate::timeline::evolve::{BakedData, BakedTrackState};
    use crate::timeline::plot::color_palettes::ColorPalette;

    fn source_for(expr: Expr) -> FuncSource {
        FuncSource::Compiled(
            vec!["x".to_string(), "y".to_string()],
            std::sync::Arc::new(expr),
            CapturedEnv::default(),
        )
    }

    fn parse_field_source(src: &str) -> FuncSource {
        let wrapped = format!("let __x = {src}\n");
        let stmts = parse(&wrapped);
        let Some(Stmt::LetDecl { value, .. }) = stmts.into_iter().next() else {
            panic!("expected LetDecl");
        };
        source_for(value)
    }

    fn parse_fn_value(src: &str) -> (String, Value) {
        let stmts = parse(src);
        let (name, params, return_type, body) = crate::timeline::fn_eval::collect_user_fns(&stmts)
            .into_iter()
            .next()
            .expect("expected user fn");
        let val = Value::UserFn {
            name: name.clone(),
            params: Arc::new(params),
            return_type,
            body: Arc::new(body),
            function_context: None,
            definition_path: None,
            component_scope: None,
        };
        (name, val)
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
    fn vector_field_user_fn_baked_series_matches_slow_and_single_pass_equivalence() {
        let mut env = standard_environment();
        let mut signals = HashMap::new();
        signals.insert(
            "swirl".to_string(),
            BakedTrackState::Baked(BakedSeries {
                start_s: 0.0,
                end_s: 2.0,
                sample_rate_hz: 2.0,
                data: BakedData::Number(Arc::from([0.5_f64, 1.0, 1.5, 2.0, 2.5])),
            }),
        );
        env.baked_signals = Some(Arc::new(signals));

        let (fn_name, fn_val) = parse_fn_value(
            "fn flow(u, v) {\n    let s = swirl(abs(u))\n    return (-v * s, u * s + 0.25)\n}\n",
        );
        env.set(&fn_name, fn_val);

        let source = parse_field_source("flow(x, y)");
        let mut fast = FastVectorField::compile(&source, &env)
            .expect("UserFn + BakedSeries Vec2 field should compile via FastScalarPlan");
        let mut slow_env = env.clone();
        for (x, y) in [(-1.25, 0.5), (0.0, 0.0), (0.75, -1.5), (1.6, 0.9)] {
            let fast_v = fast.eval(x, y);
            let slow_v = eval_vec2_field_source(&source, &mut slow_env, x, y);
            assert!((fast_v[0] - slow_v[0]).abs() < 1e-12);
            assert!((fast_v[1] - slow_v[1]).abs() < 1e-12);
        }

        // Vec3-returning expression must be rejected by the `.z` guard so it stays on the slow path.
        let vec3_source = parse_field_source("(x, y, x + y)");
        assert!(FastVectorField::compile(&vec3_source, &env).is_none());

        // Single-pass grid sampling must produce identical range & paths as two-pass sampling.
        let x_domain = [-2.0, 2.0];
        let y_domain = [-2.0, 2.0];
        let full_size = [200.0, 200.0];
        let density = 6;
        let (vectors, range) =
            sample_vector_field_grid(&mut env.clone(), &source, x_domain, y_domain, density);
        let expected_range = super::super::field_eval::sample_vector_field_data_range(
            &mut env.clone(),
            &source,
            x_domain,
            y_domain,
            density,
        );
        assert_eq!(range, expected_range);

        let scale = ResolvedColorScale {
            palette: ColorPalette::from_name("viridis").expect("viridis"),
            domain: range.expect("finite range"),
            out_of_range: OutOfRangePolicy::Clamp,
            is_diverging: false,
        };
        let single_pass = vector_field_paths_from_grid(
            &vectors,
            x_domain,
            y_domain,
            full_size,
            density,
            [1.0, 1.0, 1.0, 0.9],
            2.0,
            Some(&scale),
        );
        let direct = build_vector_field_paths_with_scale(
            &mut env,
            &source,
            x_domain,
            y_domain,
            full_size,
            density,
            [1.0, 1.0, 1.0, 0.9],
            2.0,
            Some(&scale),
        );
        assert_eq!(single_pass.len(), direct.len());
        for (a, b) in single_pass.iter().zip(direct.iter()) {
            assert_eq!(a.stroke, b.stroke);
            assert_eq!(a.path.elements(), b.path.elements());
        }
    }

    #[test]
    fn contour_set_user_fn_baked_series_and_shared_scalar_grid_cache_with_heatmap() {
        let mut env = standard_environment();
        let mut signals = HashMap::new();
        signals.insert(
            "gain".to_string(),
            BakedTrackState::Baked(BakedSeries {
                start_s: 0.0,
                end_s: 2.0,
                sample_rate_hz: 2.0,
                data: BakedData::Number(Arc::from([1.0_f64, 1.25, 1.5, 1.75, 2.0])),
            }),
        );
        env.baked_signals = Some(Arc::new(signals));

        let (fn_name, fn_val) = parse_fn_value(
            "fn potential(u, v) {\n    let g = gain(abs(u))\n    return (u * u + v * v) * g\n}\n",
        );
        env.set(&fn_name, fn_val);

        let source = parse_field_source("potential(x, y)");
        let x_domain = [-2.0, 2.0];
        let y_domain = [-2.0, 2.0];
        let full_size = [200.0, 200.0];
        let res = 16;

        // Heatmap populates SCALAR_GRID_CACHE; subsequent lookup & ContourSet share the exact Arc.
        let _ = build_heatmap_raster_with_scale(
            &env,
            &source,
            x_domain,
            y_domain,
            full_size,
            res,
            [1.0, 1.0, 1.0, 1.0],
            None,
        );
        let grid_after_heatmap =
            sample_heatmap_grid_values_readonly(&env, &source, x_domain, y_domain, res);
        let grid_second =
            sample_heatmap_grid_values_readonly(&env, &source, x_domain, y_domain, res);
        assert!(
            Arc::ptr_eq(&grid_after_heatmap, &grid_second),
            "Heatmap and ContourSet with identical plan/domain/resolution must share Arc<SampledScalarGrid>"
        );

        let different_res =
            sample_heatmap_grid_values_readonly(&env, &source, x_domain, y_domain, res + 2);
        assert!(!Arc::ptr_eq(&grid_after_heatmap, &different_res));

        let levels = [0.5, 2.0, 4.0, 999.0];
        let contours = build_contour_set_paths_with_scale(
            &mut env,
            &source,
            &levels,
            x_domain,
            y_domain,
            full_size,
            res,
            [1.0, 1.0, 1.0, 1.0],
            1.5,
            None,
        );
        // First 3 levels intersect the field; 999.0 is outside [min_val, max_val] and skipped.
        assert_eq!(contours.len(), 3);
        assert!(contours.iter().all(|vp| !vp.path.elements().is_empty()));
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
