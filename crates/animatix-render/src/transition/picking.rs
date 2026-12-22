//! CPU selection geometry matching the scene sources sampled by the compositor.

use animatix::timeline::{HitRegion, SceneDimensions};
use kurbo::{Point, Rect, Vec2};

use super::TransitionUniforms;

/// Display-space actor boxes in paint order plus up to two source masks.
/// Floating shared actors follow both masked source spans.
#[derive(Debug, Default)]
pub struct PreviewHitRegions {
    bounds: Vec<HitRegion<String>>,
    source_ends: [usize; 2],
    projection: Option<[Projection; 2]>,
    scenes: [Option<String>; 2],
    deferred_spatial_time: Option<f64>,
}

impl PreviewHitRegions {
    pub fn from_regions(bounds: Vec<HitRegion<String>>) -> Self {
        Self {
            bounds,
            ..Default::default()
        }
    }

    /// Tag the source scenes in paint order. An overlay belongs to the outgoing actor.
    pub fn with_scenes(mut self, outgoing: Option<String>, incoming: Option<String>) -> Self {
        self.scenes = [outgoing, incoming];
        self
    }

    /// The frame represented by these outline bounds, if spatial hits are deferred.
    pub fn deferred_spatial_time(&self) -> Option<f64> {
        self.deferred_spatial_time
    }

    /// Preserve the exact displayed time for an on-demand spatial hit query.
    pub fn defer_spatial_hits_at(mut self, time: f64) -> Self {
        self.deferred_spatial_time = Some(time);
        self
    }

    fn scene_at(&self, index: usize) -> Option<&str> {
        let incoming = index >= self.source_ends[0] && index < self.source_ends[1];
        self.scenes[usize::from(incoming)].as_deref()
    }

    pub fn actor_boxes(&self) -> impl Iterator<Item = (Option<&str>, &str, Rect)> {
        self.bounds
            .iter()
            .enumerate()
            .map(|(i, region)| (self.scene_at(i), region.actor.as_str(), region.bounds))
    }

    /// Display boxes, without scene provenance, for debug labels.
    pub fn bounds(&self) -> impl Iterator<Item = (&str, Rect)> {
        self.bounds.iter().map(|region| (region.actor.as_str(), region.bounds))
    }

    /// Selectable actors at this point, from front to back.
    pub fn actors_at(&self, point: Point) -> impl Iterator<Item = (Option<&str>, &str)> {
        self.bounds.iter().enumerate().rev().filter_map(move |(i, region)| {
            (region.bounds.contains(point) && self.visible_at(i, region, point, true))
                .then_some((self.scene_at(i), region.actor.as_str()))
        })
    }

    /// Centre-in-marquee rule, evaluated after clipping and projection.
    pub fn actors_in_marquee(&self, marquee: Rect) -> impl Iterator<Item = (Option<&str>, &str)> {
        self.bounds.iter().enumerate().filter_map(move |(i, region)| {
            let centre = region.layout_bounds.center();
            let inside = centre.x >= marquee.x0
                && centre.x <= marquee.x1
                && centre.y >= marquee.y0
                && centre.y <= marquee.y1;
            (inside && self.visible_at(i, region, centre, false))
                .then_some((self.scene_at(i), region.actor.as_str()))
        })
    }

    fn visible_at(
        &self,
        index: usize,
        region: &HitRegion<String>,
        point: Point,
        check_paint: bool,
    ) -> bool {
        let checked = |point| {
            if check_paint {
                region.picks_point(point)
            } else {
                region.passes_clips(point)
            }
        };
        if let Some(projection) = self.projection
            && index < self.source_ends[1]
        {
            let source = projection[usize::from(index >= self.source_ends[0])];
            source.mask.contains(point) && checked(source.unproject(point))
        } else {
            checked(point)
        }
    }

    pub(super) fn transition(
        dimensions: SceneDimensions,
        uniforms: TransitionUniforms,
        mut outgoing: Vec<HitRegion<String>>,
        mut incoming: Vec<HitRegion<String>>,
    ) -> Self {
        let [from, to] = projections(dimensions, uniforms);
        from.apply(&mut outgoing);
        to.apply(&mut incoming);
        let source_ends = [outgoing.len(), outgoing.len() + incoming.len()];
        outgoing.extend(incoming);
        Self {
            bounds: outgoing,
            source_ends,
            projection: Some([from, to]),
            scenes: [None, None],
            deferred_spatial_time: None,
        }
    }

    pub(super) fn push_overlay(
        &mut self,
        label: String,
        bounds: Rect,
        draws: &[animatix::scene::Draw],
    ) {
        self.bounds.extend(HitRegion::from_draws(label, Some(bounds), draws));
    }
}

#[derive(Clone, Copy, Debug, Default)]
enum Mask {
    #[default]
    All,
    Iris {
        centre: Point,
        radius: f64,
        inside: bool,
    },
    Clock {
        centre: Point,
        sweep: f64,
        inside: bool,
    },
}

impl Mask {
    fn contains(self, point: Point) -> bool {
        match self {
            Self::All => true,
            Self::Iris {
                centre,
                radius,
                inside,
            } => {
                let distance2 = (point - centre).hypot2();
                if inside {
                    distance2 < radius * radius
                } else {
                    distance2 > radius * radius
                }
            },
            Self::Clock {
                centre,
                sweep,
                inside,
            } => {
                let delta = point - centre;
                // Like the aspect-corrected shader, use world distance along
                // both axes and measure clockwise from twelve o'clock.
                let turn = (delta.x.atan2(-delta.y) / std::f64::consts::TAU).rem_euclid(1.0);
                if inside { turn < sweep } else { turn > sweep }
            },
        }
    }

    // Conservative boxes for outlines and fast rejection; point picking
    // checks curve coverage again at the actual pointer position.
    fn clip_bounds(self, bounds: Rect) -> Rect {
        match self {
            Self::Iris {
                centre,
                radius,
                inside: true,
            } => {
                let bounds = bounds.abs();
                let closest = Point::new(
                    centre.x.clamp(bounds.x0, bounds.x1),
                    centre.y.clamp(bounds.y0, bounds.y1),
                );
                if !self.contains(closest) {
                    return Rect::ZERO;
                }
                bounds.intersect(Rect::from_center_size(centre, (2.0 * radius, 2.0 * radius)))
            },
            Self::Iris { inside: false, .. } => {
                if corners(bounds).into_iter().any(|corner| self.contains(corner)) {
                    bounds
                } else {
                    Rect::ZERO
                }
            },
            Self::Clock {
                centre,
                sweep,
                inside,
            } => {
                if (inside && sweep <= 0.0) || (!inside && sweep >= 1.0) {
                    Rect::ZERO
                } else if (inside && sweep > 1.0)
                    || (!inside && sweep < 0.0)
                    || corners(bounds).into_iter().any(|corner| self.contains(corner))
                    || ray_crosses_box(centre, 0.0, bounds)
                    || ray_crosses_box(centre, sweep, bounds)
                {
                    bounds
                } else {
                    Rect::ZERO
                }
            },
            _ => bounds,
        }
    }
}

fn corners(bounds: Rect) -> [Point; 4] {
    [
        bounds.origin(),
        Point::new(bounds.x1, bounds.y0),
        Point::new(bounds.x1, bounds.y1),
        Point::new(bounds.x0, bounds.y1),
    ]
}

// Positive-length intersection with the open box. Sector coverage can touch
// the box interior even if no corner is visible, e.g. a narrow clock sweep.
fn ray_crosses_box(origin: Point, turns: f64, bounds: Rect) -> bool {
    let (x, neg_y) = (turns * std::f64::consts::TAU).sin_cos();
    let mut start: f64 = 0.0;
    let mut end = f64::INFINITY;
    for (at, dir, min, max) in [
        (origin.x, x, bounds.x0, bounds.x1),
        (origin.y, -neg_y, bounds.y0, bounds.y1),
    ] {
        if dir == 0.0 {
            if at <= min || at >= max {
                return false;
            }
            continue;
        }
        let a = (min - at) / dir;
        let b = (max - at) / dir;
        start = start.max(a.min(b));
        end = end.min(a.max(b));
    }
    end > start
}

#[derive(Clone, Copy, Debug)]
struct Projection {
    canvas: Rect,
    clip: Rect,
    shift: Vec2,
    scale: f64,
    mask: Mask,
    visible: bool,
}

impl Projection {
    fn unproject(self, point: Point) -> Point {
        let canvas = self.canvas.abs();
        let centre = canvas.center();
        let local = centre + (point - centre - self.shift) / self.scale;
        Point::new(local.x.clamp(canvas.x0, canvas.x1), local.y.clamp(canvas.y0, canvas.y1))
    }

    fn apply(self, bounds: &mut Vec<HitRegion<String>>) {
        if !self.visible {
            bounds.clear();
            return;
        }
        let project = |rect: Rect| {
            let base = rect.intersect(self.canvas);
            if base.width() <= 0.0 || base.height() <= 0.0 {
                return None;
            }

            let mut projected = if self.scale == 1.0 {
                base + self.shift
            } else {
                let centre = self.canvas.center();
                Rect::from_points(
                    centre + (base.origin() - centre) * self.scale + self.shift,
                    centre + (Point::new(base.x1, base.y1) - centre) * self.scale + self.shift,
                )
            };
            if self.scale < 1.0 {
                // The incoming zoom samples the texture edge outside its
                // shrunken footprint: actors touching that edge can extend.
                if base.x0 == self.canvas.x0 {
                    projected.x0 = self.canvas.x0;
                }
                if base.y0 == self.canvas.y0 {
                    projected.y0 = self.canvas.y0;
                }
                if base.x1 == self.canvas.x1 {
                    projected.x1 = self.canvas.x1;
                }
                if base.y1 == self.canvas.y1 {
                    projected.y1 = self.canvas.y1;
                }
            }
            let rect = self.mask.clip_bounds(projected.intersect(self.clip));
            (rect.width() > 0.0 && rect.height() > 0.0).then_some(rect)
        };
        bounds.retain_mut(|region| {
            let Some(paint) = project(region.bounds) else {
                return false;
            };
            region.bounds = paint;
            region.layout_bounds = project(region.layout_bounds).unwrap_or(paint);
            true
        });
    }
}

fn projections(dimensions: SceneDimensions, uniforms: TransitionUniforms) -> [Projection; 2] {
    let (width, height) = (f64::from(dimensions.width), f64::from(dimensions.height));
    let canvas = Rect::new(0.0, 0.0, width, height);
    let base = |visible| Projection {
        canvas,
        clip: canvas,
        shift: Vec2::ZERO,
        scale: 1.0,
        mask: Mask::All,
        visible,
    };
    let (outgoing, incoming) = uniforms.visible_sources();
    let [mut from, mut to] = [base(outgoing), base(incoming)];
    let p = uniforms.progress;
    if p <= 0.0 || p >= 1.0 {
        return [from, to];
    }
    let feather = uniforms.visibility_boundary;
    match uniforms.transition_type {
        2 => {
            // WipeLeft
            from.clip.x0 = width * f64::from((p - feather).max(0.0));
            to.clip.x1 = width * f64::from((p + feather).min(1.0));
        },
        3 => {
            // WipeRight
            from.clip.x1 = width * f64::from((1.0 - p + feather).min(1.0));
            to.clip.x0 = width * f64::from((1.0 - p - feather).max(0.0));
        },
        4 => {
            // WipeUp
            from.clip.y0 = height * f64::from((p - feather).max(0.0));
            to.clip.y1 = height * f64::from((p + feather).min(1.0));
        },
        5 => {
            // WipeDown
            from.clip.y1 = height * f64::from((1.0 - p + feather).min(1.0));
            to.clip.y0 = height * f64::from((1.0 - p - feather).max(0.0));
        },
        6 => {
            // PushLeft
            from.shift.x = -width * f64::from(p);
            to.shift.x = width * f64::from(1.0 - p);
        },
        7 => {
            // PushRight
            from.shift.x = width * f64::from(p);
            to.shift.x = -width * f64::from(1.0 - p);
        },
        8 => {
            // PushUp
            from.shift.y = -height * f64::from(p);
            to.shift.y = height * f64::from(1.0 - p);
        },
        9 => {
            // PushDown
            from.shift.y = height * f64::from(p);
            to.shift.y = -height * f64::from(1.0 - p);
        },
        10 => {
            // Iris; shader distances are divided by canvas height.
            let radius = 0.5 * uniforms.aspect.hypot(1.0) * p;
            if radius >= feather {
                from.mask = Mask::Iris {
                    centre: canvas.center(),
                    radius: height * f64::from(radius - feather),
                    inside: false,
                };
            }
            to.mask = Mask::Iris {
                centre: canvas.center(),
                radius: height * f64::from(radius + feather),
                inside: true,
            };
        },
        11 => {
            // ClockWipe
            from.mask = Mask::Clock {
                centre: canvas.center(),
                sweep: f64::from(p - feather),
                inside: false,
            };
            to.mask = Mask::Clock {
                centre: canvas.center(),
                sweep: f64::from(p + feather),
                inside: true,
            };
        },
        12 => {
            // ZoomThrough; same forward projection as inverse WGSL UV sampling.
            from.scale = f64::from((1.0 - p) + 1.35 * p);
            to.scale = f64::from(0.8 * (1.0 - p) + p);
        },
        _ => {},
    }
    [from, to]
}
