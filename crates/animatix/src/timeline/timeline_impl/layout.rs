use crate::timeline::*;

impl Timeline {
    /// Authored layout children for a container at the current frame.
    pub fn layout_children_for(&self, container_id: EntityId) -> Arc<Vec<ContainerLayoutChild>> {
        if let Some(cached) = self.layout_children_cache.borrow().get(&container_id) {
            return Arc::clone(cached);
        }
        let computed = Arc::new(self.compute_layout_children(container_id));
        self.layout_children_cache
            .borrow_mut()
            .insert(container_id, Arc::clone(&computed));
        computed
    }

    /// Uncached admission computation behind [`Timeline::layout_children_for`].
    pub(crate) fn compute_layout_children(
        &self,
        container_id: EntityId,
    ) -> Vec<ContainerLayoutChild> {
        let Some(metadata) = self.world.container_layout.get(container_id) else {
            return Vec::new();
        };
        metadata.layout_children(&self.world)
    }

    /// Whether the timeline contains any container needing per-frame dynamic layout.
    #[inline]
    pub(crate) fn has_any_dynamic_layout_container(&self) -> bool {
        if let Some(a) = self.eval_caches.dynamic_layout_analysis.borrow().as_ref() {
            return a.has_any_dynamic;
        }
        self.ensure_dynamic_layout_analysis();
        self.eval_caches
            .dynamic_layout_analysis
            .borrow()
            .as_ref()
            .is_some_and(|a| a.has_any_dynamic)
    }

    /// Whether `container_id` needs per-frame dynamic layout evaluation.
    ///
    /// Returns `false` in O(1) for non-containers and for containers whose
    /// layout inputs are completely static across time.
    #[inline]
    pub(crate) fn is_dynamic_layout_container(&self, container_id: EntityId) -> bool {
        if let Some(a) = self.eval_caches.dynamic_layout_analysis.borrow().as_ref() {
            return a.has_any_dynamic
                && a.dynamic_containers.get(container_id.0 as usize).copied().unwrap_or(false);
        }
        self.ensure_dynamic_layout_analysis();
        self.eval_caches
            .dynamic_layout_analysis
            .borrow()
            .as_ref()
            .and_then(|a| a.dynamic_containers.get(container_id.0 as usize).copied())
            .unwrap_or(false)
    }

    /// Whether any strict ancestor of `id` is an actively dynamic layout container.
    #[inline]
    pub(crate) fn has_dynamic_layout_ancestor(&self, id: EntityId) -> bool {
        if let Some(a) = self.eval_caches.dynamic_layout_analysis.borrow().as_ref() {
            return a.has_any_dynamic
                && a.has_dynamic_ancestor.get(id.0 as usize).copied().unwrap_or(false);
        }
        self.ensure_dynamic_layout_analysis();
        self.eval_caches
            .dynamic_layout_analysis
            .borrow()
            .as_ref()
            .and_then(|a| a.has_dynamic_ancestor.get(id.0 as usize).copied())
            .unwrap_or(false)
    }

    /// Whether any strict ancestor of `id` is a dynamic layout container whose
    /// layout depends on a modifier-targeted entity.
    #[inline]
    pub(crate) fn ancestor_layout_uses_modifiers(&self, id: EntityId) -> bool {
        if let Some(a) = self.eval_caches.dynamic_layout_analysis.borrow().as_ref() {
            return a.has_any_dynamic
                && a.ancestor_layout_uses_modifiers.get(id.0 as usize).copied().unwrap_or(false);
        }
        self.ensure_dynamic_layout_analysis();
        self.eval_caches
            .dynamic_layout_analysis
            .borrow()
            .as_ref()
            .and_then(|a| a.ancestor_layout_uses_modifiers.get(id.0 as usize).copied())
            .unwrap_or(false)
    }

    fn ensure_dynamic_layout_analysis(&self) {
        {
            let borrow = self.eval_caches.dynamic_layout_analysis.borrow();
            if borrow.is_some() {
                return;
            }
        }
        let analysis = self.compute_dynamic_layout_analysis();
        *self.eval_caches.dynamic_layout_analysis.borrow_mut() = Some(analysis);
    }

    fn tagged_prop_is_dynamic(&self, id: EntityId, name: &str) -> bool {
        let Some(slot_id) = crate::timeline::property_registry::plan_slot_id_for_tagged(name)
        else {
            return false;
        };
        let plan = self.world.property_plan(id);
        let count = plan.keyframe_count(slot_id);
        count > 1 || (count == 1 && !plan.has_keyframe_at(slot_id, 0))
    }

    fn compute_dynamic_layout_analysis(&self) -> DynamicLayoutAnalysis {
        let entity_count = self.world.tracks.len();
        let mut dynamic_containers = vec![false; entity_count];
        let mut container_uses_modifiers = vec![false; entity_count];

        if entity_count == 0 {
            return DynamicLayoutAnalysis {
                has_any_dynamic: false,
                dynamic_containers,
                has_dynamic_ancestor: Vec::new(),
                ancestor_layout_uses_modifiers: Vec::new(),
            };
        }

        let mut container_ids: Vec<EntityId> = Vec::new();
        for raw in 0..entity_count {
            let cid = EntityId(raw as u32);
            let Some(metadata) = self.world.container_layout.get(cid) else {
                continue;
            };
            container_ids.push(cid);

            let mut is_dynamic = self.world.child_order.contains(cid);
            let mut uses_mod = self
                .world
                .label(cid)
                .is_some_and(|label| self.is_layout_targeted_by_modifier(label));
            if uses_mod {
                is_dynamic = true;
            }

            let cgeo = self.world.geometry(cid);
            if cgeo
                .layout_size
                .as_ref()
                .or(cgeo.size.as_ref())
                .is_some_and(|track| !track.is_effectively_static())
            {
                is_dynamic = true;
            }

            let children = self.layout_children_for(cid);
            for child in children.iter() {
                let child_id = child.id;
                let child_geo = self.world.geometry(child_id);
                if child_geo
                    .layout_size
                    .as_ref()
                    .is_some_and(|track| !track.is_effectively_static())
                    || child_geo.min_width.as_deref().is_some_and(|t| !t.is_effectively_static())
                    || child_geo.min_height.as_deref().is_some_and(|t| !t.is_effectively_static())
                    || child_geo.max_height.as_deref().is_some_and(|t| !t.is_effectively_static())
                    || child_geo
                        .max_item_width
                        .as_deref()
                        .is_some_and(|t| !t.is_effectively_static())
                    || child_geo
                        .placement_mode
                        .as_deref()
                        .is_some_and(|t| !t.is_effectively_static())
                {
                    is_dynamic = true;
                }
                if metadata.vertical_align == "baseline"
                    && self
                        .world
                        .text_or_default(child_id)
                        .baseline
                        .as_ref()
                        .is_some_and(|t| !t.is_effectively_static())
                {
                    is_dynamic = true;
                }
                if let Some(text) = self.world.text(child_id)
                    && text.counter_data.is_some()
                    && (self.tagged_prop_is_dynamic(child_id, "value")
                        || self.tagged_prop_is_dynamic(child_id, "decimals")
                        || self.tagged_prop_is_dynamic(child_id, "comma")
                        || self.tagged_prop_is_dynamic(child_id, "roll")
                        || self.tagged_prop_is_dynamic(child_id, "prefix")
                        || self.tagged_prop_is_dynamic(child_id, "suffix")
                        || text.font_size.as_ref().is_some_and(|t| !t.is_effectively_static()))
                {
                    is_dynamic = true;
                }
                if self
                    .world
                    .label(child_id)
                    .is_some_and(|label| self.is_layout_targeted_by_modifier(label))
                {
                    is_dynamic = true;
                    uses_mod = true;
                }
            }

            dynamic_containers[raw] = is_dynamic;
            container_uses_modifiers[raw] = uses_mod;
        }

        // Propagate dynamism upward through nested containers.
        let mut changed = true;
        let mut pass = 0usize;
        while changed && pass <= container_ids.len() {
            changed = false;
            pass += 1;
            for &cid in &container_ids {
                let raw = cid.0 as usize;
                let children = self.layout_children_for(cid);
                for child in children.iter() {
                    let cidx = child.id.0 as usize;
                    if cidx < entity_count {
                        if dynamic_containers[cidx] && !dynamic_containers[raw] {
                            dynamic_containers[raw] = true;
                            changed = true;
                        }
                        if container_uses_modifiers[cidx] && !container_uses_modifiers[raw] {
                            container_uses_modifiers[raw] = true;
                            changed = true;
                        }
                    }
                }
            }
        }

        let mut has_dynamic_ancestor = vec![false; entity_count];
        let mut ancestor_layout_uses_modifiers = vec![false; entity_count];
        for raw in 0..entity_count {
            let mut cursor = self.world.hierarchy(EntityId(raw as u32)).parent;
            let mut steps = 0usize;
            while let Some(pid) = cursor {
                steps += 1;
                if steps > entity_count {
                    break;
                }
                let pidx = pid.0 as usize;
                if pidx < entity_count {
                    if dynamic_containers[pidx] {
                        has_dynamic_ancestor[raw] = true;
                    }
                    if container_uses_modifiers[pidx] {
                        ancestor_layout_uses_modifiers[raw] = true;
                    }
                }
                if has_dynamic_ancestor[raw] && ancestor_layout_uses_modifiers[raw] {
                    break;
                }
                cursor = self.world.hierarchy(pid).parent;
            }
        }

        let has_any_dynamic = dynamic_containers.iter().any(|&v| v);
        DynamicLayoutAnalysis {
            has_any_dynamic,
            dynamic_containers,
            has_dynamic_ancestor,
            ancestor_layout_uses_modifiers,
        }
    }

    /// Computes layout positions for a container using a specific child order.
    fn compute_layout_positions_for_order(
        &self,
        container_id: EntityId,
        metadata: &ContainerMetadata,
        order: &[EntityId],
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> layout::LayoutPositions {
        use crate::timeline::layout::ChildExtent;

        // Extents drop children without a sampled `layout_size`; the parallel
        // id list keeps the result map aligned with the computed positions.
        let mut admitted_ids: Vec<EntityId> = Vec::with_capacity(order.len());
        let child_extents: Vec<ChildExtent> = order
            .iter()
            .filter_map(|child_id| {
                if !self.world.caps(*child_id).participates_in_layout() {
                    return None;
                }
                let geometry = self.world.geometry(*child_id);
                let tc = self.text_compiler.borrow();
                let (half_size, _) = LayoutEngine::resolve_child_half_size(
                    *child_id,
                    time_ms,
                    &self.world,
                    overrides,
                    Some(&self.font_context),
                    tc.highlight_palette.as_ref(),
                );
                let half_size = half_size?;
                admitted_ids.push(*child_id);
                Some(ChildExtent {
                    half_size,
                    placement_mode: geometry
                        .placement_mode
                        .get(time_ms, PlacementMode::LayoutManaged),
                })
            })
            .collect();

        let geometry = self.world.geometry(container_id);
        let size = layout::sampled_container_size(geometry, time_ms);
        let cross_size =
            layout::definite_linear_cross_size(metadata.layout_type, geometry.size_spec, size);
        let child_baselines: Vec<_> = if metadata.vertical_align == "baseline" {
            admitted_ids
                .iter()
                .map(|id| self.world.text_or_default(*id).baseline_get(time_ms))
                .collect()
        } else {
            Vec::new()
        };
        let positions = LayoutEngine::compute_layout_with_specs(
            metadata,
            &child_extents,
            &child_baselines,
            &[],
            &[],
            [0.0, 0.0],
            cross_size,
        );

        let mut result = layout::LayoutPositions::new();
        for (i, extent) in child_extents.iter().enumerate() {
            if extent.placement_mode == PlacementMode::LayoutManaged {
                result.insert_id(admitted_ids[i], positions[i].position);
            }
        }
        result
    }

    /// Computes layout positions with animated child-order transitions.
    /// If a child-order component is present, interpolates positions between
    /// the old and new orders. Otherwise delegates to static layout.
    pub fn compute_animated_layout(
        &self,
        container_id: EntityId,
        time_ms: u64,
    ) -> Arc<layout::LayoutPositions> {
        self.compute_animated_layout_with_overrides(
            container_id,
            time_ms,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
        )
    }

    pub(crate) fn compute_animated_layout_with_overrides(
        &self,
        container_id: EntityId,
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Arc<layout::LayoutPositions> {
        if let Some(cached) = self.eval_caches.get_frame_layout(container_id, time_ms) {
            return cached;
        }
        let Some(metadata) = self.world.container_layout.get(container_id) else {
            // Shared empty table: this early return fires once per
            // non-container node per frame, and callers only ever read through
            // the Arc.
            return layout::empty_layout_positions();
        };

        // Check for an animated child order on the container entity
        if let Some(component) = self.world.child_order.get(container_id) {
            let track = &component.track;
            let prev = track.keyframes.prev_keyframe(time_ms);
            let next = track.keyframes.next_keyframe(time_ms);

            match (prev, next) {
                (Some((&t1, (order1, easing1))), Some((&t2, (order2, _)))) if t1 != t2 => {
                    // Between two keyframes: interpolate
                    let t = ((time_ms - t1) as f32 / (t2 - t1) as f32).clamp(0.0, 1.0);
                    let eased_t = apply_easing(t, *easing1);

                    let pos1 = self.compute_layout_positions_for_order(
                        container_id,
                        metadata,
                        order1,
                        time_ms,
                        overrides,
                    );
                    let pos2 = self.compute_layout_positions_for_order(
                        container_id,
                        metadata,
                        order2,
                        time_ms,
                        overrides,
                    );

                    let mut result = layout::LayoutPositions::new();
                    for id in order1.iter().chain(order2.iter()) {
                        let p1 = pos1.get_by_id(*id).copied().unwrap_or([0.0, 0.0]);
                        let p2 = pos2.get_by_id(*id).copied().unwrap_or([0.0, 0.0]);
                        let pos = p1.interpolate(&p2, eased_t);
                        result.insert_id(*id, pos);
                    }
                    let arc = Arc::new(result);
                    self.eval_caches.insert_frame_layout(container_id, time_ms, Arc::clone(&arc));
                    return arc;
                },
                (Some((_, (order, _))), _) => {
                    // At or after a keyframe (or at the only keyframe): use it directly
                    let arc = Arc::new(self.compute_layout_positions_for_order(
                        container_id,
                        metadata,
                        order,
                        time_ms,
                        overrides,
                    ));
                    self.eval_caches.insert_frame_layout(container_id, time_ms, Arc::clone(&arc));
                    return arc;
                },
                (None, Some((&t, (order, easing)))) => {
                    // Before the first keyframe: interpolate from default_value to first keyframe
                    let t = (time_ms as f32 / t as f32).clamp(0.0, 1.0);
                    let eased_t = apply_easing(t, *easing);

                    let pos1 = self.compute_layout_positions_for_order(
                        container_id,
                        metadata,
                        &track.default_value,
                        time_ms,
                        overrides,
                    );
                    let pos2 = self.compute_layout_positions_for_order(
                        container_id,
                        metadata,
                        order,
                        time_ms,
                        overrides,
                    );

                    let mut result = layout::LayoutPositions::new();
                    for id in track.default_value.iter().chain(order.iter()) {
                        let p1 = pos1.get_by_id(*id).copied().unwrap_or([0.0, 0.0]);
                        let p2 = pos2.get_by_id(*id).copied().unwrap_or([0.0, 0.0]);
                        let pos = p1.interpolate(&p2, eased_t);
                        result.insert_id(*id, pos);
                    }
                    let arc = Arc::new(result);
                    self.eval_caches.insert_frame_layout(container_id, time_ms, Arc::clone(&arc));
                    return arc;
                },
                (None, None) => {
                    // Empty track — should not happen, but fall through
                },
            }
        }

        // No child-order track — delegate to cached per-container layout engine
        let layout_children = self.layout_children_for(container_id);
        let tc = self.text_compiler.borrow();
        let result = self.layout_engine.compute_layout_for_time_with_overrides(
            container_id,
            metadata,
            &layout_children,
            time_ms,
            &self.world,
            overrides,
            Some(&self.font_context),
            tc.highlight_palette.as_ref(),
        );
        self.eval_caches.insert_frame_layout(container_id, time_ms, Arc::clone(&result));
        result
    }

    /// Resolve animated volume envelopes for all audio segments, composing
    /// user-authored `volume` keyframes multiplicatively with declarative
    /// `duck_under` speech-ducking ramps and `fade_in` / `fade_out` ramps.
    pub(crate) fn resolve_audio_volume_envelopes(&mut self) {
        const DUCK_ATTACK_S: f64 = 0.180;
        const DUCK_RELEASE_S: f64 = 0.280;
        const DUCK_BRIDGE_GAP_S: f64 = 0.450;

        let fallback_end_s = self.declared_duration_s.unwrap_or(30.0);
        // Pre-collect segment spans by actor label for fallback ducking when a
        // referenced narration Audio actor has no loaded transcript.
        let actor_spans: Vec<(Option<String>, f64, f64)> = self
            .audio_segments
            .iter()
            .map(|s| {
                let label = s
                    .actor_id
                    .and_then(|id| self.world.tracks.get_label(id))
                    .map(ToOwned::to_owned);
                let end_s = s.duration_s.map_or(fallback_end_s, |d| s.start_time_s + d.max(0.0));
                (label, s.start_time_s.max(0.0), end_s.max(s.start_time_s.max(0.0)))
            })
            .collect();

        for seg in &mut self.audio_segments {
            let t_start_s = seg.start_time_s.max(0.0);
            let t_start_ms = (t_start_s * 1000.0).round() as u64;
            let dur_s = seg.duration_s.unwrap_or((fallback_end_s - t_start_s).max(0.0));
            let t_end_s = t_start_s + dur_s.max(0.0);
            let t_end_ms = (t_end_s * 1000.0).round() as u64;

            let vol_track = seg
                .actor_id
                .and_then(|id| self.world.geometry(id).extras())
                .and_then(|e| e.volume.as_ref())
                .filter(|track| !track.keyframes.is_empty());

            let duck_intervals = seg
                .duck_under
                .as_deref()
                .map(|target| {
                    collect_duck_intervals(&self.world, &actor_spans, target, DUCK_BRIDGE_GAP_S)
                })
                .unwrap_or_default();

            let has_fades = seg.fade_in_s > 1e-6 || seg.fade_out_s > 1e-6;
            let has_duck = !duck_intervals.is_empty() && seg.duck_gain < 0.9999;
            if vol_track.is_none() && !has_fades && !has_duck {
                continue;
            }

            let mut times: Vec<f64> = vec![t_start_s, t_end_s];
            if let Some(track) = vol_track {
                for (time_ms, _) in track.keyframes() {
                    times.push(*time_ms as f64 / 1000.0);
                }
            }
            if seg.fade_in_s > 1e-6 {
                times.push((t_start_s + seg.fade_in_s).min(t_end_s));
            }
            if seg.fade_out_s > 1e-6 {
                times.push((t_end_s - seg.fade_out_s).max(t_start_s));
            }
            if has_duck {
                for &(s0, s1) in &duck_intervals {
                    for t in [(s0 - DUCK_ATTACK_S).max(0.0), s0, s1, s1 + DUCK_RELEASE_S] {
                        if t >= t_start_s - 1e-4 && t <= t_end_s + 1e-4 {
                            times.push(t.clamp(t_start_s, t_end_s));
                        }
                    }
                }
            }

            times.sort_by(f64::total_cmp);
            times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

            let base_vol = vol_track.map_or(seg.volume, |t| t.evaluate(t_start_ms));
            let duck_gain = seg.duck_gain.clamp(0.0, 1.0);
            let mut envelope = Vec::with_capacity(times.len());
            for t_s in times {
                let authored = if let Some(track) = vol_track {
                    let t_ms = (t_s.max(0.0) * 1000.0).round() as u64;
                    track.evaluate(t_ms.clamp(0, t_end_ms.max(t_ms)))
                } else {
                    base_vol
                };
                let fade = eval_fade_gain(t_s, t_start_s, t_end_s, seg.fade_in_s, seg.fade_out_s);
                let duck = if has_duck {
                    eval_duck_gain(t_s, &duck_intervals, duck_gain, DUCK_ATTACK_S, DUCK_RELEASE_S)
                } else {
                    1.0
                };
                envelope.push((t_s, (authored * fade * duck).clamp(0.0, 1.0)));
            }
            // Envelope points carry absolute gain (authored * fade * duck), so keep
            // seg.volume at 1.0 to match both GUI `volume_at` and FFmpeg `volume_envelope`.
            seg.volume = 1.0;
            seg.volume_envelope = Some(envelope);
        }
    }
}

/// Collect merged speech intervals `[start_s, end_s]` for `target` from its
/// transcript (if loaded) or its scheduled `AudioSegment` span, bridging gaps
/// shorter than `bridge_gap_s` so ducking does not pump between rapid sentences.
fn collect_duck_intervals(
    world: &World,
    actor_spans: &[(Option<String>, f64, f64)],
    target: &str,
    bridge_gap_s: f64,
) -> Vec<(f64, f64)> {
    let mut intervals: Vec<(f64, f64)> = Vec::new();
    if let Some(id) = world.get_id(target)
        && let Some(comp) = world.transcript.get(id)
        && !comp.0.segments.is_empty()
    {
        let base_offset_s = actor_spans
            .iter()
            .find(|(lbl, _, _)| lbl.as_deref() == Some(target))
            .map_or(0.0, |(_, s, _)| *s);
        for seg in &comp.0.segments {
            if seg.end_s > seg.start_s {
                intervals.push((base_offset_s + seg.start_s, base_offset_s + seg.end_s));
            }
        }
    }
    if intervals.is_empty() {
        for (lbl, start_s, end_s) in actor_spans {
            if lbl.as_deref() == Some(target) && end_s > start_s {
                intervals.push((*start_s, *end_s));
            }
        }
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(intervals.len());
    for (s0, s1) in intervals {
        if let Some(last) = merged.last_mut()
            && s0 <= last.1 + bridge_gap_s
        {
            last.1 = last.1.max(s1);
        } else {
            merged.push((s0, s1));
        }
    }
    merged
}

fn eval_fade_gain(t_s: f64, start_s: f64, end_s: f64, fade_in_s: f64, fade_out_s: f64) -> f32 {
    let mut gain = 1.0f64;
    if fade_in_s > 1e-6 {
        gain = gain.min(((t_s - start_s) / fade_in_s).clamp(0.0, 1.0));
    }
    if fade_out_s > 1e-6 {
        gain = gain.min(((end_s - t_s) / fade_out_s).clamp(0.0, 1.0));
    }
    gain as f32
}

fn eval_duck_gain(
    t_s: f64,
    intervals: &[(f64, f64)],
    duck_gain: f32,
    attack_s: f64,
    release_s: f64,
) -> f32 {
    let mut gain = 1.0f64;
    let target = f64::from(duck_gain);
    for &(s0, s1) in intervals {
        let local = if t_s >= s0 && t_s <= s1 {
            target
        } else if t_s >= s0 - attack_s && t_s < s0 {
            let u = ((t_s - (s0 - attack_s)) / attack_s).clamp(0.0, 1.0);
            1.0 + (target - 1.0) * u
        } else if t_s > s1 && t_s <= s1 + release_s {
            let u = ((t_s - s1) / release_s).clamp(0.0, 1.0);
            target + (1.0 - target) * u
        } else {
            1.0
        };
        gain = gain.min(local);
    }
    gain as f32
}
