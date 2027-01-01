//! Annotation family evaluation and build systems (Callout, Connector, Legend).

use std::sync::Arc;

use peniko::Color;

use crate::primitives::build_arrow_path;
use crate::primitives::connector::{
    build_connector_path, build_curved_connector_path, resolve_connector_endpoint_local,
    route_connector,
};
use crate::primitives::evaluate_text_paths_with_content;
use crate::primitives::{EvaluateCtx, RenderCommand, TextCompileCtx, sample_shape_style};
use crate::renderer::error::RenderError;
use crate::renderer::text::TextKind;
use crate::timeline::animation_track::{ConnectorEndpoint, ConnectorRouting};
use crate::timeline::callout_geometry::{derive_callout_geometry, place_direction};
use crate::timeline::{TrackAccessor, Value, VelloPath};

pub use crate::primitives::colorbar::{build_extra_colorbar, evaluate_colorbar};
pub use crate::primitives::legend::{build_extra_legend, evaluate_legend};

// ── Callout evaluation ───────────────────────────────────────────────────────

/// Evaluate draw commands for a `Callout` actor.
pub fn evaluate_callout(
    ctx: &EvaluateCtx,
    text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let geometry = ctx.geometry;
    let shape = ctx.shape.expect("callout has shape");
    let geom = derive_callout_geometry(
        geometry,
        shape,
        ctx.time_ms,
        ctx.target_resolver,
        ctx.scene_dimensions,
    );
    let mut from = geom.from;
    let mut to = geom.to;
    let mut head_size = shape.head_size.get(ctx.time_ms, 10.0);

    let target_name = geometry
        .extras()
        .map(|e| e.callout_target.get(ctx.time_ms, String::new()))
        .unwrap_or_default();
    if !target_name.is_empty() && ctx.target_resolver.is_none() {
        tracing::debug!(
            "callout '{}': target actor '{}' not found in timeline",
            ctx.label,
            target_name
        );
    } else if !target_name.is_empty() && !geom.is_targeted {
        return Ok(None);
    }

    if let Some(overrides) = ctx.overrides {
        if let Some(Value::Vec2(f)) = overrides.get("from") {
            from = [f[0] as f32, f[1] as f32];
        }
        if let Some(Value::Vec2(t)) = overrides.get("to") {
            to = [t[0] as f32, t[1] as f32];
        }
        if let Some(Value::Num(n)) = overrides.get("head_size") {
            head_size = *n as f32;
        }
    }
    let path = build_arrow_path(from, to, head_size);

    let style = sample_shape_style(ctx.style, ctx.caps, ctx.time_ms, ctx.overrides);

    let arrow_vello = VelloPath {
        path: Arc::new(path),
        fill: Some(Color::from_rgba8(
            (style.stroke_color[0] * 255.0) as u8,
            (style.stroke_color[1] * 255.0) as u8,
            (style.stroke_color[2] * 255.0) as u8,
            (style.stroke_color[3] * 255.0) as u8,
        )),
        stroke: crate::timeline::shapes::shape_stroke(style.stroke_color, style.stroke_width)
            .or_else(|| {
                Some((
                    Color::from_rgba8(
                        (style.stroke_color[0] * 255.0) as u8,
                        (style.stroke_color[1] * 255.0) as u8,
                        (style.stroke_color[2] * 255.0) as u8,
                        (style.stroke_color[3] * 255.0) as u8,
                    ),
                    1.0,
                ))
            }),
        line_cap: 0,
        line_join: 0,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: None,
        stroke_gradient: None,
    };

    let mut commands = vec![RenderCommand::Paths {
        paths: vec![arrow_vello],
    }];
    crate::primitives::styling::stamp_stroke_decoration(&mut commands, ctx);

    let label_override = match ctx.overrides.and_then(|values| values.get("label")) {
        Some(Value::Str(value)) => Some(value.as_str()),
        Some(value) => {
            tracing::debug!("Callout label override is not text: {value:?}");
            None
        },
        None => None,
    };
    let has_label = label_override.map_or_else(
        || {
            ctx.text
                .is_some_and(|text| !text.text_content.get(ctx.time_ms, String::new()).is_empty())
        },
        |label| !label.is_empty(),
    );
    let override_label_at = ctx.overrides.and_then(|overrides| match overrides.get("label_at") {
        Some(Value::Vec2(la)) => Some([la[0] as f32, la[1] as f32]),
        _ => None,
    });
    let explicit_label_at = override_label_at.or_else(|| {
        geometry
            .extras()
            .and_then(|e| e.label_at.as_ref())
            .map(|track| track.evaluate(ctx.time_ms))
    });

    let has_label_slot = geometry.extras().is_some_and(|e| e.has_label_slot);
    if has_label
        && !has_label_slot
        && let Some(text_ctx) = text_ctx
    {
        let (paths, _) =
            evaluate_text_paths_with_content(ctx, text_ctx, TextKind::Text, 24.0, label_override)?;
        let text_half = paths
            .iter()
            .map(|tp| tp.bounds)
            .reduce(|a, b| a.union(b))
            .map(|rect| [(rect.width() * 0.5) as f32, (rect.height() * 0.5) as f32])
            .unwrap_or([0.0, 12.0]);
        let [offset_x, offset_y] =
            resolve_callout_label_anchor(explicit_label_at, &geom, from, to, text_half);

        let translated_paths: Vec<crate::renderer::types::TextPath> = paths
            .iter()
            .map(|tp| {
                let mut p = tp.clone();
                p.translate((offset_x, offset_y));
                p
            })
            .collect();

        if !translated_paths.is_empty() {
            commands.push(RenderCommand::Text {
                paths: Arc::from(translated_paths.into_boxed_slice()),
                fill_gradient: None,
                clip_path: None,
                tint_color: None,
                hardware_layout: None,
            });
        }
    }

    Ok(Some(commands))
}

/// Compute the local anchor point `[x, y]` for a `Callout` label (string or `@label` slot).
pub(crate) fn resolve_callout_label_anchor(
    explicit_label_at: Option<[f32; 2]>,
    geom: &crate::timeline::callout_geometry::CalloutGeometry,
    from: [f32; 2],
    to: [f32; 2],
    text_half: [f32; 2],
) -> [f64; 2] {
    if let Some(label_at) = explicit_label_at {
        [(to[0] + label_at[0]) as f64, (to[1] + label_at[1]) as f64]
    } else if geom.is_targeted {
        let dir = place_direction(geom.place);
        [
            (from[0] + dir[0] * (text_half[0] + 10.0)) as f64,
            (from[1] + dir[1] * (text_half[1] + 10.0)) as f64,
        ]
    } else {
        [(to[0]) as f64, (to[1] + 50.0) as f64]
    }
}

/// Compute the local anchor point `[x, y]` for a `Brace` label (string or `@label` slot).
pub(crate) fn resolve_brace_label_anchor(
    tip: [f32; 2],
    normal: [f32; 2],
    standoff: f32,
) -> [f64; 2] {
    [
        (tip[0] + normal[0] * standoff) as f64,
        (tip[1] + normal[1] * standoff) as f64,
    ]
}

// ── Connector evaluation ─────────────────────────────────────────────────────

/// Evaluate draw commands for a `Connector` actor.
pub fn evaluate_connector(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let geometry = ctx.geometry;
    let extras = geometry.extras();
    let ep_from = extras.map_or(ConnectorEndpoint::Point([0.0, 0.0]), |e| {
        e.connector_from.get(ctx.time_ms, ConnectorEndpoint::Point([0.0, 0.0]))
    });
    let ep_to = extras.map_or(ConnectorEndpoint::Point([100.0, 100.0]), |e| {
        e.connector_to.get(ctx.time_ms, ConnectorEndpoint::Point([100.0, 100.0]))
    });
    let routing = extras.map_or(ConnectorRouting::Elbow, |e| {
        e.connector_routing.get(ctx.time_ms, ConnectorRouting::Elbow)
    });
    let mut arrow = extras.is_none_or(|e| e.connector_arrow.get(ctx.time_ms, true));
    let shape = ctx.shape.expect("connector has shape");
    let mut corner_radius = shape.corner_radius.get(ctx.time_ms, 8.0);
    let mut head_size = shape.head_size.get(ctx.time_ms, 10.0);

    if let Some(overrides) = ctx.overrides {
        if let Some(Value::Bool(b)) = overrides.get("arrow") {
            arrow = *b;
        }
        if let Some(Value::Num(n)) = overrides.get("corner_radius") {
            corner_radius = *n as f32;
        }
        if let Some(Value::Num(n)) = overrides.get("head_size") {
            head_size = *n as f32;
        }
    }

    let Some((pos_from_init, _)) = resolve_connector_endpoint_local(
        &ep_from,
        ctx.target_resolver,
        ctx.time_ms,
        ctx.scene_dimensions,
        None,
        ctx.local_transform,
    ) else {
        return Ok(None);
    };
    let Some((pos_to, norm_to)) = resolve_connector_endpoint_local(
        &ep_to,
        ctx.target_resolver,
        ctx.time_ms,
        ctx.scene_dimensions,
        Some(pos_from_init),
        ctx.local_transform,
    ) else {
        return Ok(None);
    };
    let Some((pos_from, norm_from)) = resolve_connector_endpoint_local(
        &ep_from,
        ctx.target_resolver,
        ctx.time_ms,
        ctx.scene_dimensions,
        Some(pos_to),
        ctx.local_transform,
    ) else {
        return Ok(None);
    };

    let (shaft_path, arrowhead_path) = if routing == ConnectorRouting::Curved {
        build_curved_connector_path(pos_from, norm_from, pos_to, norm_to, 20.0, arrow, head_size)
    } else {
        let waypoints = route_connector(pos_from, norm_from, pos_to, norm_to, routing, 20.0);
        build_connector_path(&waypoints, corner_radius, arrow, head_size)
    };

    let style = sample_shape_style(ctx.style, ctx.caps, ctx.time_ms, ctx.overrides);
    let shaft_vello = VelloPath {
        path: Arc::new(shaft_path),
        fill: None,
        stroke: crate::timeline::shapes::shape_stroke(style.stroke_color, style.stroke_width)
            .or_else(|| {
                Some((
                    Color::from_rgba8(
                        (style.stroke_color[0] * 255.0) as u8,
                        (style.stroke_color[1] * 255.0) as u8,
                        (style.stroke_color[2] * 255.0) as u8,
                        (style.stroke_color[3] * 255.0) as u8,
                    ),
                    1.5,
                ))
            }),
        line_cap: 0,
        line_join: 0,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: None,
        stroke_gradient: None,
    };
    let mut paths = vec![shaft_vello];
    if let Some(arrow_p) = arrowhead_path {
        paths.push(VelloPath {
            path: Arc::new(arrow_p),
            fill: Some(Color::from_rgba8(
                (style.stroke_color[0] * 255.0) as u8,
                (style.stroke_color[1] * 255.0) as u8,
                (style.stroke_color[2] * 255.0) as u8,
                (style.stroke_color[3] * 255.0) as u8,
            )),
            stroke: None,
            line_cap: 0,
            line_join: 0,
            dash_pattern: None,
            dash_offset: 0.0,
            fill_gradient: None,
            stroke_gradient: None,
        });
    }
    let mut commands = vec![RenderCommand::Paths { paths }];
    crate::primitives::styling::stamp_stroke_decoration(&mut commands, ctx);

    Ok(Some(commands))
}

// ── Brace evaluation ─────────────────────────────────────────────────────────

/// Evaluate draw commands for a `Brace` annotation actor.
pub fn evaluate_brace(
    ctx: &EvaluateCtx,
    text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let shape = ctx.shape.expect("brace has shape");
    let mut from = shape.line_from.get(ctx.time_ms, [0.0, 0.0]);
    let mut to = shape.line_to.get(ctx.time_ms, [120.0, 0.0]);
    let mut standoff = ctx
        .geometry
        .extras()
        .map_or(18.0, |e| e.callout_standoff.get(ctx.time_ms, 18.0));
    use crate::timeline::ActorField;
    use crate::timeline::property_engine::PropertyValue;

    let mut sharpness = match ctx.read_property_value(ActorField::Tagged("sharpness"), ctx.time_ms)
    {
        Some(PropertyValue::F32(s)) if s.is_finite() => s,
        _ => 0.5_f32,
    };
    let mut direction = match ctx.read_property_value(ActorField::Tagged("direction"), ctx.time_ms)
    {
        Some(PropertyValue::String(d)) if !d.is_empty() => d,
        _ => String::from("auto"),
    };

    if let Some(overrides) = ctx.overrides {
        if let Some(Value::Vec2(f)) = overrides.get("from")
            && f[0].is_finite()
            && f[1].is_finite()
        {
            from = [f[0] as f32, f[1] as f32];
        }
        if let Some(Value::Vec2(t)) = overrides.get("to")
            && t[0].is_finite()
            && t[1].is_finite()
        {
            to = [t[0] as f32, t[1] as f32];
        }
        if let Some(Value::Num(s)) = overrides.get("sharpness")
            && s.is_finite()
        {
            sharpness = *s as f32;
        }
        if let Some(Value::Num(st)) = overrides.get("standoff")
            && st.is_finite()
        {
            standoff = *st as f32;
        }
        if let Some(Value::Str(d)) = overrides.get("direction") {
            direction = d.clone();
        }
    }

    let (raw_path, tip, normal) =
        crate::primitives::brace::build_brace_path(from, to, &direction, sharpness);
    let (stroke_start, stroke_end) = crate::primitives::styling::sample_stroke_range(ctx);
    let path = if stroke_start > 0.0 || stroke_end < 1.0 {
        crate::timeline::path_progress::trim_path_by_range(&raw_path, stroke_start, stroke_end)
    } else {
        raw_path
    };

    let style = sample_shape_style(ctx.style, ctx.caps, ctx.time_ms, ctx.overrides);
    let stroke = if stroke_start >= stroke_end {
        None
    } else {
        crate::timeline::shapes::shape_stroke(style.stroke_color, style.stroke_width).or_else(
            || {
                Some((
                    Color::from_rgba8(
                        (style.stroke_color[0] * 255.0) as u8,
                        (style.stroke_color[1] * 255.0) as u8,
                        (style.stroke_color[2] * 255.0) as u8,
                        (style.stroke_color[3] * 255.0) as u8,
                    ),
                    2.0,
                ))
            },
        )
    };

    let brace_vello = VelloPath {
        path: Arc::new(path),
        fill: None,
        stroke,
        line_cap: 1,
        line_join: 1,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: None,
        stroke_gradient: None,
    };

    let mut commands = vec![RenderCommand::Paths {
        paths: vec![brace_vello],
    }];
    crate::primitives::styling::stamp_stroke_decoration(&mut commands, ctx);

    let label_override = match ctx.overrides.and_then(|values| values.get("label")) {
        Some(Value::Str(value)) => Some(value.as_str()),
        _ => None,
    };
    let has_label = label_override.map_or_else(
        || {
            ctx.text
                .is_some_and(|text| !text.text_content.get(ctx.time_ms, String::new()).is_empty())
        },
        |label| !label.is_empty(),
    );

    let has_label_slot = ctx.geometry.extras().is_some_and(|e| e.has_label_slot);
    if has_label
        && !has_label_slot
        && let Some(text_ctx) = text_ctx
    {
        let (paths, _) =
            evaluate_text_paths_with_content(ctx, text_ctx, TextKind::Text, 20.0, label_override)?;
        let [offset_x, offset_y] = resolve_brace_label_anchor(tip, normal, standoff);
        let translated_paths: Vec<crate::renderer::types::TextPath> = paths
            .iter()
            .map(|tp| {
                let mut p = tp.clone();
                p.translate((offset_x, offset_y));
                p
            })
            .collect();
        if !translated_paths.is_empty() {
            commands.push(RenderCommand::Text {
                paths: Arc::from(translated_paths.into_boxed_slice()),
                fill_gradient: None,
                clip_path: None,
                tint_color: None,
                hardware_layout: None,
            });
        }
    }

    Ok(Some(commands))
}
