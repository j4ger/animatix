//! `Colorbar` annotation primitive synchronized with a scientific color scale.

use std::sync::Arc;

use kurbo::{BezPath, Point, Rect, Shape};
use peniko::Color;

use crate::ast::{Expr, InlineItem, Modifier, Property};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::primitives::{EvaluateCtx, Primitive, RenderCommand, TextCompileCtx};
use crate::renderer::error::RenderError;
use crate::renderer::text::{TextCompileRequest, TextStyle};
use crate::renderer::types::{GradientExtend, GradientShape, GradientSpace, GradientSpec};
use crate::timeline::plot::{
    ColorDomainSpec, ColorScaleTracks, OutOfRangePolicy, ResolvedColorScale,
    format_axis_tick_label, parse_color_domain_expr, parse_palette_expr, resolve_domain,
};
use crate::timeline::property_track::{PropertyTrack, TrackAccessor};
use crate::timeline::{SceneDimensions, VelloPath};

const DEFAULT_VERTICAL_HALF_SIZE: [f32; 2] = [12.0, 110.0];
const DEFAULT_HORIZONTAL_HALF_SIZE: [f32; 2] = [110.0, 12.0];
const DEFAULT_FONT_SIZE: f32 = 12.0;
const DEFAULT_TICK_COUNT: u32 = 5;
const GRADIENT_STOP_SAMPLES: usize = 32;

/// The `Colorbar` primitive.
pub struct ColorbarPrimitive;

/// Singleton instance of `ColorbarPrimitive`.
pub const COLORBAR: ColorbarPrimitive = ColorbarPrimitive;

/// Orientation of a [`ColorbarPrimitive`] strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorbarOrientation {
    #[default]
    Vertical,
    Horizontal,
}

impl ColorbarOrientation {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vertical" | "v" => Some(Self::Vertical),
            "horizontal" | "h" => Some(Self::Horizontal),
            _ => None,
        }
    }
}

fn nice_step(rough: f64) -> f64 {
    if rough <= 0.0 || !rough.is_finite() {
        return 1.0;
    }
    let exp = rough.log10().floor();
    let pow10 = 10.0_f64.powf(exp);
    let frac = rough / pow10;
    let nice = if frac < 1.5 {
        1.0
    } else if frac < 3.0 {
        2.0
    } else if frac < 7.0 {
        5.0
    } else {
        10.0
    };
    nice * pow10
}

/// Compute major tick values for a `Colorbar` over `domain = [min, max]`.
///
/// On diverging scales whose domain includes zero (`min <= 0.0 && max >= 0.0`),
/// `0.0` is always guaranteed to be present in the returned sorted tick list.
pub fn compute_colorbar_ticks(domain: [f64; 2], tick_count: usize, is_diverging: bool) -> Vec<f64> {
    let [min, max] = domain;
    if !min.is_finite() || !max.is_finite() {
        return vec![0.0, 1.0];
    }
    let span = max - min;
    if span.abs() <= f64::EPSILON {
        return vec![min];
    }
    let target_intervals = tick_count.max(2).saturating_sub(1) as f64;
    let step = nice_step(span / target_intervals);
    let tol = span * 1e-9;

    let mut ticks = Vec::new();
    if step > 0.0 && step.is_finite() {
        let start_idx = (min / step).ceil() as i64;
        let end_idx = (max / step).floor() as i64;
        if end_idx >= start_idx && (end_idx - start_idx) <= 64 {
            for i in start_idx..=end_idx {
                let raw = i as f64 * step;
                let v = if raw.abs() < step * 1e-6 { 0.0 } else { raw };
                if v >= min - tol && v <= max + tol {
                    ticks.push(v.clamp(min, max));
                }
            }
        }
    }

    if ticks.len() < 2 {
        ticks.clear();
        let n = tick_count.max(2);
        let denom = (n - 1) as f64;
        for i in 0..n {
            let v = min + span * (i as f64 / denom);
            ticks.push(if v.abs() < tol { 0.0 } else { v });
        }
    }

    // Guarantee 0.0 on diverging scales that cross or touch zero.
    if is_diverging && min <= 0.0 && max >= 0.0 {
        let has_zero = ticks.iter().any(|&v| v.abs() <= span * 1e-6);
        if !has_zero {
            ticks.push(0.0);
        }
    }

    ticks.sort_by(|a, b| a.total_cmp(b));
    ticks.dedup_by(|a, b| (*a - *b).abs() <= span * 1e-6);
    ticks
}

fn compile_colorbar_text(
    text_ctx: &mut TextCompileCtx,
    text: &str,
    font_size: f32,
    color: [f32; 4],
) -> Result<Arc<[crate::renderer::types::TextPath]>, RenderError> {
    let style = TextStyle {
        color,
        ..TextStyle::new(crate::renderer::text::DEFAULT_FONT_FAMILY, font_size)
    };
    let request = TextCompileRequest {
        palette: text_ctx.text_compiler.highlight_palette.as_ref(),
        max_width: 0.0,
        ..TextCompileRequest::new(crate::renderer::text::TextKind::Text, text, style)
    };
    text_ctx.text_compiler.compile_request(&request, text_ctx.font_context)
}

fn text_bounds(paths: &[crate::renderer::types::TextPath]) -> Option<(f64, f64, f64, f64)> {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for text_path in paths {
        let bounds = text_path.path.bounding_box();
        min_x = min_x.min(bounds.x0);
        max_x = max_x.max(bounds.x1);
        min_y = min_y.min(bounds.y0);
        max_y = max_y.max(bounds.y1);
    }
    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        Some((min_x, min_y, max_x, max_y))
    } else {
        None
    }
}

fn label_color_for_background(background: [f32; 4]) -> [f32; 4] {
    let luminance = 0.299 * background[0] + 0.587 * background[1] + 0.114 * background[2];
    if luminance > 0.5 {
        [0.08, 0.1, 0.13, 1.0]
    } else {
        [0.94, 0.95, 1.0, 1.0]
    }
}

fn tagged_string_opt(ctx: &EvaluateCtx, key: &'static str, time_ms: u64) -> Option<String> {
    match ctx
        .read_property_value(crate::timeline::property_registry::ActorField::Tagged(key), time_ms)
    {
        Some(
            crate::timeline::property_engine::PropertyValue::String(v)
            | crate::timeline::property_engine::PropertyValue::Enum(v),
        ) => Some(v),
        _ => None,
    }
}

fn tagged_f32_opt(ctx: &EvaluateCtx, key: &'static str, time_ms: u64) -> Option<f32> {
    match ctx
        .read_property_value(crate::timeline::property_registry::ActorField::Tagged(key), time_ms)
    {
        Some(crate::timeline::property_engine::PropertyValue::F32(v)) => Some(v),
        _ => None,
    }
}

fn tagged_u32_opt(ctx: &EvaluateCtx, key: &'static str, time_ms: u64) -> Option<u32> {
    match ctx
        .read_property_value(crate::timeline::property_registry::ActorField::Tagged(key), time_ms)
    {
        Some(crate::timeline::property_engine::PropertyValue::U32(v)) => Some(v),
        Some(crate::timeline::property_engine::PropertyValue::F32(v)) if v >= 0.0 => Some(v as u32),
        _ => None,
    }
}

fn tagged_color_opt(ctx: &EvaluateCtx, key: &'static str, time_ms: u64) -> Option<[f32; 4]> {
    match ctx
        .read_property_value(crate::timeline::property_registry::ActorField::Tagged(key), time_ms)
    {
        Some(crate::timeline::property_engine::PropertyValue::Color(c))
        | Some(crate::timeline::property_engine::PropertyValue::Vec4(c)) => Some(c),
        _ => None,
    }
}

struct ParsedColorbarLayout {
    orientation: ColorbarOrientation,
    explicit_size: Option<[f32; 2]>,
    at: [f32; 2],
    opacity: Option<f32>,
    scale_tracks: ColorScaleTracks,
}

fn write_colorbar_field(
    timeline: &mut crate::timeline::Timeline,
    track_id: crate::timeline::EntityId,
    field: crate::timeline::property_registry::ActorField,
    val: crate::timeline::property_engine::PropertyValue,
    time_ms_u64: u64,
    diagnostics: &mut Vec<Diagnostic>,
) {
    std::sync::Arc::make_mut(&mut timeline.world).write_property_field(
        track_id,
        field,
        val,
        time_ms_u64,
        time_ms_u64,
        crate::easing::Easing::Linear,
        diagnostics,
    );
}

fn seed_colorbar_defaults(
    timeline: &mut crate::timeline::Timeline,
    track_id: crate::timeline::EntityId,
    time_ms_u64: u64,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let defaults = [
        (
            crate::timeline::property_registry::ActorField::CalloutTarget,
            crate::timeline::property_engine::PropertyValue::String(String::new()),
        ),
        (
            crate::timeline::property_registry::ActorField::Tagged("orientation"),
            crate::timeline::property_engine::PropertyValue::Enum("vertical".to_string()),
        ),
        (
            crate::timeline::property_registry::ActorField::Tagged("legend_title"),
            crate::timeline::property_engine::PropertyValue::String(String::new()),
        ),
        (
            crate::timeline::property_registry::ActorField::Tagged("unit"),
            crate::timeline::property_engine::PropertyValue::String(String::new()),
        ),
        (
            crate::timeline::property_registry::ActorField::Tagged("tick_count"),
            crate::timeline::property_engine::PropertyValue::U32(DEFAULT_TICK_COUNT),
        ),
        (
            crate::timeline::property_registry::ActorField::Tagged("legend_font_size"),
            crate::timeline::property_engine::PropertyValue::F32(DEFAULT_FONT_SIZE),
        ),
    ];
    for (field, val) in defaults {
        std::sync::Arc::make_mut(&mut timeline.world).write_property_field(
            track_id,
            field,
            val,
            time_ms_u64,
            time_ms_u64,
            crate::easing::Easing::Linear,
            diagnostics,
        );
    }
}

fn parse_colorbar_orientation(
    expr: &Expr,
    eval_env: &crate::timeline::Environment,
    subject: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<(ColorbarOrientation, &'static str)> {
    let raw = match expr {
        Expr::Str(s) | Expr::Ident(s) => Some(s.clone()),
        _ => match crate::timeline::evaluate_expr(expr, eval_env) {
            Ok(crate::timeline::Value::Str(s)) => Some(s),
            _ => None,
        },
    };
    if let Some(raw_str) = raw
        && let Some(parsed) = ColorbarOrientation::parse(&raw_str)
    {
        let canonical = match parsed {
            ColorbarOrientation::Vertical => "vertical",
            ColorbarOrientation::Horizontal => "horizontal",
        };
        return Some((parsed, canonical));
    }
    diagnostics.push(
        Diagnostic::warning(
            DiagnosticCode::InvalidPropertyValue,
            DiagnosticPhase::Build,
            format!(
                "Invalid orientation on \'{subject}\'; expected \"vertical\" or \"horizontal\"."
            ),
        )
        .with_subject(subject),
    );
    None
}

fn apply_colorbar_props(
    timeline: &mut crate::timeline::Timeline,
    track_id: crate::timeline::EntityId,
    label: &str,
    props: &[Property],
    eval_env: &crate::timeline::Environment,
    time_ms_u64: u64,
    diagnostics: &mut Vec<Diagnostic>,
) -> ParsedColorbarLayout {
    let mut orientation = ColorbarOrientation::Vertical;
    let mut explicit_size: Option<[f32; 2]> = None;
    let mut at = [0.0f32, 0.0f32];
    let mut opacity: Option<f32> = None;
    let mut scale_tracks = ColorScaleTracks::default();

    for prop in props {
        let subject = format!("{label}.{}", prop.name);
        match prop.name.as_str() {
            "target" => {
                let target_str = crate::timeline::lookup::parse_actor_ref_literal(&prop.value)
                    .or_else(|| match crate::timeline::evaluate_expr(&prop.value, eval_env) {
                        Ok(crate::timeline::Value::Str(s)) => Some(s),
                        _ => None,
                    });
                if let Some(target) = target_str {
                    write_colorbar_field(
                        timeline,
                        track_id,
                        crate::timeline::property_registry::ActorField::CalloutTarget,
                        crate::timeline::property_engine::PropertyValue::String(target),
                        time_ms_u64,
                        diagnostics,
                    );
                }
            },
            "orientation" => {
                if let Some((parsed, canonical)) =
                    parse_colorbar_orientation(&prop.value, eval_env, &subject, diagnostics)
                {
                    orientation = parsed;
                    write_colorbar_field(
                        timeline,
                        track_id,
                        crate::timeline::property_registry::ActorField::Tagged("orientation"),
                        crate::timeline::property_engine::PropertyValue::Enum(
                            canonical.to_string(),
                        ),
                        time_ms_u64,
                        diagnostics,
                    );
                }
            },
            "title" => {
                if let Some(pv) = crate::timeline::property_engine::parse_property_value(
                    crate::timeline::property_registry::ValueType::String,
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &subject,
                ) {
                    write_colorbar_field(
                        timeline,
                        track_id,
                        crate::timeline::property_registry::ActorField::Tagged("legend_title"),
                        pv,
                        time_ms_u64,
                        diagnostics,
                    );
                }
            },
            "unit" => {
                if let Some(pv) = crate::timeline::property_engine::parse_property_value(
                    crate::timeline::property_registry::ValueType::String,
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &subject,
                ) {
                    write_colorbar_field(
                        timeline,
                        track_id,
                        crate::timeline::property_registry::ActorField::Tagged("unit"),
                        pv,
                        time_ms_u64,
                        diagnostics,
                    );
                }
            },
            "tick_count" => {
                if let Ok(crate::timeline::Value::Num(n)) =
                    crate::timeline::evaluate_expr(&prop.value, eval_env)
                {
                    let count = (n.round().max(2.0)) as u32;
                    write_colorbar_field(
                        timeline,
                        track_id,
                        crate::timeline::property_registry::ActorField::Tagged("tick_count"),
                        crate::timeline::property_engine::PropertyValue::U32(count),
                        time_ms_u64,
                        diagnostics,
                    );
                }
            },
            "font_size" => {
                if let Ok(crate::timeline::Value::Num(n)) =
                    crate::timeline::evaluate_expr(&prop.value, eval_env)
                {
                    write_colorbar_field(
                        timeline,
                        track_id,
                        crate::timeline::property_registry::ActorField::Tagged("legend_font_size"),
                        crate::timeline::property_engine::PropertyValue::F32((n as f32).max(1.0)),
                        time_ms_u64,
                        diagnostics,
                    );
                }
            },
            "label_color" if !matches!(&prop.value, Expr::Ident(name) if name == "auto") => {
                if let Some(pv) = crate::timeline::property_engine::parse_property_value(
                    crate::timeline::property_registry::ValueType::Color,
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &subject,
                ) {
                    std::sync::Arc::make_mut(&mut timeline.world).write_property_field(
                        track_id,
                        crate::timeline::property_registry::ActorField::Tagged(
                            "legend_label_color",
                        ),
                        pv,
                        time_ms_u64,
                        time_ms_u64,
                        crate::easing::Easing::Linear,
                        diagnostics,
                    );
                }
            },
            "palette" => {
                if let Some(palette) =
                    parse_palette_expr(&prop.value, eval_env, diagnostics, &subject)
                {
                    let mut track = PropertyTrack::new(palette.clone());
                    track.add_keyframe(time_ms_u64, palette, crate::easing::Easing::Linear);
                    scale_tracks.palette = Some(track);
                }
            },
            "color_domain" => {
                if let Some(domain) =
                    parse_color_domain_expr(&prop.value, eval_env, diagnostics, &subject)
                {
                    let mut track = PropertyTrack::new(domain);
                    track.add_keyframe(time_ms_u64, domain, crate::easing::Easing::Linear);
                    scale_tracks.domain = Some(track);
                }
            },
            "size" => {
                if let Ok(crate::timeline::Value::Vec2([w, h])) =
                    crate::timeline::evaluate_expr(&prop.value, eval_env)
                {
                    explicit_size = Some([(w as f32 * 0.5).max(1.0), (h as f32 * 0.5).max(1.0)]);
                }
            },
            "at" | "position" => {
                if let Ok(crate::timeline::Value::Vec2([x, y])) =
                    crate::timeline::evaluate_expr(&prop.value, eval_env)
                {
                    at = [x as f32, y as f32];
                }
            },
            "opacity" => {
                if let Ok(crate::timeline::Value::Num(n)) =
                    crate::timeline::evaluate_expr(&prop.value, eval_env)
                {
                    opacity = Some((n as f32).clamp(0.0, 1.0));
                }
            },
            _ => {},
        }
    }

    ParsedColorbarLayout {
        orientation,
        explicit_size,
        at,
        opacity,
        scale_tracks,
    }
}

/// Custom build logic for `Colorbar` actors.
#[allow(clippy::too_many_arguments)]
pub fn build_extra_colorbar(
    timeline: &mut crate::timeline::Timeline,
    label: &str,
    _ty: &'static str,
    props: &[Property],
    _modifiers: &[Modifier],
    _children: &[InlineItem],
    time_ms: f64,
    parent_label: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), Vec<Diagnostic>> {
    let time_ms_u64 = time_ms as u64;
    let eval_env = timeline.build_eval_env(time_ms_u64);
    let track_id = std::sync::Arc::make_mut(&mut timeline.world).spawn(label, "Colorbar");
    std::sync::Arc::make_mut(&mut timeline.world).set_first_seen(track_id, time_ms_u64);
    if let Some(parent) = parent_label
        && let Some(parent_id) = timeline.world.get_id(parent)
    {
        std::sync::Arc::make_mut(&mut timeline.world).hierarchy.get_mut(track_id).parent =
            Some(parent_id);
    }

    seed_colorbar_defaults(timeline, track_id, time_ms_u64, diagnostics);
    let ParsedColorbarLayout {
        orientation,
        explicit_size,
        mut at,
        opacity,
        scale_tracks,
    } = apply_colorbar_props(timeline, track_id, label, props, &eval_env, time_ms_u64, diagnostics);

    if scale_tracks.has_any() {
        std::sync::Arc::make_mut(&mut timeline.world)
            .ensure_plot_payload(track_id)
            .color_scale = Some(Box::new(scale_tracks));
    }

    let half_size = explicit_size.unwrap_or(match orientation {
        ColorbarOrientation::Vertical => DEFAULT_VERTICAL_HALF_SIZE,
        ColorbarOrientation::Horizontal => DEFAULT_HORIZONTAL_HALF_SIZE,
    });
    std::sync::Arc::make_mut(&mut timeline.world)
        .geometry_mut(track_id)
        .size
        .ensure(half_size)
        .add_keyframe(time_ms_u64, half_size, crate::easing::Easing::Linear);

    if let Some((binding, bound_pos)) = timeline.resolve_declaration_position_binding(
        label,
        props,
        &eval_env,
        time_ms_u64,
        diagnostics,
    ) {
        let geometry = std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(track_id);
        geometry
            .position_binding
            .ensure(crate::timeline::PositionBinding::Absolute)
            .add_keyframe(time_ms_u64, binding, crate::easing::Easing::Linear);
        geometry
            .placement_mode
            .ensure(crate::timeline::PlacementMode::LayoutManaged)
            .add_keyframe(
                time_ms_u64,
                crate::timeline::PlacementMode::Manual,
                crate::easing::Easing::Linear,
            );
        if let Some(bound_pos) = bound_pos {
            at = bound_pos;
        }
    }
    std::sync::Arc::make_mut(&mut timeline.world)
        .geometry_mut(track_id)
        .position
        .ensure([0.0, 0.0])
        .add_keyframe(time_ms_u64, at, crate::easing::Easing::Linear);

    if let Some(op) = opacity {
        std::sync::Arc::make_mut(&mut timeline.world)
            .style_mut(track_id)
            .opacity
            .ensure(1.0)
            .add_keyframe(time_ms_u64, op, crate::easing::Easing::Linear);
    }

    Ok(())
}

/// Resolve the live [`ResolvedColorScale`] that a `Colorbar` should render at `ctx.time_ms`.
pub(crate) fn resolve_colorbar_scale(ctx: &EvaluateCtx) -> ResolvedColorScale {
    let target = ctx
        .geometry
        .extras()
        .map(|e| e.callout_target.get(ctx.time_ms, String::new()))
        .unwrap_or_default();

    let target_scale = if !target.is_empty() {
        ctx.target_resolver.and_then(|r| r.target_color_scale(&target, ctx.time_ms))
    } else {
        None
    };

    let own_cfg = ctx
        .world
        .and_then(|w| w.plot_payload(ctx.id))
        .and_then(|p| p.color_scale.as_deref())
        .map(|tracks| tracks.evaluate(ctx.time_ms))
        .unwrap_or_default();

    if let Some(mut resolved) = target_scale {
        if let Some(palette) = own_cfg.palette {
            resolved.is_diverging = palette.is_diverging();
            resolved.palette = palette;
        }
        if let Some(domain_spec) = own_cfg.domain {
            resolved.domain =
                resolve_domain(domain_spec, Some(resolved.domain), resolved.is_diverging);
        }
        return resolved;
    }

    let palette = own_cfg.palette.unwrap_or_default();
    let is_diverging = palette.is_diverging();
    let domain_spec = own_cfg.domain.unwrap_or(ColorDomainSpec::Auto);
    let domain = resolve_domain(domain_spec, None, is_diverging);
    ResolvedColorScale {
        palette,
        domain,
        out_of_range: OutOfRangePolicy::Clamp,
        is_diverging,
    }
}

/// Evaluate draw commands for a `Colorbar` actor.
pub fn evaluate_colorbar(
    ctx: &EvaluateCtx,
    mut text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let orientation = tagged_string_opt(ctx, "orientation", ctx.time_ms)
        .as_deref()
        .and_then(ColorbarOrientation::parse)
        .unwrap_or(ColorbarOrientation::Vertical);
    let title = tagged_string_opt(ctx, "legend_title", ctx.time_ms).unwrap_or_default();
    let unit = tagged_string_opt(ctx, "unit", ctx.time_ms).unwrap_or_default();
    let tick_count = tagged_u32_opt(ctx, "tick_count", ctx.time_ms)
        .unwrap_or(DEFAULT_TICK_COUNT)
        .max(2) as usize;
    let font_size = tagged_f32_opt(ctx, "legend_font_size", ctx.time_ms)
        .unwrap_or(DEFAULT_FONT_SIZE)
        .max(1.0);
    let label_color = tagged_color_opt(ctx, "legend_label_color", ctx.time_ms)
        .unwrap_or_else(|| label_color_for_background(ctx.background_color));

    let default_half = match orientation {
        ColorbarOrientation::Vertical => DEFAULT_VERTICAL_HALF_SIZE,
        ColorbarOrientation::Horizontal => DEFAULT_HORIZONTAL_HALF_SIZE,
    };
    let half = ctx.geometry.size.get(ctx.time_ms, default_half);
    let hw = f64::from(half[0].max(1.0));
    let hh = f64::from(half[1].max(1.0));
    let bar_w = hw * 2.0;
    let bar_h = hh * 2.0;

    let scale = resolve_colorbar_scale(ctx);
    let ticks = compute_colorbar_ticks(scale.domain, tick_count, scale.is_diverging);

    let gradient_angle = match orientation {
        // 0deg points upward: offset 0.0 (min) at bottom, offset 1.0 (max) at top.
        ColorbarOrientation::Vertical => 0.0,
        // 90deg points right: offset 0.0 (min) at left, offset 1.0 (max) at right.
        ColorbarOrientation::Horizontal => 90.0,
    };
    let gradient = GradientSpec {
        shape: GradientShape::Linear {
            angle: gradient_angle,
        },
        stops: scale.palette.gradient_stops(GRADIENT_STOP_SAMPLES),
        extend: GradientExtend::Pad,
        space: GradientSpace::Oklab,
    };

    let border_rgba = Color::from_rgba8(
        (label_color[0] * 255.0) as u8,
        (label_color[1] * 255.0) as u8,
        (label_color[2] * 255.0) as u8,
        ((label_color[3] * 0.65) * 255.0) as u8,
    );
    let tick_rgba = Color::from_rgba8(
        (label_color[0] * 255.0) as u8,
        (label_color[1] * 255.0) as u8,
        (label_color[2] * 255.0) as u8,
        (label_color[3] * 255.0) as u8,
    );

    let bar_rect = Rect::new(-hw, -hh, hw, hh);
    let mut paths = vec![VelloPath {
        path: Arc::new(bar_rect.to_path(0.1)),
        fill: Some(Color::WHITE),
        stroke: Some((border_rgba, 1.0)),
        line_cap: 0,
        line_join: 0,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: Some(Box::new(gradient)),
        stroke_gradient: None,
    }];

    let [min, max] = scale.domain;
    let span = max - min;
    let tick_len = 5.0;
    let label_gap = 4.0;
    let mut tick_path = BezPath::new();
    let mut commands = Vec::new();

    for &tick_val in &ticks {
        let u = if span.abs() <= f64::EPSILON {
            0.5
        } else {
            ((tick_val - min) / span).clamp(0.0, 1.0)
        };
        let label_str = format_axis_tick_label(tick_val);
        match orientation {
            ColorbarOrientation::Vertical => {
                let y = hh - u * bar_h;
                tick_path.move_to(Point::new(hw, y));
                tick_path.line_to(Point::new(hw + tick_len, y));
                if let Some(tctx) = text_ctx.as_deref_mut()
                    && let Ok(glyphs) =
                        compile_colorbar_text(tctx, &label_str, font_size, label_color)
                    && let Some((min_x, min_y, _, max_y)) = text_bounds(&glyphs)
                {
                    let mid_y = (min_y + max_y) * 0.5;
                    let translated: Vec<_> = glyphs
                        .iter()
                        .map(|tp| {
                            let mut p = tp.clone();
                            p.translate((hw + tick_len + label_gap - min_x, y - mid_y));
                            p
                        })
                        .collect();
                    commands.push(RenderCommand::Text {
                        paths: Arc::from(translated.into_boxed_slice()),
                        fill_gradient: None,
                        clip_path: None,
                        tint_color: None,
                        hardware_layout: None,
                    });
                }
            },
            ColorbarOrientation::Horizontal => {
                let x = -hw + u * bar_w;
                tick_path.move_to(Point::new(x, hh));
                tick_path.line_to(Point::new(x, hh + tick_len));
                if let Some(tctx) = text_ctx.as_deref_mut()
                    && let Ok(glyphs) =
                        compile_colorbar_text(tctx, &label_str, font_size, label_color)
                    && let Some((min_x, min_y, max_x, _)) = text_bounds(&glyphs)
                {
                    let mid_x = (min_x + max_x) * 0.5;
                    let translated: Vec<_> = glyphs
                        .iter()
                        .map(|tp| {
                            let mut p = tp.clone();
                            p.translate((x - mid_x, hh + tick_len + label_gap - min_y));
                            p
                        })
                        .collect();
                    commands.push(RenderCommand::Text {
                        paths: Arc::from(translated.into_boxed_slice()),
                        fill_gradient: None,
                        clip_path: None,
                        tint_color: None,
                        hardware_layout: None,
                    });
                }
            },
        }
    }

    if !tick_path.elements().is_empty() {
        paths.push(VelloPath {
            path: Arc::new(tick_path),
            fill: None,
            stroke: Some((tick_rgba, 1.0)),
            line_cap: 0,
            line_join: 0,
            dash_pattern: None,
            dash_offset: 0.0,
            fill_gradient: None,
            stroke_gradient: None,
        });
    }

    let mut all_commands = vec![RenderCommand::Paths { paths }];
    all_commands.extend(commands);

    let heading = match (title.is_empty(), unit.is_empty()) {
        (false, false) => Some(format!("{title} ({unit})")),
        (false, true) => Some(title),
        (true, false) => Some(unit),
        (true, true) => None,
    };
    if let Some(heading_text) = heading
        && let Some(tctx) = text_ctx
        && let Ok(glyphs) = compile_colorbar_text(tctx, &heading_text, font_size + 1.0, label_color)
        && let Some((min_x, _, max_x, max_y)) = text_bounds(&glyphs)
    {
        let mid_x = (min_x + max_x) * 0.5;
        let translated: Vec<_> = glyphs
            .iter()
            .map(|tp| {
                let mut p = tp.clone();
                p.translate((-mid_x, -hh - 8.0 - max_y));
                p
            })
            .collect();
        all_commands.push(RenderCommand::Text {
            paths: Arc::from(translated.into_boxed_slice()),
            fill_gradient: None,
            clip_path: None,
            tint_color: None,
            hardware_layout: None,
        });
    }

    Ok(Some(all_commands))
}

impl Primitive for ColorbarPrimitive {
    fn type_name(&self) -> &str {
        "Colorbar"
    }

    fn evaluate(
        &self,
        ctx: &EvaluateCtx,
        text_ctx: Option<&mut TextCompileCtx>,
    ) -> Result<Option<Vec<RenderCommand>>, RenderError> {
        evaluate_colorbar(ctx, text_ctx)
    }

    fn default_props(&self, _scene: &SceneDimensions) -> Vec<Property> {
        vec![
            Property::new("at", Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(100.0)])),
            Property::new("orientation", Expr::Str("vertical".to_string())),
            Property::new("tick_count", Expr::Num(f64::from(DEFAULT_TICK_COUNT))),
        ]
    }

    fn handle_assignment(
        &self,
        property: &str,
        value: &Expr,
        ctx: &mut crate::primitives::AssignmentCtx,
        env: &crate::timeline::Environment,
        diagnostics: &mut Vec<Diagnostic>,
        subject: &str,
    ) -> bool {
        if crate::primitives::plot_assignment::handle_color_scale_assignment(
            property,
            value,
            ctx,
            env,
            diagnostics,
            subject,
        ) {
            return true;
        }
        if property == "target" {
            let target_str =
                crate::timeline::lookup::parse_actor_ref_literal(value).or_else(|| {
                    match crate::timeline::evaluate_expr(value, env) {
                        Ok(crate::timeline::Value::Str(s)) => Some(s),
                        _ => None,
                    }
                });
            if let Some(target) = target_str
                && let Some(geometry) = ctx.geometry.as_deref_mut()
            {
                let track = geometry.extras_mut().callout_target.ensure(String::new());
                if ctx.t_end_ms > ctx.t_start_ms {
                    let prev = track.evaluate(ctx.t_start_ms);
                    track.add_keyframe(ctx.t_start_ms, prev, crate::easing::Easing::Linear);
                }
                track.add_keyframe(ctx.t_end_ms, target, ctx.easing);
            }
            return true;
        }
        false
    }
}
