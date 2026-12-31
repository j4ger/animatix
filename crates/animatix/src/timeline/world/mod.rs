//! The timeline ECS world: entities plus typed component stores.
mod caps;
mod component;
mod fields;
mod hierarchy;
mod highlight;
mod keyframes;
mod meta;
mod payload;
mod plan;
pub(crate) use plan::plan_3d_ids;
mod provenance;
mod records;
mod view;
pub use component::{AtomicEpochFlag, ComponentStore, RequiredStore, SyncMemo};
pub(crate) use component::{ShapeCommandMemoSlot, ShapeEpoch, SpinMutex, WorldInstanceId};
pub use fields::{TrackFields, TrackFieldsMut};
pub use hierarchy::SceneHierarchyComponent;
pub use meta::EntityMeta;
pub use provenance::{ActorProvenance, ComponentProvenance, LoopProvenance, SynthesizedOrigin};
pub use records::{MethodTableId, PlanOwnership};
pub use view::{EntityMut, EntityRef};

use std::collections::HashMap;

use super::components::{
    AutoColorComponent, ChildOrderComponent, CoordinateFrameComponent, PersistenceComponent,
    PublicPropsComponent, TranscriptComponent,
};
use super::effects::EffectChainTrack;
use super::entity::{EntityId, EntityStore};
use super::legend::LegendTracks;
use super::types::ContainerMetadata;
use crate::primitives::{ImagePayload, PlotPayload, SvgPayload};

/// Entities and component stores for one scene timeline.
#[derive(Clone, Debug, Default)]
pub struct World {
    pub(crate) tracks: EntityStore,
    pub(crate) contact_shadows: ComponentStore<super::contact_shadow::ContactShadow>,
    pub(crate) contact_casters: ComponentStore<Vec<EntityId>>,
    pub(crate) hierarchy: RequiredStore<SceneHierarchyComponent>,
    pub(crate) highlight: ComponentStore<crate::timeline::animation_track::HighlightTracks>,
    /// Primitive identity (registry key) for every entity.
    pub(crate) actor_types: RequiredStore<std::borrow::Cow<'static, str>>,
    pub(crate) caps: RequiredStore<animatix_core::caps::ActorCaps>,
    pub(crate) behavior: RequiredStore<crate::timeline::behavior::BehaviorId>,
    /// Per-entity visibility/lock/camera metadata.
    pub(crate) meta: RequiredStore<EntityMeta>,
    pub(crate) shape_memos: RequiredStore<ShapeCommandMemoSlot>,
    /// O(1) root-membership flag aligned with `roots`.
    pub(crate) is_root: RequiredStore<bool>,
    /// Monotonic world instance ID (fresh on both Default and Clone) for cross-world cache isolation.
    pub(crate) instance_id: WorldInstanceId,
    pub(crate) style: RequiredStore<crate::timeline::animation_track::StyleTracks>,
    pub(crate) geometry: RequiredStore<crate::timeline::animation_track::GeometryTracks>,
    pub(crate) text: ComponentStore<crate::timeline::animation_track::TextTracks>,
    pub(crate) shape: ComponentStore<crate::timeline::animation_track::ShapeTracks>,
    /// Fallback static defaults for optional tiers.
    pub(crate) default_shape: crate::timeline::animation_track::ShapeTracks,
    pub(crate) default_text: crate::timeline::animation_track::TextTracks,
    pub(crate) default_highlight: crate::timeline::animation_track::HighlightTracks,
    /// Fallback plan for entities that never wrote a registry-backed property.
    pub(crate) default_property_plan: crate::timeline::plan::PropertyPlan,
    /// Explicit capability overrides for extension primitives.
    pub(crate) caps_overrides: ComponentStore<animatix_core::caps::ActorCaps>,
    pub(crate) property_plan: ComponentStore<crate::timeline::plan::PropertyPlan>,
    /// Plan-mount owner for actors declared inside reusable timeline plans.
    pub(crate) plan_ownership: ComponentStore<PlanOwnership>,
    /// Handle to immutable method metadata for this expanded actor instance.
    pub(crate) method_table_id: ComponentStore<MethodTableId>,
    /// Public property aliases exported by a component instance Group.
    pub(crate) public_props: ComponentStore<PublicPropsComponent>,
    pub(crate) container_layout: ComponentStore<ContainerMetadata>,
    pub(crate) child_order: ComponentStore<ChildOrderComponent>,
    /// Mathematical coordinate frame for plot hosts (`Graph` and any primitive with `plot_host`).
    pub(crate) coordinate_frame: ComponentStore<CoordinateFrameComponent>,
    /// `persist` / `remove` state for actors that were targeted by an action.
    pub(crate) persistence: ComponentStore<PersistenceComponent>,
    /// `color: auto` slot for actors declared with automatic coloring.
    pub(crate) auto_color: ComponentStore<AutoColorComponent>,
    /// Parsed speech transcript for `Audio` / `Captions` actors.
    pub(crate) transcript: ComponentStore<TranscriptComponent>,
    pub(crate) local_bounds: ComponentStore<crate::timeline::LocalBoundsComponent>,
    pub(crate) legend: ComponentStore<LegendTracks>,
    /// Source span of the actor's declaration, for editor navigation.
    pub(crate) decl_span: ComponentStore<animatix_syntax::ast::Span>,
    /// Component and build-time `for`-loop provenance for generated actors.
    pub(crate) provenance: ComponentStore<ActorProvenance>,
    pub(crate) effects: ComponentStore<EffectChainTrack>,
    /// Dedicated component stores for primitive payloads.
    pub(crate) plot_payload: ComponentStore<PlotPayload>,
    pub(crate) svg_payload: ComponentStore<SvgPayload>,
    pub(crate) image_payload: ComponentStore<ImagePayload>,
    pub(crate) snapshots: ComponentStore<Box<super::snapshot::Snapshot>>,
    pub(crate) emitters: ComponentStore<crate::timeline::particles::Emitter>,
    pub(crate) video_clips: ComponentStore<crate::timeline::video::VideoClip>,
    pub(crate) along_paths: ComponentStore<crate::timeline::path::along::AlongPath>,
    pub(crate) text_subunits: ComponentStore<crate::timeline::animation_track::TextSubUnitTracks>,
    /// Root entities in authored/insertion order.
    pub(crate) roots: Vec<EntityId>,
    /// Build-time command buffer: pending parent mappings.
    pub(crate) pending_parents: HashMap<String, EntityId>,
    /// Build-time command buffer: pending auto-color slot.
    pub(crate) pending_auto_color: Option<(String, usize)>,
    /// Build-time root order for labels whose entity does not exist yet.
    pub(crate) pending_roots: Vec<String>,
    /// O(1) membership index paired with `pending_roots`.
    pub(crate) pending_roots_set: std::collections::HashSet<String>,
    /// One mutation epoch for every shape memo in this world: `Timeline::
    /// invalidate_frame_cache` bumps it once instead of walking every entity.
    /// Memos key on it and ride with `World` on clone. Not a component store,
    /// so it stays out of `for_each_store!`.
    pub(crate) shape_epoch: ShapeEpoch,
}

/// Every required (dense) component store on [`World`]: grown by [`World::ensure_len`].
macro_rules! for_each_required_store {
    ($mac:ident $(, $arg:tt)*) => {
        $mac! { $( $arg, )* hierarchy, actor_types, caps, behavior, meta,
        shape_memos, is_root, style, geometry, }
    };
}

/// Every optional (sparse) component store on [`World`]: sparse arrays grow
/// lazily on first write, not on spawn.
macro_rules! for_each_optional_store {
    ($mac:ident $(, $arg:tt)*) => {
        $mac! { $( $arg, )* highlight, text, shape, property_plan,
        plan_ownership, method_table_id, public_props, caps_overrides, container_layout,
        child_order, coordinate_frame,
        persistence, auto_color, transcript, local_bounds, legend, effects, plot_payload,
        svg_payload, image_payload, snapshots, emitters, video_clips, along_paths, text_subunits, contact_shadows, contact_casters, decl_span, provenance, }
    };
}

/// Every component store on [`World`], in one list: the single source for
/// [`World::clear`] and [`World::spawn_replacing`]'s reset.
macro_rules! for_each_store {
    ($mac:ident $(, $arg:tt)*) => {
        for_each_required_store!($mac $(, $arg)*);
        for_each_optional_store!($mac $(, $arg)*);
    };
}

macro_rules! ensure_store_len {
    ($world:tt, $len:expr, $($store:ident),* $(,)?) => {
        $( $world.$store.ensure_len($len); )*
    };
}

macro_rules! clear_stores {
    ($world:tt, $($store:ident),* $(,)?) => {
        $( $world.$store.clear(); )*
    };
}

macro_rules! reset_stores_at {
    ($world:tt, $id:expr, $($store:ident),* $(,)?) => {
        $( $world.$store.reset_at($id); )*
    };
}

mod actor_queries;
mod api;
mod spawn;

#[cfg(test)]
mod tests;
