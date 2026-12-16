use std::sync::Arc;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use super::style::StyleTracks;
use super::track_bundle;
use crate::renderer::types::VelloPath;
use crate::timeline::Easing;
use crate::timeline::actor_points::track::{PointValue, write_point};
use crate::timeline::kurbo_shapes::KurboShape;
use crate::timeline::morph;
use crate::timeline::property_track::PropertyTrack;
use crate::timeline::shapes::ShapeType;

// ShapeTracks sub-struct

/// Sub-struct holding all shape-related property tracks.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ShapeTracks {
    /// Specific shape geometry type.
    pub shape_type: Option<PropertyTrack<ShapeType>>,
    /// Line start point.
    pub line_from: Option<Box<PropertyTrack<[f32; 2]>>>,
    /// Line end point.
    pub line_to: Option<Box<PropertyTrack<[f32; 2]>>>,
    /// Arrow head size.
    pub head_size: Option<Box<PropertyTrack<f32>>>,
    /// Arc start and end angles.
    pub arc_angles: Option<Box<PropertyTrack<[f32; 2]>>>,
    /// Corner rounding radius for `Rect`, in scene pixels (0 = square corners).
    pub corner_radius: Option<Box<PropertyTrack<f32>>>,
    /// Polygon vertex list.
    pub points: Option<Box<PropertyTrack<Vec<[f32; 2]>>>>,
    /// Path command string (e.g. SVG path data).
    pub commands: Option<Box<PropertyTrack<String>>>,
    /// Pre-built vector paths for shape rendering.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub vector_paths: Option<Box<PropertyTrack<Vec<VelloPath>>>>,
    /// Lazily prepared outline alignment for the currently sampled shape segment.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) morph_alignment: morph::AlignmentCache,
    /// Memoized shape→path conversion for the render path: the key is the
    /// sampled `KurboShape` (self-validating — any geometry change misses and
    /// rebuilds; the fixed default tolerance is part of the conversion), the
    /// value is the shared `Arc<BezPath>` the render wraps with fresh style.
    /// Never serialized (recomputed on demand).
    #[cfg_attr(feature = "serde", serde(skip))]
    pub shape_path_memo: crate::timeline::world::SyncMemo<(KurboShape, Arc<kurbo::BezPath>)>,
    /// Shared memo of the last `evaluate_vector_paths` result: a static track
    /// would re-clone its whole path `Vec` every frame, so the result is shared
    /// as an `Arc` instead. Keyed by the World-level shape epoch
    /// ([`crate::timeline::World::shape_epoch`]), which
    /// `invalidate_frame_cache` bumps once because every keyframe/assignment/
    /// action mutation funnels through it. Never serialized (recomputed on
    /// demand).
    #[cfg_attr(feature = "serde", serde(skip))]
    pub vector_paths_memo: crate::timeline::world::SyncMemo<(u64, Arc<Vec<VelloPath>>)>,
    /// Local polygon centroid for a single, unchanged geometry keyframe.
    /// Keyed by the World-level shape epoch; cleared when that epoch moves.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) polygon_centroid_memo: crate::timeline::world::SyncMemo<(u64, Option<kurbo::Point>)>,
    /// Memoized "does this track's `shape_type` value ever change" verdict,
    /// guarding the per-frame primitive switch in
    /// `Self::render_type_name` (cross-type morphs): a constant
    /// shape-type track pays one `Cell` read per frame instead of re-scanning
    /// the keyframe map. Keyed by the World-level shape epoch, so a differing
    /// keyframe added by `invalidate_frame_cache`'s single bump invalidates it.
    /// Never serialized.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub shape_type_switches: crate::timeline::world::AtomicEpochFlag,

    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub(crate) from_anchor: Option<Box<PropertyTrack<PointValue>>>,
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub(crate) to_anchor: Option<Box<PropertyTrack<PointValue>>>,
}

// every animated track field must be listed here
track_bundle!(ShapeTracks {
    shape_type,
    line_from,
    line_to,
    from_anchor,
    to_anchor,
    head_size,
    arc_angles,
    corner_radius,
    points,
    commands,
    vector_paths,
});

impl ShapeTracks {
    pub(crate) fn write_endpoint(
        &mut self,
        from: bool,
        value: PointValue,
        start: u64,
        end: u64,
        easing: Easing,
    ) {
        let (binding, numeric, fallback) = if from {
            (&mut self.from_anchor, self.line_from.as_deref(), [-50.0, 0.0])
        } else {
            (&mut self.to_anchor, self.line_to.as_deref(), [50.0, 0.0])
        };
        let track = binding.get_or_insert_with(|| {
            let mut track = PropertyTrack::new(PointValue::Literal(fallback));
            if let Some(numeric) = numeric {
                track.default_value = PointValue::Literal(numeric.default_value);
                for key in numeric.keyframes.as_slice() {
                    track.add_keyframe(
                        key.time_ms,
                        PointValue::Literal(key.payload.0),
                        key.payload.1,
                    );
                }
            }
            Box::new(track)
        });
        write_point(track, value, start, end, easing);
    }

    /// The primitive type name that renders at `time_ms`.
    ///
    /// Normally the entity's actor type, but a same-label re-declaration that
    /// changes the actor type — the morph syntax — leaves the identity
    /// holding the LAST type while the `shape_type` keyframes carry the
    /// switch. Resolving the primitive from the identity alone made the
    /// target shape own the whole timeline: a `Rect` re-declared `Ellipse`
    /// drew as a circle from birth (the Ellipse primitive builds its state
    /// from the shared size track, so every pre-morph frame rounded too).
    /// Inside the vector-shape family the per-frame `shape_type` value picks
    /// the primitive instead; every other identity keeps its type, including
    /// non-shape actors whose plan carries only a vestigial constant
    /// `shape_type` (inserted by the generic morph build path).
    pub fn render_type_name<'a>(&self, actor_type: &'a str, time_ms: u64, epoch: u64) -> &'a str {
        const VECTOR_SHAPES: [&str; 6] = ["Rect", "Ellipse", "Line", "Arrow", "Polygon", "Path"];
        if !VECTOR_SHAPES.contains(&actor_type) {
            return actor_type;
        }
        let Some(shape_track) = self.shape_type.as_ref() else {
            return actor_type;
        };
        // Only a track whose value actually changes may switch the primitive.
        // The verdict is memoized (`shape_type_switches`) under the World-level
        // shape epoch: constant tracks — every non-morph vector shape — pay one
        // `Cell` read per frame instead of re-walking the keyframe map.
        let switches = match self.shape_type_switches.get() {
            Some((memo_epoch, verdict)) if memo_epoch == epoch => verdict,
            _ => {
                let mut values = shape_track.keyframes.values();
                let Some((first, _)) = values.next() else {
                    self.shape_type_switches.set(Some((epoch, false)));
                    return actor_type;
                };
                let changed = values.any(|(v, _)| v != first);
                self.shape_type_switches.set(Some((epoch, changed)));
                changed
            },
        };
        if !switches {
            return actor_type;
        }
        // A `switches == true` verdict implies a non-empty map; an edition that
        // empties the map bumps the epoch and recomputes to `false`, so this
        // guard is belt-and-braces, not a live path.
        if shape_track.keyframes.is_empty() {
            return actor_type;
        }
        let at: ShapeType = shape_track.evaluate(time_ms);
        let name = match at {
            ShapeType::Rect => "Rect",
            ShapeType::Ellipse => "Ellipse",
            ShapeType::Line => "Line",
            ShapeType::Polygon => "Polygon",
            ShapeType::Path => "Path",
            ShapeType::Arrow => "Arrow",
            _ => return actor_type,
        };
        if name != actor_type { name } else { actor_type }
    }

    /// True when `time_ms` falls inside a `shape_type` segment whose two
    /// endpoint types differ — i.e. a cross-type morph (Rect→Ellipse,
    /// Polygon→Path, …). In that window the interpolated `vector_paths` list
    /// is the geometry to draw, not either endpoint primitive.
    ///
    /// At an exact keyframe the surrounding segment halves agree (the key
    /// itself appears in both lookups), so the boundary frames render the
    /// endpoint primitive and the interior renders the interpolated paths.
    pub fn cross_type_morph_at(&self, time_ms: u64) -> bool {
        let Some(track) = self.shape_type.as_ref() else {
            return false;
        };
        let slice = track.keyframes.as_slice();
        if slice.len() < 2 {
            return false;
        }
        let next = slice.partition_point(|entry| entry.time_ms <= time_ms);
        let before = next.checked_sub(1).and_then(|i| slice.get(i));
        let after = slice.get(next);
        match (before, after) {
            (Some(a), Some(b)) => a.time_ms < time_ms && a.payload.0 != b.payload.0,
            _ => false,
        }
    }

    /// A fade uses both endpoint paths, even when their primitive types match.
    pub(crate) fn fade_morph_at(&self, style: &StyleTracks, time_ms: u64) -> bool {
        let Some(options) = style.extras().and_then(|e| e.morph_options.as_ref()) else {
            return false;
        };
        self.vector_paths
            .as_deref()
            .and_then(|paths| paths.interpolation_segment(time_ms))
            .and_then(|(end, ..)| options.keyframes.get(&end))
            .is_some_and(|(value, _)| value.strategy == crate::timeline::MorphStrategy::Fade)
    }

    /// Evaluate vector paths at `time_ms`, applying morphing if configured.
    ///
    /// A track with no `vector_paths` evaluates to an empty list; geometric
    /// shapes derive their path from `shape_type` + size instead.
    ///
    /// Returns a shared `Arc`: when the track is time-independent (no
    /// keyframes, or `time_ms` past the last keyframe, where the evaluator
    /// returns the frozen `last_value`) the value is memoized and re-clones
    /// become refcount bumps. The memo is keyed by the World-level shape epoch
    /// (bumped once by `invalidate_frame_cache`, the funnel every mutation goes
    /// through) and must never observe a track mutated without that bump.
    pub fn evaluate_vector_paths(
        &self,
        style: &StyleTracks,
        time_ms: u64,
        epoch: u64,
    ) -> Arc<Vec<VelloPath>> {
        static EMPTY_PATHS: std::sync::LazyLock<Arc<Vec<VelloPath>>> =
            std::sync::LazyLock::new(|| Arc::new(Vec::new()));
        let Some(paths_track) = self.vector_paths.as_deref() else {
            return Arc::clone(&EMPTY_PATHS);
        };
        let constant = paths_track
            .keyframes
            .keys()
            .next_back()
            .map(|&last| time_ms >= last)
            .unwrap_or(true);
        if constant {
            if let Some((memo_epoch, shared)) = self.vector_paths_memo.lock().as_ref()
                && *memo_epoch == epoch
            {
                return Arc::clone(shared);
            }
            let computed = Arc::new(self.evaluate_vector_paths_value(style, time_ms));
            *self.vector_paths_memo.lock() = Some((epoch, Arc::clone(&computed)));
            return computed;
        }
        Arc::new(self.sample_vector_paths(style, time_ms, Some(&self.morph_alignment)))
    }

    /// Unmemoized single evaluation of the vector-path track.
    ///
    /// Build-time callers (`insert_start_keyframes`, assignment rewrites) use
    /// this so they observe values they have just written instead of a memo
    /// captured before the write.
    pub(crate) fn evaluate_vector_paths_value(
        &self,
        style: &StyleTracks,
        time_ms: u64,
    ) -> Vec<VelloPath> {
        self.sample_vector_paths(style, time_ms, None)
    }

    fn sample_vector_paths(
        &self,
        style: &StyleTracks,
        time_ms: u64,
        alignment: Option<&morph::AlignmentCache>,
    ) -> Vec<VelloPath> {
        self.vector_paths.as_deref().map_or_else(Vec::new, |track| {
            morph::sample_track(
                track,
                style.extras().and_then(|e| e.morph_options.as_deref()),
                time_ms,
                |source, target, t, options| {
                    morph::sample_vello_paths(source, target, t, options, alignment)
                },
            )
        })
    }

    /// Memoized `KurboShape → BezPath` conversion for the render path.
    ///
    /// `render()` rebuilds identical geometry every frame for any actor whose
    /// geometry is static while a sibling animates (forcing a frame-cache
    /// miss). The memo compares the sampled `KurboShape` — an allocation-free
    /// equality check — and shares the converted path as an `Arc`, so static
    /// actors do not rebuild their paths per frame. The shape value fully
    /// determines the path (fixed default tolerance), so the memo is
    /// self-validating and needs no epoch.
    pub fn shape_path_memoized(&self, shape: &KurboShape) -> Arc<kurbo::BezPath> {
        if let Some((cached_shape, shared)) = self.shape_path_memo.lock().as_ref()
            && cached_shape == shape
        {
            return Arc::clone(shared);
        }
        let built = Arc::new(shape.to_path_default());
        *self.shape_path_memo.lock() = Some((shape.clone(), Arc::clone(&built)));
        built
    }

    /// Latest keyframe across the shape property tracks.
    pub fn max_keyframe_time(&self) -> Option<u64> {
        self.tracks_max_keyframe_time()
    }

    /// Whether any shape property track has animated keyframes.
    pub fn has_any_keyframes(&self) -> bool {
        self.tracks_has_any_keyframes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A differing `shape_type` keyframe only invalidates the memoized switch
    /// verdict at the next World shape epoch: the pre-bump epoch still serves
    /// the stale constant verdict, the bumped one recomputes and switches.
    #[test]
    fn shape_type_switch_verdict_follows_the_world_epoch() {
        let mut track = PropertyTrack::new(ShapeType::Rect);
        track.add_keyframe(0, ShapeType::Rect, Easing::Linear);
        let mut shape = ShapeTracks {
            shape_type: Some(track),
            ..Default::default()
        };

        // Warm the memoized verdict for a constant track.
        assert_eq!(shape.render_type_name("Rect", 500, 0), "Rect");
        assert_eq!(shape.render_type_name("Rect", 500, 0), "Rect");

        // A differing keyframe lands, but the epoch has not moved yet.
        shape
            .shape_type
            .as_mut()
            .unwrap()
            .add_keyframe(1000, ShapeType::Ellipse, Easing::Linear);
        assert_eq!(
            shape.render_type_name("Rect", 1000, 0),
            "Rect",
            "the stale epoch must still serve the memoized constant verdict"
        );

        // The invalidation bump recomputes the verdict.
        assert_eq!(shape.render_type_name("Rect", 1000, 1), "Ellipse");
    }

    #[test]
    fn a_single_static_anchor_is_not_animated_but_has_a_keyframe_time() {
        let mut shape = ShapeTracks::default();
        let mut anchor = PropertyTrack::new(PointValue::Literal([0.0, 0.0]));
        anchor.add_keyframe(0, PointValue::Literal([10.0, 20.0]), Easing::Linear);
        shape.from_anchor = Some(Box::new(anchor));

        assert!(!shape.has_any_keyframes(), "one keyframe is static, matching every other track");
        assert_eq!(shape.max_keyframe_time(), Some(0), "the lane still reports its keyframe");
    }
}
