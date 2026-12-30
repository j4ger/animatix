//! Capability projection accessors.
//!
//! Caps are stored as an ECS component (`RequiredStore<ActorCaps>`) initialized
//! at `spawn`/`set_identity` from the catalog; extension primitives that
//! override caps install an explicit override in `caps_overrides`.

use super::{EntityId, World};

impl World {
    /// Capability projection for an entity.
    #[inline(always)]
    pub fn caps(&self, id: EntityId) -> animatix_core::caps::ActorCaps {
        if self.caps_overrides.present() > 0
            && let Some(caps) = self.caps_overrides.get(id)
        {
            return *caps;
        }
        self.caps.try_get(id).copied().unwrap_or_default()
    }

    /// Install an explicit capability override (extension primitives).
    pub fn set_caps(&mut self, id: EntityId, caps: animatix_core::caps::ActorCaps) {
        self.caps_overrides.insert(id, caps);
    }

    /// Set the actor type and clear any capability override so caps re-derive.
    pub fn set_identity(&mut self, id: EntityId, actor_type: &str) {
        self.apply_identity(id, actor_type);
    }

    /// Coordinate-domain and spatial role for an entity (`O(1)` via projected [`animatix_core::caps::ActorCaps`]).
    #[inline(always)]
    pub fn spatial_role(&self, id: EntityId) -> animatix_core::spatial::SpatialRole {
        self.caps(id).spatial
    }

    /// Reapply a DSL declaration's identity, preserving the resolved backdrop
    /// strategy of the same Filter across keyframe declarations.
    pub(crate) fn set_declared_identity(&mut self, id: EntityId, actor_type: &str) {
        let is_filter_decl = animatix_core::builtins::caps_for_type(actor_type).is_some_and(|c| {
            c.child_processing == animatix_core::caps::ChildProcessingKind::Filter
        });
        let backdrop = is_filter_decl
            && self.actor_type(id) == actor_type
            && self.caps(id).child_processing == animatix_core::caps::ChildProcessingKind::Backdrop;
        self.set_identity(id, actor_type);
        if backdrop {
            self.set_caps(id, animatix_core::builtins::backdrop_filter_caps());
        }
    }

    /// Write an entity's identity: actor type, catalog-derived caps and
    /// behavior, plus the optional tier stores those caps require.
    ///
    /// The single identity-initialization path shared by [`World::spawn`],
    /// [`World::spawn_replacing`] and [`World::set_identity`]; it also clears
    /// any capability override. The `Highlight`/`Math` tier condition lives
    /// here once instead of in each caller.
    pub(crate) fn apply_identity(&mut self, id: EntityId, actor_type: &str) {
        let caps = self.apply_core_identity(id, actor_type);
        self.seed_default_optional_tiers(id, caps);
    }

    /// Write an entity's core identity (actor type, catalog-derived caps and
    /// behavior) and clear any capability override without seeding optional
    /// tier stores.
    pub(crate) fn apply_core_identity(
        &mut self,
        id: EntityId,
        actor_type: &str,
    ) -> animatix_core::caps::ActorCaps {
        self.ensure_len();
        *self.actor_types.get_mut(id) = animatix_core::builtins::catalog_lookup(actor_type)
            .filter(|info| info.type_name.as_ref() == actor_type)
            .map_or_else(
                || std::borrow::Cow::Owned(actor_type.to_string()),
                |info| info.type_name.clone(),
            );
        let caps = animatix_core::builtins::caps_for_type(actor_type).unwrap_or_default();
        *self.caps.get_mut(id) = caps;
        *self.behavior.get_mut(id) = crate::timeline::behavior::behavior_id_for_builtin(actor_type)
            .unwrap_or(crate::timeline::behavior::BehaviorId::UNKNOWN);
        self.caps_overrides.remove(id);
        caps
    }

    fn seed_default_optional_tiers(&mut self, id: EntityId, caps: animatix_core::caps::ActorCaps) {
        if caps.is_shape || caps.shape.is_some() || caps.connector || caps.callout {
            self.ensure_shape(id);
        }
        if caps.text.is_some()
            || caps.text_paths
            || caps.callout
            || caps.child_processing == animatix_core::caps::ChildProcessingKind::Captions
        {
            self.ensure_text(id);
        }
        if caps.text == Some(crate::timeline::TextKind::Math) {
            self.ensure_highlight(id);
        }
    }

    /// Whether the entity is a group-like structural actor.
    pub fn is_group_like(&self, id: EntityId) -> bool {
        self.caps(id).is_group_like()
    }

    /// Whether the entity renders visual content.
    pub fn renders_visual_content(&self, id: EntityId) -> bool {
        self.caps(id).renders_visual_content()
    }
}

impl World {
    /// Authoring/registration type name for an entity.
    #[inline(always)]
    pub fn actor_type(&self, id: EntityId) -> &str {
        self.actor_types.try_get(id).map_or("", |actor_type| actor_type.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_initializes_caps_for_all_catalog_primitives() {
        for info in animatix_core::builtins::CATALOG.iter() {
            let mut world = World::new();
            let id = world.spawn("test_actor", info.type_name.as_ref());
            let expected = animatix_core::builtins::caps_from_info(info);
            assert_eq!(
                world.caps(id),
                expected,
                "caps mismatch for primitive '{}'",
                info.type_name.as_ref()
            );
        }
    }

    #[test]
    fn set_identity_updates_caps() {
        let mut world = World::new();
        let id = world.spawn("node", "Rect");
        assert_eq!(world.caps(id), animatix_core::builtins::caps_for_type("Rect").unwrap());
        assert_eq!(world.actor_type(id), "Rect");
        assert_eq!(
            world.behavior(id),
            crate::timeline::behavior::behavior_id_for_builtin("Rect").unwrap()
        );

        world.set_identity(id, "Text");
        assert_eq!(world.caps(id), animatix_core::builtins::caps_for_type("Text").unwrap());
        assert_eq!(world.actor_type(id), "Text");
        assert_eq!(
            world.behavior(id),
            crate::timeline::behavior::behavior_id_for_builtin("Text").unwrap()
        );
    }

    #[test]
    fn set_caps_overrides_and_set_identity_clears_override() {
        let mut world = World::new();
        let id = world.spawn("node", "Rect");
        let rect_caps = animatix_core::builtins::caps_for_type("Rect").unwrap();
        assert_eq!(world.caps(id), rect_caps);

        let custom = animatix_core::caps::ActorCaps {
            image_payload: true,
            ..Default::default()
        };
        world.set_caps(id, custom);
        assert_eq!(world.caps(id), custom);

        world.set_identity(id, "Ellipse");
        assert_eq!(world.caps(id), animatix_core::builtins::caps_for_type("Ellipse").unwrap());
        assert_eq!(world.actor_type(id), "Ellipse");
    }
}
