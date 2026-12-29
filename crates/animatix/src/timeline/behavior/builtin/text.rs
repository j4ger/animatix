//! Text family evaluation and build systems (Text, Math, Code, Counter).

use kurbo::Shape;

use crate::ast::{InlineItem, Modifier, Property};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::primitives::{EvaluateCtx, RenderCommand, TextCompileCtx, evaluate_text_paths};
use crate::renderer::error::RenderError;
use crate::renderer::text::TextKind;
use crate::renderer::types::GradientSpec;
use crate::timeline::property_registry::ActorField;
use crate::timeline::{Timeline, TrackAccessor};

mod spans;

// ── Shared text evaluation helper ────────────────────────────────────────────

fn evaluate_text_kind(
    ctx: &EvaluateCtx,
    text_ctx: Option<&mut TextCompileCtx>,
    kind: TextKind,
    default_font_size: f32,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let style = ctx.style;
    let has_text_ctx = text_ctx.is_some();

    let (mut paths, clip_path) = if let Some(text_ctx) = text_ctx {
        evaluate_text_paths(ctx, text_ctx, kind, default_font_size)
    } else {
        let text = ctx.text.expect("text primitive requires text component");
        let (paths, clip) = text.evaluate_paths_and_clip(style, ctx.time_ms);
        Ok((std::sync::Arc::from(paths), clip))
    }?;

    let text = ctx.text.expect("text primitive requires text component");
    if kind == TextKind::Code {
        apply_code_focus(ctx, text.code_options.first_line, &mut paths);
    }
    let cursor = kind == TextKind::Text
        && (!paths.is_empty() || text.wipe_reveal.is_none())
        && match ctx.overrides.and_then(|values| values.get("text_cursor")) {
            Some(crate::timeline::Value::Bool(enabled)) => *enabled,
            _ => ctx.property_plan.sample_bool(
                const { animatix_core::property::const_descriptor_id("text_cursor") },
                ctx.time_ms,
                false,
            ),
        };
    let painted = kind == TextKind::Text && (!text.spans.is_empty() || cursor);
    if painted {
        paths = spans::paint(ctx, text, &paths, cursor).into();
    }
    let has_text_path = if kind == TextKind::Text && !paths.is_empty() {
        apply_text_on_path(ctx, &mut paths)
    } else {
        false
    };
    if paths.is_empty() {
        Ok(None)
    } else {
        let fill_gradient = (!painted)
            .then(|| style.extras())
            .flatten()
            .filter(|e| e.fill_gradient.is_some())
            .map(|e| Box::new(e.fill_gradient.get(ctx.time_ms, GradientSpec::default())));
        let col = ctx
            .overrides
            .and_then(|values| crate::primitives::styling::override_color(values, "color"))
            .unwrap_or_else(|| style.color.get(ctx.time_ms, [1.0, 1.0, 1.0, 1.0]));
        // Rich text carries authored fills and alpha in its compiled paths.
        let tint_color = (kind == TextKind::Text && !painted)
            .then(|| crate::renderer::text::f32_color_to_rgba8(&col));
        let text = ctx.text.expect("text primitive requires text component");
        // `text.hardware_layout` was compiled from the declaration's static
        // glyphs. With a text context it is only a valid fast path while `paths`
        // *is* that static allocation: a frame-time `.text`/style override
        // recompiles through `evaluate_text_paths` and returns a different
        // `Arc`, so replaying the declared glyph run would hide the frame-time
        // string. Position-only overrides leave the static `Arc` untouched and
        // keep the fast path. Without a text context `evaluate_paths_and_clip`
        // rebuilds the static paths as a fresh `Arc`; no override was applied,
        // so the declared layout still describes them.
        // Curved `text_path` placement transforms individual glyph BezPaths, so
        // it must bypass the flat horizontal hardware glyph fast path.
        let static_paths = text.static_paths.as_ref();
        let hardware_layout = if !painted
            && !has_text_path
            && text.char_progress.is_none()
            && static_paths.is_some_and(|static_paths| {
                !has_text_ctx || std::sync::Arc::ptr_eq(static_paths, &paths)
            }) {
            text.hardware_layout.clone()
        } else {
            None
        };

        Ok(Some(vec![RenderCommand::Text {
            paths,
            fill_gradient,
            clip_path: if has_text_path { None } else { clip_path },
            tint_color,
            hardware_layout,
        }]))
    }
}

fn anchor_shift_x(anchor: &str, half_width: f32) -> f32 {
    match anchor {
        "left" => half_width,
        "right" => -half_width,
        _ => 0.0,
    }
}

/// Lay out compiled `TextPath` glyph clusters along a target shape's path when
/// `text_path` is set on the `Text` actor. Returns `true` when curved layout
/// was applied (signaling the caller to disable `hardware_layout`).
fn apply_text_on_path(
    ctx: &EvaluateCtx,
    paths: &mut std::sync::Arc<[crate::renderer::types::TextPath]>,
) -> bool {
    use crate::timeline::Value;
    use crate::timeline::property_engine::PropertyValue;

    let target_name = match ctx.overrides.and_then(|ov| ov.get("text_path")) {
        Some(Value::Str(s)) => s.clone(),
        Some(Value::ActorRef(actor)) => actor.label().to_owned(),
        _ => match ctx.read_property_value(ActorField::Tagged("text_path"), ctx.time_ms) {
            Some(PropertyValue::String(s)) => s,
            _ => String::new(),
        },
    };
    if target_name.is_empty() {
        return false;
    }

    let Some(resolver) = ctx.target_resolver else {
        return false;
    };
    let Some(mut local_curve) =
        resolver.target_world_path(ctx.id, &target_name, ctx.time_ms, ctx.scene_dimensions)
    else {
        return false;
    };
    if let Some(world_to_local) = resolver.world_to_particle_space(ctx.id) {
        local_curve.apply_affine(world_to_local);
    } else if ctx.local_transform.determinant().abs() > 1e-9 {
        local_curve.apply_affine(ctx.local_transform.inverse());
    } else {
        return false;
    }

    let table = crate::timeline::path_progress::PathArclenTable::from_path(&local_curve);
    let total_len = table.total_length();
    if table.is_empty() || total_len <= 1e-3 {
        return false;
    }
    let closed = table.is_closed_loop();

    let path_offset = match ctx.overrides.and_then(|ov| ov.get("path_offset")) {
        Some(Value::Num(v)) if v.is_finite() => *v,
        _ => match ctx.read_property_value(ActorField::Tagged("path_offset"), ctx.time_ms) {
            Some(PropertyValue::F32(v)) if v.is_finite() => f64::from(v),
            _ => 0.0,
        },
    };
    let path_align = match ctx.overrides.and_then(|ov| ov.get("path_align")) {
        Some(Value::Str(s)) => s.clone(),
        _ => match ctx.read_property_value(ActorField::Tagged("path_align"), ctx.time_ms) {
            Some(PropertyValue::String(s) | PropertyValue::Enum(s)) => s,
            _ => "start".to_string(),
        },
    };
    let path_upright = match ctx.overrides.and_then(|ov| ov.get("path_upright")) {
        Some(Value::Bool(b)) => *b,
        _ => match ctx.read_property_value(ActorField::Tagged("path_upright"), ctx.time_ms) {
            Some(PropertyValue::Bool(b)) => b,
            _ => false,
        },
    };

    // Group glyph paths into clusters by (source_range, char_idx) so multi-contour
    // glyphs (CJK strokes, i/j dots, combining diacritics) transform rigidly together.
    let mut clusters: Vec<Vec<usize>> = Vec::new();
    let mut prev_key: Option<(Option<[u32; 2]>, u16)> = None;
    for (idx, tp) in paths.iter().enumerate() {
        let key = (tp.source_range, tp.char_idx);
        if prev_key == Some(key) {
            if let Some(last) = clusters.last_mut() {
                last.push(idx);
            }
        } else {
            clusters.push(vec![idx]);
            prev_key = Some(key);
        }
    }

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut cluster_meta: Vec<(f64, f64)> = Vec::with_capacity(clusters.len());
    for cluster in &clusters {
        let mut c_x0 = f64::INFINITY;
        let mut c_x1 = f64::NEG_INFINITY;
        let baseline_y = paths[cluster[0]].baseline_y;
        for &idx in cluster {
            let b = paths[idx].bounds;
            if b.width() > 0.0 || b.height() > 0.0 {
                c_x0 = c_x0.min(b.x0);
                c_x1 = c_x1.max(b.x1);
            } else {
                let gx = f64::from(paths[idx].glyph_center[0]);
                c_x0 = c_x0.min(gx);
                c_x1 = c_x1.max(gx);
            }
        }
        if c_x0.is_finite() && c_x1.is_finite() {
            min_x = min_x.min(c_x0);
            max_x = max_x.max(c_x1);
            cluster_meta.push(((c_x0 + c_x1) * 0.5, baseline_y));
        } else {
            cluster_meta.push((0.0, baseline_y));
        }
    }

    if !min_x.is_finite() || !max_x.is_finite() {
        return false;
    }

    let text_width = (max_x - min_x).max(0.0);
    let offset_px = path_offset * total_len;
    let start_s = match path_align.as_str() {
        "center" => offset_px + (total_len - text_width) * 0.5,
        "end" => offset_px + (total_len - text_width),
        _ => offset_px,
    };

    let mut out = Vec::with_capacity(paths.len());
    for (cluster, &(cx, baseline_y)) in clusters.iter().zip(&cluster_meta) {
        let raw_s = start_s + (cx - min_x);
        let s = if closed {
            raw_s.rem_euclid(total_len)
        } else if raw_s < 0.0 || raw_s > total_len {
            continue;
        } else {
            raw_s
        };

        let Some((pt, tangent)) = table.point_and_tangent_at_distance(s) else {
            continue;
        };
        let theta = if path_upright {
            0.0
        } else {
            tangent.y.atan2(tangent.x)
        };
        let affine = kurbo::Affine::translate((pt.x, pt.y))
            * kurbo::Affine::rotate(theta)
            * kurbo::Affine::translate((-cx, -baseline_y));

        for &idx in cluster {
            let mut tp = paths[idx].clone();
            if !tp.path.is_empty() {
                std::sync::Arc::make_mut(&mut tp.path).apply_affine(affine);
                let bbox = tp.path.bounding_box();
                let center = bbox.center();
                tp.bounds = bbox;
                tp.glyph_center = [center.x as f32, center.y as f32];
            }
            tp.baseline_y = pt.y;
            for clip in &mut tp.clips {
                clip.apply_affine(affine);
            }
            out.push(tp);
        }
    }

    *paths = std::sync::Arc::from(out);
    true
}

fn evaluate_math_paths_and_terms(
    ctx: &EvaluateCtx,
    text_ctx: Option<&mut TextCompileCtx>,
    text: &crate::timeline::animation_track::TextTracks,
    term_tracks: Option<&crate::timeline::animation_track::HighlightTracks>,
    highlights: &mut Vec<RenderCommand>,
) -> Result<(std::sync::Arc<[crate::renderer::types::TextPath]>, Option<kurbo::BezPath>), RenderError>
{
    let Some(text_ctx) = text_ctx else {
        let (paths, clip) = text.evaluate_paths_and_clip(ctx.style, ctx.time_ms);
        return Ok((std::sync::Arc::from(paths), clip));
    };

    let default_size = crate::renderer::text::default_font_size(TextKind::Math);
    let values = crate::primitives::text_frame_values(ctx, text, default_size);
    let font_family = if values.font_family.is_empty() {
        crate::renderer::text::DEFAULT_FONT_FAMILY
    } else {
        values.font_family.as_str()
    };
    let compile_grouped = |content: &str| {
        let request = crate::renderer::text::TextCompileRequest {
            code: text.code_options,
            kind: TextKind::Math,
            content,
            language: "",
            palette: text_ctx.text_compiler.highlight_palette.as_ref(),
            style: crate::renderer::text::TextStyle {
                font_family,
                font_size: values.font_size,
                font_weight: values.font_weight,
                font_style: &values.font_style,
                line_height: values.line_height,
                letter_spacing: values.letter_spacing,
                word_spacing: values.word_spacing,
                color: values.color,
            },
            max_width: values.max_width,
            max_lines: None,
            text_align: &values.text_align,
            overflow: &values.overflow,
        };
        animatix_text::compile_math_grouped_cached(&request, text_ctx.font_context)
    };

    if values.content_override.is_none()
        && let Some((_, source_text, target_text, raw_progress, easing)) = text
            .text_content
            .as_ref()
            .and_then(|track| track.interpolation_segment(ctx.time_ms))
            .filter(|(found_time, prev, found, _, _)| *found_time > ctx.time_ms && prev != found)
    {
        let progress = f64::from(crate::easing::apply_easing(raw_progress, *easing));
        let from = compile_grouped(source_text)?;
        let to = compile_grouped(target_text)?;
        let anchor_from = anchor_shift_x(&values.text_anchor, from.half_size[0]);
        let anchor_to = anchor_shift_x(&values.text_anchor, to.half_size[0]);
        let mut morphed = crate::timeline::morph::tween_formula(
            &from,
            &to,
            progress,
            anchor_from,
            anchor_to,
            |name, glyphs, visibility| {
                crate::timeline::morph::collect_term_highlight(
                    name,
                    glyphs,
                    visibility,
                    term_tracks,
                    ctx.time_ms,
                    highlights,
                );
            },
        );
        let clip =
            crate::timeline::dispatch::apply_split_text_animation(&mut morphed, text, ctx.time_ms);
        return Ok((std::sync::Arc::from(morphed), clip));
    }

    if term_tracks.is_some() {
        if values.content.trim().is_empty() {
            return Ok((std::sync::Arc::from([]), None));
        }
        let compiled = compile_grouped(&values.content)?;
        let anchor_x = anchor_shift_x(&values.text_anchor, compiled.half_size[0]);
        if text.char_progress.is_none() {
            let paths: std::sync::Arc<[crate::renderer::types::TextPath]> = if anchor_x == 0.0 {
                std::sync::Arc::clone(&compiled.glyphs)
            } else {
                let mut shifted = compiled.glyphs.to_vec();
                for p in &mut shifted {
                    p.translate((f64::from(anchor_x), 0.0));
                }
                std::sync::Arc::from(shifted)
            };
            for (index, name) in compiled.names.iter().enumerate() {
                if let Some(glyphs) = compiled.ranges.get(index).and_then(|r| paths.get(r.clone()))
                {
                    crate::timeline::morph::collect_term_highlight(
                        name,
                        glyphs,
                        1.0,
                        term_tracks,
                        ctx.time_ms,
                        highlights,
                    );
                }
            }
            return Ok((paths, None));
        }
        let mut paths_vec = compiled.glyphs.to_vec();
        if anchor_x != 0.0 {
            for p in &mut paths_vec {
                p.translate((f64::from(anchor_x), 0.0));
            }
        }
        let clip = crate::timeline::dispatch::apply_split_text_animation(
            &mut paths_vec,
            text,
            ctx.time_ms,
        );
        for (index, name) in compiled.names.iter().enumerate() {
            if let Some(range) = compiled.ranges.get(index) {
                let term_glyphs: Vec<_> = paths_vec
                    .iter()
                    .filter(|g| range.contains(&(g.char_idx as usize)))
                    .cloned()
                    .collect();
                crate::timeline::morph::collect_term_highlight(
                    name,
                    &term_glyphs,
                    1.0,
                    term_tracks,
                    ctx.time_ms,
                    highlights,
                );
            }
        }
        return Ok((std::sync::Arc::from(paths_vec), clip));
    }

    evaluate_text_paths(ctx, text_ctx, TextKind::Math, default_size)
}

fn evaluate_math_kind(
    ctx: &EvaluateCtx,
    text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let text = ctx.text.expect("math primitive requires text component");
    let term_tracks = ctx.highlight.filter(|h| !h.terms.is_empty());
    let mut highlights = Vec::new();
    let (paths, clip_path) =
        evaluate_math_paths_and_terms(ctx, text_ctx, text, term_tracks, &mut highlights)?;
    if paths.is_empty() {
        return Ok(None);
    }

    if let Some(highlight) = ctx.highlight {
        let hl_opacity = highlight.highlight_opacity.get(ctx.time_ms, 0.0);
        if hl_opacity > 0.001
            && let Some(bounds) = paths
                .iter()
                .filter(|tp| tp.opacity > 0.0 && tp.color[3] > 0 && tp.bounds.area() > 0.0)
                .map(|tp| tp.bounds)
                .reduce(|a, b| a.union(b))
        {
            let hl_color_arr = highlight.highlight_color.get(ctx.time_ms, [0.3, 0.5, 1.0, 1.0]);
            let hl_padding = f64::from(highlight.highlight_padding.get(ctx.time_ms, 4.0).max(0.0));
            let hl_radius = f64::from(highlight.highlight_radius.get(ctx.time_ms, 3.0).max(0.0));
            let [r, g, b, a] = animatix_text::f32_color_to_rgba8(&hl_color_arr);
            highlights.push(RenderCommand::HighlightLayer {
                outline: f64::from(highlight.outline_at(ctx.time_ms)),
                rect: bounds.inflate(hl_padding, hl_padding),
                color: peniko::Color::from_rgba8(r, g, b, a),
                blend: highlight.highlight_blend.to_peniko_mix().unwrap_or(peniko::Mix::Normal),
                alpha: hl_opacity,
                corner_radius: hl_radius,
            });
        }
    }

    let fill_gradient = ctx
        .style
        .extras()
        .filter(|e| e.fill_gradient.is_some())
        .map(|e| Box::new(e.fill_gradient.get(ctx.time_ms, GradientSpec::default())));

    let mut commands = Vec::with_capacity(highlights.len() + 1);
    for cmd in &highlights {
        if matches!(
            cmd,
            RenderCommand::HighlightLayer {
                blend: peniko::Mix::Normal,
                ..
            }
        ) {
            commands.push(cmd.clone());
        }
    }
    commands.push(RenderCommand::Text {
        paths,
        fill_gradient,
        clip_path,
        tint_color: None,
        hardware_layout: None,
    });
    for cmd in highlights {
        if !matches!(
            cmd,
            RenderCommand::HighlightLayer {
                blend: peniko::Mix::Normal,
                ..
            }
        ) {
            commands.push(cmd);
        }
    }
    Ok(Some(commands))
}

fn apply_code_focus(
    ctx: &EvaluateCtx<'_>,
    first_line: u32,
    paths: &mut std::sync::Arc<[crate::renderer::types::TextPath]>,
) {
    let plan = ctx.property_plan;
    let [start, end] = match ctx.overrides.and_then(|values| values.get("focus_lines")) {
        Some(crate::timeline::Value::Vec2(range)) => range.map(|n| n as f32),
        _ => plan.sample_vec2(
            const { animatix_core::property::const_descriptor_id("focus_lines") },
            ctx.time_ms,
            [0.0; 2],
        ),
    };
    if start <= 0.0 || end < start {
        return;
    }
    let dim = match ctx.overrides.and_then(|values| values.get("unfocused_opacity")) {
        Some(crate::timeline::Value::Num(value)) => *value as f32,
        _ => plan.sample_f32(
            const { animatix_core::property::const_descriptor_id("unfocused_opacity") },
            ctx.time_ms,
            0.25,
        ),
    }
    .clamp(0.0, 1.0);
    for path in std::sync::Arc::make_mut(paths) {
        if path
            .source_line
            .map(|index| first_line.saturating_add(index) as f32)
            .is_some_and(|line| line < start || line > end)
        {
            path.opacity *= dim;
        }
    }
}

// ── Evaluate functions ───────────────────────────────────────────────────────

/// Evaluate draw commands for a `Text` actor.
pub fn evaluate_text(
    ctx: &EvaluateCtx,
    text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    evaluate_text_kind(
        ctx,
        text_ctx,
        TextKind::Text,
        crate::renderer::text::default_font_size(TextKind::Text),
    )
}

/// Evaluate draw commands for a `Math` actor.
pub fn evaluate_math(
    ctx: &EvaluateCtx,
    text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    evaluate_math_kind(ctx, text_ctx)
}

/// Evaluate draw commands for a `Code` actor.
pub fn evaluate_code(
    ctx: &EvaluateCtx,
    text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    evaluate_text_kind(
        ctx,
        text_ctx,
        TextKind::Code,
        crate::renderer::text::default_font_size(TextKind::Code),
    )
}

fn counter_numeric_override(ctx: &EvaluateCtx, property: &str) -> Option<f32> {
    match ctx.overrides.and_then(|overrides| overrides.get(property)) {
        Some(crate::timeline::Value::Num(value)) => Some(*value as f32),
        Some(other) => {
            tracing::debug!("Counter {property} override has the wrong type: {other:?}");
            None
        },
        None => None,
    }
}

fn counter_decimals_override(ctx: &EvaluateCtx) -> Option<u32> {
    match ctx.overrides.and_then(|overrides| overrides.get("decimals")) {
        Some(crate::timeline::Value::Num(value)) if value.is_finite() => {
            Some((*value).max(0.0) as u32)
        },
        Some(other) => {
            tracing::debug!("Counter decimals override has the wrong type: {other:?}");
            None
        },
        None => None,
    }
}

fn counter_comma_override(ctx: &EvaluateCtx) -> Option<bool> {
    match ctx.overrides.and_then(|overrides| overrides.get("comma")) {
        Some(crate::timeline::Value::Bool(value)) => Some(*value),
        Some(other) => {
            tracing::debug!("Counter comma override has the wrong type: {other:?}");
            None
        },
        None => None,
    }
}

fn counter_roll_override(ctx: &EvaluateCtx) -> Option<bool> {
    match ctx.overrides.and_then(|overrides| overrides.get("roll")) {
        Some(crate::timeline::Value::Bool(value)) => Some(*value),
        Some(other) => {
            tracing::debug!("Counter roll override has the wrong type: {other:?}");
            None
        },
        None => None,
    }
}

fn counter_string_property(ctx: &EvaluateCtx, property: &'static str, default: &str) -> String {
    if let Some(value) = ctx.overrides.and_then(|overrides| overrides.get(property)) {
        return match value {
            crate::timeline::Value::Str(value) => value.clone(),
            other => {
                tracing::debug!("Counter {property} override has the wrong type: {other:?}");
                default.to_owned()
            },
        };
    }
    match ctx.read_property_value(ActorField::Tagged(property), ctx.time_ms) {
        Some(crate::timeline::property_engine::PropertyValue::String(value)) => value,
        Some(other) => {
            tracing::debug!("Counter {property} property has the wrong type: {other:?}");
            default.to_owned()
        },
        None => default.to_owned(),
    }
}

struct CounterFrameTypography {
    font_family: String,
    font_size: f32,
    font_weight: f32,
    font_style: String,
    line_height: f32,
}

fn counter_frame_typography(
    ctx: &EvaluateCtx,
    data: &crate::primitives::counter::CounterData,
) -> CounterFrameTypography {
    let tracks = ctx.text.expect("Counter requires text tracks");
    let mut typography = CounterFrameTypography {
        font_family: tracks.font_family.get(ctx.time_ms, data.font_family.clone()),
        font_size: tracks.font_size.get(ctx.time_ms, data.font_size),
        font_weight: tracks.font_weight.get(ctx.time_ms, data.font_weight),
        font_style: tracks.font_style.get(ctx.time_ms, data.font_style.clone()),
        line_height: tracks.line_height.get(ctx.time_ms, data.line_height),
    };
    if let Some(overrides) = ctx.overrides {
        if let Some(crate::timeline::Value::Str(value)) = overrides.get("font_family") {
            typography.font_family.clone_from(value);
        }
        if let Some(crate::timeline::Value::Num(value)) = overrides.get("font_size") {
            typography.font_size = *value as f32;
        }
        match overrides.get("font_weight") {
            Some(crate::timeline::Value::Num(value)) => typography.font_weight = *value as f32,
            Some(crate::timeline::Value::Str(value)) => {
                typography.font_weight = crate::renderer::text::parse_font_weight(value);
            },
            _ => {},
        }
        if let Some(crate::timeline::Value::Str(value)) = overrides.get("font_style") {
            typography.font_style.clone_from(value);
        }
        if let Some(crate::timeline::Value::Num(value)) = overrides.get("line_height") {
            typography.line_height = *value as f32;
        }
        for (property, value) in [
            ("font_family", overrides.get("font_family")),
            ("font_style", overrides.get("font_style")),
        ] {
            if let Some(value) = value
                && !matches!(value, crate::timeline::Value::Str(_))
            {
                tracing::debug!("Counter {property} override has the wrong type: {value:?}");
            }
        }
        for (property, value) in [
            ("font_size", overrides.get("font_size")),
            ("line_height", overrides.get("line_height")),
        ] {
            if let Some(value) = value
                && !matches!(value, crate::timeline::Value::Num(_))
            {
                tracing::debug!("Counter {property} override has the wrong type: {value:?}");
            }
        }
        if let Some(value) = overrides.get("font_weight")
            && !matches!(value, crate::timeline::Value::Num(_) | crate::timeline::Value::Str(_))
        {
            tracing::debug!("Counter font_weight override has the wrong type: {value:?}");
        }
    }
    if typography.font_family.is_empty() {
        typography.font_family = crate::renderer::text::DEFAULT_FONT_FAMILY.to_owned();
    }
    typography
}

/// Evaluate draw commands for a `Counter` actor.
pub fn evaluate_counter(
    ctx: &EvaluateCtx,
    text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let style = ctx.style;
    let Some(tracks) = ctx.text else {
        return Ok(None);
    };
    let Some(base_data) = tracks.counter_data.as_ref() else {
        return Ok(None);
    };

    let prefix = counter_string_property(ctx, "prefix", &base_data.prefix_text);
    let suffix = counter_string_property(ctx, "suffix", &base_data.suffix_text);

    // Counter glyphs are prebaked at declaration time. Frame-time typography
    // and affix changes need a matching glyph set; compile_text_cached keeps
    // repeated samples bounded and shares the result with ordinary text.
    let mut dynamic_data = None;
    let mut dynamic_prefix = None;
    let mut dynamic_suffix = None;
    if let Some(text_ctx) = text_ctx {
        let typography = counter_frame_typography(ctx, base_data);
        let font_changed = typography.font_family != base_data.font_family
            || typography.font_size != base_data.font_size
            || typography.font_weight != base_data.font_weight
            || typography.font_style != base_data.font_style
            || typography.line_height != base_data.line_height;
        if font_changed {
            dynamic_data = Some(
                crate::primitives::counter::prebake_counter(
                    &typography.font_family,
                    typography.font_size,
                    typography.font_weight,
                    &typography.font_style,
                    typography.line_height,
                    base_data.color_rgba,
                    base_data.initial_value,
                    base_data.decimals,
                    base_data.use_comma,
                    &prefix,
                    &suffix,
                    text_ctx.font_context,
                )?
                .data,
            );
        } else {
            if prefix != base_data.prefix_text {
                dynamic_prefix = Some(crate::primitives::counter::compile_counter_affix(
                    &prefix,
                    base_data,
                    text_ctx.font_context,
                )?);
            }
            if suffix != base_data.suffix_text {
                dynamic_suffix = Some(crate::primitives::counter::compile_counter_affix(
                    &suffix,
                    base_data,
                    text_ctx.font_context,
                )?);
            }
        }
    }
    let data = dynamic_data.as_ref().unwrap_or(base_data);

    let value = counter_numeric_override(ctx, "value").unwrap_or_else(|| {
        match ctx.read_property_value(ActorField::Tagged("value"), ctx.time_ms) {
            Some(crate::timeline::property_engine::PropertyValue::F32(n)) => n,
            _ => data.initial_value,
        }
    });

    let decimals = counter_decimals_override(ctx).unwrap_or_else(|| {
        match ctx.read_property_value(ActorField::Tagged("decimals"), ctx.time_ms) {
            Some(crate::timeline::property_engine::PropertyValue::U32(n)) => n,
            _ => data.decimals,
        }
    });

    let use_comma = counter_comma_override(ctx).unwrap_or_else(|| {
        match ctx.read_property_value(ActorField::Tagged("comma"), ctx.time_ms) {
            Some(crate::timeline::property_engine::PropertyValue::Bool(b)) => b,
            _ => data.use_comma,
        }
    });

    let roll = counter_roll_override(ctx).unwrap_or_else(|| {
        match ctx.read_property_value(ActorField::Tagged("roll"), ctx.time_ms) {
            Some(crate::timeline::property_engine::PropertyValue::Bool(b)) => b,
            _ => true,
        }
    });

    let (mut paths, clip_rect) = crate::primitives::counter::render_counter_columns_with_options(
        data,
        value,
        decimals,
        use_comma,
        roll,
        dynamic_prefix.as_ref(),
        dynamic_suffix.as_ref(),
    );

    let tint_color = style.color.as_ref().map(|color_track| {
        let col = color_track.evaluate(ctx.time_ms);
        [
            (col[0] * 255.0) as u8,
            (col[1] * 255.0) as u8,
            (col[2] * 255.0) as u8,
            (col[3] * 255.0) as u8,
        ]
    });

    let fill_gradient = style
        .extras()
        .filter(|e| e.fill_gradient.is_some())
        .map(|e| Box::new(e.fill_gradient.get(ctx.time_ms, GradientSpec::default())));

    let reveal_clip =
        crate::timeline::dispatch::apply_split_text_animation(&mut paths, tracks, ctx.time_ms);
    if paths.is_empty() {
        return Ok(None);
    }
    let clip_rect = reveal_clip.map_or(clip_rect, |clip| clip_rect.intersect(clip.bounding_box()));
    let clip_path = Some(clip_rect.to_path(0.1));

    Ok(Some(vec![RenderCommand::Text {
        paths: std::sync::Arc::from(paths),
        fill_gradient,
        clip_path,
        tint_color,
        hardware_layout: None,
    }]))
}

// ── Build extra functions ────────────────────────────────────────────────────

/// Shared custom build logic for text-family actors.
pub fn build_extra_text_named(
    timeline: &mut Timeline,
    label: &str,
    ty: &'static str,
    props: &[Property],
    modifiers: &[Modifier],
    _children: &[InlineItem],
    time_ms: f64,
    parent_label: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), Vec<Diagnostic>> {
    if let Err(e) = timeline.process_text_actor_decl(
        ty,
        label,
        props,
        modifiers,
        time_ms,
        parent_label,
        diagnostics,
    ) {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidModifierValue,
                DiagnosticPhase::Build,
                if animatix_core::builtins::caps_for_type(ty)
                    .is_some_and(|c| c.text == Some(animatix_core::caps::TextKind::Math))
                {
                    format!("Math '{label}': {e}")
                } else {
                    format!("{e}")
                },
            )
            .with_subject(label),
        );
    }
    Ok(())
}
