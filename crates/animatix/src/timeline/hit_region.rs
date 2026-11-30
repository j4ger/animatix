use std::sync::Arc;

use kurbo::{BezPath, Point, Rect, Shape};

/// A sampled actor box plus the actual enclosing Mask paths, in source pixels.
/// Bounds stay conservative for outlines; point picks must also pass each clip.
#[derive(Clone, Debug)]
pub struct HitRegion<A> {
    /// Actor identity within the sampled timeline.
    pub actor: A,
    /// Axis-aligned box, reduced to the enclosing clip extents.
    pub bounds: Rect,
    clips: Vec<Arc<BezPath>>,
}

impl<A> HitRegion<A> {
    /// Construct a region with no enclosing clips.
    pub fn new(actor: A, bounds: Rect) -> Self {
        Self {
            actor,
            bounds,
            clips: Vec::new(),
        }
    }

    /// Associate the same region with a different key, such as a label.
    pub fn with_actor<B>(&self, actor: B) -> HitRegion<B> {
        HitRegion {
            actor,
            bounds: self.bounds,
            clips: self.clips.clone(),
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
        if self.bounds.width() <= 0.0 || self.bounds.height() <= 0.0 {
            return false;
        }
        self.clips.push(path.clone());
        true
    }
}
