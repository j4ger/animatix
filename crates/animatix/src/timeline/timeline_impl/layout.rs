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

    /// Computes layout positions for a container using a specific child order.
    fn compute_layout_positions_for_order(
        &self,
        container_id: EntityId,
        metadata: &ContainerMetadata,
        order: &[EntityId],
        time_ms: u64,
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
                let half_size = geometry.layout_size_get(time_ms)?;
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
                    );
                    let pos2 = self.compute_layout_positions_for_order(
                        container_id,
                        metadata,
                        order2,
                        time_ms,
                    );

                    let mut result = layout::LayoutPositions::new();
                    for id in order1.iter().chain(order2.iter()) {
                        let p1 = pos1.get_by_id(*id).copied().unwrap_or([0.0, 0.0]);
                        let p2 = pos2.get_by_id(*id).copied().unwrap_or([0.0, 0.0]);
                        let pos = p1.interpolate(&p2, eased_t);
                        result.insert_id(*id, pos);
                    }
                    return Arc::new(result);
                },
                (Some((_, (order, _))), _) => {
                    // At or after a keyframe (or at the only keyframe): use it directly
                    return Arc::new(self.compute_layout_positions_for_order(
                        container_id,
                        metadata,
                        order,
                        time_ms,
                    ));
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
                    );
                    let pos2 = self.compute_layout_positions_for_order(
                        container_id,
                        metadata,
                        order,
                        time_ms,
                    );

                    let mut result = layout::LayoutPositions::new();
                    for id in track.default_value.iter().chain(order.iter()) {
                        let p1 = pos1.get_by_id(*id).copied().unwrap_or([0.0, 0.0]);
                        let p2 = pos2.get_by_id(*id).copied().unwrap_or([0.0, 0.0]);
                        let pos = p1.interpolate(&p2, eased_t);
                        result.insert_id(*id, pos);
                    }
                    return Arc::new(result);
                },
                (None, None) => {
                    // Empty track — should not happen, but fall through
                },
            }
        }

        // No child-order track — delegate to static layout
        let layout_children = self.layout_children_for(container_id);
        self.layout_engine.compute_layout_for_time(
            container_id,
            metadata,
            &layout_children,
            time_ms,
            &self.world,
        )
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
