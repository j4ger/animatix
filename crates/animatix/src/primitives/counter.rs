//! Prebaked rolling counter / odometer primitive.
//!
//! Extracts digit glyphs `0..=9`, `","`, `"."`, `"-"` at build time once,
//! unifies column width to `col_width = max(advance(0..=9))` so proportional
//! fonts do not jitter horizontally, and renders vertical rolling digits
//! with baseline/slot clipping.

use crate::ast::{Expr, Property};
use crate::diagnostics::Diagnostic;
use crate::primitives::{AssignmentCtx, EvaluateCtx, Primitive, RenderCommand};
use crate::renderer::error::RenderError;
use crate::renderer::text::{TextCompileRequest, TextKind, TextStyle};
use crate::renderer::types::TextPath;
use crate::timeline::{Environment, SceneDimensions};

/// Default font size shared by Counter declarations and carry-cache rebuilds.
pub(crate) const DEFAULT_FONT_SIZE: f32 = 48.0;

/// Prebaked data for rolling counter glyphs.
#[derive(Clone, Debug)]
pub struct CounterData {
    /// Digit paths for '0'..='9', centered within `col_width`.
    pub digits: Vec<Vec<TextPath>>,
    /// Monospace column width for digits.
    pub col_width: f32,
    /// Line / slot height for clipping and vertical travel.
    pub slot_height: f32,
    /// Comma paths and width.
    pub comma: (Vec<TextPath>, f32),
    /// Decimal point paths and width.
    pub dot: (Vec<TextPath>, f32),
    /// Minus sign paths and width.
    pub minus: (Vec<TextPath>, f32),
    /// Prefix paths and width.
    pub prefix: (Vec<TextPath>, f32),
    /// Prefix source text, used to detect frame-time changes.
    pub prefix_text: String,
    /// Suffix paths and width.
    pub suffix: (Vec<TextPath>, f32),
    /// Suffix source text, used to detect frame-time changes.
    pub suffix_text: String,
    /// Typography used to compile the cached glyph set.
    pub font_family: String,
    pub font_size: f32,
    pub font_weight: f32,
    pub font_style: String,
    pub line_height: f32,
    /// Compilation tint; actual per-frame tint is carried by the render command.
    pub color_rgba: [f32; 4],
    /// Initial value.
    pub initial_value: f32,
    /// Decimals count.
    pub decimals: u32,
    /// Comma flag.
    pub use_comma: bool,
    /// Font ascent for baseline alignment and clip bounds.
    pub ascent: f32,
    /// Font descent.
    pub descent: f32,
    /// Reference baseline Y offset of compiled digits for aligning punctuation and affixes.
    pub digit_baseline_offset: f32,
    /// Advance width of a single space character in this counter's font/size.
    pub space_width: f32,
    /// Tight vertical clip window `[y0, y1]` derived from prebaked glyph ink bounds.
    pub clip_y_bounds: [f32; 2],
}

pub struct PrebakedCounter {
    pub data: CounterData,
    pub initial_half_size: [f32; 2],
}

pub fn prebake_counter(
    font_family: &str,
    font_size: f32,
    font_weight: f32,
    font_style: &str,
    line_height: f32,
    color_rgba: [f32; 4],
    initial_value: f32,
    decimals: u32,
    use_comma: bool,
    prefix_str: &str,
    suffix_str: &str,
    font_ctx: &crate::renderer::text::FontContext,
) -> Result<PrebakedCounter, RenderError> {
    let mut raw_digits = Vec::with_capacity(10);
    let mut widths = Vec::with_capacity(10);
    let mut ascent = 0.0f32;
    let mut descent = 0.0f32;
    let mut digit_baseline_offset = 0.0f32;

    for d in 0..=9 {
        let text_s = d.to_string();
        let request = TextCompileRequest::new(
            TextKind::Text,
            &text_s,
            TextStyle {
                font_weight,
                font_style,
                line_height,
                color: color_rgba,
                ..TextStyle::new(font_family, font_size)
            },
        );
        let compiled = crate::renderer::text::compile_text_cached(&request, font_ctx)?;
        ascent = ascent.max(compiled.ascent);
        // Font descents are negative. Keep the most negative value so the
        // complete line box is available for rolling and clipping.
        descent = descent.min(compiled.descent);
        if d == 0 {
            digit_baseline_offset = compiled.baseline_offset;
        }
        let w = compiled.half_size[0] * 2.0;
        widths.push(w);
        raw_digits.push((compiled.paths.to_vec(), w, compiled.baseline_offset));
    }

    let col_width = widths.iter().copied().fold(0.0f32, f32::max);
    let slot_height = if (ascent - descent) > 0.0 {
        ascent - descent
    } else {
        font_size * line_height
    };
    let space_width = {
        let pair_req = TextCompileRequest::new(
            TextKind::Text,
            "0 0",
            TextStyle {
                font_weight,
                font_style,
                line_height,
                color: color_rgba,
                ..TextStyle::new(font_family, font_size)
            },
        );
        let zero_w = widths.first().copied().unwrap_or(0.0);
        crate::renderer::text::compile_text_cached(&pair_req, font_ctx)
            .ok()
            .map(|c| (c.half_size[0] * 2.0 - 2.0 * zero_w).max(font_size * 0.2))
            .unwrap_or(font_size * 0.28)
    };

    // Center each digit in col_width and align all digits to the shared baseline.
    let mut digits = Vec::with_capacity(10);
    for (paths, _width, baseline) in raw_digits {
        let dy = digit_baseline_offset - baseline;
        digits.push(translate_paths(&paths, col_width / 2.0, dy));
    }

    let compile_sym = |sym: &str| -> Result<(Vec<TextPath>, f32), RenderError> {
        compile_counter_symbol(
            sym,
            font_family,
            font_size,
            font_weight,
            font_style,
            line_height,
            color_rgba,
            digit_baseline_offset,
            space_width,
            font_ctx,
        )
    };

    let comma = compile_sym(",")?;
    let dot = compile_sym(".")?;
    let minus = compile_sym("-")?;
    let prefix = compile_sym(prefix_str)?;
    let suffix = compile_sym(suffix_str)?;

    let mut ink_y0 = f64::INFINITY;
    let mut ink_y1 = f64::NEG_INFINITY;
    let mut include_paths = |paths: &[TextPath]| {
        for tp in paths {
            if tp.bounds.area() > 0.0 {
                ink_y0 = ink_y0.min(tp.bounds.y0);
                ink_y1 = ink_y1.max(tp.bounds.y1);
            }
        }
    };
    for digit_paths in &digits {
        include_paths(digit_paths);
    }
    include_paths(&comma.0);
    include_paths(&dot.0);
    include_paths(&minus.0);
    include_paths(&prefix.0);
    include_paths(&suffix.0);

    let half_slot = (slot_height * 0.5) as f64;
    let clip_y_bounds = if ink_y0.is_finite() && ink_y1.is_finite() && ink_y1 > ink_y0 {
        let half_ink = (-ink_y0).max(ink_y1).min(half_slot) + 2.0;
        [-half_ink as f32, half_ink as f32]
    } else {
        [(-half_slot - 2.0) as f32, (half_slot + 2.0) as f32]
    };

    let data = CounterData {
        digits,
        col_width,
        slot_height,
        comma,
        dot,
        minus,
        prefix,
        prefix_text: prefix_str.to_owned(),
        suffix,
        suffix_text: suffix_str.to_owned(),
        font_family: font_family.to_owned(),
        font_size,
        font_weight,
        font_style: font_style.to_owned(),
        line_height,
        color_rgba,
        initial_value,
        decimals,
        use_comma,
        ascent,
        descent,
        digit_baseline_offset,
        space_width,
        clip_y_bounds,
    };

    let (_, initial_clip) = render_counter_columns(&data, initial_value, decimals, use_comma);
    let initial_width = initial_clip.width() as f32;
    let initial_height = initial_clip.height() as f32;
    let initial_half_size = [initial_width / 2.0, initial_height / 2.0];

    Ok(PrebakedCounter {
        data,
        initial_half_size,
    })
}

fn translate_paths(source: &[TextPath], dx: f32, dy: f32) -> Vec<TextPath> {
    source
        .iter()
        .map(|tp| {
            let mut new_tp = tp.clone();
            new_tp.translate((dx as f64, dy as f64));
            new_tp
        })
        .collect()
}

pub fn render_counter_columns(
    data: &CounterData,
    value: f32,
    decimals: u32,
    use_comma: bool,
) -> (Vec<TextPath>, kurbo::Rect) {
    render_counter_columns_with_affixes(data, value, decimals, use_comma, None, None)
}

fn compile_counter_symbol(
    text: &str,
    font_family: &str,
    font_size: f32,
    font_weight: f32,
    font_style: &str,
    line_height: f32,
    color_rgba: [f32; 4],
    digit_baseline_offset: f32,
    space_width: f32,
    font_ctx: &crate::renderer::text::FontContext,
) -> Result<(Vec<TextPath>, f32), RenderError> {
    if text.is_empty() {
        return Ok((Vec::new(), 0.0));
    }
    let leading_spaces = text.chars().take_while(|c| c.is_whitespace()).count();
    let total_chars = text.chars().count();
    if leading_spaces == total_chars {
        return Ok((Vec::new(), total_chars as f32 * space_width));
    }
    let trailing_spaces = text.chars().rev().take_while(|c| c.is_whitespace()).count();
    let request = TextCompileRequest::new(
        TextKind::Text,
        text,
        TextStyle {
            font_weight,
            font_style,
            line_height,
            color: color_rgba,
            ..TextStyle::new(font_family, font_size)
        },
    );
    let compiled = crate::renderer::text::compile_text_cached(&request, font_ctx)?;
    let ink_width = compiled.half_size[0] * 2.0;
    let total_width = ink_width + (leading_spaces + trailing_spaces) as f32 * space_width;
    let dx = (leading_spaces as f32 - trailing_spaces as f32) * space_width * 0.5;
    let dy = digit_baseline_offset - compiled.baseline_offset;
    let paths = if dx.abs() > 1e-4 || dy.abs() > 1e-4 {
        translate_paths(&compiled.paths, dx, dy)
    } else {
        compiled.paths.to_vec()
    };
    Ok((paths, total_width))
}

/// Compile one counter prefix/suffix with the existing bounded text cache.
pub fn compile_counter_affix(
    text: &str,
    data: &CounterData,
    font_ctx: &crate::renderer::text::FontContext,
) -> Result<(Vec<TextPath>, f32), RenderError> {
    compile_counter_symbol(
        text,
        &data.font_family,
        data.font_size,
        data.font_weight,
        &data.font_style,
        data.line_height,
        data.color_rgba,
        data.digit_baseline_offset,
        data.space_width,
        font_ctx,
    )
}

/// Compute the exact clip half-size `[half_w, half_h]` of a `Counter` at a given
/// value and formatting state in O(1) time without generating glyph paths.
pub fn counter_half_size(
    data: &CounterData,
    value: f32,
    decimals: u32,
    use_comma: bool,
    roll: bool,
    prefix_width: Option<f32>,
    suffix_width: Option<f32>,
) -> [f32; 2] {
    let safe_value = if value.is_finite() { value } else { 0.0 };
    let decimals = decimals.min(9);
    let scale_u64 = 10u64.pow(decimals);
    let scale = scale_u64 as f64;
    let max_scaled = u64::MAX as f64;
    let abs_scaled = ((safe_value.abs() as f64) * scale).min(max_scaled);
    let (floor_scaled, frac) = if roll {
        if abs_scaled >= max_scaled {
            (u64::MAX, 0.0)
        } else {
            let floored = abs_scaled.floor() as u64;
            (floored, (abs_scaled - floored as f64).clamp(0.0, 1.0) as f32)
        }
    } else {
        (abs_scaled.round() as u64, 0.0)
    };
    let is_negative = safe_value < 0.0 && (floor_scaled > 0 || frac > 0.0);

    let int_part = if decimals > 0 {
        floor_scaled / scale_u64
    } else {
        floor_scaled
    };
    let int_digit_count = if int_part == 0 {
        1usize
    } else {
        int_part.ilog10() as usize + 1
    };
    let comma_count = if use_comma && data.comma.1 > 0.0 {
        (int_digit_count - 1) / 3
    } else {
        0
    };

    let mut total_width = 0.0f32;
    if is_negative && data.minus.1 > 0.0 {
        total_width += data.minus.1;
    }
    let prefix_w = prefix_width.unwrap_or(data.prefix.1);
    if prefix_w > 0.0 {
        total_width += prefix_w;
    }
    total_width += int_digit_count as f32 * data.col_width;
    total_width += comma_count as f32 * data.comma.1;
    if decimals > 0 && data.dot.1 > 0.0 {
        total_width += data.dot.1 + decimals as f32 * data.col_width;
    }
    let suffix_w = suffix_width.unwrap_or(data.suffix.1);
    if suffix_w > 0.0 {
        total_width += suffix_w;
    }

    let clip_half_h = (data.clip_y_bounds[1] - data.clip_y_bounds[0]) * 0.5;
    [total_width * 0.5 + 4.0, clip_half_h]
}

/// Render with optional frame-time prefix and suffix glyphs (with rolling enabled).
pub fn render_counter_columns_with_affixes(
    data: &CounterData,
    value: f32,
    decimals: u32,
    use_comma: bool,
    prefix_override: Option<&(Vec<TextPath>, f32)>,
    suffix_override: Option<&(Vec<TextPath>, f32)>,
) -> (Vec<TextPath>, kurbo::Rect) {
    render_counter_columns_with_options(
        data,
        value,
        decimals,
        use_comma,
        true,
        prefix_override,
        suffix_override,
    )
}

/// Render with optional frame-time prefix/suffix glyphs and configurable digit rolling.
///
/// When `roll` is `false`, `value` is rounded to `decimals` places and rendered
/// with crisp, non-overlapping digits (ideal for live `always`-driven readouts).
pub fn render_counter_columns_with_options(
    data: &CounterData,
    value: f32,
    decimals: u32,
    use_comma: bool,
    roll: bool,
    prefix_override: Option<&(Vec<TextPath>, f32)>,
    suffix_override: Option<&(Vec<TextPath>, f32)>,
) -> (Vec<TextPath>, kurbo::Rect) {
    let safe_value = if value.is_finite() { value } else { 0.0 };
    let decimals = decimals.min(9);
    let scale_u64 = 10u64.pow(decimals);
    let scale = scale_u64 as f64;
    let max_scaled = u64::MAX as f64;
    let abs_scaled = ((safe_value.abs() as f64) * scale).min(max_scaled);
    let (floor_scaled, frac) = if roll {
        if abs_scaled >= max_scaled {
            (u64::MAX, 0.0)
        } else {
            let floored = abs_scaled.floor() as u64;
            (floored, (abs_scaled - floored as f64).clamp(0.0, 1.0) as f32)
        }
    } else {
        (abs_scaled.round() as u64, 0.0)
    };
    let is_negative = safe_value < 0.0 && (floor_scaled > 0 || frac > 0.0);

    let int_part = if decimals > 0 {
        floor_scaled / scale_u64
    } else {
        floor_scaled
    };
    let int_str = int_part.to_string();

    let frac_str = if decimals > 0 {
        let frac_part = floor_scaled % scale_u64;
        format!("{:0width$}", frac_part, width = decimals as usize)
    } else {
        String::new()
    };

    // Collect all digits from left to right
    let mut all_digits: Vec<u8> = Vec::new();
    for b in int_str.bytes() {
        all_digits.push(b - b'0');
    }
    for b in frac_str.bytes() {
        all_digits.push(b - b'0');
    }

    let total_digits = all_digits.len();
    let mut roll_f = vec![0.0f32; total_digits];
    if total_digits > 0 {
        roll_f[total_digits - 1] = frac;
        for i in (0..total_digits - 1).rev() {
            if all_digits[i + 1] == 9 && roll_f[i + 1] > 0.0 {
                roll_f[i] = roll_f[i + 1];
            } else {
                roll_f[i] = 0.0;
            }
        }
    }

    enum ColItem<'a> {
        Symbol(&'a [TextPath], f32),
        Digit(u8, f32),
    }

    let mut items: Vec<ColItem> = Vec::new();
    if is_negative && data.minus.1 > 0.0 {
        items.push(ColItem::Symbol(&data.minus.0, data.minus.1));
    }
    let prefix = prefix_override.unwrap_or(&data.prefix);
    if prefix.1 > 0.0 {
        items.push(ColItem::Symbol(&prefix.0, prefix.1));
    }

    let int_digit_count = int_str.len();
    for (idx, ch) in int_str.chars().enumerate() {
        let d = (ch as u8) - b'0';
        let roll = roll_f[idx];
        items.push(ColItem::Digit(d, roll));

        let remaining = int_digit_count - 1 - idx;
        if use_comma && remaining > 0 && remaining % 3 == 0 && data.comma.1 > 0.0 {
            items.push(ColItem::Symbol(&data.comma.0, data.comma.1));
        }
    }

    if decimals > 0 && data.dot.1 > 0.0 {
        items.push(ColItem::Symbol(&data.dot.0, data.dot.1));
        for (idx, ch) in frac_str.chars().enumerate() {
            let d = (ch as u8) - b'0';
            let roll = roll_f[int_digit_count + idx];
            items.push(ColItem::Digit(d, roll));
        }
    }

    let suffix = suffix_override.unwrap_or(&data.suffix);
    if suffix.1 > 0.0 {
        items.push(ColItem::Symbol(&suffix.0, suffix.1));
    }

    let total_width: f32 = items
        .iter()
        .map(|item| match item {
            ColItem::Symbol(_, w) => *w,
            ColItem::Digit(_, _) => data.col_width,
        })
        .sum();

    let mut x = -total_width / 2.0;
    let mut out_paths = Vec::new();
    let slot_h = data.slot_height;

    for (index, item) in items.into_iter().enumerate() {
        let start = out_paths.len();
        match item {
            ColItem::Symbol(sym_paths, w) => {
                // Compiled symbol paths are centered around their origin, while
                // `x` is the left edge of the symbol's advance slot.
                out_paths.extend(translate_paths(sym_paths, x + w / 2.0, 0.0));
                x += w;
            },
            ColItem::Digit(d, roll) => {
                let digit_idx = (d as usize).min(9);
                if digit_idx < data.digits.len() {
                    let d_paths = &data.digits[digit_idx];
                    out_paths.extend(translate_paths(d_paths, x, -roll * slot_h));
                }
                if roll > 0.0 {
                    let next_d = ((d + 1) % 10) as usize;
                    if next_d < data.digits.len() {
                        let next_paths = &data.digits[next_d];
                        out_paths.extend(translate_paths(next_paths, x, (1.0 - roll) * slot_h));
                    }
                }
                x += data.col_width;
            },
        }
        for path in &mut out_paths[start..] {
            path.char_idx = index as u16;
        }
    }

    // Clip vertically to the tight glyph ink window so rolling digits do not
    // peek out through unused ascender/descender margins above or below.
    let mut clip_y0 = data.clip_y_bounds[0] as f64;
    let mut clip_y1 = data.clip_y_bounds[1] as f64;
    for override_affix in [prefix_override, suffix_override].into_iter().flatten() {
        for tp in &override_affix.0 {
            if tp.bounds.area() > 0.0 {
                clip_y0 = clip_y0.min(tp.bounds.y0 - 2.0);
                clip_y1 = clip_y1.max(tp.bounds.y1 + 2.0);
            }
        }
    }
    let clip_rect = kurbo::Rect::new(
        -total_width as f64 / 2.0 - 4.0,
        clip_y0,
        total_width as f64 / 2.0 + 4.0,
        clip_y1,
    );

    (out_paths, clip_rect)
}

/// The `Counter` primitive.
pub struct CounterPrimitive;

/// Singleton instance of `CounterPrimitive`.
pub const COUNTER: CounterPrimitive = CounterPrimitive;

impl Primitive for CounterPrimitive {
    fn type_name(&self) -> &str {
        "Counter"
    }

    fn handle_assignment(
        &self,
        _property: &str,
        _value: &Expr,
        _ctx: &mut AssignmentCtx,
        _env: &Environment,
        _diagnostics: &mut Vec<Diagnostic>,
        _subject: &str,
    ) -> bool {
        false
    }

    fn evaluate(
        &self,
        ctx: &EvaluateCtx,
        text_ctx: Option<&mut crate::primitives::TextCompileCtx>,
    ) -> Result<Option<Vec<RenderCommand>>, RenderError> {
        crate::timeline::behavior::builtin::text::evaluate_counter(ctx, text_ctx)
    }

    fn default_props(&self, scene: &SceneDimensions) -> Vec<Property> {
        vec![
            Property::new(
                "at",
                Expr::Tuple(vec![
                    Expr::Num(scene.width as f64 / 2.0),
                    Expr::Num(scene.height as f64 / 2.0),
                ]),
            ),
            Property::new("value", Expr::Num(0.0)),
            Property::new("font_size", Expr::Num(48.0)),
        ]
    }
}
