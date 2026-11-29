//! Read-only F-curve sampling, mapping and painting for curve review.

use animatix::timeline::{
    EntityId, PROPERTY_REGISTRY, Timeline, ValueType, allowed_property_indices,
};
use animatix_syntax::easing::Easing;
use egui::{Color32, Painter, Pos2, Rect, Stroke};
use eparts::Theme;

use crate::app::design_tokens::semantic::{canvas, curve};
use crate::app::design_tokens::spatial::STROKE_WIDTH;

/// Number of polyline segments used to approximate one eased keyframe span.
const SEGMENTS_PER_SPAN: usize = 20;

/// One read-only sampled channel of one animated property.
#[derive(Debug, Clone)]
pub(crate) struct CurveChannel {
    /// Legend label — actor-qualified when more than one actor is graphed.
    pub label: String,
    /// Label without the actor prefix, kept for tooltips and diagnostics.
    pub base_label: String,
    /// Actor this channel belongs to.
    pub actor: String,
    pub color: Color32,
    /// Sampled keyframes as `(time_s, value)`.
    pub points: Vec<(f64, f32)>,
    /// Easing for the segment ending at the matching point index.
    pub segment_easing: Vec<Easing>,
}

/// Sample channels with at least two keyframes through the World field bundle,
/// including shape-tier properties.
pub(crate) fn collect_curves(
    timeline: &Timeline,
    actor: &str,
    id: EntityId,
    theme: Theme,
) -> Vec<CurveChannel> {
    let mut curves: Vec<CurveChannel> = Vec::new();

    let caps = timeline.world().caps(id);
    let actor_type = timeline.world().actor_type(id);
    for &idx in &allowed_property_indices(&caps, actor_type) {
        let schema = &PROPERTY_REGISTRY[idx];
        let kf_times = timeline.world().list_keyframes(id, schema.name);
        if kf_times.len() < 2 {
            continue;
        }

        let value_type = if actor_type == "Space3D" && schema.name == "view" {
            ValueType::Vec2
        } else {
            timeline.world().property_value_type(id, schema)
        };
        let mut push = |label: String, color: Color32, _channel: usize, points: Vec<(f64, f32)>| {
            if points.len() < 2 {
                return;
            }
            let segment_easing = kf_times
                .iter()
                .map(|time_ms| {
                    timeline
                        .world()
                        .keyframe_easing_for(id, schema.name, *time_ms)
                        .unwrap_or(Easing::Linear)
                })
                .collect();
            curves.push(CurveChannel {
                base_label: label.clone(),
                label,
                actor: actor.to_string(),
                color,
                points,
                segment_easing,
            });
        };

        match value_type {
            ValueType::F32 => {
                let mut points = Vec::new();
                for time_ms in &kf_times {
                    if let animatix::timeline::PropertyValue::F32(v) =
                        timeline.world().read_property_value_or_default(id, schema, *time_ms)
                    {
                        points.push((*time_ms as f64 / 1000.0, v));
                    }
                }
                push(schema.name.to_string(), channel_color(theme, value_type, 0), 0, points);
            },
            ValueType::Vec3 => {
                let mut channels = [Vec::new(), Vec::new(), Vec::new()];
                for t in &kf_times {
                    if let animatix::timeline::PropertyValue::Vec3(v) =
                        timeline.world().read_property_value_or_default(id, schema, *t)
                    {
                        for (c, value) in channels.iter_mut().zip(v) {
                            c.push((*t as f64 / 1000., value));
                        }
                    }
                }
                for (i, (name, channel)) in ["X", "Y", "Z"].into_iter().zip(channels).enumerate() {
                    push(
                        format!("{}.{}", schema.name, name),
                        channel_color(theme, value_type, i),
                        i,
                        channel,
                    );
                }
            },
            ValueType::Vec2 => {
                let mut x_points = Vec::new();
                let mut y_points = Vec::new();
                for time_ms in &kf_times {
                    if let animatix::timeline::PropertyValue::Vec2(v) =
                        timeline.world().read_property_value_or_default(id, schema, *time_ms)
                    {
                        x_points.push((*time_ms as f64 / 1000.0, v[0]));
                        y_points.push((*time_ms as f64 / 1000.0, v[1]));
                    }
                }
                push(
                    format!("{}.X", schema.name),
                    channel_color(theme, value_type, 0),
                    0,
                    x_points,
                );
                push(
                    format!("{}.Y", schema.name),
                    channel_color(theme, value_type, 1),
                    1,
                    y_points,
                );
            },
            ValueType::Vec4 | ValueType::Color => {
                let mut ch: [Vec<(f64, f32)>; 4] = Default::default();
                for time_ms in &kf_times {
                    let value =
                        match timeline.world().read_property_value_or_default(id, schema, *time_ms)
                        {
                            animatix::timeline::PropertyValue::Vec4(v) => Some(v),
                            animatix::timeline::PropertyValue::Color(v) => Some(v),
                            _ => None,
                        };
                    if let Some(v) = value {
                        for (i, slot) in ch.iter_mut().enumerate() {
                            slot.push((*time_ms as f64 / 1000.0, v[i]));
                        }
                    }
                }
                for (i, suffix) in ["R", "G", "B", "A"].iter().enumerate() {
                    push(
                        format!("{}.{}", schema.name, suffix),
                        channel_color(theme, value_type, i),
                        i,
                        std::mem::take(&mut ch[i]),
                    );
                }
            },
            _ => {},
        }
    }

    curves
}

/// Collect one actor's channels. Qualify labels in multi-actor plots because
/// legends, widget IDs and tooltips use them as keys. Shade shared colors to distinguish actors.
pub(crate) fn collect_curves_for_actor(
    timeline: &Timeline,
    actor: &str,
    id: EntityId,
    theme: Theme,
    qualify: bool,
    shade: f32,
) -> Vec<CurveChannel> {
    let mut curves = collect_curves(timeline, actor, id, theme);
    for curve in &mut curves {
        if qualify {
            curve.label = format!("{actor} · {}", curve.base_label);
        }
        if shade < 1.0 {
            let scale = |channel: u8| (f32::from(channel) * shade).round().clamp(0.0, 255.0) as u8;
            curve.color = Color32::from_rgba_unmultiplied(
                scale(curve.color.r()),
                scale(curve.color.g()),
                scale(curve.color.b()),
                curve.color.a(),
            );
        }
    }
    curves
}

/// Lightness factors per additional actor; the first (sorted) keeps canonical.
pub(crate) const ACTOR_SHADES: [f32; 3] = [0.78, 0.60, 0.88];

/// Hash lightness from the actor name so selection order cannot change it.
pub(crate) fn actor_shade_factor(actor: &str) -> f32 {
    let hash = actor
        .bytes()
        .fold(2166136261u32, |acc, byte| (acc ^ u32::from(byte)).wrapping_mul(16777619));
    ACTOR_SHADES[(hash % ACTOR_SHADES.len() as u32) as usize]
}

/// Stable component color; channels 0/1 use accent/error, the rest the palette.
fn channel_color(theme: Theme, value_type: ValueType, channel: usize) -> Color32 {
    match channel {
        0 => {
            if matches!(value_type, ValueType::Vec2 | ValueType::Vec4 | ValueType::Color) {
                theme.palette.status.error
            } else {
                theme.palette.accent.primary
            }
        },
        1 => curve::GREEN,
        2 => curve::BLUE,
        _ => curve::GRAY,
    }
}

/// Legend visibility, defaulting new labels to visible so toggles survive frames.
pub(crate) fn legend_visibility(
    ui: &egui::Ui,
    id: egui::Id,
    curves: &[CurveChannel],
) -> std::collections::HashMap<String, bool> {
    let mut visibility: std::collections::HashMap<String, bool> =
        ui.data(|d| d.get_temp(id).unwrap_or_default());
    for curve in curves {
        visibility.entry(curve.label.clone()).or_insert(true);
    }
    visibility
}

/// Draw the legend row of clickable channel toggles and persist the state.
pub(crate) fn draw_legend(
    ui: &egui::Ui,
    rect: Rect,
    curves: &[CurveChannel],
    visibility: &mut std::collections::HashMap<String, bool>,
    theme: Theme,
) {
    let sp = crate::app::design_tokens::spatial::spatial(ui);
    let legend_height = 18.0f32;
    let mut legend_x = rect.min.x;
    for curve in curves {
        let is_visible = *visibility.get(&curve.label).unwrap_or(&true);
        let item_width = 50.0f32;
        let item_rect = Rect::from_min_size(
            egui::pos2(legend_x, rect.min.y),
            egui::Vec2::new(item_width, legend_height),
        );
        if ui.rect_contains_pointer(item_rect) {
            ui.painter().rect_filled(
                item_rect,
                crate::app::design_tokens::spatial::RADIUS_S,
                theme.palette.surface.hover,
            );
        }
        let color_dot = if is_visible {
            curve.color
        } else {
            theme.palette.text.disabled
        };
        ui.painter().circle_filled(
            egui::pos2(item_rect.min.x + 6.0, item_rect.center().y),
            3.0,
            color_dot,
        );
        ui.painter().text(
            egui::pos2(item_rect.min.x + 14.0, item_rect.center().y),
            egui::Align2::LEFT_CENTER,
            &curve.label,
            crate::app::design_tokens::typography::TextRole::Micro.font_id(),
            if is_visible {
                theme.palette.text.secondary
            } else {
                theme.palette.text.disabled
            },
        );
        let item_response = ui.interact(
            item_rect,
            ui.scope_id().with(("legend", &curve.label)),
            egui::Sense::click(),
        );
        if item_response.clicked() {
            visibility.insert(curve.label.clone(), !is_visible);
        }
        legend_x += item_width + sp.base.space_2;
    }
}

/// Time/value window used to map data onto a plot rect.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Axis {
    pub plot_rect: Rect,
    pub duration_s: f64,
    start_s: f64,
    clip_time: bool,
    pub min_val: f32,
    pub max_val: f32,
}

impl Axis {
    /// Value window padded to a non-degenerate range.
    pub fn new(plot_rect: Rect, duration_s: f64, min_val: f32, max_val: f32) -> Self {
        let (min_val, max_val) = pad_range(min_val, max_val);
        Self {
            plot_rect,
            duration_s: duration_s.max(0.1),
            start_s: 0.0,
            clip_time: false,
            min_val,
            max_val,
        }
    }

    /// Plot a panned interval, clipping strokes at the viewport rather than
    /// pinning out-of-range keyframes to the viewport edges.
    pub fn with_time_window(mut self, start_s: f64, duration_s: f64) -> Self {
        self.start_s = start_s;
        self.duration_s = duration_s.max(f64::EPSILON);
        self.clip_time = true;
        self
    }

    fn val_range(&self) -> f32 {
        (self.max_val - self.min_val).max(0.001)
    }

    /// X pixel for a time in seconds.
    pub fn x(&self, time_s: f64) -> f32 {
        let tx = ((time_s - self.start_s) / self.duration_s) as f32;
        let tx = if self.clip_time {
            tx
        } else {
            tx.clamp(0.0, 1.0)
        };
        self.plot_rect.left() + tx * self.plot_rect.width()
    }

    /// Y pixel for a value.
    pub fn y(&self, val: f32) -> f32 {
        let ty = 1.0 - ((val - self.min_val) / self.val_range()).clamp(0.0, 1.0);
        egui::lerp(self.plot_rect.top()..=self.plot_rect.bottom(), ty)
    }

    /// Screen position of a data point.
    pub fn point(&self, time_s: f64, val: f32) -> Pos2 {
        Pos2::new(self.x(time_s), self.y(val))
    }

    /// Time in seconds at an X pixel, for scrub/drag hit-testing.
    pub fn time_at_x(&self, x: f32) -> f64 {
        let frac = ((x - self.plot_rect.left()) / self.plot_rect.width().max(0.001)).clamp(0.0, 1.0)
            as f64;
        self.start_s + frac * self.duration_s
    }
}

fn pad_range(min_val: f32, max_val: f32) -> (f32, f32) {
    if !min_val.is_finite() || !max_val.is_finite() {
        return (0.0, 1.0);
    }
    if (max_val - min_val).abs() < 0.001 {
        let mid = (min_val + max_val) / 2.0;
        let half = mid.abs().max(0.5);
        (mid - half, mid + half)
    } else {
        (min_val, max_val)
    }
}

pub(crate) fn value_window(curves: &[&CurveChannel]) -> (f32, f32) {
    let mut min_val = f32::INFINITY;
    let mut max_val = f32::NEG_INFINITY;
    for curve in curves {
        for (_, v) in &curve.points {
            min_val = min_val.min(*v);
            max_val = max_val.max(*v);
        }
    }
    pad_range(min_val, max_val)
}

pub(crate) fn value_ticks(axis: &Axis) -> impl Iterator<Item = (f32, f32)> + '_ {
    let intervals = if axis.plot_rect.height() < 64.0 { 2 } else { 4 };
    (0..=intervals).map(move |i| {
        let t = i as f32 / intervals as f32;
        let y = egui::lerp(axis.plot_rect.top()..=axis.plot_rect.bottom(), t);
        (y, axis.max_val - t * axis.val_range())
    })
}

pub(crate) fn draw_grid_lines(painter: &Painter, axis: &Axis) {
    for (y, _) in value_ticks(axis) {
        painter.line_segment(
            [
                Pos2::new(axis.plot_rect.left(), y),
                Pos2::new(axis.plot_rect.right(), y),
            ],
            Stroke::new(STROKE_WIDTH, canvas::grid_line()),
        );
    }
}

/// Draw the background grid and value labels in the standalone plot.
pub(crate) fn draw_value_grid(painter: &Painter, axis: &Axis, theme: Theme) {
    draw_grid_lines(painter, axis);
    for (y, value) in value_ticks(axis) {
        painter.text(
            Pos2::new(axis.plot_rect.left() + 2.0, y),
            egui::Align2::LEFT_CENTER,
            format!("{value:.1}"),
            crate::app::design_tokens::typography::TextRole::Micro.font_id(),
            theme.palette.text.muted,
        );
    }
}

/// Paint one channel: eased polyline plus keyframe dots, with a ring on the
/// current playhead. Extra affordances are drawn by callers via [`Axis::point`].
pub(crate) fn draw_curve(
    painter: &Painter,
    axis: &Axis,
    curve: &CurveChannel,
    current_time_s: f64,
    theme: Theme,
) {
    for i in 0..curve.points.len().saturating_sub(1) {
        let (t0, v0) = curve.points[i];
        let (t1, v1) = curve.points[i + 1];
        let easing = curve.segment_easing.get(i + 1).copied().unwrap_or(Easing::Linear);

        let mut prev = axis.point(t0, v0);
        for s in 1..=SEGMENTS_PER_SPAN {
            let progress = s as f32 / SEGMENTS_PER_SPAN as f32;
            let (time_s, val) = sample_span((t0, v0), (t1, v1), easing, progress);
            let curr = axis.point(time_s, val);
            painter.line_segment([prev, curr], Stroke::new(2.0, curve.color));
            prev = curr;
        }
    }

    for (time_s, val) in &curve.points {
        let p = axis.point(*time_s, *val);
        if !axis.plot_rect.x_range().contains(p.x) {
            continue;
        }
        let is_current = (*time_s - current_time_s).abs() < 0.05;
        let size = if is_current { 4.0 } else { 2.5 };
        painter.circle_filled(p, size, curve.color);
        if is_current {
            painter.circle_stroke(
                p,
                size + 2.0,
                Stroke::new(STROKE_WIDTH, theme.palette.status.warning),
            );
        }
    }
}

fn sample_span(a: (f64, f32), b: (f64, f32), easing: Easing, progress: f32) -> (f64, f32) {
    let eased = animatix_syntax::easing::apply_easing(progress, easing);
    (a.0 + (b.0 - a.0) * f64::from(progress), a.1 + (b.1 - a.1) * eased)
}

/// Shared test fixture: two `Rect`s animating the same property.
#[cfg(test)]
pub(crate) fn two_actor_timeline() -> Timeline {
    let source = r#"
#0s
a: Rect, at: (0, 0), size: (20, 20), color: (1, 1, 1, 1)
b: Rect, at: (10, 10), size: (20, 20), color: (1, 1, 1, 1)

#0.5s
a.at = (100, 0)
b.at = (0, 100)

#1s
a.at = (200, 0)
b.at = (0, 200)
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    Timeline::build(&ast.expect("ast"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 50.0))
    }

    #[test]
    fn eased_values_do_not_distort_the_time_axis() {
        let easing = Easing::EaseIn;
        let (time, value) = sample_span((2.0, 50.0), (4.0, 150.0), easing, 0.5);
        assert_eq!(time, 3.0);
        assert!(value < 100.0, "expected ease-in below linear midpoint: {value}");
    }

    #[test]
    fn axis_maps_time_to_full_width() {
        let axis = Axis::new(rect(), 10.0, 0.0, 1.0);
        assert!((axis.x(0.0) - 0.0).abs() < 0.001);
        assert!((axis.x(10.0) - 100.0).abs() < 0.001);
        assert!((axis.x(5.0) - 50.0).abs() < 0.001);
    }

    #[test]
    fn axis_time_at_x_round_trips() {
        let axis = Axis::new(rect(), 4.0, 0.0, 1.0);
        assert!((axis.time_at_x(25.0) - 1.0).abs() < 0.001);
        assert!((axis.time_at_x(100.0) - 4.0).abs() < 0.001);
    }

    #[test]
    fn degenerate_value_window_is_padded() {
        let (min, max) = pad_range(3.0, 3.0);
        assert!(max > min);
    }

    /// Two actors on one property: qualified labels stay unique (they key the
    /// legend, widget ids and tooltips); single-actor labels stay canonical.
    #[test]
    fn qualified_labels_keep_two_actors_distinct() {
        let timeline = two_actor_timeline();
        let theme = eparts::Theme::default();
        let a = timeline.get_entity_id("a").expect("actor a");
        let b = timeline.get_entity_id("b").expect("actor b");

        let a_curves = collect_curves_for_actor(&timeline, "a", a, theme, true, 1.0);
        let b_curves = collect_curves_for_actor(&timeline, "b", b, theme, true, 1.0);
        assert!(!a_curves.is_empty(), "actor a must have graphed channels");
        assert!(!b_curves.is_empty(), "actor b must have graphed channels");
        for curve in a_curves.iter().chain(b_curves.iter()) {
            assert!(
                curve.label.starts_with(&curve.actor),
                "qualified label must name its actor, got {}",
                curve.label
            );
            assert_eq!(curve.base_label, curve.label.split(" · ").nth(1).unwrap());
        }
        for left in &a_curves {
            assert!(
                !b_curves.iter().any(|right| right.label == left.label),
                "labels from different actors must not collide: {}",
                left.label
            );
        }

        let unqualified = collect_curves_for_actor(&timeline, "a", a, theme, false, 1.0);
        assert!(
            unqualified.iter().all(|curve| curve.label == curve.base_label),
            "single-actor labels stay canonical"
        );
    }

    #[test]
    fn actor_shade_factor_is_stable_and_off_canonical() {
        let first = actor_shade_factor("card_reel");
        assert_eq!(first, actor_shade_factor("card_reel"), "shade must be deterministic");
        assert!(ACTOR_SHADES.contains(&first));
        assert!(first < 1.0, "additional actors must differ from the canonical colour");
    }

    #[test]
    fn model_curves_include_the_third_axis_and_sample_full_box_dimensions() {
        let source = "s: Space3D { b: Box3D, size:(10,20,30) }\n#1s\n b.size = (15,25,35) [1s]";
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let tl = Timeline::build(&ast.unwrap());
        let id = tl.get_entity_id("b").unwrap();
        let curves = collect_curves(&tl, "b", id, eparts::Theme::default());
        let z = curves.iter().find(|c| c.base_label == "size.Z").expect("spatial Z channel");
        assert_eq!(z.points.last(), Some(&(2., 35.)));
    }

    /// Shape-tier properties graph like any other: `to` lives on the World shape
    /// component, which a track-only read misses.
    #[test]
    fn shape_tier_channel_is_graphed() {
        let source = r#"
#0s
a: Line, from: (0, 0), to: (10, 10)

#1s
a.to = (40, 20)
"#;
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        let timeline = Timeline::build(&ast.expect("ast"));
        let id = timeline.get_entity_id("a").expect("line entity");

        let curves = collect_curves(&timeline, "a", id, eparts::Theme::default());
        let to_y = curves
            .iter()
            .find(|curve| curve.base_label == "to.Y")
            .expect("shape-tier `to.Y` channel must be graphed");
        assert!(to_y.points.len() >= 2, "points: {:?}", to_y.points);
        let last = to_y.points.last().expect("points");
        assert!((last.0 - 1.0).abs() < 0.001, "last point time: {last:?}");
        assert!((last.1 - 20.0).abs() < 0.001, "last point value: {last:?}");
    }
}
