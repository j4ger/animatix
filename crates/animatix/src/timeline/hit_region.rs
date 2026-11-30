use std::sync::Arc;

use kurbo::{BezPath, Point, Rect, Shape};

use super::paint_coverage::PaintCoverage;
use crate::scene::Draw;

/// A sampled actor box plus the actual enclosing Mask paths, in source pixels.
/// Bounds stay conservative for outlines; point picks must also pass each clip.
#[derive(Clone, Debug)]
pub struct HitRegion<A> {
    /// Actor identity within the sampled timeline.
    pub actor: A,
    /// Axis-aligned box, reduced to the enclosing clip extents.
    pub bounds: Rect,
    /// Layout box used for marquee selection, independent of stroke width.
    pub layout_bounds: Rect,
    clips: Vec<Arc<BezPath>>,
    paint: Option<Arc<PaintCoverage>>,
}

impl<A> HitRegion<A> {
    /// Construct a region with no enclosing clips.
    pub fn new(actor: A, bounds: Rect) -> Self {
        Self {
            actor,
            bounds,
            layout_bounds: bounds,
            clips: Vec::new(),
            paint: None,
        }
    }

    /// Build a pick from the actor's actual draw commands. Layout-only actors
    /// use a separate box; unsupported paint may use it as an approximation.
    pub fn from_draws(actor: A, layout: Option<Rect>, draws: &[Draw]) -> Option<Self> {
        let paint = PaintCoverage::from_draws(draws);
        if let Some(bounds) = paint.bounds() {
            let mut hit = Self::new(actor, bounds);
            hit.layout_bounds = layout.unwrap_or(bounds);
            if paint.approximate() {
                hit.bounds = hit.bounds.union(hit.layout_bounds);
            }
            if !paint.approximate() {
                hit.paint = Some(Arc::new(paint));
            }
            Some(hit)
        } else if draws.is_empty() || paint.approximate() {
            layout.map(|bounds| Self::new(actor, bounds))
        } else {
            None
        }
    }

    /// Test actual paint and masks at a source-space point. The calling host
    /// applies display-space broad-phase bounds separately.
    pub fn picks_point(&self, point: Point) -> bool {
        self.passes_clips(point) && self.paint.as_ref().is_none_or(|paint| paint.contains(point))
    }

    pub(super) fn contains(&self, point: Point) -> bool {
        self.bounds.contains(point) && self.picks_point(point)
    }

    /// Associate the same region with a different key, such as a label.
    pub fn with_actor<B>(&self, actor: B) -> HitRegion<B> {
        HitRegion {
            actor,
            bounds: self.bounds,
            layout_bounds: self.layout_bounds,
            clips: self.clips.clone(),
            paint: self.paint.clone(),
        }
    }

    /// Whether this region requires an exact source-space clip test.
    pub fn has_clips(&self) -> bool {
        !self.clips.is_empty()
    }

    /// Test the exact Mask paths at a source-space point.
    pub fn passes_clips(&self, point: Point) -> bool {
        self.clips.iter().all(|path| path.winding(point) != 0)
    }

    pub(super) fn clip_to(&mut self, bounds: Rect, path: &Arc<BezPath>) -> bool {
        self.bounds = self.bounds.intersect(bounds);
        self.layout_bounds = self.layout_bounds.intersect(bounds);
        if self.bounds.width() <= 0.0 || self.bounds.height() <= 0.0 {
            return false;
        }
        self.clips.push(path.clone());
        true
    }
}
