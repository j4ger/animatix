//! Axis ticks, tick-label formatting and graph tick-label placement.

use super::super::utils::ScaleType;
use super::*;
use crate::ast::Property;

/// Half-width of an axis stroke exclusion band (axis stroke is 2 px plus margin).
const AXIS_STROKE_HALF_BAND: f64 = 2.5;
/// Minimum horizontal/vertical breathing room between neighboring tick labels.
const LABEL_NEIGHBOR_GAP: f64 = 2.0;

#[derive(Clone, Copy, Debug)]
struct LabelRect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl LabelRect {
    fn from_center(cx: f64, cy: f64, half_w: f64, half_h: f64) -> Self {
        Self {
            x0: cx - half_w,
            y0: cy - half_h,
            x1: cx + half_w,
            y1: cy + half_h,
        }
    }

    fn intersects(self, other: Self) -> bool {
        self.x0 < other.x1 && self.x1 > other.x0 && self.y0 < other.y1 && self.y1 > other.y0
    }

    fn expanded(self, pad: f64) -> Self {
        Self {
            x0: self.x0 - pad,
            y0: self.y0 - pad,
            x1: self.x1 + pad,
            y1: self.y1 + pad,
        }
    }
}

/// Data for tick/bar labels: positions and display text.
#[derive(Clone, Debug, Default)]
pub(crate) struct TickLabelData {
    /// (screen_x, screen_y, label text) for each x-axis tick
    pub x_labels: Vec<(f64, f64, String)>,
    /// (screen_x, screen_y, label text) for each y-axis tick
    pub y_labels: Vec<(f64, f64, String)>,
    /// (local_x, local_y, label text) for each BarChart bar
    pub bar_labels: Vec<(f64, f64, String)>,
    /// Font size for generated labels when the graph style supplies one.
    pub font_size: Option<f64>,
}

/// Axes to label: "auto", "true", "false", "x", "y", or "both".
pub(super) fn tick_labels_has_axis(value: &str, axis: char) -> bool {
    match value {
        "auto" | "true" | "both" => true,
        "x" => axis == 'x',
        "y" => axis == 'y',
        _ => false, // "false" or unrecognised
    }
}

/// Normalize `v` in `[min, max]` to `[0, 1]` using the given scale.
/// Returns `0.5` for invalid log domains (any input ≤ 0).
#[inline]
pub(super) fn normalize_axis(
    v: f64,
    min: f64,
    max: f64,
    scale: super::super::utils::ScaleType,
) -> f64 {
    crate::timeline::build::utils::normalize(v, min, max, scale)
}

/// Helper to compute "nice numbers" for linear axis tick intervals (Wilkinson/Heckbert style).
fn nice_number(val: f64, round: bool) -> f64 {
    if val <= 0.0 || !val.is_finite() {
        return 1.0;
    }
    let exponent = val.log10().floor();
    let fraction = val / 10.0_f64.powf(exponent);
    let nice_fraction = if round {
        if fraction < 1.5 {
            1.0
        } else if fraction < 3.0 {
            2.0
        } else if fraction < 7.0 {
            5.0
        } else {
            10.0
        }
    } else if fraction <= 1.0 {
        1.0
    } else if fraction <= 2.0 {
        2.0
    } else if fraction <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice_fraction * 10.0_f64.powf(exponent)
}

/// Generate tick positions for an axis.
///
/// For `Log` scale, returns powers-of-10 and their multiples (1–9).
/// For linear, returns clean "nice number" ticks based on domain span.
pub(super) fn generate_axis_ticks(
    min: f64,
    max: f64,
    scale: super::super::utils::ScaleType,
) -> Vec<f64> {
    if scale.is_log() {
        if min <= 0.0 || max <= 0.0 {
            return vec![];
        }
        let mut ticks = vec![];
        let min_exp = min.log10().floor() as i32;
        let max_exp = max.log10().ceil() as i32;
        for exp in min_exp..=max_exp {
            let base = 10.0_f64.powi(exp);
            for i in 1..10u32 {
                let tick = base * i as f64;
                if tick >= min && tick <= max {
                    ticks.push(tick);
                }
            }
        }
        ticks
    } else {
        linear_ticks(min, max, 8.0, true)
    }
}

fn linear_ticks(min: f64, max: f64, intervals: f64, round: bool) -> Vec<f64> {
    let span = (max - min).abs();
    if span <= f64::EPSILON {
        return vec![min];
    }
    let step = nice_number(span / intervals, round);
    if step <= 0.0 || !step.is_finite() {
        return vec![];
    }

    let mut ticks = Vec::new();
    let start_idx = (min / step).ceil() as i64;
    let end_idx = (max / step).floor() as i64;
    for i in start_idx..=end_idx {
        let v = i as f64 * step;
        let v = if v.abs() < step * 1e-6 { 0.0 } else { v };
        if v >= min - 1e-9 && v <= max + 1e-9 {
            ticks.push(v);
        }
    }
    ticks
}

/// Format an axis tick number cleanly (e.g. 1 instead of 1.0, 0.5 instead of 0.500000).
pub(crate) fn format_axis_tick_label(n: f64) -> String {
    if !n.is_finite() {
        return format!("{}", n);
    }
    let rounded = (n * 1e6).round() / 1e6;
    if rounded == rounded.floor() {
        format!("{}", rounded as i64)
    } else {
        let s = format!("{:.4}", rounded);
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        trimmed.to_string()
    }
}

pub(super) fn parse_tick_values(
    props: &[Property],
    key: &str,
    env: &Environment,
    label: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<crate::timeline::components::AxisTicks> {
    use crate::timeline::components::AxisTicks;
    let prop = props.iter().find(|prop| prop.name == key)?;
    let value = evaluate_expr_with_lookup_diagnostic(&prop.value, env, diagnostics, label)?;
    let ticks = match value {
        Value::Num(n) if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= 1024.0 => {
            Some(AxisTicks::Count(n as usize))
        },
        Value::List(list) => list
            .iter()
            .map(|item| match item {
                Value::Num(number) if number.is_finite() => Some(*number),
                _ => None, // The declaration is diagnosed as a whole below.
            })
            .collect::<Option<Vec<f64>>>()
            .map(AxisTicks::Values),
        _ => None, // The declaration is diagnosed as a whole below.
    };
    if ticks.is_none() {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!(
                    "'{label}': '{key}' expects a non-negative integer count or a list of finite numbers."
                ),
            )
            .with_subject(label),
        );
    }
    ticks
}

pub(super) fn parse_tick_labels(
    props: &[Property],
    key: &str,
    env: &Environment,
    label: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Vec<String>> {
    let prop = props.iter().find(|prop| prop.name == key)?;
    let value = evaluate_expr_with_lookup_diagnostic(&prop.value, env, diagnostics, label)?;
    let labels = match value {
        Value::List(list) => list
            .iter()
            .map(|item| match item {
                Value::Str(text) => Some(text.to_string()),
                _ => None,
            })
            .collect::<Option<Vec<String>>>(),
        _ => None,
    };
    if labels.is_none() {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!("'{label}': '{key}' expects a list of strings."),
            )
            .with_subject(label),
        );
    }
    labels
}

fn axis_ticks_with_labels(
    domain: [f64; 2],
    scale: ScaleType,
    span_px: f64,
    explicit: Option<&crate::timeline::components::AxisTicks>,
    custom_labels: Option<&[String]>,
    label_size: Option<f64>,
    horizontal: bool,
) -> Vec<(f64, String)> {
    use crate::timeline::components::AxisTicks;
    if let (Some(AxisTicks::Values(values)), Some(labels)) = (explicit, custom_labels) {
        let [min, max] = domain;
        let mut pairs: Vec<(f64, String)> = values
            .iter()
            .copied()
            .enumerate()
            .filter(|&(_, value)| value >= min && value <= max && (!scale.is_log() || value > 0.0))
            .map(|(i, value)| {
                let text = labels.get(i).cloned().unwrap_or_else(|| format_axis_tick_label(value));
                (value, text)
            })
            .collect();
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        pairs.dedup_by(|a, b| a.0 == b.0);
        return pairs;
    }
    let ticks = axis_ticks(domain, scale, span_px, explicit, label_size, horizontal);
    ticks
        .into_iter()
        .enumerate()
        .map(|(i, value)| {
            let text = custom_labels
                .and_then(|labels| labels.get(i).cloned())
                .unwrap_or_else(|| format_axis_tick_label(value));
            (value, text)
        })
        .collect()
}

/// The same positions drive grid lines, ticks and generated labels.
pub(super) fn graph_ticks(
    size: [f32; 2],
    frame: &CoordinateFrameComponent,
) -> (Vec<f64>, Vec<f64>) {
    let [left, right, top, bottom] = frame.padding;
    (
        axis_ticks(
            frame.x_domain,
            frame.x_scale,
            2.0 * f64::from(size[0]) - left - right,
            frame.axis_options.x_ticks.as_ref(),
            frame.axis_options.label_size,
            true,
        ),
        axis_ticks(
            frame.y_domain,
            frame.y_scale,
            2.0 * f64::from(size[1]) - top - bottom,
            frame.axis_options.y_ticks.as_ref(),
            frame.axis_options.label_size,
            false,
        ),
    )
}

fn axis_ticks(
    [min, max]: [f64; 2],
    scale: ScaleType,
    span_px: f64,
    explicit: Option<&crate::timeline::components::AxisTicks>,
    label_size: Option<f64>,
    horizontal: bool,
) -> Vec<f64> {
    use crate::timeline::components::AxisTicks;
    match explicit {
        Some(AxisTicks::Values(values)) => {
            let mut values: Vec<_> = values
                .iter()
                .copied()
                .filter(|value| *value >= min && *value <= max && (!scale.is_log() || *value > 0.0))
                .collect();
            values.sort_by(f64::total_cmp);
            values.dedup();
            return values;
        },
        Some(AxisTicks::Count(0)) => return Vec::new(),
        Some(AxisTicks::Count(1)) => {
            if scale.is_log() {
                return if min > 0.0 && max >= min {
                    vec![min]
                } else {
                    Vec::new()
                };
            }
            return if min <= 0.0 && max >= 0.0 {
                vec![0.0]
            } else {
                vec![0.5 * (min + max)]
            };
        },
        Some(&AxisTicks::Count(count)) => {
            if scale.is_log() {
                let all = generate_axis_ticks(min, max, scale);
                if all.len() <= count {
                    return all;
                }
                let denom = (count - 1) as f64;
                let last = (all.len() - 1) as f64;
                let mut picked: Vec<f64> =
                    (0..count).map(|i| all[((i as f64 / denom) * last).round() as usize]).collect();
                picked.dedup();
                return picked;
            }
            let intervals = (count - 1) as f64;
            let ticks = linear_ticks(min, max, intervals, true);
            if ticks.len() == count {
                return ticks;
            }
            let span = max - min;
            if span.abs() <= f64::EPSILON {
                return vec![min];
            }
            let tol = span.abs() * 1e-9;
            return (0..count)
                .map(|i| {
                    let v = min + span * (i as f64 / intervals);
                    if v.abs() < tol { 0.0 } else { v }
                })
                .collect();
        },
        None => {},
    }

    let candidates = generate_axis_ticks(min, max, scale);
    let Some(font_size) = label_size.filter(|_| span_px > 0.0) else {
        return candidates;
    };
    let spacing = if horizontal {
        candidates.iter().map(|&tick| label_width(tick, font_size)).fold(0.0, f64::max) + 14.0
    } else {
        font_size * 1.8
    };
    if !scale.is_log() {
        // A shared nice step across the axis keeps symmetric domains symmetric.
        let intervals = (span_px / spacing).clamp(1.0, 6.0);
        let ticks = linear_ticks(min, max, intervals, false);
        if ticks.len() >= 2 {
            return ticks;
        }
        return linear_ticks(min, max, intervals, true);
    }

    let major: Vec<_> = candidates
        .iter()
        .copied()
        .filter(|value| {
            let exponent = value.log10();
            (exponent - exponent.round()).abs() < 1e-8
        })
        .collect();
    let values = if major.len() >= 2 { major } else { candidates };
    let mut previous = f64::NEG_INFINITY;
    values
        .into_iter()
        .filter(|&tick| {
            let at = normalize_axis(tick, min, max, scale) * span_px;
            if at - previous >= spacing.max(span_px / 6.0) {
                previous = at;
                true
            } else {
                false
            }
        })
        .collect()
}

fn label_text_width(text: &str, font_size: f64) -> f64 {
    text.chars().count() as f64 * font_size * 0.65
}

fn label_width(value: f64, font_size: f64) -> f64 {
    // Conservative width for digits, a minus sign and a decimal separator.
    label_text_width(&format_axis_tick_label(value), font_size)
}

/// Position labels with the same padded mapping as `build_graph_axis_paths`.
pub(super) fn compute_graph_tick_labels(
    size: [f32; 2],
    frame: &CoordinateFrameComponent,
) -> TickLabelData {
    let [x_domain, y_domain] = [frame.x_domain, frame.y_domain];
    let [x_scale, y_scale] = [frame.x_scale, frame.y_scale];
    let graph_padding = frame.padding;
    let label_size = frame.axis_options.label_size;
    let effective_font_size = label_size.unwrap_or(10.0);
    let auto_suppressed = frame.tick_labels == "auto" && !frame.ticks;
    let label_x = !auto_suppressed && tick_labels_has_axis(&frame.tick_labels, 'x');
    let label_y = !auto_suppressed && tick_labels_has_axis(&frame.tick_labels, 'y');
    let mut tick_label_data = TickLabelData {
        font_size: label_size,
        ..Default::default()
    };
    let [left_pad, right_pad, top_pad, bottom_pad] = frame.padding;
    let x_ticks = axis_ticks_with_labels(
        frame.x_domain,
        frame.x_scale,
        2.0 * f64::from(size[0]) - left_pad - right_pad,
        frame.axis_options.x_ticks.as_ref(),
        frame.axis_options.x_tick_labels.as_deref(),
        frame.axis_options.label_size,
        true,
    );
    let y_ticks = axis_ticks_with_labels(
        frame.y_domain,
        frame.y_scale,
        2.0 * f64::from(size[1]) - top_pad - bottom_pad,
        frame.axis_options.y_ticks.as_ref(),
        frame.axis_options.y_tick_labels.as_deref(),
        frame.axis_options.label_size,
        false,
    );

    let tick_label_offset = label_size.map_or(14.0, |size| size * 0.8 + 3.0);
    let hw = size[0] as f64;
    let hh = size[1] as f64;
    let left_edge = -hw + graph_padding[0];
    let right_edge = hw - graph_padding[1];
    let top_edge = -hh + graph_padding[2];
    let bot_edge = hh - graph_padding[3];
    let plot_fw = right_edge - left_edge;
    let plot_fh = bot_edge - top_edge;
    let shift_x = (graph_padding[0] - graph_padding[1]) / 2.0;
    let shift_y = (graph_padding[2] - graph_padding[3]) / 2.0;
    let tick_math_x_to_screen = |mx: f64| {
        let norm = normalize_axis(mx, x_domain[0], x_domain[1], x_scale);
        shift_x + (norm - 0.5) * plot_fw
    };
    let tick_math_y_to_screen = |my: f64| {
        let norm = normalize_axis(my, y_domain[0], y_domain[1], y_scale);
        shift_y + (0.5 - norm) * plot_fh
    };

    // X-axis screen position (at y=0 or bottom edge)
    let axis_y = if !y_scale.is_log() && y_domain[0] <= 0.0 && y_domain[1] >= 0.0 {
        tick_math_y_to_screen(0.0)
    } else {
        bot_edge
    };
    // Y-axis screen position (at x=0 or left edge)
    let axis_x = if !x_scale.is_log() && x_domain[0] <= 0.0 && x_domain[1] >= 0.0 {
        tick_math_x_to_screen(0.0)
    } else {
        left_edge
    };

    let x_axis_band = LabelRect {
        x0: left_edge,
        y0: axis_y - AXIS_STROKE_HALF_BAND,
        x1: right_edge,
        y1: axis_y + AXIS_STROKE_HALF_BAND,
    };
    let y_axis_band = LabelRect {
        x0: axis_x - AXIS_STROKE_HALF_BAND,
        y0: top_edge,
        x1: axis_x + AXIS_STROKE_HALF_BAND,
        y1: bot_edge,
    };
    let axes_cross_inside = axis_x > left_edge + 1e-6
        && axis_x < right_edge - 1e-6
        && axis_y > top_edge + 1e-6
        && axis_y < bot_edge - 1e-6;

    let label_rect = |cx: f64, cy: f64, text: &str| {
        let half_w = label_text_width(text, effective_font_size) / 2.0;
        let half_h = effective_font_size * 0.55;
        LabelRect::from_center(cx, cy, half_w, half_h)
    };

    let mut placed_x_rects: Vec<LabelRect> = Vec::new();
    if label_x {
        let nominal_x_pos = |x: f64, text: &str| {
            let mut screen_x = tick_math_x_to_screen(x);
            let mut screen_y = if frame.axis_options.label_x_at_edge {
                hh - graph_padding[3] / 2.0
            } else {
                axis_y + tick_label_offset
            };
            if let Some(size) = label_size {
                let edge = (hw - label_text_width(text, size) / 2.0).max(0.0);
                screen_x = screen_x.clamp(-edge, edge);
                screen_y = screen_y.min(hh - size / 2.0);
            }
            (screen_x, screen_y)
        };

        let non_zero_rects: Vec<LabelRect> = x_ticks
            .iter()
            .filter(|(x, text)| x.abs() >= 1e-6 && !text.is_empty())
            .map(|(x, text)| {
                let (sx, sy) = nominal_x_pos(*x, text);
                label_rect(sx, sy, text)
            })
            .collect();

        for (x, text) in &x_ticks {
            if text.is_empty() {
                continue;
            }
            let x = *x;
            let (sx, sy) = nominal_x_pos(x, text);
            if x.abs() < 1e-6 {
                let clears_all = |rect: LabelRect| {
                    !rect.intersects(y_axis_band)
                        && !rect.intersects(x_axis_band)
                        && non_zero_rects
                            .iter()
                            .all(|other| !rect.expanded(LABEL_NEIGHBOR_GAP).intersects(*other))
                };
                let nominal_rect = label_rect(sx, sy, text);
                if clears_all(nominal_rect) {
                    placed_x_rects.push(nominal_rect);
                    tick_label_data.x_labels.push((sx, sy, text.clone()));
                } else {
                    let half_w = label_text_width(text, effective_font_size) / 2.0;
                    let clearance = (effective_font_size * 0.15).max(3.0);
                    let shift = AXIS_STROKE_HALF_BAND + half_w + clearance;
                    let right_candidate = axis_x + shift;
                    let left_candidate = axis_x - shift;
                    let candidates = if right_edge - axis_x >= axis_x - left_edge {
                        [right_candidate, left_candidate]
                    } else {
                        [left_candidate, right_candidate]
                    };
                    for mut candidate_x in candidates {
                        if let Some(size) = label_size {
                            let edge = (hw - label_text_width(text, size) / 2.0).max(0.0);
                            candidate_x = candidate_x.clamp(-edge, edge);
                        }
                        let candidate_rect = label_rect(candidate_x, sy, text);
                        if clears_all(candidate_rect) {
                            placed_x_rects.push(candidate_rect);
                            tick_label_data.x_labels.push((candidate_x, sy, text.clone()));
                            break;
                        }
                    }
                }
            } else {
                placed_x_rects.push(label_rect(sx, sy, text));
                tick_label_data.x_labels.push((sx, sy, text.clone()));
            }
        }
    }

    if label_y {
        for (y, text) in &y_ticks {
            if text.is_empty() {
                continue;
            }
            let y = *y;
            let mut screen_y = tick_math_y_to_screen(y);
            let mut screen_x = axis_x - tick_label_offset;
            if let Some(size) = label_size {
                let half_label = label_text_width(text, size) / 2.0;
                let edge = (hh - size / 2.0).max(0.0);
                screen_x = (axis_x - half_label - 7.0).max(-hw + half_label);
                screen_y = screen_y.clamp(-edge, edge);
            }
            if y.abs() < 1e-6 {
                let rect = label_rect(screen_x, screen_y, text);
                let collides_with_axes =
                    rect.intersects(x_axis_band) || rect.intersects(y_axis_band);
                let collides_with_x_labels = placed_x_rects
                    .iter()
                    .any(|other| rect.expanded(LABEL_NEIGHBOR_GAP).intersects(*other));
                if axes_cross_inside || collides_with_axes || collides_with_x_labels {
                    continue;
                }
            }
            tick_label_data.y_labels.push((screen_x, screen_y, text.clone()));
        }
    }

    tick_label_data
}
