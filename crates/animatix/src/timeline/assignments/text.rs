use super::*;
use crate::renderer::text::{TextCompileRequest, TextStyle};
use crate::timeline::animation_track::{GeometryTracks, StyleTracks, TextTracks};

pub(crate) fn recompile_text_at_assignment(
    caps: animatix_core::caps::ActorCaps,
    style: &mut StyleTracks,
    text: &mut TextTracks,
    geometry: &mut GeometryTracks,
    target_text: String,
    t_start_ms: u64,
    t_end_ms: u64,
    easing: Easing,
    duration_ms: f64,
    font_ctx: &crate::renderer::text::FontContext,
    text_compiler: &mut crate::renderer::text::TextCompiler,
) -> Result<(), RenderError> {
    // Seed `text_paths` from `static_paths` before invalidating so animated
    // transitions (`duration_ms > 0`) and delayed instant writes preserve the
    // prior glyphs.
    if text.text_paths.is_none()
        && let Some(prev_static) = text.static_paths.take()
    {
        text.text_paths
            .ensure(Vec::new())
            .add_keyframe(0, prev_static.to_vec(), Easing::Linear);
    } else {
        // Invalidate declaration glyphs so rendering reads the new text-path track.
        text.static_paths = None;
    }
    text.hardware_layout = None;

    if duration_ms > 0.0 {
        let start_val = text.text_content.get(t_start_ms, String::new());
        text.text_content
            .ensure(String::new())
            .add_keyframe(t_start_ms, start_val, Easing::Linear);
    } else {
        // Fence instant changes one millisecond before the step (including delayed
        // writes); otherwise the prior gap cross-fades and overprints both strings.
        preserve_instant_delayed_value(&mut text.text_content, t_start_ms);
    }
    text.text_content
        .ensure(String::new())
        .add_keyframe(t_end_ms, target_text.clone(), easing);

    // Derive caps from actor type because the bare-track path has no World.
    // World-aware callers apply extension overrides themselves.
    let text_kind = match caps.text {
        Some(crate::timeline::TextKind::Text) | Some(crate::timeline::TextKind::Counter) => {
            crate::renderer::text::TextKind::Text
        },
        Some(crate::timeline::TextKind::Code) => crate::renderer::text::TextKind::Code,
        Some(crate::timeline::TextKind::Math) => crate::renderer::text::TextKind::Math,
        _ => return Ok(()),
    };

    let font_family = text.font_family.get(t_end_ms, String::new());
    let font_size = text.font_size.get(t_end_ms, 48.0);
    let font_weight = text.font_weight.get(t_end_ms, 400.0);
    let font_style = text.font_style.get(t_end_ms, "normal".to_string());
    let line_height = text.line_height.get(t_end_ms, 1.2);
    let letter_spacing = text.letter_spacing.get(t_end_ms, 0.0);
    let word_spacing = text.word_spacing.get(t_end_ms, 0.0);
    let color = style.color.get(t_end_ms, [1.0, 1.0, 1.0, 1.0]);
    let language = text.language.get(t_end_ms, String::new());
    let max_width = text.text_max_width.get(t_end_ms, 0.0);
    let text_align = text.text_align.get(t_end_ms, "left".to_string());
    let overflow = text.overflow.get(t_end_ms, "visible".to_string());

    let text_style = TextStyle {
        font_family: &font_family,
        font_size,
        font_weight,
        font_style: &font_style,
        line_height,
        letter_spacing,
        word_spacing,
        color,
    };
    let request = TextCompileRequest {
        code: text.code_options,
        kind: text_kind,
        content: &target_text,
        language: &language,
        palette: text_compiler.highlight_palette.as_ref(),
        style: text_style,
        max_width,
        max_lines: None,
        text_align: &text_align,
        overflow: &overflow,
    };
    let compiled = crate::renderer::text::compile_text_cached(&request, font_ctx)?;
    let new_paths = &compiled.paths;
    let (ascent, descent, baseline_offset) =
        (compiled.ascent, compiled.descent, compiled.baseline_offset);
    let new_half_size = crate::renderer::text::measure_text_paths(new_paths);
    let text_anchor = text.text_anchor.get(t_end_ms, "center".to_string());
    let mut new_paths_vec = new_paths.to_vec();
    let anchor_offset_x = match text_anchor.as_str() {
        "left" | "baseline_left" => new_half_size[0],
        "right" | "baseline_right" => -new_half_size[0],
        _ => 0.0,
    };
    let anchor_offset_y = match text_anchor.as_str() {
        "baseline" | "baseline_left" | "baseline_right" => -baseline_offset,
        _ => 0.0,
    };
    if anchor_offset_x != 0.0 || anchor_offset_y != 0.0 {
        for p in &mut new_paths_vec {
            p.translate((anchor_offset_x as f64, anchor_offset_y as f64));
        }
    }

    if duration_ms > 0.0 {
        let start_val = text.evaluate_paths_and_clip(style, t_start_ms).0;
        text.text_paths
            .ensure(Vec::new())
            .add_keyframe(t_start_ms, start_val, Easing::Linear);
        let start_size = geometry.size.get(t_start_ms, DEFAULT_LAYOUT_HALF_SIZE);
        let start_layout_size =
            geometry.layout_size_get(t_start_ms).unwrap_or(DEFAULT_LAYOUT_HALF_SIZE);
        geometry.size.ensure(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
            t_start_ms,
            start_size,
            Easing::Linear,
        );
        geometry.ensure_layout_size(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
            t_start_ms,
            start_layout_size,
            Easing::Linear,
        );
    } else {
        preserve_instant_delayed_value(&mut text.text_paths, t_start_ms);
        geometry.size.ensure(DEFAULT_LAYOUT_HALF_SIZE);
        geometry.ensure_layout_size(DEFAULT_LAYOUT_HALF_SIZE);
        preserve_instant_delayed_value(&mut geometry.size, t_start_ms);
        preserve_instant_delayed_value(&mut geometry.layout_size, t_start_ms);
    }

    // Cross-fade source and target glyphs rather than interpolate strings.
    if duration_ms > 0.0 {
        style
            .extras_mut()
            .morph_options
            .ensure(crate::timeline::MorphOptions::default())
            .add_keyframe(
                t_end_ms,
                crate::timeline::MorphOptions {
                    strategy: crate::timeline::MorphStrategy::Fade,
                    ..Default::default()
                },
                easing,
            );
    }

    // Baseline metrics were already captured from the single cached compile above.

    text.text_paths.ensure(Vec::new()).add_keyframe(t_end_ms, new_paths_vec, easing);
    geometry
        .size
        .ensure(DEFAULT_LAYOUT_HALF_SIZE)
        .add_keyframe(t_end_ms, new_half_size, easing);
    geometry.ensure_layout_size(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
        t_end_ms,
        new_half_size,
        easing,
    );
    text.set_metrics(t_end_ms, ascent, descent, baseline_offset);
    Ok(())
}
