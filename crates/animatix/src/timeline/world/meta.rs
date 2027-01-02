//! Per-entity metadata that is not a keyframed property tier: visibility,
//! authoring lock, and camera participation.

/// Header data every entity carries (kept strictly at 16 bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct EntityMeta {
    /// First frame (ms) this actor appears; `u64::MAX` until seen.
    pub first_seen_ms: u64,
    /// Continuous parallax multiplier for camera movement on root actors.
    pub parallax: f32,
    /// Whether the actor is visible in the preview and export.
    pub visible: bool,
    /// Whether the actor is locked (prevents selection and drag in the GUI).
    pub locked: bool,
    /// Whether the scene camera wraps this actor.
    pub camera_follow: bool,
    /// Whether the build hid this actor until an entrance action.
    pub hidden_by_default: bool,
}

impl EntityMeta {
    /// Default header data for an entity that has no component slot yet.
    pub const DEFAULT: Self = Self {
        first_seen_ms: u64::MAX,
        parallax: 1.0,
        visible: true,
        locked: false,
        camera_follow: true,
        hidden_by_default: false,
    };
}

impl Default for EntityMeta {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Sparse per-entity motion defaults (exit choreography & explicit entrance opt-out).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActorMotionDefaults {
    /// Inherited or declared intra-scene exit choreography (`verb`, `duration_ms`, `easing`).
    pub default_exit: Option<(&'static str, f64, crate::easing::Easing)>,
    /// True when the author explicitly opted out of entrance motion via `[none]`.
    pub explicit_no_entrance: bool,
}

impl super::World {
    /// Borrow an entity's metadata.
    #[inline(always)]
    pub fn meta(&self, id: super::EntityId) -> &EntityMeta {
        self.meta.try_get(id).unwrap_or(&EntityMeta::DEFAULT)
    }

    /// First frame this entity appears, or `u64::MAX` when unseen.
    #[inline(always)]
    pub fn first_seen(&self, id: super::EntityId) -> u64 {
        self.meta(id).first_seen_ms
    }

    /// Record the first sighting of `id`; later calls keep the first time.
    #[inline(always)]
    pub fn record_first_seen(&mut self, id: super::EntityId, time_ms: u64) {
        let meta = self.meta_mut(id);
        if meta.first_seen_ms == u64::MAX {
            meta.first_seen_ms = time_ms;
        }
    }

    /// Record the first frame this entity appears.
    #[inline(always)]
    pub fn set_first_seen(&mut self, id: super::EntityId, time_ms: u64) {
        self.record_first_seen(id, time_ms);
    }

    /// Mutably borrow an entity's metadata.
    #[inline(always)]
    pub fn meta_mut(&mut self, id: super::EntityId) -> &mut EntityMeta {
        self.meta.get_mut(id)
    }

    /// Read an entity's inherited or declared default exit choreography.
    #[inline(always)]
    pub fn default_exit(
        &self,
        id: super::EntityId,
    ) -> Option<(&'static str, f64, crate::easing::Easing)> {
        self.motion_defaults.get(id).and_then(|m| m.default_exit)
    }

    /// Record an entity's default exit choreography.
    pub fn set_default_exit(
        &mut self,
        id: super::EntityId,
        spec: Option<(&'static str, f64, crate::easing::Easing)>,
    ) {
        let mut entry = self.motion_defaults.get(id).cloned().unwrap_or_default();
        entry.default_exit = spec;
        self.motion_defaults.insert(id, entry);
    }

    /// Whether the author explicitly opted this entity out of entrance motion via `[none]`.
    #[inline(always)]
    pub fn explicit_no_entrance(&self, id: super::EntityId) -> bool {
        self.motion_defaults
            .get(id)
            .is_some_and(|m| m.explicit_no_entrance)
    }

    /// Record that the author explicitly opted this entity out of entrance motion via `[none]`.
    pub fn set_explicit_no_entrance(&mut self, id: super::EntityId, flag: bool) {
        let mut entry = self.motion_defaults.get(id).cloned().unwrap_or_default();
        entry.explicit_no_entrance = flag;
        self.motion_defaults.insert(id, entry);
    }
}
