use kurbo::Shape;

use crate::timeline::{
    DEFAULT_LAYOUT_HALF_SIZE, EntityId, SceneDimensions, Timeline, TrackAccessor,
};

impl Timeline {
    /// Resolve a `Mask` entity's `(clip_child_id, local_clip_path, keep_clip)` at `time_ms`,
    /// applying `corner_radius` on box fallbacks and `invert` boolean cutouts.
    pub(crate) fn resolve_mask_clip_geometry(
        &self,
        node_id: EntityId,
        global_transform: kurbo::Affine,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        warn_on_missing_geom: bool,
    ) -> (Option<EntityId>, kurbo::BezPath, bool) {
        let geom = self.world.geometry(node_id);
        let node_ov = overrides.get_by_id(&self.world, node_id);
        let half_size = match node_ov.and_then(|ov| ov.get("size")) {
            Some(crate::timeline::Value::Vec2([w, h])) => [(*w * 0.5) as f32, (*h * 0.5) as f32],
            _ => geom.size.get(time_ms, DEFAULT_LAYOUT_HALF_SIZE),
        };
        let corner_radius = match node_ov.and_then(|ov| ov.get("corner_radius")) {
            Some(crate::timeline::Value::Num(r)) if r.is_finite() => *r as f32,
            _ => self.world.shape_or_default(node_id).corner_radius.get(time_ms, 0.0),
        };
        let box_clip = || {
            let w = f64::from(half_size[0]);
            let h = f64::from(half_size[1]);
            let rect = kurbo::Rect::new(-w, -h, w, h);
            if corner_radius > 0.0 {
                crate::primitives::surface::rounded_rect(rect, corner_radius).into_path(1e-3)
            } else {
                rect.into_path(1e-3)
            }
        };

        let clip_child_id = match geom.extras().and_then(|e| e.mask_clip.as_ref()) {
            Some(clip) => clip.id,
            None => self
                .world
                .hierarchy(node_id)
                .children
                .iter()
                .copied()
                .find(|&id| self.world.label(id) == Some("clip_shape")),
        };

        let base_path = match clip_child_id {
            Some(child_id) => {
                match self.clip_path_for_child(child_id, time_ms, scene_dimensions, overrides) {
                    Some(path) => path,
                    None => {
                        if warn_on_missing_geom {
                            self.eval_caches.runtime_diagnostics.borrow_mut().push(
                                crate::diagnostics::Diagnostic::warning(
                                    crate::diagnostics::DiagnosticCode::RenderFailure,
                                    crate::diagnostics::DiagnosticPhase::Render,
                                    format!(
                                        "Mask clip_shape '{}' provides no clip geometry; using a rectangular clip",
                                        self.world.label(child_id).unwrap_or("")
                                    ),
                                ),
                            );
                        }
                        box_clip()
                    },
                }
            },
            None => box_clip(),
        };

        let plan = self.world.property_plan(node_id);
        let invert = match node_ov.and_then(|ov| ov.get("invert")) {
            Some(crate::timeline::Value::Bool(b)) => *b,
            _ => plan.sample_bool_prop("invert", time_ms, false),
        };
        let keep_clip = match node_ov.and_then(|ov| ov.get("keep_clip")) {
            Some(crate::timeline::Value::Bool(b)) => *b,
            _ => plan.sample_bool_prop("keep_clip", time_ms, false),
        };

        let final_path = if invert {
            let has_explicit_size =
                geom.size_spec.is_some() || node_ov.is_some_and(|ov| ov.contains_key("size"));
            let outer_path = if has_explicit_size || global_transform.determinant().abs() <= 1e-12 {
                box_clip()
            } else {
                let canvas_rect = kurbo::Rect::new(
                    -2.0,
                    -2.0,
                    f64::from(scene_dimensions.width) + 2.0,
                    f64::from(scene_dimensions.height) + 2.0,
                );
                global_transform.inverse() * canvas_rect.into_path(1e-3)
            };
            crate::scene::geom_kernel::boolean_2d(
                &outer_path,
                &base_path,
                crate::scene::geom_kernel::BooleanOp::Subtract,
                0.25,
            )
        } else {
            base_path
        };

        (clip_child_id, final_path, keep_clip)
    }

    /// Mask strategy selected by `ChildProcessingKind::Mask`: children render
    /// inside the Mask's clip geometry.
    fn render_mask_children(
        &self,
        node_id: EntityId,
        node_label: &str,
        global_transform: kurbo::Affine,
        global_opacity: f32,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        let time_ms = frame.time_ms;
        let scene_dimensions = frame.scene_dimensions;
        let overrides = frame.overrides;
        let node_id = if self.world.exists(node_id) {
            node_id
        } else if let Some(id) = self.world.get_id(node_label) {
            id
        } else {
            return;
        };

        let child_layout_positions = if self.is_dynamic_layout_container(node_id) {
            self.compute_animated_layout_with_overrides(node_id, time_ms, frame.overrides)
        } else {
            crate::timeline::layout::empty_layout_positions()
        };

        let (clip_child_id, clip_path, keep_clip) = self.resolve_mask_clip_geometry(
            node_id,
            global_transform,
            time_ms,
            scene_dimensions,
            overrides,
            true,
        );

        let ordered = self.ordered_siblings(
            &self.world.hierarchy(node_id).children,
            frame.time_ms,
            frame.overrides,
        );

        let render_clipped_slice =
            |slice: &[EntityId], out: &mut crate::primitives::RenderOutputs<'_, '_>| {
                if slice.is_empty() {
                    return;
                }
                out.scene.push_layer(
                    peniko::Fill::NonZero,
                    peniko::BlendMode::default(),
                    1.0,
                    global_transform,
                    &clip_path,
                );
                let hit_start = out.hit_regions.len();
                let bounds_start = self.eval_caches.precise_bounds.borrow().written.len();
                for &child_id in slice {
                    if self.world.exists(child_id) && clip_child_id != Some(child_id) {
                        self.evaluate_node_by_id(
                            child_id,
                            global_transform,
                            global_opacity,
                            &child_layout_positions,
                            allow_pending_composites,
                            frame,
                            out,
                        );
                    }
                }
                out.scene.pop_layer();
                self.clip_precise_bounds_from(bounds_start, global_transform, &clip_path);
                if out.hit_regions.len() > hit_start {
                    let world_clip = std::sync::Arc::new(global_transform * clip_path.clone());
                    let bounds = world_clip.bounding_box();
                    let mut kept = hit_start;
                    for i in hit_start..out.hit_regions.len() {
                        if out.hit_regions[i].clip_to(bounds, &world_clip) {
                            out.hit_regions.swap(kept, i);
                            kept += 1;
                        }
                    }
                    out.hit_regions.truncate(kept);
                }
            };

        if keep_clip
            && let Some(cid) = clip_child_id
            && let Some(pos) = ordered.iter().position(|&id| id == cid)
        {
            render_clipped_slice(&ordered[..pos], out);
            if self.world.exists(cid) {
                self.evaluate_node_by_id(
                    cid,
                    global_transform,
                    global_opacity,
                    &child_layout_positions,
                    allow_pending_composites,
                    frame,
                    out,
                );
            }
            render_clipped_slice(&ordered[pos + 1..], out);
        } else {
            render_clipped_slice(&ordered, out);
        }
    }

    /// Apply the Mask strategy from a `RenderChildrenCtx`.
    pub(crate) fn render_mask_children_ctx(
        &self,
        ctx: &mut crate::primitives::RenderChildrenCtx<'_, '_, '_>,
    ) {
        let host_id = ctx.host_id;
        let node_label = ctx.node_label;
        let global_transform = ctx.global_transform;
        let global_opacity = ctx.global_opacity;
        let allow_pending_composites = ctx.allow_pending_composites;
        ctx.with_frame_outputs(|timeline, frame, out| {
            timeline.render_mask_children(
                host_id,
                node_label,
                global_transform,
                global_opacity,
                allow_pending_composites,
                frame,
                out,
            );
        });
    }
}
