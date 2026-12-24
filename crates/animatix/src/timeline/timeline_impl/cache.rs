use crate::timeline::property_registry::{PROPERTY_REGISTRY, PropertyFlags, PropertySchema};
use crate::timeline::*;

/// One label's frame-env injection decision, borrowing the referenced property
/// filter; [`Timeline::env_inject_decision`] is the single source of truth.
pub(crate) enum EnvInjectDecision<'a> {
    /// Actor not referenced by any expression: no property injection.
    Skip,
    /// Referenced but no property read: only per-frame overrides apply.
    NoProps,
    /// Full injection (wildcard target, or no referenced-roots analysis).
    Wildcard(bool),
    /// Filtered injection: only these property names are read.
    Props {
        allowed: &'a std::collections::HashSet<String>,
        builtins: Option<&'a [&'static PropertySchema]>,
        animating: bool,
    },
}

/// Build-fixed per-entity decision for frame-env property injection, derived
/// once from the referenced-roots analysis. Only non-`Skip` entries are stored
/// in [`EnvInjectionPlan::active`].
#[derive(Clone)]
pub(crate) enum EnvInjectEntry {
    /// Referenced but no property read: only per-frame overrides apply.
    NoProps,
    /// Full injection (wildcard target, or no referenced-roots analysis).
    Wildcard { animating: bool },
    /// Filtered injection: only these property names are read.
    Props {
        allowed: std::sync::Arc<std::collections::HashSet<String>>,
        builtins: Box<[&'static PropertySchema]>,
        animating: bool,
    },
}

impl EnvInjectEntry {
    /// Borrow this plan entry as an [`EnvInjectDecision`].
    #[inline]
    pub(crate) fn decision(&self) -> EnvInjectDecision<'_> {
        match self {
            EnvInjectEntry::NoProps => EnvInjectDecision::NoProps,
            EnvInjectEntry::Wildcard { animating } => EnvInjectDecision::Wildcard(*animating),
            EnvInjectEntry::Props {
                allowed,
                builtins,
                animating,
            } => EnvInjectDecision::Props {
                allowed,
                builtins: Some(builtins),
                animating: *animating,
            },
        }
    }
}

/// The precomputed sparse frame-env injection plan: active `(EntityId, entry)`
/// pairs (skipping unreferenced entities) plus the pooled-env capacity estimate;
/// [`Timeline::needs_frame_env`] is the memoized answer both consumers share.
pub(crate) struct EnvInjectionPlan {
    pub(crate) active: Vec<(EntityId, EnvInjectEntry)>,
    pub(crate) estimated_prop_entries: usize,
}

impl Timeline {
    /// The per-label injection decision, recomputed on demand: the build path
    /// uses it directly.
    pub(crate) fn env_inject_decision(&self, label: &str) -> EnvInjectDecision<'_> {
        self.env_inject_decision_with(label, &self.wildcard_actors)
    }

    /// Frame-time injection decision: excludes build-only wildcard receivers
    /// when no opaque frame call is present, so fixed property reads stay
    /// filtered to [`EnvInjectDecision::Props`].
    pub(crate) fn frame_env_inject_decision(&self, label: &str) -> EnvInjectDecision<'_> {
        if self.has_opaque_frame_calls {
            return self.env_inject_decision(label);
        }
        self.env_inject_decision_with(label, &self.frame_wildcard_actors)
    }

    /// Whether a frame-time modifier override to `(label, property)` may be read
    /// from the frame `Environment` by any later expression or plot in this timeline.
    pub(crate) fn needs_env_override(&self, label: &str, property: &str) -> bool {
        match self.frame_env_inject_decision(label) {
            EnvInjectDecision::Skip => false,
            EnvInjectDecision::NoProps | EnvInjectDecision::Wildcard(_) => true,
            EnvInjectDecision::Props { allowed, .. } => {
                allowed.contains(property)
                    || property.split_once('.').is_some_and(|(head, _)| allowed.contains(head))
                    || (property == "size" && allowed.contains("radius"))
            },
        }
    }

    fn env_inject_decision_with(
        &self,
        label: &str,
        wildcards: &std::collections::HashSet<String>,
    ) -> EnvInjectDecision<'_> {
        let Some(roots) = &self.referenced_roots else {
            // No referenced-roots analysis: every track injects fully.
            return EnvInjectDecision::Wildcard(true);
        };
        // This decision is baked per entity into EnvInjectionPlan. Match a
        // generated instance to its source-side component path without adding
        // a label lookup to frame evaluation.
        let source_label;
        let reference_label = if roots.contains(label) {
            label
        } else if label.contains("__") {
            source_label = label
                .split('.')
                .map(|part| crate::ast::is_array_member_label(part).unwrap_or(part))
                .collect::<Vec<_>>()
                .join(".");
            source_label.as_str()
        } else {
            return EnvInjectDecision::Skip;
        };
        if !roots.contains(reference_label) {
            return EnvInjectDecision::Skip;
        }
        // A wildcard actor or any `{wildcard}__`-prefixed label injects fully.
        let is_wildcard = wildcards.contains(reference_label)
            || wildcards.contains(label)
            || label.match_indices("__").any(|(idx, _)| wildcards.contains(&label[..idx]));
        if is_wildcard {
            return EnvInjectDecision::Wildcard(self.is_animating_used);
        }
        match self
            .referenced_properties
            .get(label)
            .or_else(|| self.referenced_properties.get(reference_label))
        {
            Some(allowed) => EnvInjectDecision::Props {
                allowed,
                builtins: None,
                animating: self.is_animating_used,
            },
            None => EnvInjectDecision::NoProps,
        }
    }

    pub(crate) fn collect_frame_written_vars(
        modifiers: &[Stmt],
    ) -> std::collections::HashSet<String> {
        fn walk(stmts: &[Stmt], out: &mut std::collections::HashSet<String>) {
            for stmt in stmts {
                match stmt {
                    Stmt::Assignment {
                        target, property, ..
                    } if target.is_empty() => {
                        out.insert(property.clone());
                    },
                    Stmt::LetDecl { name, .. } => {
                        out.insert(name.clone());
                    },
                    Stmt::Conditional {
                        then_branch,
                        else_branch,
                        ..
                    } => {
                        walk(then_branch, out);
                        if let Some(else_branch) = else_branch {
                            walk(else_branch, out);
                        }
                    },
                    Stmt::ForLoop { body, .. } => walk(body, out),
                    _ => {}, // Only variable writes matter for the gate.
                }
            }
        }
        let mut out = std::collections::HashSet::new();
        walk(modifiers, &mut out);
        out
    }

    /// Returns true if any actor has a procedural plot requiring per-frame
    /// evaluation; static plots use cached build-time paths.
    pub(crate) fn has_procedural_plots(&self) -> bool {
        self.world.tracks.iter().any(|(_, id)| {
            self.world
                .procedural_plot(id)
                .is_some_and(|pp| pp.is_dynamic(&self.frame_written_vars))
                || !self.world.func_transitions(id).is_empty()
                || self
                    .world
                    .geometry(id)
                    .projection
                    .as_ref()
                    .is_some_and(|g| g.has_model_sampler())
        })
    }

    /// Whether this timeline may need the GPU filter backend.
    ///
    /// This is based on capability scopes, not the effects' sampled values:
    /// disabled or identity stages may become active on a later frame.
    pub fn needs_filter_backend(&self) -> bool {
        if let Some(needed) = self.eval_caches.needs_filter_backend.get() {
            return needed;
        }
        let needed = self.world.tracks.iter().any(|(_, id)| self.world.caps(id).is_effect_scope());
        self.eval_caches.needs_filter_backend.set(Some(needed));
        needed
    }

    /// Memoized [`Self::needs_frame_env`]: computing it walks every entity, so
    /// the answer is cached until `invalidate_frame_cache`.
    pub(crate) fn needs_frame_env(&self) -> bool {
        if let Some(cached) = self.eval_caches.needs_frame_env.get() {
            return cached;
        }
        let needed = !self.modifiers.is_empty()
            || !self.modifier_programs.is_empty()
            || self.has_procedural_plots();
        self.eval_caches.needs_frame_env.set(Some(needed));
        needed
    }

    /// The build-fixed frame-env injection plan (see [`EnvInjectionPlan`]):
    /// which entities inject, with which property filter, plus the pooled-env
    /// capacity estimate. Cleared by `invalidate_frame_cache`, so the per-frame
    /// env build avoids per-label `format!` wildcard checks; valid only after
    /// the build converges.
    pub(crate) fn env_injection_plan(&self) -> std::sync::Arc<EnvInjectionPlan> {
        if let Some(plan) = self.eval_caches.env_injection_plan.borrow().clone() {
            return plan;
        }
        let plan = std::sync::Arc::new(self.compute_env_injection_plan());
        *self.eval_caches.env_injection_plan.borrow_mut() = Some(std::sync::Arc::clone(&plan));
        plan
    }

    fn compute_env_injection_plan(&self) -> EnvInjectionPlan {
        let mut active: Vec<(EntityId, EnvInjectEntry)> = Vec::new();
        let mut estimated_prop_entries = 0usize;
        for (label, id) in self.world.tracks.iter() {
            let entry = match self.frame_env_inject_decision(label) {
                EnvInjectDecision::Skip => continue,
                EnvInjectDecision::NoProps => EnvInjectEntry::NoProps,
                EnvInjectDecision::Wildcard(animating) => {
                    estimated_prop_entries += 120;
                    EnvInjectEntry::Wildcard { animating }
                },
                EnvInjectDecision::Props {
                    allowed, animating, ..
                } => {
                    estimated_prop_entries += allowed.len() * 4;
                    EnvInjectEntry::Props {
                        allowed: std::sync::Arc::new(allowed.clone()),
                        builtins: PROPERTY_REGISTRY
                            .iter()
                            .filter(|schema| {
                                schema.flags.contains(PropertyFlags::INJECTABLE)
                                    && allowed.contains(schema.name)
                            })
                            .collect(),
                        animating,
                    }
                },
            };
            active.push((id, entry));
        }
        EnvInjectionPlan {
            active,
            estimated_prop_entries,
        }
    }

    /// Ensure `precise_bounds.slots` covers every entity id in `World`.
    pub(crate) fn ensure_bounds_registry(&self) {
        self.eval_caches.ensure_bounds_registry(&self.world);
    }

    /// World-space bounds for `label` recorded during the current frame, if any.
    pub(crate) fn precise_bounds_for(&self, label: &str) -> Option<kurbo::Rect> {
        let id = self.world.get_id(label)?;
        self.eval_caches
            .precise_bounds
            .borrow()
            .slots
            .get(id.index())
            .copied()
            .flatten()
    }

    /// Record `rect` as the world-space bounds of the node at `slot` (`EntityId.0`)
    /// during the current frame.
    pub(crate) fn record_precise_bounds(&self, slot: u32, _label: &str, rect: kurbo::Rect) {
        let mut table = self.eval_caches.precise_bounds.borrow_mut();
        let needed = (slot as usize) + 1;
        if table.slots.len() < needed {
            table.slots.resize(self.world.tracks.len().max(needed), None);
        }
        table.write(slot, rect);
    }

    /// One beat in milliseconds: `config { bpm: … }` when declared, else the default tempo.
    pub(crate) fn beat_duration_ms(&self) -> f64 {
        self.beat_ms
            .unwrap_or(crate::ast::beat_seconds(crate::ast::DEFAULT_BPM) * 1000.0)
    }

    /// True once any track carries `blend:`. Lazily computed and reset in O(1)
    /// by `invalidate_frame_cache`.
    pub(crate) fn is_blend_used(&self) -> bool {
        if let Some(used) = self.eval_caches.blend_used.get() {
            return used;
        }
        let used = self
            .world
            .style
            .iter()
            .any(|(_, style)| style.extras().is_some_and(|e| e.blend.is_some()));
        self.eval_caches.blend_used.set(Some(used));
        used
    }

    /// True once any track carries `z_index:`. Lazily computed and reset in O(1)
    /// by `invalidate_frame_cache`.
    pub(crate) fn is_z_index_used(&self) -> bool {
        if let Some(used) = self.eval_caches.z_index_used.get() {
            return used;
        }
        let used = self
            .world
            .style
            .iter()
            .any(|(_, style)| style.extras().is_some_and(|e| e.z_index.is_some()));
        self.eval_caches.z_index_used.set(Some(used));
        used
    }

    /// True once the camera is addressed from a keyframe **or** a modifier block.
    /// Lazily computed and reset in O(1) by `invalidate_frame_cache`.
    pub(crate) fn is_camera_used(&self) -> bool {
        if let Some(used) = self.eval_caches.camera_used.get() {
            return used;
        }
        let used = self.camera.is_authored() || self.modifiers_address_camera;
        self.eval_caches.camera_used.set(Some(used));
        used
    }

    /// Mark the camera as used (e.g. during build when a `camera.*` assignment is processed).
    pub(crate) fn mark_camera_used(&self) {
        self.eval_caches.camera_used.set(Some(true));
    }

    /// Whether **any** actor declares `camera_follow: false` or `parallax != 1.0`.
    /// Lazily computed and reset in O(1) by `invalidate_frame_cache`.
    pub(crate) fn is_camera_exempt_present(&self) -> bool {
        if let Some(present) = self.eval_caches.camera_exempt_present.get() {
            return present;
        }
        let present = self
            .world
            .meta
            .iter()
            .any(|(_, meta)| !meta.camera_follow || meta.parallax != 1.0);
        self.eval_caches.camera_exempt_present.set(Some(present));
        present
    }

    pub(crate) fn stmts_address_camera(stmts: &[crate::ast::Stmt]) -> bool {
        use crate::ast::Stmt;
        stmts.iter().any(|stmt| match stmt {
            Stmt::Assignment { target, .. } => target
                .first()
                .is_some_and(|segment| segment.label_str() == camera::CAMERA_TARGET),
            Stmt::Always { body, .. }
            | Stmt::Sequence { body, .. }
            | Stmt::Stagger { body, .. }
            | Stmt::Block { body, .. } => Self::stmts_address_camera(body),
            _ => false, // Every other statement form is a leaf for camera purposes.
        })
    }

    pub(crate) fn stmts_write_solo(stmts: &[crate::ast::Stmt]) -> bool {
        use crate::ast::Stmt;
        stmts.iter().any(|stmt| {
            matches!(
                stmt,
                Stmt::Assignment { property, .. } if property == "solo"
            )
        })
    }

    pub(crate) fn is_static_subtree_id(&self, id: EntityId) -> bool {
        if let Some(cached) = self.eval_caches.subtree_static(id) {
            return cached;
        }
        if !self.world.exists(id) {
            return true;
        }
        let is_static = self.compute_static_subtree(id);
        self.eval_caches.set_subtree_static(id, is_static);
        is_static
    }

    /// Whether the entity's transform inputs are time-invariant (no keyframes on
    /// geometry, opacity, or 3D tilt/elevation tracks), so the cache reuses them
    /// across times even when paint properties animate. Memoized; cleared by
    /// the invalidation funnel.
    pub(crate) fn is_transform_static(&self, id: EntityId) -> bool {
        if let Some(cached) = self.eval_caches.transform_static(id) {
            return cached;
        }
        let parent_percent_animated = self.world.exists(id)
            && self.world.geometry(id).position_binding.as_ref().is_some_and(|track| {
                track.keyframes.values().any(|(binding, _)| {
                    matches!(
                        binding,
                        PositionBinding::ScenePercent { .. } | PositionBinding::AxisPercent { .. }
                    )
                })
            })
            && self
                .world
                .hierarchy(id)
                .parent
                .is_some_and(|parent| self.world.has_transform_keyframes(parent));
        let data_coord_animated = self.world.exists(id)
            && crate::timeline::property_registry::property_id("coord").is_some_and(|prop_id| {
                self.world.property_plan(id).get(prop_id).is_some_and(|slot| {
                    slot.track.has_any_keyframes()
                        || self.world.hierarchy(id).parent.is_some_and(|parent| {
                            self.world.coordinate_frame(parent).is_some()
                                && (self.world.has_transform_keyframes(parent)
                                    || self
                                        .world
                                        .label(parent)
                                        .is_some_and(|label| self.is_targeted_by_modifier(label)))
                        })
                })
            });
        let is_static = self.world.exists(id)
            && self.world.geometry(id).projection.is_none()
            && !self.world.has_transform_keyframes(id)
            && !parent_percent_animated
            && !data_coord_animated
            && !self.has_relative_position_binding(id);
        self.eval_caches.set_transform_static(id, is_static);
        is_static
    }

    /// Returns `true` if `label` is targeted by any modifier assignment (`Assign` or `AssignIndexed`).
    pub(crate) fn is_targeted_by_modifier(&self, label: &str) -> bool {
        Self::label_matches_modifier_set(&self.modifier_written_targets, label)
    }

    /// Returns `true` if `label` has a layout-affecting property written by a modifier.
    pub(crate) fn is_layout_targeted_by_modifier(&self, label: &str) -> bool {
        Self::label_matches_modifier_set(&self.modifier_layout_targets, label)
    }

    fn label_matches_modifier_set(
        targets: &std::collections::HashSet<String>,
        label: &str,
    ) -> bool {
        if targets.contains(label) {
            return true;
        }
        for target in targets.iter() {
            if let Some(rest) = label.strip_prefix(target.as_str())
                && (rest.starts_with("__") || rest.starts_with('.'))
            {
                return true;
            }
        }
        false
    }

    /// Single source of truth for whether `id`'s own properties, external target
    /// bindings, modifier writes, and render-style boil are time-invariant.
    pub(crate) fn node_own_is_static(&self, id: EntityId) -> bool {
        // Animated child orders can change layout outside keyframe detection.
        if self.world.child_order.contains(id) {
            return false;
        }
        // A modifier writes this actor at frame time, so it cannot be cached.
        if self.world.label(id).is_some_and(|label| self.is_targeted_by_modifier(label)) {
            return false;
        }
        !(self.world.caps(id).time_dependent
            || self.world.contact_casters.contains(id)
            || self.world.transcript.contains(id)
            || self.world.effects(id).is_some_and(|chain| chain.has_any_keyframes())
            || self.world.has_any_keyframes(id)
            || self.world.procedural_plot(id).is_some()
            || self.has_external_paint_target(id)
            || self.has_relative_position_binding(id)
            || self
                .world
                .shape
                .get(id)
                .is_some_and(|shape| shape.from_anchor.is_some() || shape.to_anchor.is_some())
            || self.effective_boil_fps(id) > 0.0)
    }

    /// Uncached static-subtree computation ([`Self::is_static_subtree_id`] wraps it in a memo).
    pub(crate) fn compute_static_subtree(&self, id: EntityId) -> bool {
        if !self.world.exists(id) {
            return true;
        }
        self.node_own_is_static(id)
            && self
                .world
                .hierarchy(id)
                .children
                .iter()
                .all(|child_id| self.is_static_subtree_id(*child_id))
    }

    /// Effective `boil_fps` for static-subtree classification, honoring both explicit
    /// `boil_fps` tracks and presets like `chalk` whose default `boil_fps > 0`.
    fn effective_boil_fps(&self, id: EntityId) -> f64 {
        use crate::primitives::stylize::RenderStylePreset;
        use crate::timeline::property_engine::PropertyValue;
        if let Some(PropertyValue::F32(v)) =
            self.world
                .read_property_value(id, crate::timeline::ActorField::Tagged("boil_fps"), 0)
            && v.is_finite()
        {
            return f64::from(v).max(0.0);
        }
        if let Some(PropertyValue::String(s) | PropertyValue::Enum(s)) = self
            .world
            .read_property_value(id, crate::timeline::ActorField::Tagged("render_style"), 0)
        {
            return RenderStylePreset::from_str_opt(&s).default_boil_fps();
        }
        0.0
    }

    /// Whether this actor's authored geometry resolves a named actor on each
    /// frame. Those references are not represented as keyframes on the target
    /// actor, so caching the annotation subtree would freeze the first frame's
    /// endpoint even while the referenced actor moves. Point-only connectors
    /// and manual callouts remain eligible for static caching.
    fn has_external_paint_target(&self, id: EntityId) -> bool {
        let label = self.world.label(id).unwrap_or("");
        if let Some(crate::timeline::property_engine::PropertyValue::String(target)) = self
            .world
            .read_property_value(id, crate::timeline::ActorField::Tagged("text_path"), 0)
            && !target.is_empty()
            && target != label
        {
            return true;
        }
        let Some(extras) = self.world.geometry(id).extras() else {
            return false;
        };

        extras
            .callout_target
            .get_or_default(0)
            .is_some_and(|target| !target.is_empty() && target != label)
            || extras.connector_from.get_or_default(0).is_some_and(|endpoint| {
                matches!(
                    endpoint,
                    crate::timeline::ConnectorEndpoint::Target { actor, .. }
                        | crate::timeline::ConnectorEndpoint::BoundActor { actor, .. }
                        if actor != label
                )
            })
            || extras.connector_to.get_or_default(0).is_some_and(|endpoint| {
                matches!(
                    endpoint,
                    crate::timeline::ConnectorEndpoint::Target { actor, .. }
                        | crate::timeline::ConnectorEndpoint::BoundActor { actor, .. }
                        if actor != label
                )
            })
    }

    #[cfg(test)]
    pub(crate) fn has_static_subtree_cached(
        &self,
        label: &str,
        dimensions: SceneDimensions,
        collect_items: bool,
        debug_options: DebugRenderOptions,
    ) -> bool {
        let Some(id) = self.world.get_id(label) else {
            return false;
        };
        self.eval_caches.static_subtree_cache.borrow().contains_key(&(
            id,
            dimensions,
            collect_items,
            debug_options,
        ))
    }
}

impl EvalCaches {
    /// Reset every per-frame cache, keeping allocations worth recycling: the
    /// encoded scene is recycled, per-entity tables and the bounds registry are
    /// cleared, and build-fixed memos drop so they re-derive from the world.
    ///
    /// The caller advances the content epoch and drops the pooled frame
    /// environment because the injected key set may have changed.
    pub(crate) fn clear(&self) {
        // Recycle the encoded scene and bounds buffer so the next evaluation
        // reuses their allocations (every GUI edit calls this).
        if let Some(entry) = self.frame_cache.borrow_mut().take() {
            *self.scene_buffer.borrow_mut() = Some(entry.program.scene.clone());
            let mut bounds_buf = entry.precise_bounds;
            bounds_buf.clear();
            *self.precise_bounds_buffer.borrow_mut() = bounds_buf;
        }
        self.exposure_sampler.borrow_mut().take();
        self.transform_cache.borrow_mut().clear();
        self.fixed_actor_points.borrow_mut().clear();
        self.static_flags.borrow_mut().clear();
        self.dynamic_layout_analysis.borrow_mut().take();
        self.static_subtree_cache.borrow_mut().clear();
        self.static_run_cache.borrow_mut().clear();
        self.spatial_rasters.borrow_mut().clear();
        // Hit regions describe the last evaluated frame; an edit makes them stale.
        self.hit_regions.borrow_mut().clear();
        // Flat-vec clear: no string keys to recycle (entity-id indexed table).
        self.precise_bounds.borrow_mut().clear_frame();
        // O(1) lazy flag resets; derived on demand on next read.
        self.blend_used.set(None);
        self.z_index_used.set(None);
        self.camera_used.set(None);
        self.camera_exempt_present.set(None);
        // The env-path answers are as build-fixed as the ones above.
        self.needs_frame_env.set(None);
        self.needs_filter_backend.set(None);
        self.can_cull_plot_ink.set(None);
        self.has_spatial_raster.set(None);
        *self.env_injection_plan.borrow_mut() = None;
        // Mutations can add or remove `solo` (and modifiers), so the scan answer is stale.
        self.solo_scan_needed.set(None);
    }

    /// Memoized `is_static_subtree_id` answer for `id`, when computed.
    pub(crate) fn subtree_static(&self, id: EntityId) -> Option<bool> {
        self.static_flags.borrow().get(id.index()).and_then(|flags| flags.subtree)
    }

    /// Record the `is_static_subtree_id` answer for `id`.
    pub(crate) fn set_subtree_static(&self, id: EntityId, value: bool) {
        self.update_static_flags(id, |flags| flags.subtree = Some(value));
    }

    /// Memoized `is_transform_static` answer for `id`, when computed.
    pub(crate) fn transform_static(&self, id: EntityId) -> Option<bool> {
        self.static_flags.borrow().get(id.index()).and_then(|flags| flags.transform)
    }

    /// Record the `is_transform_static` answer for `id`.
    pub(crate) fn set_transform_static(&self, id: EntityId, value: bool) {
        self.update_static_flags(id, |flags| flags.transform = Some(value));
    }

    fn update_static_flags(&self, id: EntityId, update: impl FnOnce(&mut EntityStaticFlags)) {
        let mut flags = self.static_flags.borrow_mut();
        let index = id.index();
        if index >= flags.len() {
            flags.resize(index + 1, EntityStaticFlags::default());
        }
        update(&mut flags[index]);
    }
}
