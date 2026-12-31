use animatix_core::error::RenderError;

use crate::font_context::FontContext;
use crate::{CompiledText, TextPath, f32_color_to_rgba8};

use super::layout::{ParagraphBidi, ShapedTextFragment, VisualLayoutItem};
use super::{
    EmitOptions, FastPathFace, HardwarePendingGlyph, clip_line_width, emit_shaped_glyphs,
    finalize_layout, line_alignment, parse_faces, resolve_faces, scaled_line_metrics,
    shape_fragment, space_advance, tokenize_words,
};

/// One measured word: total advance in scene coords, its shaped glyphs, and
/// whether a space separated it from the previous word in the paragraph.
struct WordInfo {
    width: f64,
    fragments: Vec<ShapedTextFragment>,
    space_before: bool,
    source_start: usize,
    source_end: usize,
}

/// One laid-out line: indices into the word table plus its total advance.
#[derive(Default)]
struct LineInfo {
    words: Vec<usize>,
    visual_items: Vec<VisualLayoutItem>,
    total_width: f64,
    source_start: usize,
    source_end: usize,
}

/// Typography shared by the measure and emit phases of the wrapped fast path.
struct LayoutParams<'a> {
    faces: &'a [FastPathFace<'a>],
    size: f32,
    letter_spacing: f32,
    space_width: f64,
    max_width: f32,
    line_height_pts: f32,
    rgba: [u8; 4],
}

/// Shape every word and break the paragraphs into lines at `max_width`.
fn measure_and_break(
    content: &str,
    params: &LayoutParams<'_>,
    wrap: bool,
) -> Result<(Vec<WordInfo>, Vec<LineInfo>), RenderError> {
    let wrap_threshold = if wrap && params.max_width > 0.0 {
        params.max_width as f64
    } else {
        f64::INFINITY
    };

    let mut word_infos: Vec<WordInfo> = Vec::new();
    let mut lines: Vec<LineInfo> = Vec::new();

    let mut paragraph_char_start = 0usize;
    for paragraph in content.split('\n') {
        let p = paragraph.strip_suffix('\r').unwrap_or(paragraph);
        let raw_tokens = tokenize_words(p);
        let paragraph_line_start = lines.len();
        let bidi = ParagraphBidi::new(p);

        if raw_tokens.is_empty() {
            lines.push(LineInfo::default());
            paragraph_char_start += paragraph.chars().count() + 1;
            continue;
        }

        let mut paragraph_word_indices = Vec::with_capacity(raw_tokens.len());
        for token in &raw_tokens {
            let mut fragments = Vec::new();
            let mut token_width = 0.0;
            for fragment in bidi.text_fragments(token.byte_start..token.byte_end) {
                let local = fragment.range.start - token.byte_start;
                let source_char =
                    paragraph_char_start + token.char_start + token.text[..local].chars().count();
                let direction = if fragment.rtl {
                    rustybuzz::Direction::RightToLeft
                } else {
                    rustybuzz::Direction::LeftToRight
                };
                let (width, glyphs) = shape_fragment(
                    &p[fragment.range.clone()],
                    source_char,
                    params.faces,
                    params.size,
                    params.letter_spacing,
                    direction,
                );
                token_width += width;
                fragments.push(ShapedTextFragment {
                    range: fragment.range,
                    width,
                    glyphs,
                });
            }
            let wi_idx = word_infos.len();
            word_infos.push(WordInfo {
                width: token_width,
                fragments,
                space_before: token.space_before,
                source_start: token.byte_start,
                source_end: token.byte_end,
            });
            paragraph_word_indices.push(wi_idx);
        }

        let mut current_line = LineInfo::default();

        for &wi_idx in &paragraph_word_indices {
            let wi = &word_infos[wi_idx];
            let space_needed = if current_line.words.is_empty() {
                0.0
            } else if wi.space_before {
                params.space_width
            } else {
                0.0
            };

            if current_line.total_width + space_needed + wi.width > wrap_threshold
                && !current_line.words.is_empty()
            {
                lines.push(current_line);
                current_line = LineInfo::default();
            }

            if !current_line.words.is_empty() && wi.space_before {
                current_line.total_width += params.space_width;
            }
            if current_line.words.is_empty() {
                current_line.source_start = wi.source_start;
            }
            current_line.source_end = wi.source_end;
            current_line.words.push(wi_idx);
            current_line.total_width += wi.width;
        }
        if !current_line.words.is_empty() {
            lines.push(current_line);
        }

        for line in &mut lines[paragraph_line_start..] {
            let mut items = Vec::new();
            let mut ranges = Vec::new();
            for (line_word_idx, &word_idx) in line.words.iter().enumerate() {
                let word = &word_infos[word_idx];
                if line_word_idx > 0 && word.space_before {
                    let previous = &word_infos[line.words[line_word_idx - 1]];
                    let gap = previous.source_end..word.source_start;
                    if !gap.is_empty() {
                        if !bidi.range_has_single_level(gap.clone()) {
                            return Err(RenderError::TextCompilation(
                                "inter-word whitespace crosses bidi levels".into(),
                            ));
                        }
                        items.push(VisualLayoutItem::Gap);
                        ranges.push((gap.start, gap.end));
                    }
                }
                for (fragment_idx, fragment) in word.fragments.iter().enumerate() {
                    items.push(VisualLayoutItem::Text {
                        word_idx,
                        fragment_idx,
                    });
                    ranges.push((fragment.range.start, fragment.range.end));
                }
            }
            let order =
                bidi.visual_order_for_ranges(&ranges, line.source_start..line.source_end)?;
            line.visual_items = order.into_iter().map(|index| items[index]).collect();
        }
        paragraph_char_start += paragraph.chars().count() + 1;
    }

    Ok((word_infos, lines))
}

/// Emit centered glyph paths for the laid-out lines: per-line alignment,
/// justification, truncation by `max_lines`, and the ellipsis
/// marker on the last surviving line.
fn emit_lines(
    word_infos: &[WordInfo],
    lines: &[LineInfo],
    params: &LayoutParams<'_>,
    max_lines: Option<usize>,
    text_align: &str,
    overflow: &str,
) -> (Vec<TextPath>, Vec<HardwarePendingGlyph>) {
    let truncated_lines = &lines[..max_lines.unwrap_or(lines.len()).min(lines.len())];

    let mut glyphs: Vec<TextPath> = Vec::new();
    let mut y_curr: f64 = -(truncated_lines.len() as f64 * params.line_height_pts as f64) / 2.0; // start at top, centered vertically
    let mut pending_hardware = Vec::new();
    let mut use_hardware = true;

    for (line_idx, line) in truncated_lines.iter().enumerate() {
        let first_glyph = glyphs.len();
        let mut x_curr: f64 = 0.0;
        let line_width = line.total_width;
        let (alignment_width, x_offset) =
            line_alignment(params.max_width, line_width, text_align, overflow);
        let is_last_line = line_idx == truncated_lines.len() - 1;
        let gap_count = line
            .visual_items
            .iter()
            .filter(|item| matches!(item, VisualLayoutItem::Gap))
            .count();
        let is_justify = text_align == "justify"
            && !is_last_line
            && gap_count > 0
            && alignment_width > line_width;
        let extra_space_per_gap = if is_justify {
            (alignment_width - line_width) / gap_count as f64
        } else {
            0.0
        };

        for item in &line.visual_items {
            match *item {
                VisualLayoutItem::Gap => {
                    x_curr += params.space_width + extra_space_per_gap;
                },
                VisualLayoutItem::Text {
                    word_idx,
                    fragment_idx,
                } => {
                    let word = &word_infos[word_idx];
                    let fragment = &word.fragments[fragment_idx];
                    emit_shaped_glyphs(
                        &mut glyphs,
                        &mut pending_hardware,
                        params.faces,
                        &fragment.glyphs,
                        &EmitOptions {
                            size: params.size,
                            rgba: params.rgba,
                            source_line: None,
                            line_idx: line_idx.min(u16::MAX as usize) as u16,
                            word_idx: word_idx.min(u16::MAX as usize) as u16,
                            x: x_curr + x_offset,
                            y: y_curr,
                            outline_gated_hardware: false,
                        },
                    );
                    x_curr += fragment.width;
                },
            }
        }

        let width = f64::from(params.max_width);
        let overflows_width = width > 0.0
            && (line_width > width || glyphs[first_glyph..].iter().any(|g| g.bounds.x1 > width));
        if overflow == "ellipsis"
            && (overflows_width || (is_last_line && lines.len() > truncated_lines.len()))
        {
            trim_line_with_ellipsis(
                &mut glyphs,
                first_glyph,
                params,
                line_idx.min(u16::MAX as usize) as u16,
                x_offset,
                y_curr,
            );
            use_hardware = false;
        }
        if width > 0.0 && matches!(overflow, "clip" | "ellipsis") {
            use_hardware &= clip_line_width(&mut glyphs[first_glyph..], width);
        }

        y_curr += params.line_height_pts as f64;
    }

    if !use_hardware {
        pending_hardware.clear();
    }
    (glyphs, pending_hardware)
}

fn trim_line_with_ellipsis(
    glyphs: &mut Vec<TextPath>,
    start: usize,
    params: &LayoutParams<'_>,
    line: u16,
    x: f64,
    y: f64,
) {
    let (advance, marker) =
        shape_fragment("…", 0, params.faces, params.size, 0.0, rustybuzz::Direction::LeftToRight);
    let width = f64::from(params.max_width);
    let end = if width > 0.0 {
        (width - advance).max(0.0)
    } else {
        f64::INFINITY
    };
    let mut next_x = if width > 0.0 { x.min(end) } else { x };
    let mut keep = start;
    while keep < glyphs.len() {
        let char_idx = glyphs[keep].char_idx;
        let cluster = &glyphs[keep..];
        let count = cluster.iter().take_while(|glyph| glyph.char_idx == char_idx).count();
        let right = cluster[..count].iter().fold(next_x, |right, glyph| right.max(glyph.bounds.x1));
        if right > end {
            break;
        }
        next_x = right;
        keep += count;
    }
    let word = glyphs.get(keep).map_or(0, |glyph| glyph.word_idx);
    glyphs.truncate(keep);
    emit_shaped_glyphs(
        glyphs,
        &mut Vec::new(),
        params.faces,
        &marker,
        &EmitOptions {
            size: params.size,
            rgba: params.rgba,
            source_line: None,
            line_idx: line,
            word_idx: word,
            x: next_x,
            y,
            outline_gated_hardware: false,
        },
    );
}

/// Compile plain text into glyph paths with word wrapping (fast path).
///
/// Like `compile_text_fast`, but wraps text at `max_width` points.
/// Honors `text_align` per line and `overflow` mode.
pub fn compile_text_fast_wrapped(
    content: &str,
    family: &str,
    weight: f32,
    style: &str,
    size: f32,
    line_height: f32,
    color: [f32; 4],
    letter_spacing: f32,
    word_spacing: f32,
    font_ctx: &FontContext,
    max_width: f32,
    max_lines: Option<usize>,
    text_align: &str,
    overflow: &str,
) -> Result<CompiledText, RenderError> {
    let probe: std::borrow::Cow<'_, str> = if overflow == "ellipsis" && !content.contains('…') {
        format!("{content}…").into()
    } else {
        std::borrow::Cow::Borrowed(content)
    };
    let sources = resolve_faces(&probe, family, weight, style, font_ctx, "fast path wrapped")?;
    let faces = parse_faces(&sources, weight, style);
    let Some(primary) = faces.first().map(|face| &face.ttf) else {
        return Err(RenderError::TextCompilation("No usable font face for ordinary text".into()));
    };
    let (ascent_pts, descent_pts, line_height_pts) =
        scaled_line_metrics(primary, size, line_height);

    if content.is_empty() {
        let first_line_baseline = (ascent_pts - descent_pts) * 0.5 - descent_pts;
        return Ok(CompiledText {
            layout_metrics: Some(crate::TextLayoutMetrics {
                width: 0.0,
                height: 0.0,
                lines: 0,
            }),
            glyphs: Vec::new(),
            ascent: ascent_pts,
            descent: descent_pts,
            baseline_offset: first_line_baseline,
            hardware_layout: None,
        });
    }

    let rgba = f32_color_to_rgba8(&color);
    let space_width = space_advance(&faces, size, letter_spacing, word_spacing);
    let params = LayoutParams {
        faces: &faces,
        size,
        letter_spacing,
        space_width,
        max_width,
        line_height_pts,
        rgba,
    };

    let (word_infos, lines) =
        measure_and_break(content, &params, overflow != "ellipsis" || max_lines.is_some())?;
    let layout_metrics = Some(crate::TextLayoutMetrics {
        width: lines.iter().map(|line| line.total_width as f32).fold(0.0, f32::max),
        height: line_height_pts * lines.len() as f32,
        lines: lines.len(),
    });
    if word_infos.is_empty() {
        let first_line_baseline = (ascent_pts - descent_pts) * 0.5 - descent_pts;
        return Ok(CompiledText {
            layout_metrics,
            glyphs: Vec::new(),
            ascent: ascent_pts,
            descent: descent_pts,
            baseline_offset: first_line_baseline,
            hardware_layout: None,
        });
    }

    let (glyphs, pending_hardware) =
        emit_lines(&word_infos, &lines, &params, max_lines, text_align, overflow);

    let mut compiled =
        finalize_layout(glyphs, pending_hardware, &faces, size, ascent_pts, descent_pts);
    compiled.layout_metrics = layout_metrics;
    Ok(compiled)
}
