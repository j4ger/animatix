//! Carry-bag injection into a successor scene (`Timeline::inject_carry_bag`).

use super::*;

/// Insert a carry snapshot and rebuild its hierarchy through
/// [`crate::timeline::World`]; the saved track has no links.
/// For root entries, convert layout-managed/container-relative position
/// to the source world position. Child entries are linked by their caller.
fn inject_entry(
    dest: &mut Timeline,
    label: &str,
    entry: &CarryEntry,
    is_root: bool,
    source_timeline: &Timeline,
    source_duration_ms: u64,
    dims: [f64; 2],
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut geometry = entry.geometry.clone();

    if is_root {
        reroot_carried_geometry(&mut geometry, label, source_timeline, source_duration_ms, dims);
    }

    // Insert children first; links live in World, not the snapshot.
    for (child_label, child_entry) in &entry.children {
        inject_entry(
            dest,
            child_label,
            child_entry,
            false, // children are not re-rooted
            source_timeline,
            source_duration_ms,
            dims,
            diagnostics,
        );
    }

    restore_carried_entity(dest, label, entry, &geometry, is_root, source_timeline);
    if let Some(source_id) = source_timeline.world.get_id(label)
        && source_timeline
            .world
            .plot_payload(source_id)
            .is_some_and(|plot| plot.bar_captions.is_some())
        && let Some(plot) = entry.payload.as_plot()
        && let Some(layout) = &plot.bar_layout
    {
        for (i, ((key, _), anchor)) in plot
            .bar_data
            .iter()
            .zip(layout.caption_anchors(plot.bar_data.len()))
            .enumerate()
        {
            let child = format!("{label}_bar_label_{i}");
            dest.spawn_plot_label(label, &child, anchor, key.clone(), 0.0, diagnostics);
        }
    }
    carry_auxiliary_state(dest, label, entry, source_timeline);
    dest.rebuild_carried_counter(label);
}

/// Resolve a root entry's layout-managed or container-relative position binding
/// from the source timeline and rewrite it to `Absolute`.
fn reroot_carried_geometry(
    geometry: &mut crate::timeline::animation_track::GeometryTracks,
    label: &str,
    source_timeline: &Timeline,
    source_duration_ms: u64,
    dims: [f64; 2],
) {
    let placement_mode = geometry
        .placement_mode
        .as_ref()
        .map(|pt| pt.evaluate(0))
        .unwrap_or(PlacementMode::Manual);

    let binding = geometry
        .position_binding
        .as_ref()
        .map(|pt| pt.evaluate(0))
        .unwrap_or(PositionBinding::Absolute);

    let parent_percent = matches!(
        binding,
        PositionBinding::ScenePercent { .. } | PositionBinding::AxisPercent { .. }
    ) && source_timeline.world.get_id(label).is_some_and(|id| {
        source_timeline.parent_percent_basis(id, source_duration_ms) != [None, None]
    });
    let needs_reroot = placement_mode == PlacementMode::LayoutManaged
        || matches!(
            binding,
            PositionBinding::ContainerDefault { .. } | PositionBinding::ContainerPercent { .. }
        )
        || parent_percent;

    if needs_reroot {
        let scene_dims = SceneDimensions {
            width: dims[0] as u32,
            height: dims[1] as u32,
        };
        if let Some(world_affine) =
            source_timeline.actor_world_affine(label, source_duration_ms, scene_dims)
        {
            let t = world_affine.translation();
            let world_pos = [t.x as f32, t.y as f32];

            let pos_track = geometry.position.ensure([0.0, 0.0]);
            pos_track.keyframes.clear();
            pos_track.add_keyframe(0, world_pos, Easing::Linear);

            let bind_track = geometry.position_binding.ensure(PositionBinding::Absolute);
            bind_track.keyframes.clear();
            bind_track.add_keyframe(0, PositionBinding::Absolute, Easing::Linear);

            let mode_track = geometry.placement_mode.ensure(PlacementMode::Manual);
            mode_track.keyframes.clear();
            mode_track.add_keyframe(0, PlacementMode::Manual, Easing::Linear);
        }
    }
}

/// (Re-)create the entity from the snapshot's per-tier data and relink its
/// children.
fn restore_carried_entity(
    dest: &mut Timeline,
    label: &str,
    entry: &CarryEntry,
    geometry: &crate::timeline::animation_track::GeometryTracks,
    is_root: bool,
    source_timeline: &Timeline,
) {
    // `spawn_replacing` retains the ID and resets components. Use one
    // `world_mut()` borrow to preserve the invalidation funnel (docs/ecs.md §2.1).
    let world = dest.world_mut();
    let id = world.spawn_replacing(label, &entry.actor_type);
    // Restore primitive identity after the spawn resets it, so caps/plans resolve.
    world.set_identity(id, &entry.actor_type);
    if let Some(caps) = entry.caps {
        world.set_caps(id, caps);
    }
    world.meta_mut(id).first_seen_ms = 0;
    world.set_payload(id, entry.payload.clone());
    let caps = world.caps(id);
    if caps.is_shape
        || caps.shape.is_some()
        || caps.connector
        || caps.callout
        || entry.shape.has_any_keyframes()
        || entry.shape.shape_type.is_some()
    {
        world.shape.insert(id, entry.shape.clone());
    }
    if caps.text.is_some()
        || caps.text_paths
        || entry.text.has_any_keyframes()
        || entry.text.text_content.is_some()
    {
        world.text.insert(id, entry.text.clone());
    }
    if !entry.highlight.terms.is_empty()
        || entry.highlight.has_any_keyframes()
        || entry.highlight.highlight_color.is_some()
        || entry.highlight.highlight_opacity.is_some()
    {
        world.highlight.insert(id, entry.highlight.clone());
    }
    if !entry.property_plan.is_empty() {
        *world.property_plan_mut(id) = entry.property_plan.clone();
    }
    *world.geometry.get_mut(id) = geometry.clone();
    *world.style.get_mut(id) = entry.style.clone();
    if let Some(effects) = entry.effects.clone() {
        world.effects.insert(id, effects);
    }
    if let Some(bounds) = entry.local_bounds {
        world.set_local_bounds(id, bounds);
    }

    // `adopt` already re-rooted it; use the same declaration-order helper.
    if is_root {
        world.set_parent_label(label, None);
    }

    for child_label in entry.children.keys() {
        if let Some(child_id) = world.get_id(child_label) {
            world.link(id, child_id);
        }
    }

    // Restore legend participation after spawn clears the component. Otherwise
    // carried actors vanish from the destination legend; its entries are rebuilt.
    if let Some(source_id) = source_timeline.world.get_id(label) {
        if let Some(legend) = source_timeline.world.legend(source_id) {
            world.ensure_legend(id).clone_from(legend);
        }
        if let Some(span) = source_timeline.world.decl_span(source_id) {
            world.set_decl_span(id, *span);
        }
        if let Some(prov) = source_timeline.world.provenance(source_id) {
            world.set_provenance(id, prov.clone());
        }
        world
            .hierarchy_mut(id)
            .reparented_at
            .clone_from(&source_timeline.world.hierarchy(source_id).reparented_at);
    }

    // Restore meta flags after the spawn reset them.
    if let Some(meta) = entry.meta {
        let entity_meta = world.meta_mut(id);
        entity_meta.visible = meta.visible;
        entity_meta.camera_follow = meta.camera_follow;
        entity_meta.parallax = meta.parallax;
        entity_meta.hidden_by_default = meta.hidden_by_default;
    }

    // Completed reorder contains source-local IDs; remap through carried labels
    // and drop absent children, as layout admission does.
    if let Some(carried) = &entry.child_order {
        remap_carried_child_order(world, id, carried);
    }
}

/// Remap a carried child-order track's labels to this scene's entities.
fn remap_carried_child_order(
    world: &mut crate::timeline::World,
    id: EntityId,
    carried: &CarriedChildOrder,
) {
    let resolve = |labels: &[String]| -> Vec<EntityId> {
        labels.iter().filter_map(|l| world.get_id(l)).collect()
    };
    let mut track = PropertyTrack::new(resolve(&carried.default_order));
    for (time, labels, easing) in &carried.keyframes {
        track.add_keyframe(*time, resolve(labels), *easing);
    }
    world.child_order.insert(id, ChildOrderComponent { track });
}

/// Remap carried `PositionBinding::RelativeTo` entity IDs to the destination
/// world via their recorded target labels, or bake to `Absolute` when the
/// target actor was not carried into the successor scene.
fn remap_carried_relative_bindings(
    dest: &mut Timeline,
    entries: &BTreeMap<String, CarryEntry>,
    source_timeline: &Timeline,
    source_duration_ms: u64,
    dims: [f64; 2],
) {
    let scene_dims = SceneDimensions {
        width: dims[0] as u32,
        height: dims[1] as u32,
    };
    for (label, entry) in entries {
        remap_carried_relative_bindings(
            dest,
            &entry.children,
            source_timeline,
            source_duration_ms,
            dims,
        );
        let Some(target_label) = entry.relative_position_target.as_deref() else {
            continue;
        };
        let Some(id) = dest.world.get_id(label) else {
            continue;
        };
        if let Some(new_target) = dest.world.get_id(target_label) {
            if let Some(track) = dest.world_mut().geometry_mut(id).position_binding.as_mut() {
                if let PositionBinding::RelativeTo { target, .. } = &mut track.default_value {
                    *target = new_target;
                }
                for entry in track.keyframes.as_mut_slice() {
                    if let PositionBinding::RelativeTo { target, .. } = &mut entry.payload.0 {
                        *target = new_target;
                    }
                }
            }
        } else {
            let mut baked_pos = [0.0f32, 0.0f32];
            if let Some(world_affine) =
                source_timeline.actor_world_affine(label, source_duration_ms, scene_dims)
            {
                let mut pt =
                    kurbo::Point::new(world_affine.translation().x, world_affine.translation().y);
                if let Some(parent_id) = dest.world.hierarchy(id).parent
                    && let Some(parent_label) = dest.world.label(parent_id)
                    && let Some(parent_affine) = source_timeline.actor_world_affine(
                        parent_label,
                        source_duration_ms,
                        scene_dims,
                    )
                    && parent_affine.determinant().abs() > 1e-12
                {
                    pt = parent_affine.inverse() * pt;
                }
                baked_pos = [pt.x as f32, pt.y as f32];
            }
            let geometry = dest.world_mut().geometry_mut(id);
            let pos_track = geometry.position.ensure([0.0, 0.0]);
            pos_track.keyframes.clear();
            pos_track.add_keyframe(0, baked_pos, Easing::Linear);

            let bind_track = geometry.position_binding.ensure(PositionBinding::Absolute);
            bind_track.keyframes.clear();
            bind_track.add_keyframe(0, PositionBinding::Absolute, Easing::Linear);

            let mode_track = geometry.placement_mode.ensure(PlacementMode::Manual);
            mode_track.keyframes.clear();
            mode_track.add_keyframe(0, PlacementMode::Manual, Easing::Linear);
        }
    }
}

/// Carry the entity-level side data that lives outside `World` components.
fn carry_auxiliary_state(
    dest: &mut Timeline,
    label: &str,
    entry: &CarryEntry,
    source_timeline: &Timeline,
) {
    // Keep chain persistence active without a new declaration.
    dest.set_persistence_flag(label, entry.persistent);

    if let Some(slot) = entry.auto_color_slot {
        dest.set_auto_color_slot(label, slot);
        // Advance the destination allocator past the carried slot.
        if slot >= dest.next_auto_color_index {
            dest.next_auto_color_index = slot + 1;
        }
    }

    // Keep carried Audio/Captions word timings.
    if let Some(transcript) = &entry.transcript {
        dest.set_transcript(label, transcript.clone());
    }

    // Keep the Graph domain for hosted children; domain values need no ID remap.
    if let Some(frame) = &entry.coordinate_frame {
        dest.set_coordinate_frame(label, frame.clone());
    }

    // Restore container layout cleared by spawn. Its child order stores source
    // IDs: remap through labels, dropping stale or uncarried children.
    if let Some(metadata) = &entry.container_layout {
        let mut metadata = metadata.clone();
        metadata.child_order = metadata
            .child_order
            .iter()
            .filter_map(|source_id| source_timeline.get_entity_label(*source_id))
            .filter_map(|child_label| dest.get_entity_id(child_label))
            .collect();
        dest.set_container_layout(label, metadata);
    }

    // Restore build-phase face tracking for carried Box3D/Cylinder solids.
    if let Some(role) = entry.geometry.projection.as_deref().and_then(|g| g.face_role()) {
        let solids = dest
            .env
            .spatial_face_solids
            .get_or_insert_with(|| std::sync::Arc::new(std::collections::HashMap::new()));
        std::sync::Arc::make_mut(solids).insert(label.to_string(), role);
        if let Some(id) = dest.world.get_id(label)
            && role
                .face_slots()
                .iter()
                .any(|slot| dest.world.get_id(&format!("{label}.faces.{slot}")).is_some())
            && !dest.declared_face_hosts.contains(&id)
        {
            dest.declared_face_hosts.push(id);
        }
    }
}

impl Timeline {
    /// Inject carry before the build walk (see [`Timeline::build_with_options`])
    /// so statements can address carried actors.
    ///
    /// Sample `source_timeline` at `source_duration_ms` to resolve formerly managed
    /// roots. `dims` supplies pixel width/height for percentages and anchors.
    pub fn inject_carry_bag(
        &mut self,
        carry: &CarryBag,
        source_timeline: &Timeline,
        source_duration_ms: u64,
        dims: [f64; 2],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for (label, entry) in &carry.entries {
            inject_entry(
                self,
                label,
                entry,
                true, // top-level entries are re-rooted
                source_timeline,
                source_duration_ms,
                dims,
                diagnostics,
            );
        }
        remap_carried_relative_bindings(
            self,
            &carry.entries,
            source_timeline,
            source_duration_ms,
            dims,
        );
        // Seed the camera at zero so later authored writes take over. Skip identity
        // axes to keep empty carry off the per-frame camera path.
        if let Some(camera) = carry.camera {
            self.camera.seed_from(camera.pan, camera.zoom, camera.spin, 0);
            // Keep the camera sticky across scenes until `remove camera`.
            self.set_persistence_flag(crate::timeline::camera::CAMERA_TARGET, true);
        }
    }
}
