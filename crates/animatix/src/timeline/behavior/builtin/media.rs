//! Media family evaluation and build systems (Image, Svg, Audio).

use crate::ast::{InlineItem, Modifier, Property};
use crate::diagnostics::Diagnostic;
use crate::primitives::styling::sample_stroke_progress;
use crate::primitives::{EvaluateCtx, RenderCommand, TextCompileCtx};
use crate::renderer::error::RenderError;
use crate::timeline::path_progress::trim_path_by_progress;
use crate::timeline::{DEFAULT_LAYOUT_HALF_SIZE, Timeline, TrackAccessor};

// ── Evaluate functions ───────────────────────────────────────────────────────

/// Evaluate draw commands for an `Image` actor.
pub fn evaluate_image(
    ctx: &EvaluateCtx,
    _text_ctx: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    if let Some(image) = ctx.image_track().and_then(|t| t.evaluate(ctx.time_ms)) {
        let half_size = crate::primitives::resolve_half_size(
            ctx.geometry.size.get(ctx.time_ms, DEFAULT_LAYOUT_HALF_SIZE),
            ctx.overrides,
        );
        let natural_size = [half_size[0] * 2.0, half_size[1] * 2.0];
        // Actor local space is centered on the position (every geometry
        // track stores half-sizes), so shift the box back by half its
        // display size to keep `at`/`anchor` meaning "the image is here",
        // not "the image's top-left is here".
        Ok(Some(vec![RenderCommand::Image {
            image,
            natural_size,
            offset: [(-half_size[0]) as f64, (-half_size[1]) as f64],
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

    let progress = sample_stroke_progress(ctx.style, ctx.time_ms, ctx.overrides);
    let fill_opacity = ctx.style.fill_opacity.get(ctx.time_ms, 1.0).clamp(0.0, 1.0);
    if progress >= 1.0 && fill_opacity >= 1.0 {
        return Ok(Some(vec![RenderCommand::Paths { paths }]));
    }

    let mut out = Vec::with_capacity(paths.len());
    for vp in paths {
        let fill = vp.fill.and_then(|fc| {
            let alpha = fc.components[3] * fill_opacity;
            (alpha > 0.0).then(|| fc.with_alpha(alpha))
        });

        if vp.stroke.is_some() {
            if progress < 1.0 {
                if fill.is_some() {
                    let mut fill_only = vp.clone();
                    fill_only.fill = fill;
                    fill_only.stroke = None;
                    out.push(fill_only);
                }
                if progress > 0.0 {
                    let mut stroke_only = vp;
                    stroke_only.fill = None;
                    stroke_only.path =
                        std::sync::Arc::new(trim_path_by_progress(&stroke_only.path, progress));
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
    if ty == "Audio" {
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
