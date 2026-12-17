use kurbo::Shape;

use crate::timeline::{DEFAULT_LAYOUT_HALF_SIZE, EntityId, Timeline, TrackAccessor};

impl Timeline {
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
        // Resolve the scope's entity id: trust `node_id`, fall back to the label.
        let node_id = if self.world.exists(node_id) {
            node_id
        } else if let Some(id) = self.world.get_id(node_label) {
            id
        } else {
            return;
        };

        let child_layout_positions = if self.dynamic_layout {
            self.compute_animated_layout(node_id, time_ms)
        } else {
            crate::timeline::layout::empty_layout_positions()
        };
        let half_size = self.world.geometry(node_id).size.get(time_ms, DEFAULT_LAYOUT_HALF_SIZE);

        // Resolve the clip geometry. A child labelled `clip_shape` defines
        // the clip and is NOT rendered itself; its behavior supplies the
        // geometry via `BehaviorDef::evaluate` (through `clip_path_for_child`), so
        // any shape (built-in or extension) works. Without one — or when the
        // behavior has no clip geometry — the clip falls back to a rect covering the
        // Mask's own size; the latter case warns instead of silently clipping wrong.
        let clip_child_id =
            match self.world.geometry(node_id).extras().and_then(|e| e.mask_clip.as_ref()) {
                Some(clip) => clip.id,
                None => self
                    .world
                    .hierarchy(node_id)
                    .children
                    .iter()
                    .copied()
                    .find(|&id| self.world.label(id) == Some("clip_shape")),
            };
        let fallback_clip = || {
            let w = half_size[0] as f64;
            let h = half_size[1] as f64;
            kurbo::Rect::new(-w, -h, w, h).into_path(1e-3)
        };
        let clip_path: kurbo::BezPath = match clip_child_id {
            Some(child_id) => {
                match self.clip_path_for_child(child_id, time_ms, scene_dimensions, overrides) {
                    Some(path) => path,
                    None => {
                        self.eval_caches.runtime_diagnostics.borrow_mut().push(
                            crate::diagnostics::Diagnostic::warning(
                                crate::diagnostics::DiagnosticCode::RenderFailure,
                                crate::diagnostics::DiagnosticPhase::Render,
                                format!(
                                    "Mask clip_shape '{}' provides no clip geometry; \
                                         using a rectangular clip",
                                    self.world.label(child_id).unwrap_or("")
                                ),
                            ),
                        );
                        fallback_clip()
                    },
                }
            },
            None => fallback_clip(),
        };

        // Push clip layer. The clip path is in the mask's LOCAL space, so
        // it must be transformed into out.scene space — pushing it with the
        // identity transform pinned the clip at the out.scene origin, clipping
        // away every child of any mask not positioned at the top-left
        // corner (Mask + Image children were the visible symptom).
        out.scene.push_layer(
            peniko::Fill::NonZero,
            peniko::BlendMode::default(),
            1.0,
            global_transform,
            &clip_path,
        );

        let hit_start = out.hit_regions.len();
        // Render all children normally inside the clip
        let ordered = self.ordered_siblings(
            &self.world.hierarchy(node_id).children,
            frame.time_ms,
            frame.overrides,
        );
        for &child_id in ordered.iter() {
            if self.world.exists(child_id) {
                if clip_child_id == Some(child_id) {
                    continue;
                }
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

        // Pop clip layer
        out.scene.pop_layer();
        if out.hit_regions.len() > hit_start {
            let world_clip = std::sync::Arc::new(global_transform * clip_path);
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
