//! ScatterPlot data parsing and marker path generation.

use std::sync::Arc;

use kurbo::{BezPath, Circle, Point, Rect, Shape};
use peniko::Color;

use super::PlotActorProps;
use super::*;
use crate::ast::{Expr, Property};
use crate::timeline::VelloPath;
use crate::timeline::plot::color_scale::{OutOfRangePolicy, ResolvedColorScale, resolve_domain};
use crate::timeline::utils::evaluate_expr;

/// Supported marker shapes for `ScatterPlot`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PointShape {
    #[default]
    Circle,
    Square,
    Diamond,
    Cross,
    Ring,
}

impl PointShape {
    pub(crate) fn from_str_lossy(raw: &str) -> Self {
        match raw.to_ascii_lowercase().as_str() {
            "square" | "rect" => Self::Square,
            "diamond" => Self::Diamond,
            "cross" | "x" | "plus" => Self::Cross,
            "ring" | "hollow" => Self::Ring,
            _ => Self::Circle,
        }
    }
}

/// One parsed scatter point `(x, y)` with an optional scalar `value` for color mapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScatterDatum {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) value: Option<f64>,
}

/// Parse `points` or `data` from `ScatterPlot` properties.
///
/// Supports tuples/arrays of 2-element `(x, y)` or 3-element `(x, y, value)` entries.
pub(crate) fn parse_scatter_data(props: &[Property], eval_env: &Environment) -> Vec<ScatterDatum> {
    let expr = props
        .iter()
        .find(|p| p.name == "data")
        .or_else(|| props.iter().find(|p| p.name == "points"))
        .map(|p| &p.value);
    let Some(expr) = expr else {
        return Vec::new();
    };
    parse_scatter_expr(expr, eval_env)
}

fn parse_scatter_expr(expr: &Expr, eval_env: &Environment) -> Vec<ScatterDatum> {
    let mut out = Vec::new();
    match expr {
        Expr::Tuple(items) | Expr::List(items) => {
            for item in items {
                if let Some(datum) = parse_scatter_item(item, eval_env) {
                    out.push(datum);
                }
            }
        },
        _ => {
            if let Ok(Value::List(items)) = evaluate_expr(expr, eval_env) {
                for item in items.iter() {
                    if let Some(datum) = datum_from_value(item) {
                        out.push(datum);
                    }
                }
            }
        },
    }
    out
}

fn parse_scatter_item(expr: &Expr, eval_env: &Environment) -> Option<ScatterDatum> {
    match expr {
        Expr::Tuple(parts) if parts.len() >= 2 => {
            let x = match evaluate_expr(&parts[0], eval_env) {
                Ok(Value::Num(n)) => n,
                _ => return None,
            };
            let y = match evaluate_expr(&parts[1], eval_env) {
                Ok(Value::Num(n)) => n,
                _ => return None,
            };
            let value = if parts.len() >= 3 {
                match evaluate_expr(&parts[2], eval_env) {
                    Ok(Value::Num(n)) if n.is_finite() => Some(n),
                    _ => None,
                }
            } else {
                None
            };
            if x.is_finite() && y.is_finite() {
                Some(ScatterDatum { x, y, value })
            } else {
                None
            }
        },
        _ => evaluate_expr(expr, eval_env).ok().and_then(|v| datum_from_value(&v)),
    }
}

fn datum_from_value(value: &Value) -> Option<ScatterDatum> {
    match value {
        Value::Vec2([x, y]) if x.is_finite() && y.is_finite() => Some(ScatterDatum {
            x: *x,
            y: *y,
            value: None,
        }),
        Value::Vec3([x, y, v]) if x.is_finite() && y.is_finite() => Some(ScatterDatum {
            x: *x,
            y: *y,
            value: v.is_finite().then_some(*v),
        }),
        Value::List(items) if items.len() >= 2 => {
            let Value::Num(x) = items[0] else {
                return None;
            };
            let Value::Num(y) = items[1] else {
                return None;
            };
            let v = match items.get(2) {
                Some(Value::Num(n)) if n.is_finite() => Some(*n),
                _ => None,
            };
            (x.is_finite() && y.is_finite()).then_some(ScatterDatum { x, y, value: v })
        },
        _ => None,
    }
}

/// Build the vector path for a single scatter marker centered at `(cx, cy)`.
pub(crate) fn build_marker_path(cx: f64, cy: f64, radius: f64, shape: PointShape) -> BezPath {
    match shape {
        PointShape::Circle | PointShape::Ring => {
            Circle::new(Point::new(cx, cy), radius).to_path(0.1)
        },
        PointShape::Square => {
            Rect::new(cx - radius, cy - radius, cx + radius, cy + radius).to_path(0.1)
        },
        PointShape::Diamond => {
            let mut p = BezPath::new();
            p.move_to((cx, cy - radius));
            p.line_to((cx + radius, cy));
            p.line_to((cx, cy + radius));
            p.line_to((cx - radius, cy));
            p.close_path();
            p
        },
        PointShape::Cross => {
            let mut p = BezPath::new();
            p.move_to((cx - radius, cy));
            p.line_to((cx + radius, cy));
            p.move_to((cx, cy - radius));
            p.line_to((cx, cy + radius));
            p
        },
    }
}

fn rgba_to_color(rgba: [f32; 4], alpha_mul: f32) -> Color {
    let a = (rgba[3] * alpha_mul).clamp(0.0, 1.0);
    Color::from_rgba8(
        (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (a * 255.0).round() as u8,
    )
}

impl Timeline {
    /// Build `ScatterPlot` vector paths, inheriting a parent `Graph` frame when nested.
    pub(super) fn build_scatter_plot_paths(
        &self,
        parent_label: Option<&str>,
        props: &[Property],
        parsed: &PlotActorProps,
        size: [f32; 2],
        fill_opacity: f32,
        eval_env: &Environment,
    ) -> Vec<VelloPath> {
        let data = parse_scatter_data(props, eval_env);
        if data.is_empty() {
            return Vec::new();
        }

        let p_label = parent_label.unwrap_or("");
        let has_x_domain = props.iter().any(|p| p.name == "x_domain");
        let has_y_domain = props.iter().any(|p| p.name == "y_domain");
        let has_size = props.iter().any(|p| p.name == "size" || p.name == "radius");

        let mut p_x_domain = parsed.x_domain;
        let mut p_y_domain = parsed.y_domain;
        let mut p_size = [f64::from(size[0]) * 2.0, f64::from(size[1]) * 2.0];
        let mut p_padding = [0.0; 4];

        if let Some(frame) = self.coordinate_frame_for(p_label) {
            if !has_x_domain {
                p_x_domain = frame.x_domain;
            }
            if !has_y_domain {
                p_y_domain = frame.y_domain;
            }
            p_padding = frame.padding;
            if !has_size && let Some(host_size) = self.graph_host_full_size(p_label) {
                p_size = host_size;
            }
        }

        let radius = props
            .iter()
            .find(|p| p.name == "point_radius")
            .and_then(|p| match evaluate_expr(&p.value, eval_env) {
                Ok(Value::Num(n)) if n.is_finite() && n > 0.0 => Some(n),
                _ => None,
            })
            .unwrap_or(4.0);

        let shape = props
            .iter()
            .find(|p| p.name == "point_shape")
            .and_then(|p| match &p.value {
                Expr::Ident(s) | Expr::Str(s) => Some(PointShape::from_str_lossy(s)),
                _ => match evaluate_expr(&p.value, eval_env) {
                    Ok(Value::Str(s)) => Some(PointShape::from_str_lossy(&s)),
                    _ => None,
                },
            })
            .unwrap_or(PointShape::Circle);

        let has_scalar_values = data.iter().any(|d| d.value.is_some());
        let color_scale = if has_scalar_values {
            let mut min_v = f64::INFINITY;
            let mut max_v = f64::NEG_INFINITY;
            for d in &data {
                if let Some(v) = d.value {
                    min_v = min_v.min(v);
                    max_v = max_v.max(v);
                }
            }
            let data_range = (min_v.is_finite() && max_v.is_finite()).then_some([min_v, max_v]);
            let palette = parsed.color_scale.palette.clone().unwrap_or_default();
            let is_diverging = palette.is_diverging();
            let domain_spec = parsed.color_scale.domain.unwrap_or_default();
            let domain = resolve_domain(domain_spec, data_range, is_diverging);
            let out_of_range = parsed.color_scale.out_of_range.unwrap_or(OutOfRangePolicy::Clamp);
            Some(ResolvedColorScale {
                palette,
                domain,
                out_of_range,
                is_diverging,
            })
        } else {
            None
        };

        let default_stroke = if parsed.stroke_width > 0.0 && parsed.stroke_color[3] > 0.0 {
            Some((rgba_to_color(parsed.stroke_color, 1.0), parsed.stroke_width))
        } else {
            None
        };

        let mut paths = Vec::with_capacity(data.len());
        for d in &data {
            let (sx, sy) = crate::timeline::plot::math_to_screen_padded(
                d.x,
                d.y,
                &p_x_domain,
                &p_y_domain,
                &p_size,
                &p_padding,
            );
            let rgba = if let (Some(scale), Some(v)) = (color_scale.as_ref(), d.value) {
                let Some(mapped) = scale.map_value(v) else {
                    continue;
                };
                mapped
            } else {
                parsed.color
            };
            let bez = build_marker_path(sx, sy, radius, shape);
            let (fill, stroke) = match shape {
                PointShape::Cross => {
                    let sw = parsed.stroke_width.max(1.5);
                    (None, Some((rgba_to_color(rgba, 1.0), sw)))
                },
                PointShape::Ring => {
                    let sw = parsed.stroke_width.max(1.5);
                    (None, Some((rgba_to_color(rgba, 1.0), sw)))
                },
                PointShape::Circle | PointShape::Square | PointShape::Diamond => {
                    (Some(rgba_to_color(rgba, fill_opacity)), default_stroke)
                },
            };
            paths.push(VelloPath {
                path: Arc::new(bez),
                fill,
                stroke,
                line_cap: 0,
                line_join: 0,
                dash_pattern: None,
                dash_offset: 0.0,
                fill_gradient: None,
                stroke_gradient: None,
            });
        }
        paths
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_points_and_vec3_data() {
        let env = Environment::new();
        let props = vec![Property::new(
            "data",
            Expr::List(vec![
                Expr::Tuple(vec![Expr::Num(0.0), Expr::Num(1.0)]),
                Expr::Tuple(vec![Expr::Num(2.0), Expr::Num(3.0), Expr::Num(0.75)]),
            ]),
        )];
        let parsed = parse_scatter_data(&props, &env);
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            parsed[0],
            ScatterDatum {
                x: 0.0,
                y: 1.0,
                value: None
            }
        );
        assert_eq!(
            parsed[1],
            ScatterDatum {
                x: 2.0,
                y: 3.0,
                value: Some(0.75)
            }
        );
    }

    #[test]
    fn builds_distinct_marker_shapes() {
        let circle = build_marker_path(10.0, 20.0, 5.0, PointShape::Circle);
        let square = build_marker_path(10.0, 20.0, 5.0, PointShape::Square);
        let diamond = build_marker_path(10.0, 20.0, 5.0, PointShape::Diamond);
        let cross = build_marker_path(10.0, 20.0, 5.0, PointShape::Cross);
        let ring = build_marker_path(10.0, 20.0, 5.0, PointShape::Ring);

        assert!(!circle.elements().is_empty());
        assert!(!square.elements().is_empty());
        assert_eq!(diamond.elements().len(), 5); // move + 3 lines + close
        assert_eq!(cross.elements().len(), 4); // 2 moves + 2 lines
        assert_eq!(ring.elements().len(), circle.elements().len());
    }
}
