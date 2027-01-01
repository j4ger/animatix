//! Read-only F-curve sampling, mapping and painting for curve review.

use animatix::timeline::{
    EntityId, PROPERTY_REGISTRY, PropertySchema, PropertyValue, Timeline, ValueType,
    allowed_property_indices,
};
use egui::{Color32, Painter, Pos2, Rect, Stroke};
use eparts::Theme;

use crate::app::design_tokens::semantic::{canvas, curve};
use crate::app::design_tokens::spatial::STROKE_WIDTH;

/// Number of polyline segments used to approximate one eased keyframe span.
const SEGMENTS_PER_SPAN: u64 = 20;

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
    entity: EntityId,
    property: &'static PropertySchema,
    component: usize,
}

pub(crate) struct CurveTrace<'a> {
    pub channel: &'a CurveChannel,
    pub samples: Vec<(f64, f32)>,
}

impl CurveChannel {
    /// Sample only plotted channels, using the engine's track reads between
    /// keyframes rather than reconstructing interpolation from the endpoints.
    pub(crate) fn trace(&self, timeline: &Timeline) -> CurveTrace<'_> {
        let mut samples = Vec::new();
        if let Some(first) = self.points.first() {
            samples.push(*first);
        }
        for pair in self.points.windows(2) {
            let start = animatix::time::sample_tick_millis(pair[0].0);
            let end = animatix::time::sample_tick_millis(pair[1].0);
            let span = end.saturating_sub(start);
            let segments = span.min(SEGMENTS_PER_SPAN);
            for step in 1..segments {
                let time_ms = start + span.saturating_mul(step) / segments;
                let value = timeline.world().read_property_value_or_default(
                    self.entity,
                    self.property,
                    time_ms,
                );
                if let Some(value) = channel_value(&value, self.component) {
                    samples.push((time_ms as f64 / 1000.0, value));
                }
            }
            samples.push(pair[1]);
        }
        CurveTrace {
            channel: self,
            samples,
        }
    }
}

fn channel_value(value: &PropertyValue, component: usize) -> Option<f32> {
    match value {
        PropertyValue::F32(v) if component == 0 => Some(*v),
        PropertyValue::Vec2(v) => v.get(component).copied(),
        PropertyValue::Vec3(v) => v.get(component).copied(),
        PropertyValue::Vec4(v) | PropertyValue::Color(v) => v.get(component).copied(),
        _ => None,
    }
}

/// Collect exact keyframe values for graphable properties of one actor.
pub(crate) fn collect_curves(
    timeline: &Timeline,
    actor: &str,
    id: EntityId,
    theme: Theme,
) -> Vec<CurveChannel> {
    let world = timeline.world();
    let mut curves = Vec::new();
    let caps = world.caps(id);
    let actor_type = world.actor_type(id);
    for &idx in &allowed_property_indices(&caps, actor_type) {
        let schema = &PROPERTY_REGISTRY[idx];
        let times = world.list_keyframes(id, schema.name);
        if times.len() < 2 {
            continue;
        }
        const VIEW_PROP_ID: animatix_core::property::PropertyId =
            animatix_core::property::const_descriptor_id("view");
        let value_type = if animatix_core::spatial::role_for_type(actor_type)
            == animatix_core::spatial::SpatialRole::Space
            && animatix_core::property::descriptor_id(schema.name) == Some(VIEW_PROP_ID)
        {
            ValueType::Vec2
        } else {
            world.property_value_type(id, schema)
        };
        let value_type = match value_type {
            ValueType::Union(_) => match world.read_property_value_or_default(id, schema, times[0])
            {
                PropertyValue::F32(_) => ValueType::F32,
                PropertyValue::Vec2(_) => ValueType::Vec2,
                PropertyValue::Vec3(_) => ValueType::Vec3,
                PropertyValue::Vec4(_) => ValueType::Vec4,
                PropertyValue::Color(_) => ValueType::Color,
                _ => continue,
            },
            other => other,
        };
        let suffixes: &[&str] = match value_type {
            ValueType::F32 => &[""],
            ValueType::Vec2 => &["X", "Y"],
            ValueType::Vec3 => &["X", "Y", "Z"],
            ValueType::Vec4 | ValueType::Color => &["R", "G", "B", "A"],
            _ => continue,
        };
        let mut channels: [Vec<_>; 4] = Default::default();
        for time_ms in times {
            let value = world.read_property_value_or_default(id, schema, time_ms);
            for (component, points) in channels.iter_mut().take(suffixes.len()).enumerate() {
                if let Some(v) = channel_value(&value, component) {
                    points.push((time_ms as f64 / 1000.0, v));
                }
            }
        }
        for (component, (suffix, points)) in suffixes.iter().zip(channels).enumerate() {
            if points.len() < 2 {
                continue;
            }
            let label = if suffix.is_empty() {
                schema.name.to_owned()
            } else {
                format!("{}.{suffix}", schema.name)
            };
            curves.push(CurveChannel {
                base_label: label.clone(),
                label,
                actor: actor.to_owned(),
                color: channel_color(theme, value_type, component),
                points,
                entity: id,
                property: schema,
                component,
            });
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
    let font_id = crate::app::design_tokens::typography::TextRole::Micro.font_id();
    let mut legend_x = rect.min.x;
    for curve in curves {
        let remaining = rect.right() - legend_x;
        if remaining < 20.0 {
            break;
        }
        let is_visible = *visibility.get(&curve.label).unwrap_or(&true);
        let text_color = if is_visible {
            theme.palette.text.secondary
        } else {
            theme.palette.text.disabled
        };
        let galley = ui.painter().layout_no_wrap(curve.label.clone(), font_id.clone(), text_color);
        let item_width = (14.0 + galley.size().x + 6.0).min(remaining);
        let item_rect = Rect::from_min_size(
            egui::pos2(legend_x, rect.min.y),
            egui::Vec2::new(item_width, legend_height),
        );
        let clipped_painter = ui.painter().with_clip_rect(item_rect);
        if ui.rect_contains_pointer(item_rect) {
            clipped_painter.rect_filled(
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
        clipped_painter.circle_filled(
            egui::pos2(item_rect.min.x + 6.0, item_rect.center().y),
            3.0,
            color_dot,
        );
        clipped_painter.galley(
            egui::pos2(item_rect.min.x + 14.0, item_rect.center().y - galley.size().y / 2.0),
            galley,
            text_color,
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
        let half = (mid.abs() * 0.05).max(0.5);
        (mid - half, mid + half)
    } else {
        (min_val, max_val)
    }
}

pub(crate) fn value_window<'a>(samples: impl IntoIterator<Item = &'a (f64, f32)>) -> (f32, f32) {
    let mut min_val = f32::INFINITY;
    let mut max_val = f32::NEG_INFINITY;
    for (_, v) in samples {
        if !v.is_finite() {
            continue;
        }
        min_val = min_val.min(*v);
        max_val = max_val.max(*v);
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
    trace: &CurveTrace<'_>,
    current_time_s: f64,
    theme: Theme,
) {
    let curve = trace.channel;
    for span in trace.samples.windows(2) {
        painter.line_segment(
            [
                axis.point(span[0].0, span[0].1),
                axis.point(span[1].0, span[1].1),
            ],
            Stroke::new(2.0, curve.color),
        );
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
    fn curve_samples_use_compiled_track_values_without_moving_the_time_axis() {
        let source = r#"
#0s
r: Rect, rotate: 0, at: (100, 100)
r.rotate = 1.047197551 [1s, ease: spring(2, 9)]
r.at = (200, 300) [1s, ease: spring(2, 9)]

#1.25s
r.rotate = 2.094395102 [1s, ease: linear]
"#;
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let timeline = Timeline::build(&ast.unwrap());
        let id = timeline.get_entity_id("r").unwrap();
        let curves = collect_curves(&timeline, "r", id, Theme::default());
        for (label, expected) in [("rotate", std::f32::consts::FRAC_PI_3), ("at.Y", 300.0)] {
            let channel = curves.iter().find(|c| c.label == label).unwrap();
            let trace = channel.trace(&timeline);
            assert_eq!(trace.samples.iter().find(|(t, _)| *t == 0.35), Some(&(0.35, expected)));
            assert!(trace.samples.iter().find(|(t, _)| *t == 0.70).unwrap().1 < expected);
            for point in &channel.points {
                assert!(trace.samples.contains(point));
            }
        }
    }

    #[test]
    fn curve_range_includes_real_spatial_overshoot() {
        let source = r#"
#0s
space: Space3D, at: (320, 180) {
    ball: Sphere, at: (0, 0, 0), radius: 20
}
ball.at = (0, 0, 60) [1s, ease: spring(2, 9)]
"#;
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let timeline = Timeline::build(&ast.unwrap());
        let id = timeline.get_entity_id("ball").unwrap();
        let curves = collect_curves(&timeline, "ball", id, Theme::default());
        let z = curves.iter().find(|channel| channel.label == "at.Z").unwrap();
        let trace = z.trace(&timeline);
        let crest = trace.samples.iter().find(|(t, _)| *t == 0.35).unwrap().1;
        assert!((crest - 89.79).abs() < 0.01, "crest={crest}");
        assert!(value_window(&trace.samples).1 >= crest);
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
        let (lo, hi) = pad_range(1000.0, 1000.0);
        assert!((lo - 950.0).abs() < 1e-3 && (hi - 1050.0).abs() < 1e-3);
        let (w_lo, w_hi) = value_window(&[(0.0, f32::NAN), (0.5, 10.0), (1.0, f32::INFINITY)]);
        assert!((w_lo - 9.5).abs() < 1e-3 && (w_hi - 10.5).abs() < 1e-3);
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
