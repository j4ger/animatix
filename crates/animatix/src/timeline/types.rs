//! Public timeline data types shared by build, evaluation and the GUI.
//!
//! Split out of `timeline/mod.rs` so the module root stays a table of
//! contents and re-exports. Behaviour lives with the systems that use these
//! types.

use std::collections::BTreeMap;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::easing::{Easing, apply_easing};
use crate::timeline::PlacementMode;
use crate::timeline::World;
use crate::timeline::entity::EntityId;
use crate::timeline::env::Value;
use crate::timeline::evolve::{BakedSeries, BakedTrackState};
use crate::timeline::property_track::TrackAccessor;

// Build quality levels

/// Controls plot sampling fidelity during timeline build.
///
/// - `Draft` — fastest, used during live GUI editing.
/// - `Preview` — balanced, used when paused or scrubbing.
/// - `Production` — maximum fidelity, used for export.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum BuildQuality {
    /// Fastest quality for live GUI editing.
    #[default]
    Draft,
    /// Balanced quality for paused/scrubbing preview.
    Preview,
    /// Maximum fidelity for export.
    Production,
}

impl BuildQuality {
    /// Apply quality scaling to plot sampling parameters.
    pub fn scale_plot_params(
        &self,
        tolerance: &mut f64,
        max_depth: &mut usize,
        resolution: &mut usize,
    ) {
        match self {
            BuildQuality::Draft => {
                *tolerance = (*tolerance * 4.0).max(0.5);
                *max_depth = max_depth.saturating_sub(4).max(6);
                *resolution = (*resolution / 4).max(16);
            },
            BuildQuality::Preview => {
                *tolerance = (*tolerance * 2.0).max(0.5);
                *max_depth = max_depth.saturating_sub(2).max(6);
                *resolution = (*resolution / 2).max(16);
            },
            BuildQuality::Production => {
                // No scaling — use values as-is (already clamped by caller)
            },
        }
    }
}

/// Layout strategy for container actors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum LayoutType {
    /// Horizontal left-to-right flow.
    Row,
    /// Vertical top-to-bottom flow.
    Col,
    /// CSS-like grid with configurable columns.
    Grid,
    /// Absolute/manual positioning.
    Stack,
}

impl LayoutType {
    /// Parse a container type string into a `LayoutType`.
    ///
    /// Defaults to `Row` for unrecognized names.
    pub fn from_container_ty(container_ty: &str) -> Self {
        use animatix_core::caps::LayoutKind;
        match LayoutKind::from_type_name(container_ty) {
            Some(LayoutKind::Row) | None => Self::Row,
            Some(LayoutKind::Col) => Self::Col,
            Some(LayoutKind::Grid) => Self::Grid,
            Some(LayoutKind::Stack) => Self::Stack,
        }
    }

    /// Return the string representation of this layout type.
    pub fn as_str(&self) -> &'static str {
        use animatix_core::caps::LayoutKind;
        match self {
            Self::Row => LayoutKind::Row.as_str(),
            Self::Col => LayoutKind::Col.as_str(),
            Self::Grid => LayoutKind::Grid.as_str(),
            Self::Stack => LayoutKind::Stack.as_str(),
        }
    }
}

/// A child actor admitted into a container's layout system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerLayoutChild {
    /// Layout-admitted child entity.
    ///
    /// This is a validated subset of scene-graph children used only for layout
    /// membership/order. Children excluded here still remain in the entity's
    /// `SceneHierarchyComponent` for scene traversal/rendering.
    pub id: EntityId,
    /// Cached placement mode from build time to avoid repeated track lookups.
    pub placement_mode: PlacementMode,
}

/// Metadata describing the layout configuration of a container actor.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ContainerMetadata {
    /// Row, Col, Grid, or Stack.
    pub layout_type: LayoutType,
    /// Gap between children in logical pixels.
    /// `[0]` = main-axis gap, `[1]` = cross-axis gap.
    pub gap: [f32; 2],
    /// Padding inside the container bounds in logical pixels.
    /// `[left, top, right, bottom]`.
    pub padding: [f32; 4],
    /// Cross-axis alignment string (e.g. "center", "start").
    pub align: String,
    /// Vertical alignment string ("center", "baseline", "top", "bottom").
    /// Default is "center" for backward compatibility.
    pub vertical_align: String,
    /// Number of columns when `layout_type` is `Grid`.
    pub cols: Option<usize>,
    /// Raw authored child order snapshot for this container, as entity ids.
    ///
    /// This is retained for debugging/tests and for preserving the distinction
    /// between authored scene-graph membership and admitted layout membership.
    /// Layout-admitted children are derived from this on demand via
    /// `Timeline::layout_children_for` or `ContainerMetadata::layout_children`.
    pub child_order: Vec<EntityId>,
}

/// Create a uniform `[f32; 2]` gap array where both axes use the same value.
pub fn gap_uniform(v: f32) -> [f32; 2] {
    [v, v]
}

/// Create a uniform `[f32; 4]` padding array where all sides use the same value.
pub fn padding_uniform(v: f32) -> [f32; 4] {
    [v, v, v, v]
}

impl ContainerMetadata {
    /// Compute layout-admitted children on demand from `child_order` + the world.
    ///
    /// `child_order` holds entity ids and so does the admission result, so the
    /// layout pipeline stays id-keyed end to end (`docs/ecs.md` §4). Each
    /// child's track supplies its placement mode. Ids without a live track (a
    /// stale carried order) are dropped, matching the old label lookup's
    /// missing-label behaviour.
    pub fn layout_children(&self, world: &World) -> Vec<ContainerLayoutChild> {
        self.child_order
            .iter()
            .filter_map(|child_id| {
                if !world.exists(*child_id) {
                    return None;
                }
                if !world.caps(*child_id).participates_in_layout() {
                    return None;
                }
                let geometry = world.geometry(*child_id);
                // A child needs a measured `layout_size`, OR a size spec the
                // layout pass can resolve (`Percent`/`Fill`/`Auto`/`Fit`). The
                // spec case enters at zero extent and is sized by Taffy against
                // the parent content box; excluding it left percentage children
                // invisible to layout, so the container shrank to its fixed
                // siblings and the percentage resolved against that.
                let resolvable = geometry.size_spec.is_some_and(|spec| spec.needs_parent_box());
                if geometry.layout_size.is_none() && !resolvable {
                    return None;
                }
                Some(ContainerLayoutChild {
                    id: *child_id,
                    placement_mode: geometry.placement_mode.last(PlacementMode::LayoutManaged),
                })
            })
            .collect()
    }
}

/// Layout engine for computing child positions inside containers.
///
/// Caches layout results per-container to avoid redundant Taffy computation
/// when children's layout sizes haven't changed between frames.
#[derive(Clone, Debug)]
pub struct LayoutEngine {
    /// Per-container cache bucket keyed by container entity id: the lookup is a
    /// copy, so no label `String` is hashed per frame. Static layout inputs are
    /// implied by the bucket; only per-frame dynamic inputs (`layout_size`,
    /// baselines) are compared inside it.
    pub(crate) cache: std::cell::RefCell<
        std::collections::HashMap<EntityId, crate::timeline::layout::LayoutContainerCache>,
    >,
}

impl Default for LayoutEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// Width and height of the output scene in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SceneDimensions {
    /// Scene width in pixels.
    pub width: u32,
    /// Scene height in pixels.
    pub height: u32,
}

/// How to collect model-space hits when hit regions are requested.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SpatialHitMode {
    /// Compute full painted coverage for point and marquee selection.
    #[default]
    Full,
    /// Record outline bounds during playback. Resolve selection separately.
    Bounds,
    /// Test one canvas pixel against the model, without painting the model.
    Pixel([u32; 2]),
    /// Compute full hit coverage without painting model pixels.
    Coverage,
}

/// Select the depth encoder for one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SpatialDepthMode {
    /// Read `Timeline::set_gpu_spatial`, which defaults to `false` for
    /// headless `Timeline::evaluate` calls and benchmarks. GUI,
    /// `OffscreenRenderer`, and Web enable GPU spatial layers explicitly.
    #[default]
    Auto,
    /// Request GPU depth layers wherever their coverage rules allow.
    Gpu,
    /// Use the CPU reference encoder, including on a GPU renderer.
    Reference,
}

/// Optional frame rendering and debug options.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct DebugRenderOptions {
    /// Draw bounding-box outlines around actors.
    pub draw_bounds: bool,
    /// When true, compute hit regions during evaluation.
    /// The GUI sets this to true when it needs click-to-select data.
    pub compute_hit_regions: bool,
    /// Model-space coverage needed by this consumer.
    pub spatial_hits: SpatialHitMode,
    /// Depth path request for this frame.
    pub spatial_depth: SpatialDepthMode,
    /// Show layout-specific debug info (container labels, slot outlines, sizes).
    pub draw_layout_debug: bool,
    /// Show padding and gap regions as semi-transparent overlays.
    pub draw_spacing: bool,
}

impl Default for SceneDimensions {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
        }
    }
}

/// A single audio segment to be muxed during export.
#[derive(Clone, Debug)]
pub struct AudioSegment {
    /// Audio actor identity whose volume track belongs to this segment. Export
    /// and GUI-created segments may omit this association.
    pub actor_id: Option<EntityId>,
    /// Path or identifier of the audio asset.
    pub source: String,
    /// Start time within the global timeline in seconds.
    pub start_time_s: f64,
    /// Time to skip at the beginning of the decoded audio stream.
    pub source_offset_s: f64,
    /// Playback duration in seconds.
    pub duration_s: Option<f64>,
    /// Playback volume multiplier (1.0 = full volume).
    pub volume: f32,
    /// Optional animated volume envelope (sample_time_s, gain 0.0..1.0).
    pub volume_envelope: Option<Vec<(f64, f32)>>,
    /// Loop the source stream across the segment or export duration.
    pub looped: bool,
    /// Playback speed multiplier (`> 0.0`, default `1.0`).
    pub playback_rate: f32,
    /// Linear fade-in duration at the start of the segment in seconds.
    pub fade_in_s: f64,
    /// Linear fade-out duration at the end of the segment in seconds.
    pub fade_out_s: f64,
    /// Optional narration `Audio` actor label whose speech ducks this segment.
    pub duck_under: Option<String>,
    /// Gain multiplier applied while ducked (`0.0..=1.0`, default `0.22`).
    pub duck_gain: f32,
    /// Optional BCP-47 / ISO language tag (e.g. `"en"`, `"zh"`) grouping alternate audio streams.
    pub language: Option<String>,
}

/// One logical subtitle track extracted from a `Captions` actor or merged across scenes.
#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleTrack {
    /// Author-assigned `Captions` actor label (or primary track label when merged by language).
    pub label: String,
    /// Optional BCP-47 / ISO language tag authored via `language: "en"`.
    pub language: Option<String>,
    /// Ordered, non-overlapping cues on the target clock.
    pub cues: Vec<animatix_text::transcript::SubtitleCue>,
}

impl AudioSegment {
    /// Evaluate the volume gain at a given timeline time in seconds.
    pub fn volume_at(&self, time_s: f64) -> f32 {
        if let Some(env) = &self.volume_envelope {
            if env.is_empty() {
                return self.volume;
            }
            if time_s <= env[0].0 {
                return env[0].1;
            }
            if time_s >= env.last().unwrap().0 {
                return env.last().unwrap().1;
            }
            for i in 0..env.len() - 1 {
                let (t0, v0) = env[i];
                let (t1, v1) = env[i + 1];
                if time_s >= t0 && time_s <= t1 {
                    if (t1 - t0).abs() < 1e-6 {
                        return v1;
                    }
                    let factor = ((time_s - t0) / (t1 - t0)) as f32;
                    return v0 + (v1 - v0) * factor;
                }
            }
            self.volume
        } else {
            self.volume
        }
    }
}

/// A scene variable track defined by `let` declarations and timed assignments in
/// keyframes. `let` declarations are piecewise-constant; a timed assignment
/// (`var = expr [dur, ease]` / `var += expr [dur, ease]`) interpolates from its
/// start value to its end value over that span.
#[derive(Clone, Debug, Default)]
pub struct VariableTrack {
    /// Map from time in milliseconds to the variable value at that keyframe.
    pub keyframes: BTreeMap<u64, Value>,
    /// Easing for keyframes that end a tween. A keyframe without an entry here
    /// is a step: it holds the previous value until its own timestamp.
    pub(crate) easings: BTreeMap<u64, Easing>,
    /// Optional time-evolving simulation state (`Pending` during build, `Baked` after integration).
    pub(crate) baked: Option<BakedTrackState>,
}

impl VariableTrack {
    /// Create a placeholder variable track for an `evolve` state variable
    /// before post-walk simulation baking runs.
    pub(crate) fn from_pending_evolve(from_ms: u64, initial: Value) -> Self {
        Self {
            keyframes: BTreeMap::new(),
            easings: BTreeMap::new(),
            baked: Some(BakedTrackState::Pending { from_ms, initial }),
        }
    }

    /// Upgrade this variable track to hold a baked simulation series.
    pub(crate) fn upgrade_to_baked(&mut self, series: BakedSeries) {
        self.baked = Some(BakedTrackState::Baked(series));
    }

    /// Whether this variable track represents an `evolve` simulation state.
    pub(crate) fn is_evolve_state(&self) -> bool {
        self.baked.is_some()
    }

    /// Whether this track can change value over time (multiple keyframes or `evolve` state).
    pub(crate) fn is_time_varying(&self) -> bool {
        self.keyframes.len() > 1 || self.baked.is_some()
    }

    /// Evaluate the variable at the given time in milliseconds.
    pub fn evaluate(&self, time_ms: u64) -> Option<Value> {
        if let Some(baked) = &self.baked {
            return Some(match baked {
                BakedTrackState::Baked(series) => series.evaluate(time_ms as f64 / 1000.0),
                BakedTrackState::Pending { initial, .. } => initial.clone(),
            });
        }
        let (&prev_t, prev_val) = self.keyframes.range(..=time_ms).next_back()?;
        if prev_t == time_ms {
            return Some(prev_val.clone());
        }
        let Some((&next_t, next_val)) = self
            .keyframes
            .range((std::ops::Bound::Excluded(prev_t), std::ops::Bound::Unbounded))
            .next()
        else {
            return Some(prev_val.clone());
        };
        let Some(&easing) = self.easings.get(&next_t) else {
            return Some(prev_val.clone());
        };
        let raw_u = (time_ms - prev_t) as f64 / (next_t - prev_t) as f64;
        let u = f64::from(apply_easing(raw_u as f32, easing));
        Some(interpolate_value(prev_val, next_val, u))
    }

    /// Evaluate the variable at the given time in floating-point seconds
    /// without quantizing `time_s` to integer milliseconds.
    pub(crate) fn evaluate_seconds(&self, time_s: f64) -> Option<Value> {
        if let Some(baked) = &self.baked {
            return Some(match baked {
                BakedTrackState::Baked(series) => series.evaluate(time_s),
                BakedTrackState::Pending { initial, .. } => initial.clone(),
            });
        }
        if time_s.is_nan() || time_s < 0.0 {
            return None;
        }
        let ceil_ms = if time_s >= (u64::MAX as f64 / 1000.0) {
            u64::MAX
        } else {
            (time_s * 1000.0).ceil() as u64
        };
        let (&prev_t, prev_val) = self
            .keyframes
            .range(..=ceil_ms)
            .rev()
            .find(|(t, _)| (**t as f64 / 1000.0) <= time_s)?;
        let prev_s = prev_t as f64 / 1000.0;
        if prev_s == time_s {
            return Some(prev_val.clone());
        }
        let Some((&next_t, next_val)) = self
            .keyframes
            .range((std::ops::Bound::Excluded(prev_t), std::ops::Bound::Unbounded))
            .next()
        else {
            return Some(prev_val.clone());
        };
        let Some(&easing) = self.easings.get(&next_t) else {
            return Some(prev_val.clone());
        };
        let next_s = next_t as f64 / 1000.0;
        let raw_u = ((time_s - prev_s) / (next_s - prev_s)).clamp(0.0, 1.0);
        let u = f64::from(apply_easing(raw_u as f32, easing));
        Some(interpolate_value(prev_val, next_val, u))
    }

    /// Whether the track's value at `0.0` and `end_s` (in seconds) matches closely
    /// enough for a seamless loop.
    pub(crate) fn wraps_at_seconds(&self, end_s: f64) -> bool {
        if let Some(baked) = &self.baked {
            return match baked {
                BakedTrackState::Baked(series) => series.wraps_at_seconds(end_s),
                BakedTrackState::Pending { .. } => true,
            };
        }
        const EPSILON: f64 = 1e-3;
        let (Some(first), Some(last)) = (self.evaluate_seconds(0.0), self.evaluate_seconds(end_s))
        else {
            return true;
        };
        if let (Value::Duration(a), Value::Duration(b)) = (&first, &last) {
            return (a - b).abs() <= EPSILON;
        }
        match (
            crate::timeline::property_engine::property_value_from_value(first.clone()),
            crate::timeline::property_engine::property_value_from_value(last.clone()),
        ) {
            (Some(a), Some(b)) => crate::timeline::values_wrap(&a, &b),
            _ => first == last,
        }
    }

    /// Record a timed assignment from `start_val` at `t_start_ms` to `end_val`
    /// at `t_end_ms`. Ordinary `let` declarations never call this, so their
    /// step semantics stay unchanged.
    pub(crate) fn add_tween(
        &mut self,
        t_start_ms: u64,
        t_end_ms: u64,
        start_val: Value,
        end_val: Value,
        easing: Easing,
    ) {
        if t_end_ms > t_start_ms {
            self.keyframes.entry(t_start_ms).or_insert(start_val);
            self.keyframes.insert(t_end_ms, end_val);
            self.easings.insert(t_end_ms, easing);
        } else {
            self.keyframes.insert(t_start_ms, end_val);
            self.easings.remove(&t_start_ms);
        }
    }

    /// Record a `yoyo` round trip: base at `t_start_ms`, target at the peak,
    /// an optional plateau, then base again at `t_end_ms` with the mirrored
    /// easing. `duration_ms` is the full round-trip total.
    pub(crate) fn add_yoyo_tween(
        &mut self,
        t_start_ms: u64,
        t_end_ms: u64,
        base: Value,
        target: Value,
        easing: Easing,
        hold_ms: Option<u64>,
    ) {
        let duration_ms = t_end_ms.saturating_sub(t_start_ms);
        let (peak_start, peak_end, end) =
            crate::timeline::utils::yoyo_schedule(t_start_ms, duration_ms, hold_ms);
        self.keyframes.entry(t_start_ms).or_insert(base.clone());
        self.easings.remove(&t_start_ms);
        self.keyframes.insert(peak_start, target.clone());
        self.easings.insert(peak_start, easing);
        if peak_end > peak_start {
            self.keyframes.insert(peak_end, target);
            self.easings.insert(peak_end, Easing::Linear);
        }
        self.keyframes.insert(end, base);
        self.easings.insert(end, easing.mirror());
    }
}

/// Whether a variable value has a continuous interpolation, matching
/// [`interpolate_value`]. Discrete values cannot show a `yoyo` round trip.
pub(crate) fn value_is_interpolatable(value: &Value) -> bool {
    matches!(
        value,
        Value::Num(_)
            | Value::Vec2(_)
            | Value::Vec3(_)
            | Value::Vec4(_)
            | Value::Color(_)
            | Value::Duration(_)
    )
}

/// Blend two values for a tween. Types without a numeric interpolation fall back
/// to the previous value, matching the pre-tween step behaviour.
fn interpolate_value(from: &Value, to: &Value, u: f64) -> Value {
    let blend = |a: f64, b: f64| a + (b - a) * u;
    match (from, to) {
        (Value::Num(a), Value::Num(b)) => Value::Num(blend(*a, *b)),
        (Value::Vec2(a), Value::Vec2(b)) => Value::Vec2([blend(a[0], b[0]), blend(a[1], b[1])]),
        (Value::Vec3(a), Value::Vec3(b)) => {
            Value::Vec3([blend(a[0], b[0]), blend(a[1], b[1]), blend(a[2], b[2])])
        },
        (Value::Vec4(a), Value::Vec4(b)) => Value::Vec4([
            blend(a[0], b[0]),
            blend(a[1], b[1]),
            blend(a[2], b[2]),
            blend(a[3], b[3]),
        ]),
        (Value::Color(a), Value::Color(b)) => Value::Color([
            blend(a[0], b[0]),
            blend(a[1], b[1]),
            blend(a[2], b[2]),
            blend(a[3], b[3]),
        ]),
        (Value::Duration(a), Value::Duration(b)) => Value::Duration(blend(*a, *b)),
        _ => from.clone(),
    }
}

/// Trait for types that have a notion of their maximum keyframe time.
pub trait HasDuration {
    /// Returns the maximum keyframe time in milliseconds.
    fn max_keyframe_time_ms(&self) -> u64;
}

impl<T: crate::timeline::Interpolate> HasDuration for crate::timeline::PropertyTrack<T> {
    fn max_keyframe_time_ms(&self) -> u64 {
        self.last_keyframe_time().unwrap_or(0)
    }
}

impl HasDuration for VariableTrack {
    fn max_keyframe_time_ms(&self) -> u64 {
        let kf_max = self.keyframes.keys().next_back().copied().unwrap_or(0);
        let baked_max = match &self.baked {
            Some(BakedTrackState::Baked(series)) => series.end_ms(),
            Some(BakedTrackState::Pending { from_ms, .. }) => *from_ms,
            None => 0,
        };
        kf_max.max(baked_max)
    }
}

/// Collect all keyframe times (in seconds) across all property tracks of an
/// entity, including discrete Snapshot exposures.
/// Used by the GUI to show keyframe markers on the mini timeline and time lens.
pub fn collect_all_keyframe_times(
    id: EntityId,
    effects: Option<&crate::timeline::effects::EffectChainTrack>,
    world: &crate::timeline::World,
) -> Vec<f64> {
    let caps = world.caps(id);
    let actor_type = world.actor_type(id);
    let indices = crate::timeline::property_registry::allowed_property_indices(&caps, actor_type);
    let mut times = std::collections::BTreeSet::new();

    for &idx in &indices {
        let schema = &crate::timeline::property_registry::PROPERTY_REGISTRY[idx];
        let field = schema.field_for_actor(&caps, actor_type);
        for t in world.property_keyframe_times(id, field) {
            times.insert(t);
        }
    }

    // Effect chain parameters live outside the property registry.
    if let Some(effects) = effects {
        for t in effects.keyframe_times() {
            times.insert(t);
        }
    }
    if let Some(shape) = world.shape(id) {
        for track in [&shape.from_anchor, &shape.to_anchor].into_iter().flatten() {
            times.extend(track.keyframes().keys().copied());
        }
    }

    if let Some(highlight) = world.highlight(id) {
        times.extend(highlight.outlines.keys().copied());
        for term in highlight.terms.values() {
            times.extend(term.cue_times());
        }
    }

    if let Some(photo) = world.snapshots.get(id) {
        times.extend(photo.times.iter().copied());
    }

    times.into_iter().map(|ms| ms as f64 / 1000.0).collect()
}
