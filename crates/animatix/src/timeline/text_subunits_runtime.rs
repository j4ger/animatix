//! Runtime helpers for shaped `Text` `.chars` / `.words` / `.lines` sub-unit
//! views (zero-reshape `always` writes and `.length` / `.center` queries).

use crate::renderer::types::TextPath;
use crate::timeline::EntityId;
use crate::timeline::animation_track::{
    SubUnitFrameValues, SubUnitKind, SubUnitProp, SubUnitSelector, TextSubUnitTracks,
};
use crate::timeline::world::World;

/// Return the number of `(chars | words | lines)` sub-units in `glyphs`.
pub fn subunit_length(glyphs: &[TextPath], kind: SubUnitKind) -> usize {
    TextSubUnitTracks::unit_ranges(glyphs, kind).len()
}

/// Return the bounding-box center `[x, y]` of sub-unit `index` in `glyphs`.
pub fn subunit_center(glyphs: &[TextPath], kind: SubUnitKind, index: usize) -> Option<[f64; 2]> {
    TextSubUnitTracks::unit_center(glyphs, kind, index).map(|p| [p.x, p.y])
}

/// Apply a zero-reshape per-frame property write to a `Text` actor's
/// `TextSubUnitTracks` ECS component during `always` evaluation (used by both
/// the Dual-Rail bytecode VM and the AST fallback evaluator).
pub fn apply_subunit_live_write(
    world: &mut World,
    entity_id: EntityId,
    kind: SubUnitKind,
    selector: SubUnitSelector,
    prop: SubUnitProp,
    values: SubUnitFrameValues,
) {
    let _ = prop;
    let tracks = world.text_subunits.get_or_insert_with(entity_id, TextSubUnitTracks::default);
    tracks.set_live_override(kind, selector, values);
}

/// Clear all transient `always` sub-unit overrides on `world` before a frame.
pub fn clear_all_subunit_live_writes(world: &mut World, entity_id: EntityId) {
    if let Some(tracks) = world.text_subunits.get_mut(entity_id) {
        tracks.clear_live_overrides();
    }
}

/// Return OpenType feature flags to disable ligatures when `.chars` is active.
pub fn ligature_features_for_entity(world: &World, entity_id: EntityId) -> &'static [&'static str] {
    if world.text_subunits.get(entity_id).is_some_and(|t| t.disable_ligatures) {
        TextSubUnitTracks::CHAR_MODE_DISABLED_FEATURES
    } else {
        &[]
    }
}
