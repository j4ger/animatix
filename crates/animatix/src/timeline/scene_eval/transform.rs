//! Node transform and world-space resolution.

use super::*;
use crate::timeline::property_engine::{
    effective_f32_resolved, effective_half_size_resolved, effective_transform,
};

struct SampledTransformInputs {
    rotation: f64,
    scale: f64,
    scale_x: f64,
    scale_y: f64,
    opacity: f32,
    half_size: [f32; 2],
    custom_transform: Option<[f32; 6]>,
    rotate_x: f64,
    rotate_y: f64,
    elevation: f64,
}

impl Timeline {
    /// [`Self::evaluate_node_transform`] behind the two-tier transform cache.
    ///
    /// `Timed` entries serve repeated evaluation of the same (time, parent
    /// transform) instant. Entities with no keyframes anywhere
    /// (`is_transform_static`) have time-invariant transform inputs of their
    /// own, so their entry keys on parent state + layout position instead of
    /// time — playback reuses it across frames and skips the per-node
    /// property sampling. Node overrides bypass the cache entirely (they are
    /// per-frame modifier output and must always win).
    pub(crate) fn cached_node_transform(
        &self,
        id: EntityId,
        time_ms: u64,
        parent_opacity: f32,
        parent_transform: kurbo::Affine,
        scene_dimensions: SceneDimensions,
        layout_pos: Option<[f32; 2]>,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> NodeTransform {
        let data_coord_parent_changed = self.world.hierarchy(id).parent.is_some_and(|parent| {
            self.world.coordinate_frame(parent).is_some()
                && overrides.has_entity(&self.world, parent)
                && (crate::timeline::property_registry::property_id("coord")
                    .is_some_and(|prop_id| self.world.property_plan(id).get(prop_id).is_some())
                    || crate::timeline::property_registry::property_id("child_coord").is_some_and(
                        |prop_id| self.world.property_plan(parent).get(prop_id).is_some(),
                    )
                    || overrides
                        .get_by_id(&self.world, parent)
                        .is_some_and(|ov| ov.contains_key("child_coord")))
        });
        let changed = !overrides.is_empty()
            && (overrides.has_entity(&self.world, id)
                || self.world.geometry(id).projection.is_some()
                || self.has_relative_position_binding(id)
                || data_coord_parent_changed);
        let parent_coeffs = parent_transform.as_coeffs();
        let hit = if changed {
            None
        } else {
            let idx = id.index();
            self.eval_caches.transform_cache.borrow().get(idx).copied().flatten().and_then(
                |entry| match entry {
                    TransformCacheEntry::Timed(cached_time, cached_parent, cached) => {
                        (cached_time == time_ms && cached_parent == parent_coeffs).then_some(cached)
                    },
                    TransformCacheEntry::Static(
                        cached_parent,
                        cached_opacity,
                        cached_layout,
                        cached,
                    ) => (cached_parent == parent_coeffs
                        && cached_opacity == parent_opacity
                        && cached_layout == layout_pos)
                        .then_some(cached),
                },
            )
        };
        if let Some(transform) = hit {
            return transform;
        }
        let t = self.evaluate_node_transform(
            id,
            time_ms,
            parent_opacity,
            parent_transform,
            scene_dimensions,
            layout_pos,
            overrides,
        );
        if !changed {
            let entry = if self.is_transform_static(id) {
                TransformCacheEntry::Static(parent_coeffs, parent_opacity, layout_pos, t)
            } else {
                TransformCacheEntry::Timed(time_ms, parent_coeffs, t)
            };
            let mut cache = self.eval_caches.transform_cache.borrow_mut();
            let idx = id.index();
            if idx >= cache.len() {
                cache.resize(idx + 1, None);
            }
            cache[idx] = Some(entry);
        }
        t
    }

    fn resolve_child_data_coord_position(
        &self,
        id: EntityId,
        raw_position: [f32; 2],
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> [f32; 2] {
        let Some(parent_id) = self.world.hierarchy(id).parent else {
            return raw_position;
        };
        let Some(frame) = self.world.coordinate_frame(parent_id) else {
            return raw_position;
        };
        let child_has_explicit_coord = crate::timeline::property_registry::property_id("coord")
            .is_some_and(|prop_id| self.world.property_plan(id).get(prop_id).is_some());
        let uses_data = if let Some(Value::Str(mode)) =
            overrides.get_by_id(&self.world, id).and_then(|ov| ov.get("coord"))
        {
            mode == "data"
        } else if child_has_explicit_coord {
            self.world.property_plan(id).sample_cow_str(
                const { animatix_core::property::const_descriptor_id("coord") },
                time_ms,
                "local",
            ) == "data"
        } else if self.world.caps(id).plot_geometry {
            false
        } else if let Some(Value::Str(mode)) =
            overrides.get_by_id(&self.world, parent_id).and_then(|ov| ov.get("child_coord"))
        {
            mode == "data"
        } else {
            self.world.property_plan(parent_id).sample_cow_str(
                const { animatix_core::property::const_descriptor_id("child_coord") },
                time_ms,
                "local",
            ) == "data"
        };
        if !uses_data {
            return raw_position;
        }
        let parent_size = self.world.geometry(parent_id).size.get(time_ms, [0.0, 0.0]);
        frame.map_data_to_screen(parent_size, [raw_position[0] as f64, raw_position[1] as f64])
    }

    /// Evaluate position, size, and transform for a node directly from the SoA
    /// `geometry` and `style` stores (falling back to `PropertyPlan`-aware
    /// reads only for entities that actually carry a custom `PropertyPlan`).
    ///
    /// `overrides` — when set (from an `always` modifier), overrides for
    /// spatial properties (`at`/`position`, `shift`, `pivot`, `rotation`,
    /// `scale`, `opacity`, `size`/`extent`/`radius*`, `transform`, `elevation`)
    /// take precedence over the track's keyframed values.
    pub(crate) fn evaluate_node_transform(
        &self,
        id: EntityId,
        time_ms: u64,
        parent_opacity: f32,
        parent_transform: kurbo::Affine,
        scene_dimensions: SceneDimensions,
        layout_position: Option<[f32; 2]>,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> NodeTransform {
        let geo = self.world.geometry(id);
        let hot = crate::timeline::modifiers::hot_property_ids();
        let node_overrides = overrides
            .get_by_id(&self.world, id)
            .filter(|ov| ov.has_any_mask(hot.transform_mask));

        let override_position: Option<[f32; 2]> = node_overrides
            .and_then(|ov| {
                ov.get_by_id(hot.at, "at").or_else(|| ov.get_by_id(hot.position, "position"))
            })
            .and_then(|v| match v {
                Value::Vec2(pos) => Some([pos[0] as f32, pos[1] as f32]),
                _ => None,
            });

        let raw_position = if let Some(ov_pos) = override_position {
            ov_pos
        } else if let Some(layout_pos) = layout_position
            && geo.placement_mode.get(time_ms, PlacementMode::LayoutManaged)
                == PlacementMode::LayoutManaged
        {
            layout_pos
        } else {
            geo.position.get(time_ms, [0.0, 0.0])
        };

        let base_position =
            self.resolve_child_data_coord_position(id, raw_position, time_ms, overrides);

        let motion_offset = if let Some(Value::Vec2(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.shift, "shift"))
        {
            [v[0] as f32, v[1] as f32]
        } else {
            geo.motion_offset.get(time_ms, [0.0, 0.0])
        };

        let mut inputs = if !self.world.has_custom_property_plan(id) {
            self.sample_transform_inputs_soa(id, geo, time_ms, node_overrides)
        } else {
            self.sample_transform_inputs_with_plan(id, time_ms, node_overrides)
        };

        let base_position = if self.world.along_paths.get(id).is_some() {
            let progress_ov =
                node_overrides.and_then(|ov| ov.get("progress")).and_then(|v| match v {
                    Value::Num(n) => Some(*n),
                    _ => None, // Non-numeric override ignored.
                });
            if let Some((pt, angle_deg, orient)) = self.eval_along_path(id, time_ms, progress_ov) {
                if orient {
                    inputs.rotation += angle_deg.to_radians();
                }
                [pt[0] as f32, pt[1] as f32]
            } else {
                base_position
            }
        } else {
            base_position
        };

        let sx = inputs.scale * inputs.scale_x;
        let sy = inputs.scale * inputs.scale_y;
        let scale_affine = if sx == sy {
            kurbo::Affine::scale(sx)
        } else {
            kurbo::Affine::scale_non_uniform(sx, sy)
        };
        let has_projection = geo.projection.is_some();
        let raw_linear = if !has_projection
            && inputs.custom_transform.is_none()
            && inputs.rotate_x == 0.0
            && inputs.rotate_y == 0.0
        {
            if inputs.rotation == 0.0 && sx == 1.0 && sy == 1.0 {
                kurbo::Affine::IDENTITY
            } else {
                kurbo::Affine::rotate(inputs.rotation) * scale_affine
            }
        } else {
            let base_affine = match inputs.custom_transform {
                Some(t) => kurbo::Affine::new([
                    t[0] as f64,
                    t[1] as f64,
                    t[2] as f64,
                    t[3] as f64,
                    t[4] as f64,
                    t[5] as f64,
                ]),
                None => kurbo::Affine::IDENTITY,
            };
            let transform_affine = if has_projection {
                self.spatial_local_affine(id, time_ms, overrides)
                    .unwrap_or(kurbo::Affine::IDENTITY)
                    * base_affine
            } else {
                base_affine
            };
            let tilt_affine = if inputs.rotate_x != 0.0 || inputs.rotate_y != 0.0 {
                kurbo::Affine::new([
                    inputs.rotate_y.cos(),
                    inputs.rotate_x.sin() * inputs.rotate_y.sin(),
                    0.0,
                    inputs.rotate_x.cos(),
                    0.0,
                    0.0,
                ])
            } else {
                kurbo::Affine::IDENTITY
            };
            transform_affine * tilt_affine * kurbo::Affine::rotate(inputs.rotation) * scale_affine
        };

        let pivot = if let Some(Value::Vec2(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.pivot, "pivot"))
        {
            [v[0] as f32, v[1] as f32]
        } else {
            geo.extras().map_or([0.0, 0.0], |e| e.pivot.get(time_ms, [0.0, 0.0]))
        };
        let own_linear = if pivot != [0.0, 0.0] {
            kurbo::Affine::translate((pivot[0] as f64, pivot[1] as f64))
                * raw_linear
                * kurbo::Affine::translate((-pivot[0] as f64, -pivot[1] as f64))
        } else {
            raw_linear
        };

        // When an override position is set, always use Absolute binding so the
        // modifier value is used directly; when no `position_binding` track
        // exists, `PositionBinding::Absolute` is also the unconditional default.
        let position = if override_position.is_some() || geo.position_binding.is_none() {
            base_position
        } else {
            self.resolve_entity_position(
                id,
                base_position,
                time_ms,
                parent_transform,
                own_linear,
                scene_dimensions,
                overrides,
            )
        };

        let local_transform = parent_transform
            * kurbo::Affine::translate((
                position[0] as f64 + motion_offset[0] as f64,
                position[1] as f64 + motion_offset[1] as f64 - inputs.elevation,
            ))
            * own_linear;

        NodeTransform {
            half_size: inputs.half_size,
            opacity: inputs.opacity * parent_opacity,
            scale: inputs.scale,
            local_transform,
        }
    }

    #[inline(always)]
    fn sample_transform_inputs_soa(
        &self,
        id: EntityId,
        geo: &crate::timeline::GeometryTracks,
        time_ms: u64,
        node_overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> SampledTransformInputs {
        let hot = crate::timeline::modifiers::hot_property_ids();
        let style = self.world.style(id);
        let rotation = if let Some(Value::Num(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.rotation, "rotation"))
        {
            f64::from(*v as f32)
        } else {
            f64::from(geo.rotation.get(time_ms, 0.0))
        };
        let scale = if let Some(Value::Num(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.scale, "scale"))
        {
            f64::from(*v as f32)
        } else {
            f64::from(geo.scale.get(time_ms, 1.0))
        };
        let opacity = if let Some(Value::Num(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.opacity, "opacity"))
        {
            *v as f32
        } else {
            style.opacity.get(time_ms, 1.0)
        };
        let track_half = geo.size.get(time_ms, DEFAULT_LAYOUT_HALF_SIZE);
        let half_size = crate::primitives::resolve_half_size(track_half, node_overrides);
        let custom_transform = if let Some(Value::List(items)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.transform, "transform"))
            && items.len() == 6
        {
            let mut t = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
            for (i, item) in items.iter().enumerate() {
                t[i] = item.as_num() as f32;
            }
            Some(t)
        } else {
            geo.transform.as_deref().map(|t| t.evaluate(time_ms))
        };
        let elevation = if let Some(Value::Num(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.elevation, "elevation"))
        {
            f64::from((*v as f32).max(0.0))
        } else {
            0.0
        };
        let scale_x = if let Some(Value::Num(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.scale_x, "scale_x"))
        {
            f64::from(*v as f32)
        } else {
            1.0
        };
        let scale_y = if let Some(Value::Num(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.scale_y, "scale_y"))
        {
            f64::from(*v as f32)
        } else {
            1.0
        };
        SampledTransformInputs {
            rotation,
            scale,
            scale_x,
            scale_y,
            opacity,
            half_size,
            custom_transform,
            rotate_x: 0.0,
            rotate_y: 0.0,
            elevation,
        }
    }

    #[cold]
    fn sample_transform_inputs_with_plan(
        &self,
        id: EntityId,
        time_ms: u64,
        node_overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> SampledTransformInputs {
        let hot = crate::timeline::modifiers::hot_property_ids();
        let reads = crate::timeline::property_registry::transform_property_reads();
        let fields = self.world.fields(id);
        let fields_ref = fields.as_ref();
        let actor_type = self.world.actor_type(id);
        let rotation = f64::from(effective_f32_resolved(
            fields_ref,
            actor_type,
            node_overrides,
            time_ms,
            hot.rotation,
            "rotation",
            reads.rotation,
            0.0,
        ));
        let scale = f64::from(effective_f32_resolved(
            fields_ref,
            actor_type,
            node_overrides,
            time_ms,
            hot.scale,
            "scale",
            reads.scale,
            1.0,
        ));
        let opacity = effective_f32_resolved(
            fields_ref,
            actor_type,
            node_overrides,
            time_ms,
            hot.opacity,
            "opacity",
            reads.opacity,
            1.0,
        );
        let half_size = effective_half_size_resolved(
            fields_ref,
            actor_type,
            node_overrides,
            time_ms,
            reads.size,
            DEFAULT_LAYOUT_HALF_SIZE,
        );
        let t = effective_transform(
            fields_ref,
            actor_type,
            node_overrides,
            time_ms,
            hot.transform,
            "transform",
            reads.transform,
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        );
        let custom_transform = (t != [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]).then_some(t);
        let (rotate_x, rotate_y, _plan_elev) = self.world.sample_plan_3d(id, time_ms);
        let elevation = f64::from(
            effective_f32_resolved(
                fields_ref,
                actor_type,
                node_overrides,
                time_ms,
                hot.elevation,
                "elevation",
                reads.elevation,
                0.0,
            )
            .max(0.0),
        );
        let (plan_sx, plan_sy) = self.world.sample_plan_scale_xy(id, time_ms);
        let scale_x = if let Some(Value::Num(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.scale_x, "scale_x"))
        {
            f64::from(*v as f32)
        } else {
            plan_sx
        };
        let scale_y = if let Some(Value::Num(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.scale_y, "scale_y"))
        {
            f64::from(*v as f32)
        } else {
            plan_sy
        };
        SampledTransformInputs {
            rotation,
            scale,
            scale_x,
            scale_y,
            opacity,
            half_size,
            custom_transform,
            rotate_x,
            rotate_y,
            elevation,
        }
    }

    /// Add debug bounds and hit regions for a node.
    pub(crate) fn add_node_debug_overlays(
        &self,
        svg_paths: &[VelloPath],
        half_size: [f32; 2],
        local_transform: &kurbo::Affine,
        scene: &mut crate::scene::Scene,
        vector_paths: &[VelloPath],
        text_paths: &[TextPath],
        has_image: bool,
    ) -> Option<kurbo::Rect> {
        let local_bounds =
            node_local_bounds(vector_paths, text_paths, svg_paths, has_image.then_some(half_size));

        if let Some(bounds) = local_bounds {
            let stroke = kurbo::Stroke::new(1.25);
            let debug_color = peniko::Color::from_rgba8(255, 214, 102, 220);
            scene.stroke_rect(&stroke, *local_transform, debug_color, None, bounds);
        }

        local_bounds
    }

    /// Return the parent container's 2D `[Option<width>, Option<height>]` when
    /// `id`'s percentage coordinates normalize against a sized parent container
    /// rather than the whole scene.
    pub(crate) fn parent_percent_basis(&self, id: EntityId, time_ms: u64) -> [Option<f32>; 2] {
        let Some(parent_id) = self.world.hierarchy(id).parent else {
            return [None, None];
        };
        let parent_role = self.world.spatial_role(parent_id);
        if parent_role == animatix_core::spatial::SpatialRole::Space || parent_role.model_only() {
            return [None, None];
        }
        let parent_geom = self.world.geometry(parent_id);
        let has_box = parent_geom.size_spec.is_some()
            || self.world.container_layout.get(parent_id).is_some()
            || self.world.caps(parent_id).is_shape;
        if !has_box {
            return [None, None];
        }
        let half = parent_geom
            .layout_size_get(time_ms)
            .unwrap_or_else(|| parent_geom.size.get(time_ms, [0.0, 0.0]));
        [
            (half[0] > 0.0).then_some(half[0] * 2.0),
            (half[1] > 0.0).then_some(half[1] * 2.0),
        ]
    }
}

impl Timeline {
    /// Resolve the world-space affine transform of an actor at a given time.
    ///
    /// Delegates to [`Timeline::actor_world_affine`] which walks the scene
    /// graph from root to `label` accumulating transforms.
    pub fn resolve_actor_world_transform(
        &self,
        label: &str,
        time_ms: u64,
        dims: [f64; 2],
    ) -> Option<kurbo::Affine> {
        self.actor_world_affine(
            label,
            time_ms,
            SceneDimensions {
                width: dims[0] as u32,
                height: dims[1] as u32,
            },
        )
    }

    /// Resolve the world-space position `[x, y]` of an actor at a given time.
    ///
    /// Extracts the translation component of the world-space affine transform
    /// returned by `resolve_actor_world_transform`.
    ///
    /// Returns `None` if the actor is not present in this timeline.
    pub fn resolve_actor_world_position(
        &self,
        label: &str,
        time_ms: u64,
        dims: [f64; 2],
    ) -> Option<[f32; 2]> {
        let affine = self.resolve_actor_world_transform(label, time_ms, dims)?;
        let t = affine.translation();
        Some([t.x as f32, t.y as f32])
    }

    /// Extract all text glyph paths from every track in the timeline.
    pub fn extract_all_glyphs(&self) -> Vec<TextPath> {
        let mut glyphs = Vec::new();
        for (_, id) in self.world.tracks.iter() {
            if let Some(text) = self.world.text(id) {
                if let Some(text_paths) = text.text_paths.as_ref() {
                    for (paths, _) in text_paths.keyframes.values() {
                        for glyph in paths {
                            glyphs.push(glyph.clone());
                        }
                    }
                    for glyph in &text_paths.default_value {
                        glyphs.push(glyph.clone());
                    }
                } else if let Some(static_paths) = text.static_paths.as_ref() {
                    glyphs.extend(static_paths.iter().cloned());
                }
            }
        }
        glyphs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::BuildOptions;

    fn build_amx(source: &str) -> Timeline {
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let report = Timeline::build_with_options(
            &ast.unwrap(),
            &Default::default(),
            BuildOptions::default(),
        );
        assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
        report.output
    }

    fn reference_evaluate_node_transform(
        timeline: &Timeline,
        id: EntityId,
        time_ms: u64,
        parent_opacity: f32,
        parent_transform: kurbo::Affine,
        scene_dimensions: SceneDimensions,
        layout_position: Option<[f32; 2]>,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> NodeTransform {
        let hot = crate::timeline::modifiers::hot_property_ids();
        let node_overrides = overrides
            .get_by_id(&timeline.world, id)
            .filter(|ov| ov.has_any_mask(hot.transform_mask));
        let override_position: Option<[f32; 2]> = node_overrides
            .and_then(|ov| {
                ov.get_by_id(hot.at, "at").or_else(|| ov.get_by_id(hot.position, "position"))
            })
            .and_then(|v| match v {
                Value::Vec2(pos) => Some([pos[0] as f32, pos[1] as f32]),
                _ => None,
            });
        let placement_mode = timeline
            .world
            .geometry(id)
            .placement_mode
            .get(time_ms, PlacementMode::LayoutManaged);
        let mut base_position = if let Some(ov_pos) = override_position {
            ov_pos
        } else {
            timeline.world.geometry(id).position.get(time_ms, [0.0, 0.0])
        };
        if let Some(layout_pos) = layout_position
            && placement_mode == PlacementMode::LayoutManaged
            && override_position.is_none()
        {
            base_position = layout_pos;
        }
        let motion_offset = if let Some(Value::Vec2(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.shift, "shift"))
        {
            [v[0] as f32, v[1] as f32]
        } else {
            timeline.world.geometry(id).motion_offset.get(time_ms, [0.0, 0.0])
        };
        let reads = crate::timeline::property_registry::transform_property_reads();
        let fields = timeline.world.fields(id);
        let fields = fields.as_ref();
        let actor_type = timeline.world.actor_type(id);
        let rotation = effective_f32_resolved(
            fields,
            actor_type,
            node_overrides,
            time_ms,
            hot.rotation,
            "rotation",
            reads.rotation,
            0.0,
        ) as f64;
        let scale = effective_f32_resolved(
            fields,
            actor_type,
            node_overrides,
            time_ms,
            hot.scale,
            "scale",
            reads.scale,
            1.0,
        ) as f64;
        let opacity = effective_f32_resolved(
            fields,
            actor_type,
            node_overrides,
            time_ms,
            hot.opacity,
            "opacity",
            reads.opacity,
            1.0,
        );
        let half_size = effective_half_size_resolved(
            fields,
            actor_type,
            node_overrides,
            time_ms,
            reads.size,
            DEFAULT_LAYOUT_HALF_SIZE,
        );
        let transform = effective_transform(
            fields,
            actor_type,
            node_overrides,
            time_ms,
            hot.transform,
            "transform",
            reads.transform,
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        );
        let transform_affine = kurbo::Affine::new([
            transform[0] as f64,
            transform[1] as f64,
            transform[2] as f64,
            transform[3] as f64,
            transform[4] as f64,
            transform[5] as f64,
        ]);
        let transform_affine = timeline
            .spatial_local_affine(id, time_ms, overrides)
            .unwrap_or(kurbo::Affine::IDENTITY)
            * transform_affine;
        let tilt_angle = |name| match fields
            .and_then(|f| f.read_property_value(crate::timeline::ActorField::Tagged(name), time_ms))
        {
            Some(crate::timeline::property_engine::PropertyValue::F32(v)) => f64::from(v),
            _ => 0.0,
        };
        let rotate_x = tilt_angle("rotate_x");
        let rotate_y = tilt_angle("rotate_y");
        let tilt_affine = if rotate_x != 0.0 || rotate_y != 0.0 {
            kurbo::Affine::new([
                rotate_y.cos(),
                rotate_x.sin() * rotate_y.sin(),
                0.0,
                rotate_x.cos(),
                0.0,
                0.0,
            ])
        } else {
            kurbo::Affine::IDENTITY
        };
        let scale_factor = |name, ov_id| {
            if let Some(Value::Num(v)) = node_overrides.and_then(|ov| ov.get_by_id(ov_id, name)) {
                return f64::from(*v as f32);
            }
            match fields.and_then(|f| {
                f.read_property_value(crate::timeline::ActorField::Tagged(name), time_ms)
            }) {
                Some(crate::timeline::property_engine::PropertyValue::F32(v)) => f64::from(v),
                _ => 1.0,
            }
        };
        let sx = scale * scale_factor("scale_x", hot.scale_x);
        let sy = scale * scale_factor("scale_y", hot.scale_y);
        let scale_affine = if sx == sy {
            kurbo::Affine::scale(sx)
        } else {
            kurbo::Affine::scale_non_uniform(sx, sy)
        };
        let raw_linear =
            transform_affine * tilt_affine * kurbo::Affine::rotate(rotation) * scale_affine;
        let pivot = if let Some(Value::Vec2(v)) =
            node_overrides.and_then(|ov| ov.get_by_id(hot.pivot, "pivot"))
        {
            [v[0] as f32, v[1] as f32]
        } else {
            timeline
                .world
                .geometry(id)
                .extras()
                .map_or([0.0, 0.0], |e| e.pivot.get(time_ms, [0.0, 0.0]))
        };
        let own_linear = if pivot != [0.0, 0.0] {
            kurbo::Affine::translate((pivot[0] as f64, pivot[1] as f64))
                * raw_linear
                * kurbo::Affine::translate((-pivot[0] as f64, -pivot[1] as f64))
        } else {
            raw_linear
        };
        let position = if override_position.is_some() {
            base_position
        } else {
            timeline.resolve_entity_position(
                id,
                base_position,
                time_ms,
                parent_transform,
                own_linear,
                scene_dimensions,
                overrides,
            )
        };
        let local_transform = parent_transform
            * kurbo::Affine::translate((
                position[0] as f64 + motion_offset[0] as f64,
                position[1] as f64 + motion_offset[1] as f64
                    - timeline.elevation(id, time_ms, node_overrides),
            ))
            * own_linear;
        NodeTransform {
            half_size,
            opacity: opacity * parent_opacity,
            scale,
            local_transform,
        }
    }

    #[test]
    fn fast_soa_transform_matches_reference_across_anchors_pivots_overrides_and_3d_tilt() {
        let timeline = build_amx(
            r#"
#0s
  plain: Rect, at: (120, 240), size: (80, 50)
  anchored: Rect, anchor: top_right, offset: (-30, 40), size: (60, 40), rotation: 0.35, scale: 1.4
  pivoted: Rect, at: (400, 300), size: (100, 60), pivot: (25, -15), rotation: 0.7, scale: 0.85
  tilted: Rect, at: (640, 360), size: (140, 90), rotate_x: 0.4, rotate_y: -0.25, elevation: 18
  for i in range(0, 8) {
    d[i]: Ellipse, size: (20, 20), at: (50 * i, 100)
  }
  always {
    for i in range(0, 8) {
      d[i].at = (100 + i * 35 + t * 20, 200 + sin(t + i) * 40)
    }
    pivoted.rotation = 0.7 + t * 0.5
  }
#1s
  tilted.elevation = 36 [1s, ease: ease_in_out]
  tilted.rotate_x = 0.8 [1s, ease: linear]
"#,
        );

        let dims = SceneDimensions {
            width: 1920,
            height: 1080,
        };
        let parent_tx = kurbo::Affine::translate((12.5, -7.25)) * kurbo::Affine::scale(0.95);
        for time_ms in [0_u64, 350, 1000, 1500, 2000] {
            let mut env = timeline.build_frame_env(time_ms, dims, &Default::default());
            let mut ov_buf = crate::timeline::modifiers::FrameOverrides::default();
            for prog in &timeline.modifier_programs {
                timeline
                    .apply_modifier_program(prog, time_ms, dims, &mut env, &mut ov_buf)
                    .unwrap();
            }
            let ov_ref = crate::timeline::modifiers::FrameOverridesRef::from(&ov_buf);
            for (_, id) in timeline.world.tracks.iter() {
                for layout_pos in [None, Some([333.0_f32, 444.0_f32])] {
                    let fast = timeline.evaluate_node_transform(
                        id, time_ms, 0.85, parent_tx, dims, layout_pos, ov_ref,
                    );
                    let expected = reference_evaluate_node_transform(
                        &timeline, id, time_ms, 0.85, parent_tx, dims, layout_pos, ov_ref,
                    );
                    assert_eq!(fast.half_size, expected.half_size);
                    assert_eq!(fast.opacity.to_bits(), expected.opacity.to_bits());
                    assert_eq!(fast.scale.to_bits(), expected.scale.to_bits());
                    assert_eq!(
                        fast.local_transform.as_coeffs(),
                        expected.local_transform.as_coeffs(),
                        "mismatch on entity {:?} at t={time_ms}ms",
                        timeline.world.label(id)
                    );
                }
            }
        }
    }

    #[test]
    fn non_uniform_scale_composes_multiplicatively_with_scale() {
        let timeline = build_amx(
            r#"
rect: Rect, at: (100, 200), size: (80, 40), scale: 2, scale_x: -1.25, scale_y: 0.8
"#,
        );
        let id = timeline.world.tracks.get_id("rect").expect("rect entity");
        let dims = SceneDimensions {
            width: 1920,
            height: 1080,
        };
        let tx = timeline.evaluate_node_transform(
            id,
            0,
            1.0,
            kurbo::Affine::IDENTITY,
            dims,
            None,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
        );
        let [a, b, c, d, tx_e, ty_f] = tx.local_transform.as_coeffs();
        assert!((a - -2.5).abs() < 1e-5, "expected scale_x*scale=-2.5, got {a}");
        assert!(b.abs() < 1e-5 && c.abs() < 1e-5);
        assert!((d - 1.6).abs() < 1e-5, "expected scale_y*scale=1.6, got {d}");
        assert!((tx_e - 100.0).abs() < 1e-5 && (ty_f - 200.0).abs() < 1e-5);
    }
}
