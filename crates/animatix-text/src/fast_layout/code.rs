//! Direct `rustybuzz` + `ttf_parser` layout and syntax-highlighted shaping
//! for [`crate::TextKind::Code`] blocks, bypassing Typst.

use animatix_core::error::RenderError;
use kurbo::{Affine, BezPath, Rect, Shape as _};
use unicode_segmentation::UnicodeSegmentation;

use crate::code_highlight::{HighlightPalette, HighlightRole, highlight_code_lines};
use crate::font_context::{DEFAULT_CODE_FONT_FAMILY, FontContext};
use crate::geometry::PathBuilder;
use crate::{CompiledText, TextCompileRequest, TextLayoutMetrics, TextPath, is_cjk_char};

use super::layout::{default_ignorable, finalize_layout, parse_faces, resolve_faces};
use super::{FastPathFace, HardwarePendingGlyph};

/// Typst's `raw` show rule renders code at `0.8em` of the surrounding text
/// size. Preserving this scale keeps `Code` sizes consistent across paths.
const RAW_TEXT_EM_SCALE: f32 = 0.8;

/// Disable ligatures and kerning so monospace code columns stay uniform across
/// syntax-highlight span boundaries.
const CODE_SHAPING_FEATURES: [rustybuzz::Feature; 5] = [
    rustybuzz::Feature {
        tag: ttf_parser::Tag::from_bytes(b"liga"),
        value: 0,
        start: 0,
        end: u32::MAX,
    },
    rustybuzz::Feature {
        tag: ttf_parser::Tag::from_bytes(b"clig"),
        value: 0,
        start: 0,
        end: u32::MAX,
    },
    rustybuzz::Feature {
        tag: ttf_parser::Tag::from_bytes(b"calt"),
        value: 0,
        start: 0,
        end: u32::MAX,
    },
    rustybuzz::Feature {
        tag: ttf_parser::Tag::from_bytes(b"dlig"),
        value: 0,
        start: 0,
        end: u32::MAX,
    },
    rustybuzz::Feature {
        tag: ttf_parser::Tag::from_bytes(b"kern"),
        value: 0,
        start: 0,
        end: u32::MAX,
    },
];

struct ShapedCodeGlyph {
    face_idx: usize,
    glyph_id: u16,
    x_offset: f64,
    y_offset: f64,
    char_idx: u16,
    source_range: Option<[u32; 2]>,
    caret_x: f64,
    has_outline_candidate: bool,
}

struct PlacedPiece {
    width: f64,
    glyphs: Vec<ShapedCodeGlyph>,
    rgba: [u8; 4],
    word_idx: u16,
}

struct WrapUnit {
    pieces: Vec<PlacedPiece>,
    width: f64,
    is_whitespace: bool,
    is_line_prefix: bool,
}

struct VisualCodeLine {
    source_line: Option<u32>,
    pieces: Vec<PlacedPiece>,
    total_width: f64,
}

struct CodeLayoutParams<'a> {
    faces: &'a [FastPathFace<'a>],
    size: f32,
    line_height_pts: f32,
    max_width: f32,
    max_lines: Option<usize>,
    text_align: &'a str,
    overflow: &'a str,
    base_rgba: [u8; 4],
}

/// Compile a `Code` request directly using lightweight highlighting and `rustybuzz`.
pub fn compile_code_fast(
    request: &TextCompileRequest<'_>,
    font_ctx: &FontContext,
) -> Result<CompiledText, RenderError> {
    let effective_size = request.style.font_size * RAW_TEXT_EM_SCALE;
    let family = resolve_code_font_family(request.style.font_family, font_ctx);
    let probe: std::borrow::Cow<'_, str> =
        if request.overflow == "ellipsis" && !request.content.contains('…') {
            format!("{}…", request.content).into()
        } else {
            std::borrow::Cow::Borrowed(request.content)
        };
    let sources = resolve_faces(
        &probe,
        family,
        request.style.font_weight,
        request.style.font_style,
        font_ctx,
        "fast code path",
    )?;
    let faces = parse_faces(&sources, request.style.font_weight, request.style.font_style);
    let Some(primary) = faces.first().map(|face| &face.ttf) else {
        return Err(RenderError::TextCompilation("No usable font face for code".into()));
    };

    let font_scale = effective_size / primary.units_per_em() as f32;
    let ascent = primary.ascender() as f32;
    let descent = primary.descender() as f32;
    let line_gap = primary.line_gap() as f32;
    let ascent_pts = ascent * font_scale;
    let descent_pts = descent * font_scale;
    let lh_mult = if request.style.line_height.is_finite() && request.style.line_height > 0.0 {
        request.style.line_height
    } else {
        1.2
    };
    let line_height_pts = (ascent - descent + line_gap) * font_scale * lh_mult;

    if request.content.is_empty() {
        return Ok(CompiledText {
            layout_metrics: Some(TextLayoutMetrics {
                width: 0.0,
                height: 0.0,
                lines: 0,
            }),
            glyphs: Vec::new(),
            ascent: ascent_pts,
            descent: descent_pts,
            baseline_offset: 0.0,
            hardware_layout: None,
        });
    }

    let tab_width = usize::from(request.code.tab_width.max(1));
    let normalized = normalize_code_source(request.content, tab_width);
    let logical_lines = build_logical_lines(&normalized, request.language);
    let base_rgba = request.solid_rgba();
    let visual_lines =
        build_visual_lines(&logical_lines, request, &faces, effective_size, base_rgba);

    let layout_metrics = Some(TextLayoutMetrics {
        width: visual_lines.iter().map(|line| line.total_width as f32).fold(0.0, f32::max),
        height: line_height_pts * visual_lines.len() as f32,
        lines: visual_lines.len(),
    });

    let params = CodeLayoutParams {
        faces: &faces,
        size: effective_size,
        line_height_pts,
        max_width: request.max_width,
        max_lines: request.max_lines,
        text_align: request.text_align,
        overflow: request.overflow,
        base_rgba,
    };

    let (glyphs, pending_hardware) = emit_code_lines(&visual_lines, &params);
    let mut compiled =
        finalize_layout(glyphs, pending_hardware, &faces, effective_size, ascent_pts, descent_pts);
    compiled.layout_metrics = layout_metrics;
    Ok(compiled)
}

fn resolve_code_font_family<'a>(requested: &'a str, font_ctx: &FontContext) -> &'a str {
    if requested.is_empty()
        || (requested.eq_ignore_ascii_case("monospace") && !font_ctx.has_family(requested))
    {
        DEFAULT_CODE_FONT_FAMILY
    } else {
        requested
    }
}

fn normalize_code_source(code: &str, tab_width: usize) -> String {
    let mut expanded = String::with_capacity(code.len());
    let mut column = 0usize;
    let mut chars = code.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                expanded.push('\n');
                column = 0;
            },
            '\n' => {
                expanded.push('\n');
                column = 0;
            },
            '\t' => {
                let spaces = tab_width - column % tab_width;
                expanded.extend(std::iter::repeat_n(' ', spaces));
                column += spaces;
            },
            _ => {
                expanded.push(ch);
                column += 1;
            },
        }
    }
    expanded
}

fn build_logical_lines(normalized: &str, language: &str) -> Vec<Vec<(String, HighlightRole)>> {
    if !language.is_empty() {
        if let Some(lines) = highlight_code_lines(normalized, language) {
            return lines;
        }
        tracing::warn!(
            "Code: unknown 'language' {:?}; rendering without syntax highlighting",
            language
        );
    }
    normalized
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                Vec::new()
            } else {
                vec![(line.to_string(), HighlightRole::Base)]
            }
        })
        .collect()
}

fn role_rgba(
    role: HighlightRole,
    palette: Option<&HighlightPalette>,
    base_rgba: [u8; 4],
) -> [u8; 4] {
    let color = match palette {
        Some(palette) => palette.resolve_role(role),
        None => HighlightPalette::default_role_color(role),
    };
    match color {
        Some(c) => [
            (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            (c[3].clamp(0.0, 1.0) * 255.0).round() as u8,
        ],
        None => base_rgba,
    }
}

fn build_visual_lines(
    logical_lines: &[Vec<(String, HighlightRole)>],
    request: &TextCompileRequest<'_>,
    faces: &[FastPathFace<'_>],
    size: f32,
    base_rgba: [u8; 4],
) -> Vec<VisualCodeLine> {
    let wrap =
        request.max_width > 0.0 && (request.overflow != "ellipsis" || request.max_lines.is_some());
    let wrap_threshold = if wrap {
        f64::from(request.max_width)
    } else {
        f64::INFINITY
    };
    let last_line_num = request
        .code
        .first_line
        .saturating_add(logical_lines.len().saturating_sub(1) as u32);
    let num_width = last_line_num.to_string().len();

    let mut visual_lines = Vec::with_capacity(logical_lines.len());
    let mut char_cursor = 0usize;
    let mut source_char_cursor = 0usize;
    let mut word_cursor = 0usize;

    for (orig_line_idx, spans) in logical_lines.iter().enumerate() {
        let source_line = if request.code.track_lines {
            u32::try_from(orig_line_idx).ok()
        } else {
            None
        };
        let mut units = Vec::new();
        if request.code.line_numbers {
            let number = request.code.first_line.saturating_add(orig_line_idx as u32);
            let prefix = format!("{number:>num_width$}  ");
            let (width, glyphs) = shape_code_text(
                &prefix,
                char_cursor,
                None,
                faces,
                size,
                request.style.letter_spacing,
                request.style.word_spacing,
            );
            char_cursor += prefix.chars().count();
            let word_idx = word_cursor.min(u16::MAX as usize) as u16;
            word_cursor += 1;
            units.push(WrapUnit {
                pieces: vec![PlacedPiece {
                    width,
                    glyphs,
                    rgba: base_rgba,
                    word_idx,
                }],
                width,
                is_whitespace: false,
                is_line_prefix: true,
            });
        }
        collect_line_units(
            spans,
            request,
            faces,
            size,
            base_rgba,
            &mut char_cursor,
            &mut source_char_cursor,
            &mut word_cursor,
            &mut units,
        );
        // Account for the `\n` separating logical lines in `normalized`.
        source_char_cursor += 1;
        wrap_units_into_visual_lines(units, source_line, wrap_threshold, &mut visual_lines);
    }
    visual_lines
}

#[allow(clippy::too_many_arguments)]
fn collect_line_units(
    spans: &[(String, HighlightRole)],
    request: &TextCompileRequest<'_>,
    faces: &[FastPathFace<'_>],
    size: f32,
    base_rgba: [u8; 4],
    char_cursor: &mut usize,
    source_char_cursor: &mut usize,
    word_cursor: &mut usize,
    units: &mut Vec<WrapUnit>,
) {
    let mut active_word: Option<(Vec<PlacedPiece>, f64)> = None;
    let flush_word = |active: &mut Option<(Vec<PlacedPiece>, f64)>,
                      units: &mut Vec<WrapUnit>,
                      word_cursor: &mut usize| {
        if let Some((pieces, width)) = active.take() {
            units.push(WrapUnit {
                pieces,
                width,
                is_whitespace: false,
                is_line_prefix: false,
            });
            *word_cursor += 1;
        }
    };

    for (span_text, role) in spans {
        let rgba = role_rgba(*role, request.palette, base_rgba);
        for (segment, is_ws, can_break_before) in split_code_segments(span_text) {
            if is_ws {
                flush_word(&mut active_word, units, word_cursor);
                let (width, glyphs) = shape_code_text(
                    segment,
                    *char_cursor,
                    Some(*source_char_cursor),
                    faces,
                    size,
                    request.style.letter_spacing,
                    request.style.word_spacing,
                );
                let chars = segment.chars().count();
                *char_cursor += chars;
                *source_char_cursor += chars;
                units.push(WrapUnit {
                    pieces: vec![PlacedPiece {
                        width,
                        glyphs,
                        rgba,
                        word_idx: (*word_cursor).min(u16::MAX as usize) as u16,
                    }],
                    width,
                    is_whitespace: true,
                    is_line_prefix: false,
                });
                continue;
            }
            if can_break_before {
                flush_word(&mut active_word, units, word_cursor);
            }
            let word_idx = (*word_cursor).min(u16::MAX as usize) as u16;
            let (width, glyphs) = shape_code_text(
                segment,
                *char_cursor,
                Some(*source_char_cursor),
                faces,
                size,
                request.style.letter_spacing,
                request.style.word_spacing,
            );
            let chars = segment.chars().count();
            *char_cursor += chars;
            *source_char_cursor += chars;
            let piece = PlacedPiece {
                width,
                glyphs,
                rgba,
                word_idx,
            };
            match &mut active_word {
                Some((pieces, total)) => {
                    pieces.push(piece);
                    *total += width;
                },
                None => active_word = Some((vec![piece], width)),
            }
        }
    }
    flush_word(&mut active_word, units, word_cursor);
}

/// Split a span into `(segment, is_whitespace, can_break_before)` segments.
/// Whitespace stays intact (never dropped); non-whitespace splits only around
/// CJK characters so code operators (`->`, `!=`, `::`) never break mid-token.
fn split_code_segments(text: &str) -> Vec<(&str, bool, bool)> {
    let mut out = Vec::new();
    let mut iter = text.char_indices().peekable();
    while let Some((start, first)) = iter.next() {
        if first.is_whitespace() {
            let mut end = start + first.len_utf8();
            while let Some(&(pos, ch)) = iter.peek() {
                if !ch.is_whitespace() {
                    break;
                }
                end = pos + ch.len_utf8();
                iter.next();
            }
            out.push((&text[start..end], true, true));
        } else if is_cjk_char(first) {
            let end = start + first.len_utf8();
            out.push((&text[start..end], false, true));
        } else {
            let mut end = start + first.len_utf8();
            while let Some(&(pos, ch)) = iter.peek() {
                if ch.is_whitespace() || is_cjk_char(ch) {
                    break;
                }
                end = pos + ch.len_utf8();
                iter.next();
            }
            out.push((&text[start..end], false, false));
        }
    }
    out
}

fn wrap_units_into_visual_lines(
    units: Vec<WrapUnit>,
    source_line: Option<u32>,
    wrap_threshold: f64,
    visual_lines: &mut Vec<VisualCodeLine>,
) {
    let mut current_pieces: Vec<PlacedPiece> = Vec::new();
    let mut current_width = 0.0f64;
    let mut has_visible = false;
    let mut pending_ws: Vec<WrapUnit> = Vec::new();
    let mut pending_ws_width = 0.0f64;
    let mut emitted_for_line = false;

    for unit in units {
        if unit.is_whitespace {
            pending_ws_width += unit.width;
            pending_ws.push(unit);
            continue;
        }
        let needed = current_width + pending_ws_width + unit.width;
        if has_visible && needed > wrap_threshold {
            visual_lines.push(VisualCodeLine {
                source_line,
                pieces: std::mem::take(&mut current_pieces),
                total_width: current_width,
            });
            emitted_for_line = true;
            current_width = 0.0;
            pending_ws.clear();
            pending_ws_width = 0.0;
        } else if !pending_ws.is_empty() {
            for ws in pending_ws.drain(..) {
                current_width += ws.width;
                current_pieces.extend(ws.pieces);
            }
            pending_ws_width = 0.0;
        }
        current_width += unit.width;
        current_pieces.extend(unit.pieces);
        if !unit.is_line_prefix {
            has_visible = true;
        }
    }

    if !current_pieces.is_empty() || !emitted_for_line {
        visual_lines.push(VisualCodeLine {
            source_line,
            pieces: current_pieces,
            total_width: current_width,
        });
    }
}

fn shape_code_text(
    text: &str,
    char_idx_start: usize,
    source_char_start: Option<usize>,
    faces: &[FastPathFace<'_>],
    size: f32,
    letter_spacing: f32,
    word_spacing: f32,
) -> (f64, Vec<ShapedCodeGlyph>) {
    if text.is_empty() || faces.is_empty() {
        return (0.0, Vec::new());
    }
    let mut glyphs = Vec::new();
    let mut total_width = 0.0f64;
    let letter_spacing_f64 = f64::from(letter_spacing);
    let word_spacing_f64 = f64::from(word_spacing);

    let mut face_runs: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
    for (start, grapheme) in text.grapheme_indices(true) {
        let end = start + grapheme.len();
        let face_idx = best_face_for_cluster(grapheme, faces);
        if let Some((last_range, last_face)) = face_runs.last_mut()
            && *last_face == face_idx
            && last_range.end == start
        {
            last_range.end = end;
        } else {
            face_runs.push((start..end, face_idx));
        }
    }

    for (range, face_idx) in face_runs {
        let face = &faces[face_idx];
        let run_text = &text[range.clone()];
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(run_text);
        buffer.set_direction(rustybuzz::Direction::LeftToRight);
        let shaped = rustybuzz::shape(&face.rb, &CODE_SHAPING_FEATURES, buffer);
        let font_scale = f64::from(size / face.ttf.units_per_em() as f32);
        let infos = shaped.glyph_infos();
        let positions = shaped.glyph_positions();

        let mut last_glyph_for_cluster = std::collections::HashMap::new();
        for (idx, info) in infos.iter().enumerate() {
            last_glyph_for_cluster.insert(info.cluster, idx);
        }
        let mut cluster_starts: Vec<_> = infos.iter().map(|info| info.cluster as usize).collect();
        cluster_starts.sort_unstable();
        cluster_starts.dedup();

        for (glyph_index, (info, pos)) in infos.iter().zip(positions).enumerate() {
            let cluster_ends = last_glyph_for_cluster.get(&info.cluster) == Some(&glyph_index);
            let cluster_start = info.cluster as usize;
            let next_cluster = cluster_starts.partition_point(|s| *s <= cluster_start);
            let cluster_end = cluster_starts.get(next_cluster).copied().unwrap_or(run_text.len());
            let cluster_slice = &run_text[cluster_start..cluster_end];
            let cluster_is_visible = cluster_slice.chars().any(|ch| !default_ignorable(ch));
            let is_space = cluster_slice.chars().all(char::is_whitespace);
            let tracking = if cluster_ends && cluster_is_visible {
                letter_spacing_f64 + if is_space { word_spacing_f64 } else { 0.0 }
            } else {
                0.0
            };
            let advance = f64::from(pos.x_advance) * font_scale + tracking;
            if info.glyph_id == 0 && is_space {
                total_width += advance;
                continue;
            }
            let local_chars = text[..range.start + cluster_start].chars().count();
            let cluster_chars = cluster_slice.chars().count();
            let char_idx = (char_idx_start + local_chars).min(u16::MAX as usize) as u16;
            let source_range = source_char_start.map(|base| {
                let start_c = (base + local_chars).min(u32::MAX as usize) as u32;
                let end_c = (base + local_chars + cluster_chars).min(u32::MAX as usize) as u32;
                [start_c, end_c]
            });
            glyphs.push(ShapedCodeGlyph {
                face_idx,
                glyph_id: info.glyph_id as u16,
                x_offset: total_width + f64::from(pos.x_offset) * font_scale,
                y_offset: -(f64::from(pos.y_offset) * font_scale),
                char_idx,
                source_range,
                caret_x: total_width + advance,
                has_outline_candidate: !is_space,
            });
            total_width += advance;
        }
    }
    (total_width, glyphs)
}

fn best_face_for_cluster(cluster: &str, faces: &[FastPathFace<'_>]) -> usize {
    let mut best_face = 0;
    let mut best_missing = usize::MAX;
    for (index, face) in faces.iter().enumerate() {
        let missing = cluster
            .chars()
            .filter(|ch| !default_ignorable(*ch) && face.ttf.glyph_index(*ch).is_none())
            .count();
        if missing == 0 {
            return index;
        }
        if missing < best_missing {
            best_face = index;
            best_missing = missing;
        }
    }
    best_face
}

fn emit_code_lines(
    visual_lines: &[VisualCodeLine],
    params: &CodeLayoutParams<'_>,
) -> (Vec<TextPath>, Vec<HardwarePendingGlyph>) {
    let visible_count = params.max_lines.unwrap_or(visual_lines.len()).min(visual_lines.len());
    let truncated = &visual_lines[..visible_count];

    let mut glyphs = Vec::new();
    let mut pending_hardware = Vec::new();
    let mut use_hardware = true;
    let mut y_curr = -(truncated.len() as f64 * f64::from(params.line_height_pts)) / 2.0;

    for (line_idx, line) in truncated.iter().enumerate() {
        let first_glyph = glyphs.len();
        let line_width = line.total_width;
        let alignment_width = if params.max_width.is_finite() && params.max_width > 0.0 {
            f64::from(params.max_width)
        } else {
            line_width
        };
        let constrained_width = if params.max_width > 0.0 && params.overflow != "visible" {
            line_width.min(alignment_width)
        } else {
            line_width
        };
        let x_offset = match params.text_align {
            "center" => (alignment_width - constrained_width) / 2.0,
            "right" => alignment_width - constrained_width,
            _ => 0.0,
        };

        let mut x_curr = 0.0f64;
        for piece in &line.pieces {
            if !piece.glyphs.is_empty() && piece.rgba != params.base_rgba {
                use_hardware = false;
            }
            emit_code_glyphs(
                &mut glyphs,
                &mut pending_hardware,
                params.faces,
                &piece.glyphs,
                params.size,
                piece.rgba,
                line.source_line,
                line_idx.min(u16::MAX as usize) as u16,
                piece.word_idx,
                x_curr + x_offset,
                y_curr,
            );
            x_curr += piece.width;
        }

        let width = f64::from(params.max_width);
        let is_last_line = line_idx + 1 == truncated.len();
        let overflows_width = width > 0.0
            && (line_width > width || glyphs[first_glyph..].iter().any(|g| g.bounds.x1 > width));
        if params.overflow == "ellipsis"
            && (overflows_width || (is_last_line && visual_lines.len() > truncated.len()))
        {
            trim_code_line_with_ellipsis(
                &mut glyphs,
                first_glyph,
                params,
                line.source_line,
                line_idx.min(u16::MAX as usize) as u16,
                x_offset,
                line_width,
                y_curr,
            );
            use_hardware = false;
        }
        if width > 0.0 && matches!(params.overflow, "clip" | "ellipsis") {
            use_hardware &= clip_line_width(&mut glyphs[first_glyph..], width);
        }

        y_curr += f64::from(params.line_height_pts);
    }

    if !use_hardware {
        pending_hardware.clear();
    }
    (glyphs, pending_hardware)
}

#[allow(clippy::too_many_arguments)]
fn emit_code_glyphs(
    glyphs: &mut Vec<TextPath>,
    pending_hardware: &mut Vec<HardwarePendingGlyph>,
    faces: &[FastPathFace<'_>],
    shaped: &[ShapedCodeGlyph],
    size: f32,
    rgba: [u8; 4],
    source_line: Option<u32>,
    line_idx: u16,
    word_idx: u16,
    x: f64,
    y: f64,
) {
    for g in shaped {
        let face = &faces[g.face_idx];
        let glyph_scale = size / (face.ttf.units_per_em() as f32);

        let mut builder = PathBuilder(BezPath::new());
        if face.ttf.outline_glyph(ttf_parser::GlyphId(g.glyph_id), &mut builder).is_some() {
            if g.has_outline_candidate {
                pending_hardware.push(HardwarePendingGlyph {
                    face_idx: g.face_idx,
                    id: u32::from(g.glyph_id),
                    x: (x + g.x_offset) as f32,
                    y: (y + g.y_offset) as f32,
                });
            }
            let mut final_path = builder.0;
            let scale_affine =
                Affine::scale_non_uniform(f64::from(glyph_scale), -f64::from(glyph_scale));
            let translate = Affine::translate(kurbo::Vec2::new(x + g.x_offset, y + g.y_offset));
            final_path.apply_affine(translate * scale_affine);

            let bounds = final_path.bounding_box();
            glyphs.push(TextPath {
                source_line,
                source_range: g.source_range,
                caret: Some((x + g.caret_x, false)),
                path: std::sync::Arc::new(final_path),
                clips: Vec::new(),
                color: rgba,
                opacity: 1.0,
                line_idx,
                word_idx,
                char_idx: g.char_idx,
                baseline_y: y,
                glyph_center: [0.0, 0.0],
                bounds,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn trim_code_line_with_ellipsis(
    glyphs: &mut Vec<TextPath>,
    start: usize,
    params: &CodeLayoutParams<'_>,
    source_line: Option<u32>,
    line_idx: u16,
    x_offset: f64,
    line_width: f64,
    y: f64,
) {
    let next_char = glyphs[start..].last().map_or(0, |g| usize::from(g.char_idx).saturating_add(1));
    let (_, marker) = shape_code_text("…", next_char, None, params.faces, params.size, 0.0, 0.0);
    let advance = marker.last().map_or(0.0, |g| g.caret_x);
    let width = f64::from(params.max_width);
    let end = if width > 0.0 {
        (width - advance).max(0.0)
    } else {
        f64::INFINITY
    };

    let mut next_x = x_offset;
    let mut keep = start;
    while keep < glyphs.len() {
        let char_idx = glyphs[keep].char_idx;
        let cluster = &glyphs[keep..];
        let count = cluster.iter().take_while(|g| g.char_idx == char_idx).count();
        let right = cluster[..count]
            .iter()
            .fold(next_x, |r, g| r.max(g.bounds.x1).max(g.caret.map_or(g.bounds.x1, |(cx, _)| cx)));
        if right > end {
            break;
        }
        next_x = right;
        keep += count;
    }
    if keep == glyphs.len() && width <= 0.0 {
        next_x = next_x.max(x_offset + line_width);
    } else if keep == start && width > 0.0 {
        next_x = x_offset.min(end);
    }

    let word_idx = glyphs.get(keep).map_or(0, |g| g.word_idx);
    glyphs.truncate(keep);
    emit_code_glyphs(
        glyphs,
        &mut Vec::new(),
        params.faces,
        &marker,
        params.size,
        params.base_rgba,
        source_line,
        line_idx,
        word_idx,
        next_x,
        y,
    );
}

fn clip_line_width(glyphs: &mut [TextPath], width: f64) -> bool {
    let mut unchanged = true;
    for glyph in glyphs {
        if glyph.bounds.x0 < 0.0 || glyph.bounds.x1 > width {
            let bounds = Rect::new(0.0, glyph.bounds.y0, width, glyph.bounds.y1);
            glyph.apply_clip(&bounds.to_path(0.0), bounds);
            unchanged = false;
        }
    }
    unchanged
}
