use animatix_core::actor_query::{Access, Actor, Operation, Slot, SlotName, Support};
use animatix_core::property::PropertyDescriptor;
use animatix_core::spatial::{Domain, SpatialRole, role_for_type};

use super::{EntityId, World};

impl World {
    /// Find the nearest ancestor that supplies its own child coordinate domain.
    pub fn placement_domain(&self, id: EntityId) -> Option<Domain> {
        if !self.tracks.exists(id) {
            return None;
        }
        let mut parent = self.hierarchy(id).parent;
        // A query on an incomplete or cyclic hierarchy must terminate.
        for _ in 0..self.tracks.len() {
            let Some(id) = parent else {
                return Some(Domain::Canvas);
            };
            if let Some(domain) = role_for_type(self.actor_type(id)).child_domain() {
                return Some(domain);
            }
            parent = self.hierarchy(id).parent;
        }
        None
    }

    /// Collect the facts needed to check language operations on an entity.
    pub fn actor_query(&self, id: EntityId) -> Option<Actor<'_>> {
        let domain = self.placement_domain(id)?;
        Some(Actor {
            ty: self.actor_type(id),
            caps: Some(self.caps(id)),
            domain: Some(domain),
        })
    }

    /// Logical insertion slot. A solid's named slot becomes occupied when its
    /// synthetic Plane contains authored artwork.
    pub fn insertion_slot(&self, parent: Option<EntityId>, name: SlotName) -> Option<Slot> {
        let Some(id) = parent else {
            return Some(Slot {
                name: Some(name),
                ..Slot::root(Some(Domain::Canvas))
            });
        };
        let actor = self.actor_query(id)?;
        let owner = role_for_type(actor.ty);
        let child_processing = actor.caps.map(|caps| caps.child_processing);
        let occupied = match name {
            SlotName::Face(face) if matches!(owner, SpatialRole::Box | SpatialRole::Cylinder) => {
                let label = self.label(id)?;
                self.get_id(&format!("{label}.faces.{face}"))
                    .is_some_and(|plane| !self.hierarchy(plane).children.is_empty())
            },
            SlotName::Clip
                if child_processing == Some(animatix_core::caps::ChildProcessingKind::Mask) =>
            {
                self.geometry(id)
                    .extras()
                    .and_then(|extras| extras.mask_clip.as_ref())
                    .is_some()
            },
            _ => false,
        };
        Some(Slot {
            owner: Some(owner),
            child_processing,
            domain: actor.domain,
            name: Some(name),
            occupied,
            effects: actor.caps.map(|caps| caps.is_effect_scope()),
        })
    }

    /// Enumerate built-in primitives that may be authored in the requested slot.
    pub fn insertable_types(
        &self,
        parent: Option<EntityId>,
        name: SlotName,
    ) -> impl Iterator<Item = &'static str> {
        self.insertion_slot(parent, name).into_iter().flat_map(Slot::insertable_types)
    }

    /// Check the availability of a specific operation on an entity.
    pub fn supports(&self, id: EntityId, operation: Operation<'_>) -> Support {
        self.actor_query(id).map_or(Support::Unknown, |actor| actor.supports(operation))
    }

    /// Enumerate the built-in properties supporting the requested access mode.
    pub fn members(
        &self,
        id: EntityId,
        access: Access,
    ) -> impl Iterator<Item = &'static PropertyDescriptor> + '_ {
        self.actor_query(id).into_iter().flat_map(move |actor| actor.properties(access))
    }

    /// Select entities known to support an operation, in entity order.
    pub fn query_supporting<'a>(
        &'a self,
        operation: Operation<'a>,
    ) -> impl Iterator<Item = EntityId> + 'a {
        self.tracks
            .iter()
            .map(|(_, id)| id)
            .filter(move |&id| self.supports(id, operation) == Support::Allowed)
    }
}
