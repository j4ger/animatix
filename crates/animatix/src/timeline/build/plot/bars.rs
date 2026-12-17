//! BarChart data parsing, layout resolution and bar path generation.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use super::PlotActorProps;
use super::graph::format_float;
use super::*;
use crate::ast::{Expr, Property};

/// Resolve the same dataset expression for declarations and timed assignments.
pub(crate) fn parse_bar_chart_data_expr(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    label: &str,
) -> Option<Vec<(String, f32)>> {
    let mut warn = |message: &str| {
        diagnostics.push(Diagnostic::warning(
            DiagnosticCode::InvalidPropertyValue,
            DiagnosticPhase::Build,
            format!("BarChart '{label}' data: {message}"),
        ));
    };
    let items = match crate::timeline::utils::evaluate_expr(expr, env) {
        Ok(Value::List(items)) => items,
        Ok(_) => {
            warn("expected a list of (key, value) pairs or numbers");
            return None;
        },
        Err(error) => {
            warn(&error.to_string());
            return None;
        },
    };
    if !items.is_empty() && items.iter().all(|item| matches!(item, Value::Num(_))) {
        warn(
            "flat number list detected — auto-labeling with 1-based indices. Use (label, value) pairs for custom labels",
        );
        return Some(
            items
                .iter()
                .enumerate()
                .map(|(i, item)| ((i + 1).to_string(), item.as_num() as f32))
                .collect(),
        );
    }

    let mut data = Vec::with_capacity(items.len());
    for item in items.iter() {
        let (key, value) = match item {
            Value::Vec2([key, value]) => (format_float(*key), *value),
            Value::List(pair) if pair.len() == 2 => {
                let key = match &pair[0] {
                    Value::Num(key) => format_float(*key),
                    Value::Str(key) => key.clone(),
                    _ => {
                        warn("key must be a number or string");
                        continue;
                    },
                };
                let Value::Num(value) = pair[1] else {
                    warn("value must be a number");
                    continue;
                };
                (key, value)
            },
            _ => {
                warn("entry must be a (key, value) tuple");
                continue;
            },
        };
        data.push((key, value as f32));
    }
    Some(data)
}

/// Build-resolved layout for a `BarChart`. Frame-time callers can rebuild the
/// geometry for new data without evaluating declaration properties again.
///
/// A standalone chart uses its own pixel bounds; a hosted one uses the
/// `Graph`'s math domain. The caller turns caption anchors into Text tracks.
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[derive(Clone, Debug)]
pub(crate) struct BarChartLayout {
    /// Half-extents, the same convention every shape actor carries.
    size: [f32; 2],
    color: [f32; 4],
    stroke_color: [f32; 4],
    stroke_width: f32,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    /// Full size of the parent `Graph`, if hosted.
    parent_size: Option<[f64; 2]>,
    /// Plot area insets `[left, right, top, bottom]` of the parent `Graph`, if hosted.
    #[cfg_attr(feature = "serde", serde(default))]
    parent_padding: [f64; 4],
    bar_width_auto: bool,
    bar_width_val: f32,
    gap_auto: bool,
    gap_val: f32,
    bar_colors_auto: bool,
    bar_colors: Vec<[f32; 4]>,
    show_axis: bool,
    show_labels: bool,
    max_value_auto: bool,
    max_value_val: f32,
}

/// Pixel frame and x domain resolved for one [`BarChartLayout::paths_for`] call.
struct BarPlotGeometry {
    use_math_coords: bool,
    plot_left: f64,
    plot_w: f64,
    plot_h: f64,
    math_x0: f64,
    math_x1: f64,
    baseline_value: f64,
    baseline_y: f64,
}

impl BarChartLayout {
    pub(crate) fn spacing_property(
        &self,
        property: &str,
    ) -> Option<crate::timeline::PropertyValue> {
        let (automatic, value) = match property {
            "bar_width" => (self.bar_width_auto, self.bar_width_val),
            "gap" => (self.gap_auto, self.gap_val),
            _ => return None,
        };
        Some(if automatic {
            crate::timeline::PropertyValue::String("auto".into())
        } else {
            crate::timeline::PropertyValue::F32(value)
        })
    }

    pub(crate) fn has_captions(&self) -> bool {
        self.show_labels
    }

    fn slots(&self, count: usize) -> (BarPlotGeometry, f64, f64) {
        let geometry = self.plot_geometry((self.size[0] * 2.0) as f64, (self.size[1] * 2.0) as f64);
        let width = self.bar_width(count as f64, &geometry);
        let gap = self.bar_gap(count as f64, width, &geometry);
        (geometry, width, gap)
    }

    pub(crate) fn caption_anchors(&self, count: usize) -> impl Iterator<Item = [f64; 2]> {
        let (geometry, width, gap) = self.slots(count.max(1));
        (0..count).map(move |i| geometry.caption_anchor(i, width, gap))
    }

    /// Optional axis followed by bars in dataset order, plus caption anchors.
    /// Skip empty datasets before computing per-bar spacing.
    pub(crate) fn paths_for(
        &self,
        data: &[(String, f32)],
    ) -> (Vec<VelloPath>, Vec<(f64, f64, String)>) {
        if data.is_empty() {
            return (vec![], vec![]);
        }
        let paths = self.vector_paths(data);
        let bar_labels = if self.show_labels {
            self.caption_anchors(data.len())
                .zip(data)
                .map(|([x, y], (key, _))| (x, y, key.clone()))
                .collect()
        } else {
            Vec::new()
        };
        (paths, bar_labels)
    }

    pub(crate) fn vector_paths(&self, data: &[(String, f32)]) -> Vec<VelloPath> {
        if data.is_empty() {
            return Vec::new();
        }
        let (geom, bw, gap) = self.slots(data.len());

        let (origin, span) = if !self.max_value_auto {
            (0.0, f64::from(self.max_value_val))
        } else if geom.use_math_coords {
            // The full plot height corresponds to the entire y-domain.
            (geom.baseline_value, self.y_domain[1] - self.y_domain[0])
        } else {
            let max = data.iter().map(|(_, v)| f64::from(*v)).fold(0.0f64, f64::max);
            (0.0, max.max(0.001))
        };

        let mut paths: Vec<VelloPath> = Vec::with_capacity(data.len() + 1);

        if self.show_axis {
            paths.push(self.axis_path(&geom));
        }

        for (i, (_, value)) in data.iter().enumerate() {
            let height = if span > 0.0 {
                (f64::from(*value) - origin) / span * geom.plot_h
            } else {
                0.0
            };
            paths.push(self.bar_path(i, height, bw, gap, &geom));
        }

        paths
    }

    /// Resolve the plot frame: math-coordinate mapping when hosted by a `Graph`,
    /// otherwise pixel bounds inside `size`.
    fn plot_geometry(&self, full_w: f64, full_h: f64) -> BarPlotGeometry {
        if let Some(p_size) = self.parent_size {
            let [pad_left, pad_right, pad_top, pad_bottom] = self.parent_padding;
            let pw = p_size[0];
            let ph = p_size[1];
            let plot_w = (pw - pad_left - pad_right).max(0.0);
            let plot_h = (ph - pad_top - pad_bottom).max(0.0);
            let plot_left = -(pw / 2.0) + pad_left;
            let shift_y = (pad_top - pad_bottom) / 2.0;
            let [y_min, y_max] = self.y_domain;
            // Match the Graph's linear axis: use zero where visible and the
            // lower edge otherwise.
            let (baseline_value, baseline_norm) = if y_min <= 0.0 && y_max >= 0.0 && y_max > y_min {
                (0.0, -y_min / (y_max - y_min))
            } else {
                (y_min, 0.0)
            };
            // Local Y points down: match Graph's padded mapping `shift_y + (0.5 - norm) * plot_h`.
            let baseline = shift_y + (0.5 - baseline_norm) * plot_h;
            BarPlotGeometry {
                use_math_coords: true,
                plot_left,
                plot_w,
                plot_h,
                math_x0: self.x_domain[0],
                math_x1: self.x_domain[1],
                baseline_value,
                baseline_y: baseline,
            }
        } else {
            let plot_left = -(full_w / 2.0) + 40.0; // margin for labels
            let plot_right = full_w / 2.0 - 20.0;
            let plot_top = -(full_h / 2.0) + 20.0;
            let plot_bottom = full_h / 2.0 - 40.0; // margin for labels
            let plot_w = plot_right - plot_left;
            BarPlotGeometry {
                use_math_coords: false,
                plot_left: -(plot_w / 2.0),
                plot_w,
                plot_h: plot_bottom - plot_top,
                math_x0: plot_left,
                math_x1: plot_right,
                baseline_value: 0.0,
                baseline_y: plot_bottom, // baseline at bottom
            }
        }
    }

    /// Bar width in pixels: auto-distributed, or the declared value converted
    /// from math x-units in graph mode.
    fn bar_width(&self, n_f64: f64, geom: &BarPlotGeometry) -> f64 {
        if self.bar_width_auto {
            let total_gap = self.gap_auto as usize as f64 * n_f64 * 4.0;
            ((geom.plot_w - total_gap) / n_f64).max(4.0)
        } else if geom.use_math_coords {
            let x_range_pixels = geom.plot_w;
            let x_range_math = geom.math_x1 - geom.math_x0;
            if x_range_math > 0.0 {
                self.bar_width_val as f64 * x_range_pixels / x_range_math
            } else {
                self.bar_width_val as f64
            }
        } else {
            self.bar_width_val as f64
        }
    }

    /// Gap in pixels. Multi-bar auto spacing shares leftover width among the
    /// gaps plus the two outer margins with a 1 px floor; explicit gaps (such
    /// as `gap: 0`) are preserved without drift.
    fn bar_gap(&self, n_f64: f64, bw: f64, geom: &BarPlotGeometry) -> f64 {
        if self.gap_auto {
            if n_f64 <= 1.0 {
                0.0
            } else {
                ((geom.plot_w - bw * n_f64) / (n_f64 + 1.0)).max(1.0)
            }
        } else if geom.use_math_coords {
            let x_range_pixels = geom.plot_w;
            let x_range_math = geom.math_x1 - geom.math_x0;
            let gap = if x_range_math > 0.0 {
                self.gap_val as f64 * x_range_pixels / x_range_math
            } else {
                self.gap_val as f64
            };
            gap.max(0.0)
        } else {
            (self.gap_val as f64).max(0.0)
        }
    }

    /// The optional baseline axis line, styled with the layout's stroke.
    fn axis_path(&self, geom: &BarPlotGeometry) -> VelloPath {
        let mut axis = kurbo::BezPath::new();
        if geom.use_math_coords {
            let ax0 = geom.plot_left;
            let ax1 = geom.plot_left + geom.plot_w;
            axis.move_to((ax0, geom.baseline_y));
            axis.line_to((ax1, geom.baseline_y));
        } else {
            axis.move_to((geom.plot_w / 2.0, geom.baseline_y));
            axis.line_to((-geom.plot_w / 2.0, geom.baseline_y));
        };
        let c = peniko::Color::from_rgba8(
            (self.stroke_color[0] * 255.0) as u8,
            (self.stroke_color[1] * 255.0) as u8,
            (self.stroke_color[2] * 255.0) as u8,
            (self.stroke_color[3] * 255.0) as u8,
        );
        VelloPath {
            path: std::sync::Arc::new(axis),
            fill: None,
            stroke: Some((c, self.stroke_width.max(1.0))),
            line_cap: 0,
            line_join: 0,
            dash_pattern: None,
            dash_offset: 0.0,
            fill_gradient: None,
            stroke_gradient: None,
        }
    }

    fn bar_path(
        &self,
        i: usize,
        height: f64,
        bw: f64,
        gap: f64,
        geom: &BarPlotGeometry,
    ) -> VelloPath {
        let bar_x_start = geom.bar_left(i, bw, gap);
        let bar_x_end = bar_x_start + bw;

        let bar_end_y = geom.baseline_y - height;

        let mut bp = kurbo::BezPath::new();
        bp.move_to(kurbo::Point::new(bar_x_start, geom.baseline_y));
        bp.line_to(kurbo::Point::new(bar_x_end, geom.baseline_y));
        bp.line_to(kurbo::Point::new(bar_x_end, bar_end_y));
        bp.line_to(kurbo::Point::new(bar_x_start, bar_end_y));
        bp.close_path();

        // One color applies to every bar; missing entries fall back to actor color.
        let bar_c = if !self.bar_colors_auto && self.bar_colors.len() == 1 {
            self.bar_colors[0]
        } else if !self.bar_colors_auto && i < self.bar_colors.len() {
            self.bar_colors[i]
        } else {
            self.color
        };
        let fill_c = peniko::Color::from_rgba8(
            (bar_c[0] * 255.0) as u8,
            (bar_c[1] * 255.0) as u8,
            (bar_c[2] * 255.0) as u8,
            (bar_c[3] * 255.0) as u8,
        );

        VelloPath {
            path: std::sync::Arc::new(bp),
            fill: Some(fill_c),
            stroke: if self.stroke_width > 0.0 {
                let sc = peniko::Color::from_rgba8(
                    (self.stroke_color[0] * 255.0) as u8,
                    (self.stroke_color[1] * 255.0) as u8,
                    (self.stroke_color[2] * 255.0) as u8,
                    (self.stroke_color[3] * 255.0) as u8,
                );
                Some((sc, self.stroke_width))
            } else {
                None
            },
            line_cap: 0,
            line_join: 0,
            dash_pattern: None,
            dash_offset: 0.0,
            fill_gradient: None,
            stroke_gradient: None,
        }
    }
}

impl BarPlotGeometry {
    fn bar_left(&self, i: usize, width: f64, gap: f64) -> f64 {
        self.plot_left + gap + i as f64 * (width + gap)
    }

    fn caption_anchor(&self, i: usize, width: f64, gap: f64) -> [f64; 2] {
        [
            self.bar_left(i, width, gap) + width / 2.0,
            self.baseline_y + 16.0,
        ]
    }
}

/// Resolve the declaration's bar properties into a [`BarChartLayout`], plus the
/// dataset the declaration carries.
pub(crate) fn resolve_bar_chart_layout(
    props: &[Property],
    size: [f32; 2], // half-size (same convention as other plot builders)
    color: [f32; 4],
    stroke_color: [f32; 4],
    stroke_width: f32,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    parent_size: Option<[f64; 2]>, // Some() when inside a Graph
    parent_padding: [f64; 4],
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    label: &str,
) -> (BarChartLayout, Vec<(String, f32)>) {
    let data = props
        .iter()
        .find(|prop| prop.name == "data")
        .and_then(|prop| parse_bar_chart_data_expr(&prop.value, env, diagnostics, label))
        .unwrap_or_default();

    let mut bar_width_auto = true;
    let mut bar_width_val = 20.0f32;
    let mut gap_auto = true;
    let mut gap_val = 4.0f32;
    let mut bar_colors_auto = true;
    let mut bar_colors: Vec<[f32; 4]> = vec![];
    let mut show_axis = true;
    let mut show_labels = true;
    let mut max_value_auto = true;
    let mut max_value_val = 0.0f32;

    for prop in props {
        let subject = format!("{}.{}", label, prop.name);
        match prop.name.as_str() {
            "bar_width" => {
                (bar_width_auto, bar_width_val) = resolve_bar_number(
                    prop,
                    env,
                    diagnostics,
                    label,
                    &subject,
                    "bar_width",
                    (bar_width_auto, bar_width_val),
                );
            },
            "gap" => {
                (gap_auto, gap_val) = resolve_bar_number(
                    prop,
                    env,
                    diagnostics,
                    label,
                    &subject,
                    "gap",
                    (gap_auto, gap_val),
                );
            },
            "bar_colors" => {
                (bar_colors_auto, bar_colors) = resolve_bar_colors(
                    prop,
                    env,
                    diagnostics,
                    label,
                    &subject,
                    (bar_colors_auto, bar_colors),
                );
            },
            "show_axis" => {
                show_axis = resolve_bar_bool(
                    prop,
                    env,
                    diagnostics,
                    label,
                    &subject,
                    "show_axis",
                    show_axis,
                );
            },
            "show_labels" => {
                show_labels = resolve_bar_bool(
                    prop,
                    env,
                    diagnostics,
                    label,
                    &subject,
                    "show_labels",
                    show_labels,
                );
            },
            "direction" => {
                resolve_bar_direction(prop, env, diagnostics, label, &subject);
            },
            "max_value" => {
                (max_value_auto, max_value_val) = resolve_bar_max_value(
                    prop,
                    env,
                    diagnostics,
                    label,
                    &subject,
                    (max_value_auto, max_value_val),
                );
            },
            _ => {}, // Non-bar-chart properties are handled by the general actor pipeline.
        }
    }

    (
        BarChartLayout {
            size,
            color,
            stroke_color,
            stroke_width,
            x_domain,
            y_domain,
            parent_size,
            parent_padding,
            bar_width_auto,
            bar_width_val,
            gap_auto,
            gap_val,
            bar_colors_auto,
            bar_colors,
            show_axis,
            show_labels,
            max_value_auto,
            max_value_val,
        },
        data,
    )
}

/// `bar_width`/`gap`: a number switches off `auto`; `auto` and evaluation
/// failures keep the current `(auto, value)`.
fn resolve_bar_number(
    prop: &Property,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    label: &str,
    subject: &str,
    prop_name: &str,
    current: (bool, f32),
) -> (bool, f32) {
    let (auto, val) = current;
    let is_auto = matches!(&prop.value, Expr::Ident(s) | Expr::Str(s) if s == "auto");
    if is_auto {
        return (auto, val);
    }
    match evaluate_expr_with_lookup_diagnostic(&prop.value, env, diagnostics, subject) {
        Some(Value::Num(n)) => (false, n as f32),
        Some(other) => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "BarChart '{label}' {prop_name} expects a number or \"auto\", got {other:?}"
                    ),
                )
                .with_subject(subject),
            );
            (auto, val)
        },
        None => (auto, val),
    }
}

/// `max_value`: a positive number switches off auto scaling; non-positive
/// numbers and evaluation failures keep `auto`, while the value is recorded
/// either way.
fn resolve_bar_max_value(
    prop: &Property,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    label: &str,
    subject: &str,
    current: (bool, f32),
) -> (bool, f32) {
    let (auto, val) = current;
    let is_auto = matches!(&prop.value, Expr::Ident(s) | Expr::Str(s) if s == "auto");
    if is_auto {
        return (auto, val);
    }
    match evaluate_expr_with_lookup_diagnostic(&prop.value, env, diagnostics, subject) {
        Some(Value::Num(n)) => {
            let n = n as f32;
            let auto = if n > 0.0 { false } else { auto };
            (auto, n)
        },
        Some(other) => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "BarChart '{label}' max_value expects a positive number or \"auto\", got {other:?}"
                    ),
                )
                .with_subject(subject),
            );
            (auto, val)
        },
        None => (auto, val),
    }
}

/// `show_axis`/`show_labels`: a bool, or the strings `"true"`, `"1"`, `"false"`
/// or `"0"`. Anything else warns and falls back to `true`, the original default.
fn resolve_bar_bool(
    prop: &Property,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    label: &str,
    subject: &str,
    prop_name: &str,
    current: bool,
) -> bool {
    let Some(v) = evaluate_expr_with_lookup_diagnostic(&prop.value, env, diagnostics, subject)
    else {
        return current;
    };
    match v {
        Value::Bool(b) => b,
        Value::Str(ref s) => match s.as_str() {
            "true" | "1" => true,
            "false" | "0" => false,
            other => {
                // The type row allows strings; reject values such as "yes" here.
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "BarChart '{label}' {prop_name} expects a boolean, got \"{other}\""
                        ),
                    )
                    .with_subject(subject),
                );
                true
            },
        },
        _ => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("BarChart '{label}' {prop_name} expects a boolean"),
                )
                .with_subject(subject),
            );
            true
        },
    }
}

/// Horizontal bars are documented as reserved. Accept the implemented
/// vertical direction and make unsupported values visible to the author.
fn resolve_bar_direction(
    prop: &Property,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    label: &str,
    subject: &str,
) {
    let value = if let Some(s) =
        crate::timeline::lookup::extract_enum_ident_or_str("direction", &prop.value, env)
    {
        Value::Str(s)
    } else if let Some(v) =
        evaluate_expr_with_lookup_diagnostic(&prop.value, env, diagnostics, subject)
    {
        v
    } else {
        return;
    };
    let got = match value {
        Value::Str(direction) if direction == "vertical" => return,
        Value::Str(direction) => format!("\"{direction}\""),
        other => format!("{other:?}"),
    };
    diagnostics.push(
        Diagnostic::warning(
            DiagnosticCode::InvalidPropertyValue,
            DiagnosticPhase::Build,
            format!(
                "BarChart '{label}' direction expects \"vertical\"; horizontal bars are reserved, got {got}"
            ),
        )
        .with_subject(subject),
    );
}

/// `bar_colors`: `auto`, a list (one color per bar) or a single color (uniform).
/// `auto` and evaluation failures keep the current `(auto, colors)`. A
/// variable or function may supply an evaluated list of color values too.
fn resolve_bar_colors(
    prop: &Property,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    label: &str,
    subject: &str,
    current: (bool, Vec<[f32; 4]>),
) -> (bool, Vec<[f32; 4]>) {
    let (auto, colors) = current;
    let is_auto = match &prop.value {
        Expr::Ident(s) => s == "auto",
        _ => false,
    };
    if is_auto {
        return (auto, colors);
    }
    if let Expr::List(list) = &prop.value {
        return resolve_bar_color_items(
            list.iter()
                .map(|item| (Some(item), crate::timeline::utils::evaluate_color_expr(item, env)))
                .collect(),
            &prop.value,
            env,
            diagnostics,
            label,
            subject,
            (auto, colors),
        );
    }

    match crate::timeline::utils::evaluate_color_expr(&prop.value, env) {
        Ok(Value::List(items)) => resolve_bar_color_items(
            items.iter().cloned().map(|item| (None, Ok(item))).collect(),
            &prop.value,
            env,
            diagnostics,
            label,
            subject,
            (auto, colors),
        ),
        Ok(Value::Str(_)) => {
            push_bar_color_error(EvalError::StringInColor, subject, diagnostics);
            (auto, colors)
        },
        Ok(value) => match crate::timeline::utils::color_from_value(&value) {
            Some(color) => (false, vec![color]),
            None => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("BarChart '{label}' bar_colors value is not a color; falling back to auto"),
                    )
                    .with_subject(subject),
                );
                (auto, colors)
            },
        },
        Err(EvalError::UndefinedVariable(key)) => {
            let candidate_keys = env.all_keys();
            let suggestion = best_path_suggestion(&key, candidate_keys.iter().map(String::as_str));
            let hint = suggestion
                .map(|candidate| format!(" Did you mean '{candidate}'?"))
                .unwrap_or_default();
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::UnknownColorReference,
                    DiagnosticPhase::Build,
                    format!("Color value '{key}' on '{label}.bar_colors' does not resolve to a known color; falling back to auto bar colors.{hint}"),
                )
                .with_subject(subject),
            );
            (auto, colors)
        },
        Err(error @ (EvalError::StringInColor | EvalError::ColorChannelOutOfRange { .. })) => {
            push_bar_color_error(error, subject, diagnostics);
            (auto, colors)
        },
        Err(_) => (auto, colors), // Evaluation already failed; retain the current palette.
    }
}

fn resolve_bar_color_items(
    items: Vec<(Option<&Expr>, Result<Value, EvalError>)>,
    source: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    label: &str,
    subject: &str,
    current: (bool, Vec<[f32; 4]>),
) -> (bool, Vec<[f32; 4]>) {
    let (auto, colors) = current;
    if items.len() == 3 || items.len() == 4 {
        let values: Option<Vec<_>> =
            items.iter().map(|(_, item)| item.as_ref().ok().cloned()).collect();
        if let Some(values) = values
            && let Some(color) =
                crate::timeline::utils::color_from_value(&Value::List(values.into()))
        {
            return (false, vec![color]);
        }
    }

    let mut parsed = Vec::with_capacity(items.len());
    for (item_expr, item) in items {
        if let Some(color) = parse_color_value_with_lookup_diagnostic(
            label,
            "bar_colors",
            item_expr.unwrap_or(source),
            item,
            env,
            diagnostics,
            subject,
        ) {
            parsed.push(color);
        }
    }
    if parsed.is_empty() {
        (auto, colors)
    } else {
        (false, parsed)
    }
}

fn push_bar_color_error(error: EvalError, subject: &str, diagnostics: &mut Vec<Diagnostic>) {
    diagnostics.push(
        Diagnostic::error(DiagnosticCode::TypeMismatch, DiagnosticPhase::Build, error.to_string())
            .with_subject(subject),
    );
}

impl Timeline {
    /// Resolve a BarChart declaration into its layout, dataset and paths.
    #[allow(clippy::type_complexity)]
    pub(super) fn build_bar_chart_plot(
        &self,
        label: &str,
        parent_label: Option<&str>,
        props: &[Property],
        parsed: &PlotActorProps,
        size: [f32; 2],
        eval_env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> (BarChartLayout, Vec<(String, f32)>, Vec<VelloPath>, Vec<(f64, f64, String)>) {
        let p_label = parent_label.unwrap_or("").to_string();
        let size_key = crate::timeline::env_keys::side_channel(&p_label, "size");
        let mut parent_size = if let Some(Value::Vec2(sz)) = self.env.get(size_key.as_str()) {
            Some(sz)
        } else {
            None
        };
        let mut p_x_domain = parsed.x_domain;
        let mut p_y_domain = parsed.y_domain;
        let mut p_padding = [0.0; 4];

        // A hosted BarChart inherits omitted domains, size, and padding from its parent Graph.
        let has_x_domain = props.iter().any(|p| p.name == "x_domain");
        let has_y_domain = props.iter().any(|p| p.name == "y_domain");
        if let Some(frame) = self.coordinate_frame_for(&p_label) {
            if !has_x_domain {
                p_x_domain = frame.x_domain;
            }
            if !has_y_domain {
                p_y_domain = frame.y_domain;
            }
            p_padding = frame.padding;
            if parent_size.is_none() {
                parent_size = self.graph_host_full_size(&p_label);
            }
        }

        let (layout, data) = resolve_bar_chart_layout(
            props,
            size,
            parsed.color,
            parsed.stroke_color,
            parsed.stroke_width,
            p_x_domain,
            p_y_domain,
            parent_size,
            p_padding,
            eval_env,
            diagnostics,
            label,
        );
        let (paths, bar_labels) = layout.paths_for(&data);
        (layout, data, paths, bar_labels)
    }
}
