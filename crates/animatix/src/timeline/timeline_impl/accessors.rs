use crate::timeline::*;

impl Timeline {
    /// Return the reusable modifier block cache from this build, if it had modifiers.
    pub fn modifier_cache(
        &self,
    ) -> Option<std::sync::Arc<crate::timeline::modifiers::ModifierCache>> {
        self.modifier_cache.clone()
    }

    /// Create a new empty timeline with a fresh font context.
    pub fn new() -> Self {
        Self::new_with_font_context(std::sync::Arc::new(crate::renderer::text::FontContext::new()))
    }

    /// Create a new empty timeline with the given font context.
    pub fn new_with_font_context(
        font_context: std::sync::Arc<crate::renderer::text::FontContext>,
    ) -> Self {
        let mut bg_track = PropertyTrack::new([0.0, 0.0, 0.0, 1.0]);
        bg_track.add_keyframe(0, [0.0, 0.0, 0.0, 1.0], Easing::Linear);
        Self {
            world: Arc::new(World::new()),
            background_color: bg_track,
            env: Environment::new(),
            block_scope: Vec::new(),
            build_loop_scopes: Vec::new(),
            build_loop_let_captures: Vec::new(),
            primitive_registry: std::sync::Arc::new(crate::primitives::PrimitiveRegistry::new()),
            behavior_registry: std::sync::Arc::new(
                crate::timeline::behavior::BehaviorRegistry::new(),
            ),
            extensions: None,
            env_base: std::sync::Arc::new(Default::default()),
            env_pool: std::cell::RefCell::new(None),
            modifiers: Vec::new(),
            frame_written_vars: std::sync::Arc::new(std::collections::HashSet::new()),
            modifier_programs: Vec::new(),
            compiled_modifiers: Vec::new(),
            modifier_written_targets: std::sync::Arc::new(std::collections::HashSet::new()),
            modifier_layout_targets: std::sync::Arc::new(std::collections::HashSet::new()),
            pose_defs: Vec::new(),
            pose_targets: std::collections::HashSet::new(),
            on_events: Vec::new(),
            colorscheme: BuiltInTheme::Studio.resolved(Appearance::Dark),
            style_preset: Default::default(),
            theme_catalog: None,
            export_preset: None,
            configured_bg_color: None,
            canvas_size: None,
            declared_duration_s: None,
            tail_seconds: None,
            max_authored_marker_ms: 0,
            current_block_max_end_ms: 0.0,
            default_easing: None,
            active_block_timing: None,
            active_block_birth_index: 0,
            local_time_scope_end_ms: 0,
            plan_clock_rate: 1.0,
            compiling_particle_clip: false,
            build_plan_ownership: Vec::new(),
            snapshot_ids: Vec::new(),
            pending_relative_bindings: Vec::new(),
            deferred_build: Box::default(),
            next_auto_color_index: 0,
            layout_children_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
            layout_engine: LayoutEngine::new(),
            has_evolve_tracks: false,
            seamless_loop: false,
            beat_ms: None,
            cli_defines: std::collections::HashSet::new(),
            asset_cache: std::sync::Arc::new(assets::AssetCache::new()),
            font_context,
            build_quality: BuildQuality::Production,
            default_opacity: 1.0,
            camera_persistent: false,
            pause_points: Vec::new(),
            text_compiler: std::cell::RefCell::new(crate::renderer::text::TextCompiler::new()),
            eval_caches: EvalCaches::default(),
            camera: camera::Camera::default(),
            modifiers_address_camera: false,
            modifiers_write_solo: false,
            modifiers_read_pointer: false,
            modifiers_read_time: false,
            variable_tracks: Arc::new(BTreeMap::new()),
            variable_tracks_monotonic_ms: Some(0),
            runtime_input_names: Vec::new(),
            runtime_input_specs: BTreeMap::new(),
            work_input_schema: WorkInputSchema::default(),
            effective_work_inputs: BTreeMap::new(),
            referenced_roots: None,
            stats_used: false,
            is_animating_used: false,
            faces_referenced: false,
            declared_face_hosts: Vec::new(),
            wildcard_actors: std::sync::Arc::new(std::collections::HashSet::new()),
            frame_wildcard_actors: std::sync::Arc::new(std::collections::HashSet::new()),
            has_opaque_frame_calls: false,
            referenced_properties: std::sync::Arc::new(std::collections::HashMap::new()),
            audio_segments: Vec::new(),
            action_events: Vec::new(),
            resolved_markers: Vec::new(),
            named_cues: Default::default(),
            plot_path_cache: std::collections::HashMap::new(),
            modifier_cache: None,
        }
    }

    /// Runtime primitive registry snapshot used by this build.
    pub fn primitive_registry_snapshot(
        &self,
    ) -> std::sync::Arc<crate::primitives::PrimitiveRegistry> {
        std::sync::Arc::clone(&self.primitive_registry)
    }

    /// Register every extension primitive from [`Self::primitive_registry`]
    /// into the behavior table.
    ///
    /// Built-ins already own ids `0..BUILT_INS.len()` in
    /// [`crate::timeline::behavior::BehaviorRegistry::new`]; extensions append
    /// after them. Registration is idempotent by type name, so calling this
    /// again (or seeding a registry that already contains the primitive) keeps
    /// the existing id instead of duplicating the definition.
    pub(crate) fn sync_extension_behaviors(&mut self) {
        let entries: Vec<_> = self.primitive_registry.extension_entries().collect();
        if entries.is_empty() {
            return;
        }
        let behaviors = std::sync::Arc::make_mut(&mut self.behavior_registry);
        for (primitive, info) in entries {
            behaviors.register_extension(primitive, info);
        }
    }

    /// External property descriptors installed on this build.
    pub fn extension_property_specs(&self) -> Vec<crate::extension_context::ExtensionPropertySpec> {
        self.extensions
            .as_ref()
            .map(|ctx| ctx.property_specs().to_vec())
            .unwrap_or_default()
    }

    /// Unified descriptors for extension-only properties.
    pub fn extension_property_descriptors(
        &self,
    ) -> Vec<crate::property_descriptor::PropertyDescriptor> {
        self.extensions
            .as_ref()
            .map(|ctx| ctx.extension_property_descriptors())
            .unwrap_or_default()
    }

    /// Unified callable descriptors installed on this build.
    pub fn extension_callable_descriptors(
        &self,
    ) -> Vec<animatix_core::callable::CallableDescriptor> {
        self.extensions
            .as_ref()
            .map(|ctx| ctx.callable_descriptors().to_vec())
            .unwrap_or_default()
    }

    /// Descriptors for extension services installed on this build.
    pub fn extension_service_descriptors(&self) -> Vec<animatix_syntax::schema::ServiceDescriptor> {
        self.extensions
            .as_ref()
            .map(|ctx| ctx.service_descriptors())
            .unwrap_or_default()
    }

    /// Unified property descriptor view for built-in and extension properties.
    ///
    /// This is the tooling-facing migration point: consumers that need one
    /// property table can use this instead of reading built-in and extension
    /// tables separately.
    pub fn property_descriptors(&self) -> Vec<crate::property_descriptor::PropertyDescriptor> {
        match self.extensions.as_ref() {
            Some(registry) => registry.property_descriptors(),
            None => crate::timeline::property_registry::builtin_descriptors(),
        }
    }

    /// Execution mode of compiled `always` modifiers: `"none"`, `"full_vm"`,
    /// `"mixed_vm"`, or `"ast_fallback"`. Used by `cargo xtask cpu-budget` to
    /// guard against Dual-Rail VM lowering regressions.
    pub fn compiled_modifier_mode(&self) -> &'static str {
        if self.modifier_programs.is_empty() {
            return "none";
        }
        if self.compiled_modifiers.is_empty() {
            return "ast_fallback";
        }
        let all_full = self.compiled_modifiers.len() >= self.modifier_programs.len()
            && self.compiled_modifiers.iter().all(|plan| {
                matches!(plan, crate::timeline::modifiers::CompiledModifierPlan::Full(_))
            });
        if all_full { "full_vm" } else { "mixed_vm" }
    }

    /// Duration of the authored animation in seconds, derived from the latest
    /// keyframe across all tracks, background, and child order animations.
    pub fn duration_seconds(&self) -> f64 {
        let max_ms = self
            .world
            .tracks
            .iter()
            .map(|(_, id)| self.world.max_keyframe_time(id).unwrap_or(0))
            .max()
            .unwrap_or(0)
            .max(self.local_time_scope_end_ms)
            .max(self.background_color.max_keyframe_time_ms())
            .max(
                self.world
                    .effects
                    .iter()
                    .filter_map(|(_, chain)| chain.max_keyframe_time())
                    .max()
                    .unwrap_or(0),
            )
            .max(
                self.world
                    .child_order
                    .iter()
                    .map(|(_, component)| component.track.max_keyframe_time_ms())
                    .max()
                    .unwrap_or(0),
            )
            .max(
                self.variable_tracks
                    .values()
                    .map(|t| t.max_keyframe_time_ms())
                    .max()
                    .unwrap_or(0),
            )
            // The scene camera is not a track, but its stamps are content: a
            // scene whose only motion is a push-in ends at the push, not at zero.
            .max(self.camera.max_keyframe_time_ms())
            .max(self.max_authored_marker_ms);
        self.world
            .video_clips
            .iter()
            .map(|(_, clip)| clip.end_s())
            .chain(self.world.emitters.iter().map(|(_, emitter)| emitter.end_hint()))
            .chain(
                self.snapshot_ids
                    .iter()
                    .filter_map(|&id| self.world.snapshots.get(id)?.times.last())
                    .map(|&t| t as f64 / 1000.0),
            )
            .fold((max_ms as f64) / 1000.0, f64::max)
    }

    /// Last valid caption boundary, including offsets and trims for bound narration.
    pub fn caption_end_seconds(&self) -> f64 {
        self.world
            .tracks
            .iter()
            .filter(|&(_, id)| self.world.caps(id).is_captions())
            .map(|(_, id)| self.caption_container_end(id))
            .fold(0.0, f64::max)
    }

    fn caption_container_end(&self, id: EntityId) -> f64 {
        let mut has_cues = false;
        let mut end_s: f64 = 0.0;
        for &cue in &self.world.hierarchy(id).children {
            if !self.world.caps(cue).caption_cue {
                continue;
            }
            has_cues = true;
            let plan = self.world.property_plan(cue);
            let mut times = vec![self.world.first_seen(cue)];
            for property in ["start", "end"] {
                if let Some(key) = crate::timeline::property_id(property) {
                    times.extend(plan.keyframe_times(key));
                }
            }
            for time in times {
                let start = plan.sample_f32(
                    const { animatix_core::property::const_descriptor_id("start") },
                    time,
                    0.0,
                );
                let end = plan.sample_f32(
                    const { animatix_core::property::const_descriptor_id("end") },
                    time,
                    0.0,
                );
                if end > start {
                    end_s = end_s.max(f64::from(end));
                }
            }
        }
        if has_cues {
            return end_s;
        }

        let mut times = vec![self.world.first_seen(id)];
        if let Some(key) = crate::timeline::property_id("source") {
            times.extend(self.world.property_plan(id).keyframe_times(key));
        }
        times
            .into_iter()
            .filter_map(|time| self.caption_transcript(id, time))
            .flat_map(|(transcript, start, limit)| {
                transcript.segments.iter().filter_map(move |cue| {
                    let end = (start + cue.end_s).min(limit);
                    (end > start + cue.start_s).then_some(end)
                })
            })
            .fold(0.0, f64::max)
    }

    pub(crate) fn caption_transcript(
        &self,
        caption: EntityId,
        time_ms: u64,
    ) -> Option<(&animatix_text::transcript::SpeechTranscript, f64, f64)> {
        if let Some(transcript) = self.world.transcript.get(caption) {
            return Some((&transcript.0, 0.0, f64::INFINITY));
        }
        let source = self.world.property_plan(caption).sample_cow_str(
            const { animatix_core::property::const_descriptor_id("source") },
            time_ms,
            "",
        );
        let track = self.world.get_id(&source)?;
        let transcript = &self.world.transcript.get(track)?.0;
        let Some(audio) = self.audio_segment_for_actor(track) else {
            return Some((transcript, 0.0, f64::INFINITY));
        };
        let start = audio.start_time_s;
        let end = audio.duration_s.map_or(f64::INFINITY, |duration| start + duration);
        Some((transcript, start, end))
    }

    /// Duration declared by `config { duration: N }`, if any.
    pub fn declared_duration_seconds(&self) -> Option<f64> {
        self.declared_duration_s
    }

    /// Trailing hold declared by `config { tail: Ns }`, if any.
    pub fn tail_seconds(&self) -> Option<f64> {
        self.tail_seconds
    }

    /// Record the end timestamp (in milliseconds) of an animation scheduled inside
    /// the active keyframe block, driving subsequent `#>` / `#>Ns` resolution.
    pub(crate) fn record_block_end_ms(&mut self, end_ms: f64) {
        if end_ms.is_finite() {
            self.current_block_max_end_ms = self.current_block_max_end_ms.max(end_ms);
        }
    }

    /// Parse statement timing modifiers and apply active keyframe-block and
    /// scene-level `config { ease }` defaults.
    pub(crate) fn resolve_timing_modifiers(
        &self,
        modifiers: &[Modifier],
        host: ModifierHost,
        subject: Option<&str>,
        explicit_easing: Option<Easing>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> ParsedTimingModifiers {
        resolve_timing_with_defaults(
            modifiers,
            host,
            subject,
            explicit_easing,
            self.active_block_timing,
            self.default_easing,
            diagnostics,
        )
    }

    /// Interactive pause points in milliseconds marked by `#step` or `pause`.
    pub fn pause_points(&self) -> &[u64] {
        &self.pause_points
    }

    /// Returns the next pause point strictly after `current_time_ms`, if any.
    pub fn step_next(&self, current_time_ms: u64) -> Option<u64> {
        self.pause_points.iter().copied().find(|&t| t > current_time_ms)
    }

    /// Returns the previous pause point strictly before `current_time_ms`, if any.
    pub fn step_prev(&self, current_time_ms: u64) -> Option<u64> {
        self.pause_points.iter().copied().rfind(|&t| t < current_time_ms)
    }

    /// Check whether a shared title opts into a brief fade through its handoff.
    pub fn shared_text_fade_through(&self, label: &str, time_ms: u64) -> bool {
        self.world.get_id(label).is_some_and(|id| {
            let mode = self.world.property_plan(id).sample_string_prop(
                "shared_text_transition",
                time_ms,
                "none",
            );
            mode == "fade_through"
        })
    }

    /// Collects actor labels with non-empty `shared_id` at `time_ms`, keyed by `shared_id`.
    pub fn shared_id_actors(&self, time_ms: u64) -> std::collections::HashMap<String, String> {
        let mut map = std::collections::HashMap::new();
        for (label, entity_id) in self.world.tracks.iter() {
            if let Some(crate::timeline::property_engine::PropertyValue::String(id)) =
                self.world.read_property_value(
                    entity_id,
                    crate::timeline::ActorField::Tagged("shared_id"),
                    time_ms,
                )
                && !id.is_empty()
            {
                map.insert(id, label.to_string());
            }
        }
        map
    }

    /// How long this timeline *plays*: the declared duration when the file set
    /// one, otherwise the keyframe-inferred length.
    ///
    /// A declared duration overrides rather than extends, so keyframes past it
    /// are never reached — `docs/spec.md` ("sets explicit scene duration
    /// (overrides keyframe-inferred duration)") and the per-scene composition
    /// path both say so, and this is the single-scene equivalent. Build emits a
    /// `duration-shorter-than-content` warning in that case so the truncation is
    /// not silent.
    ///
    /// Editing surfaces that must reach every keyframe — the GUI timeline strip,
    /// the keyframe table — keep using [`Timeline::duration_seconds`], which
    /// stays the inferred extent.
    pub fn playback_duration_seconds(&self) -> f64 {
        self.declared_duration_s
            .unwrap_or_else(|| self.duration_seconds() + self.tail_seconds.unwrap_or(0.0))
    }

    /// Resolved anchor names and scene-local times, in seconds.
    pub fn named_cues(&self) -> impl Iterator<Item = (&str, f64)> {
        self.named_cues.iter().map(|(name, (time, _))| (name.as_str(), *time))
    }

    /// Source span of this cue's effective header, when one was retained.
    pub fn named_cue_span(&self, name: &str) -> Option<crate::ast::Span> {
        self.named_cues.get(name).and_then(|(_, span)| *span)
    }

    /// Component call-site/template and build-time `for`-loop provenance for `id`, if any.
    pub fn actor_provenance(
        &self,
        id: EntityId,
    ) -> Option<&crate::timeline::world::ActorProvenance> {
        self.world.provenance(id)
    }

    pub(crate) fn resolve_span_path(&self, span: crate::ast::Span) -> Option<std::path::PathBuf> {
        if let Some(file_id) = span.file {
            return self.env.function_context.as_ref()?.source_files.get(&file_id).cloned();
        }
        self.env.source_path().map(std::path::Path::to_path_buf)
    }

    pub(crate) fn validate_cue_range(
        &mut self,
        duration_s: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.named_cues.retain(|name, (time, span)| {
            if *time <= duration_s {
                return true;
            }
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidModifierValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Cue '{name}' at {time}s is outside the playable duration of {duration_s}s."
                    ),
                )
                .with_subject(name)
                .with_ast_span(*span),
            );
            false
        });
    }

    /// Returns all keyframe time positions across all tracks, in seconds.
    /// Used by the GUI timeline scrubber to show keyframe markers.
    ///
    /// Uses the property registry to discover all applicable fields per actor kind,
    /// plus cross-track sources (background_color, child-order tracks,
    /// variable_tracks)
    /// and dynamic plot parameter tracks that the registry cannot enumerate statically.
    pub fn keyframe_times_s(&self) -> Vec<f64> {
        let mut times_ms: BTreeSet<u64> = BTreeSet::new();
        for (_, entity_id) in self.world.tracks.iter() {
            // Registry-driven: covers all applicable fields for this actor kind
            for &time_s in
                collect_all_keyframe_times(entity_id, self.world.effects(entity_id), &self.world)
                    .iter()
            {
                let ms = crate::timeline::utils::seconds_to_millis(time_s) as u64;
                times_ms.insert(ms);
            }
            // D4 exception: dynamic plot parameter tracks (not statically representable)
            if let Some(param_tracks) = self.world.plot_param_tracks(entity_id) {
                for pt in param_tracks.values() {
                    times_ms.extend(pt.keyframes.keys().copied());
                }
            }
        }
        // Cross-track sources
        times_ms.extend(self.background_color.keyframes.keys().copied());
        for (_, component) in self.world.child_order.iter() {
            times_ms.extend(component.track.keyframes.keys().copied());
        }
        for t in self.variable_tracks.values() {
            times_ms.extend(t.keyframes.keys().copied());
            if let Some(crate::timeline::evolve::BakedTrackState::Baked(series)) = &t.baked {
                times_ms.insert(series.start_ms());
                times_ms.insert(series.end_ms());
            }
        }
        times_ms.into_iter().map(|ms| ms as f64 / 1000.0).collect()
    }

    /// Returns true if an actor with the given label exists.
    pub fn has_actor(&self, label: &str) -> bool {
        self.world.tracks.contains_key(label)
    }

    /// Returns an iterator over all track labels.
    pub fn actor_labels(&self) -> impl Iterator<Item = &str> {
        self.world.tracks.keys()
    }

    /// Labels of `label`'s direct children, in authored/insertion order.
    ///
    /// Label-boundary helper: build diagnostics, action target resolution and
    /// the GUI use it; the frame path walks `world.hierarchy(id).children`.
    pub fn child_labels(&self, label: &str) -> impl Iterator<Item = &str> {
        self.world.get_id(label).into_iter().flat_map(|id| self.world.child_labels(id))
    }

    /// Finds the common parent container of two child labels in O(1).
    /// Returns `None` if no shared parent exists.
    pub fn find_common_parent(&self, child_a: &str, child_b: &str) -> Option<String> {
        let child_a = self.world.get_id(child_a)?;
        let child_b = self.world.get_id(child_b)?;
        let parent_a = self.world.hierarchy(child_a).parent?;
        let parent_b = self.world.hierarchy(child_b).parent?;
        if parent_a == parent_b {
            self.world.label(parent_a).map(str::to_string)
        } else {
            None
        }
    }

    /// Returns the effective child order for a container at the given time,
    /// as actor labels.
    ///
    /// Label-boundary helper: the animated order lives on the container's
    /// [`ChildOrderComponent`] as [`EntityId`]s; ids are mapped to labels here
    /// so the GUI and action diagnostics keep their label contract.
    /// [`Self::get_child_order_ids`] is the id-preserving form used by layout.
    pub fn get_child_order(&self, container_label: &str, time_ms: u64) -> Vec<String> {
        self.get_child_order_ids(container_label, time_ms)
            .into_iter()
            .filter_map(|id| self.world.label(id))
            .map(str::to_string)
            .collect()
    }

    /// Returns the effective child order for a container at the given time, as
    /// entity ids.
    ///
    /// Samples the container's [`ChildOrderComponent`]; an absent component or
    /// an empty track falls back to the authored
    /// [`ContainerMetadata::child_order`] (`Vec<EntityId>` too). The frame path
    /// keeps ids and resolves labels only at the Taffy boundary; the GUI/action
    /// boundary uses [`Self::get_child_order`].
    pub fn get_child_order_ids(&self, container_label: &str, time_ms: u64) -> Vec<EntityId> {
        if let Some(component) = self.child_order(container_label) {
            let value = component.track.evaluate(time_ms);
            if !value.is_empty() {
                return value;
            }
        }
        self.container_layout(container_label)
            .map(|metadata| metadata.child_order.clone())
            .unwrap_or_default()
    }

    /// Borrow a container's animated child-order component, if it has one.
    pub fn child_order(&self, container_label: &str) -> Option<&ChildOrderComponent> {
        self.entity(container_label)?.child_order()
    }

    /// Mutably borrow a container's animated child-order component.
    ///
    /// Invalidates the frame cache before returning, because reordering writes
    /// change layout output.
    pub fn child_order_mut(&mut self, container_label: &str) -> Option<&mut ChildOrderComponent> {
        self.invalidate_frame_cache();
        let id = self.world.get_id(container_label)?;
        std::sync::Arc::make_mut(&mut self.world).child_order.get_mut(id)
    }

    /// Inserts or replaces a container's animated child-order track.
    ///
    /// Returns `false` when no such entity exists (the action targeted a label
    /// with no track). Invalidates the frame cache, like every component write.
    pub fn set_child_order_track(
        &mut self,
        container_label: &str,
        track: PropertyTrack<Vec<EntityId>>,
    ) -> bool {
        self.invalidate_frame_cache();
        let Some(id) = self.world.get_id(container_label) else {
            tracing::warn!("child-order track for '{container_label}' dropped: no such actor");
            return false;
        };
        std::sync::Arc::make_mut(&mut self.world)
            .child_order
            .insert(id, ChildOrderComponent { track });
        true
    }

    /// Iterate every animated child-order track, keyed by entity id.
    pub fn child_orders_iter(&self) -> impl Iterator<Item = (EntityId, &ChildOrderComponent)> + '_ {
        self.world.child_order.iter()
    }
}

impl Timeline {
    /// Whether the named actor is visible in the preview/export.
    pub fn is_actor_visible(&self, label: &str) -> bool {
        self.world.tracks.get_id(label).is_some_and(|id| self.world.meta(id).visible)
    }

    /// Whether the named actor is locked against selection/dragging.
    pub fn is_actor_locked(&self, label: &str) -> bool {
        self.world.tracks.get_id(label).is_some_and(|id| self.world.meta(id).locked)
    }
}
