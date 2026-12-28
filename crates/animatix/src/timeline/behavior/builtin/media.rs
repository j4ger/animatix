//! Media family evaluation and build systems (Image, Svg, Audio).

use crate::ast::{InlineItem, Modifier, Property};
use crate::diagnostics::Diagnostic;
use crate::primitives::commands::ImageFit;
use crate::primitives::styling::sample_stroke_range;
use crate::primitives::{EvaluateCtx, RenderCommand, TextCompileCtx};
use crate::renderer::error::RenderError;
use crate::timeline::path_progress::trim_path_by_range;
use crate::timeline::{ActorField, DEFAULT_LAYOUT_HALF_SIZE, Timeline, TrackAccessor};

// ── Evaluate functions ───────────────────────────────────────────────────────

/// Evaluate draw commands for an `Image` actor.
pub fn evaluate_image(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    use crate::timeline::property_engine::PropertyValue;

    if let Some(image) = ctx.image_track().and_then(|t| t.evaluate(ctx.time_ms)) {
        let half_size = crate::primitives::resolve_half_size(
            ctx.geometry.size.get(ctx.time_ms, DEFAULT_LAYOUT_HALF_SIZE),
            ctx.overrides,
        );
        let natural_size = [half_size[0] * 2.0, half_size[1] * 2.0];
        let fit = ctx
            .overrides
            .and_then(|ov| ov.get("fit"))
            .and_then(|v| match v {
                crate::timeline::Value::Str(s) => Some(ImageFit::from_str_name(s)),
                _ => None,
            })
            .or_else(|| match ctx.read_property_value(ActorField::Tagged("fit"), ctx.time_ms) {
                Some(PropertyValue::String(s)) => Some(ImageFit::from_str_name(&s)),
                _ => None,
            })
            .unwrap_or(ImageFit::Fill);
        let crop = ctx
            .overrides
            .and_then(|ov| ov.get("crop"))
            .and_then(|v| match v {
                crate::timeline::Value::Vec4(c) => Some(c.map(|x| x as f32)),
                _ => None,
            })
            .or_else(|| match ctx.read_property_value(ActorField::Tagged("crop"), ctx.time_ms) {
                Some(PropertyValue::Vec4(c)) => Some(c),
                _ => None,
            })
            .unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let corner_radius = ctx
            .overrides
            .and_then(|ov| {
                ov.get_by_id(
                    crate::timeline::modifiers::hot_property_ids().corner_radius,
                    "corner_radius",
                )
            })
            .and_then(|v| match v {
                crate::timeline::Value::Num(r) if r.is_finite() => Some((*r as f32).max(0.0)),
                _ => None,
            })
            .unwrap_or_else(|| {
                ctx.shape.map(|s| s.corner_radius.get(ctx.time_ms, 0.0).max(0.0)).unwrap_or(0.0)
            });
        // Actor local space is centered on the position (every geometry
        // track stores half-sizes), so shift the box back by half its
        // display size to keep `at`/`anchor` meaning "the image is here",
        // not "the image's top-left is here".
        Ok(Some(vec![RenderCommand::Image {
            image,
            natural_size,
            offset: [(-half_size[0]) as f64, (-half_size[1]) as f64],
            fit,
            crop,
            corner_radius,
        }]))
    } else {
        Ok(None)
    }
}

/// Evaluate draw commands for an `Svg` actor.
pub fn evaluate_svg(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let Some(paths) = ctx.svg_paths_at(ctx.time_ms) else {
        return Ok(None);
    };
    if paths.is_empty() {
        return Ok(None);
    }

    let (stroke_start, stroke_end) = sample_stroke_range(ctx);
    let is_trimmed = stroke_start > 0.0 || stroke_end < 1.0;
    let fill_opacity = ctx.style.fill_opacity.get(ctx.time_ms, 1.0).clamp(0.0, 1.0);
    if !is_trimmed && fill_opacity >= 1.0 {
        return Ok(Some(vec![RenderCommand::Paths { paths }]));
    }

    let mut out = Vec::with_capacity(paths.len());
    for vp in paths {
        let fill = vp.fill.and_then(|fc| {
            let alpha = fc.components[3] * fill_opacity;
            (alpha > 0.0).then(|| fc.with_alpha(alpha))
        });

        if vp.stroke.is_some() {
            if is_trimmed {
                if fill.is_some() {
                    let mut fill_only = vp.clone();
                    fill_only.fill = fill;
                    fill_only.stroke = None;
                    out.push(fill_only);
                }
                if stroke_start < stroke_end {
                    let mut stroke_only = vp;
                    stroke_only.fill = None;
                    stroke_only.path = std::sync::Arc::new(trim_path_by_range(
                        &stroke_only.path,
                        stroke_start,
                        stroke_end,
                    ));
                    out.push(stroke_only);
                }
            } else {
                let mut updated = vp;
                updated.fill = fill;
                out.push(updated);
            }
        } else if fill.is_some() {
            let mut updated = vp;
            updated.fill = fill;
            out.push(updated);
        }
    }

    if out.is_empty() {
        Ok(None)
    } else {
        Ok(Some(vec![RenderCommand::Paths { paths: out }]))
    }
}

/// Evaluate draw commands for an `Audio` actor.
pub fn evaluate_audio(
    _ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    Ok(None)
}

// ── Build extra functions ────────────────────────────────────────────────────

/// Shared custom build logic for media-family actors.
///
/// `Image`/`Svg` share the media declaration handler; `Audio` has its own
/// transcript-aware path.
pub fn build_extra_media_named(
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
    if animatix_core::builtins::caps_for_type(ty).is_some_and(|c| c.is_audio()) {
        timeline.process_audio_actor_decl(
            label,
            props,
            modifiers,
            time_ms,
            parent_label,
            diagnostics,
        );
    } else {
        timeline.process_media_actor_decl(
            ty,
            label,
            props,
            modifiers,
            time_ms,
            parent_label,
            diagnostics,
        );
    }
    Ok(())
}
