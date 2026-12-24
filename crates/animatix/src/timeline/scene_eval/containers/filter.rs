use crate::scene::CompositePlacement;
use crate::timeline::effects::{EffectChain, EffectRegion};
use crate::timeline::{EntityId, SceneDimensions, Timeline};

impl Timeline {
    /// Filter strategy selected by `ChildProcessingKind::Filter`: children render
    /// into an offscreen scene, post-processing is applied, and the result is
    /// composited back.
    fn render_filter_children(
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
        // Resolve the scope's entity id: trust `node_id`, fall back to the label.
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
        const MIN_VISIBLE_OPACITY: f32 = 1e-4;
        if self.world.hierarchy(node_id).children.is_empty()
            || global_opacity <= MIN_VISIBLE_OPACITY
        {
            return;
        }

        // Check if a filter backend is available
        if out.filter_backend.is_none() {
            self.render_filter_unfiltered(
                node_id,
                node_label,
                global_transform,
                global_opacity,
                allow_pending_composites,
                &child_layout_positions,
                frame,
                out,
            );
            return;
        }

        // Build sub-scene with children rendered at their world positions
        let mut sub_scene = crate::scene::Scene::new();
        out.with_scene(&mut sub_scene, |out| {
            let ordered = self.ordered_siblings(
                &self.world.hierarchy(node_id).children,
                frame.time_ms,
                frame.overrides,
            );
            for &child_id in ordered.iter() {
                self.evaluate_node_by_id(
                    child_id,
                    global_transform,
                    global_opacity,
                    &child_layout_positions,
                    false,
                    frame,
                    out,
                );
            }
        });

        // Effects are lowered onto the scope's chain at build time; identity
        // and disabled stages are dropped during sampling.
        let chain = self
            .world
            .effects(node_id)
            .map(|effects| {
                effects.build_chain_with_points(time_ms, Some(scene_dimensions), |id, point| {
                    self.actor_point(id, point, frame, true)
                })
            })
            .unwrap_or_default();

        if chain.is_empty() {
            out.scene.append(&sub_scene, None);
            return;
        }

        let region = self.filter_effect_region(node_id, scene_dimensions, time_ms, frame);

        if let Some(r) = region
            && (r.origin[0] >= scene_dimensions.width as f32
                || r.origin[1] >= scene_dimensions.height as f32
                || r.origin[0] + r.size.width as f32 <= 0.0
                || r.origin[1] + r.size.height as f32 <= 0.0)
        {
            // The effect scope's region of interest is entirely off-screen.
            return;
        }

        let allow_pending_composites = allow_pending_composites
            && self.can_post_composite_filter_at(node_id, time_ms, frame.overrides);

        // A scene-recording backend defers execution to the renderer. Keep the
        // complete child program and its painter-order placement in Scene.
        if out
            .filter_backend
            .as_ref()
            .is_some_and(|backend| backend.records_scene_effects())
        {
            let placement = if allow_pending_composites {
                CompositePlacement::AfterScene
            } else {
                CompositePlacement::Inline
            };
            out.scene.push_filter(sub_scene, region, chain, global_opacity, placement);
            return;
        }

        let chain = chain.normalized_region(region, scene_dimensions);
        // Always take the zero-readback path when a backend exists: the
        // pending composites are blitted after the main scene render in
        // declaration order, and the CPU readback path is the one that loses
        // full-canvas scopes in exported video (see docs/roadmap.md Known
        // Issues).
        if allow_pending_composites && let Some(backend) = out.filter_backend.as_mut() {
            match backend.render_scene_to_pending_composite(
                &sub_scene,
                scene_dimensions,
                region,
                &chain,
                global_opacity,
            ) {
                Ok(()) => {
                    // Filter output is stored as a pending GPU composite.
                    // The renderer will blit it after the main scene render.
                    return;
                },
                Err(e) => {
                    tracing::warn!(
                        "Zero-readback filter path failed, falling back to readback: {e}"
                    );
                },
            }
        }

        self.composite_filtered_scene(
            out,
            &sub_scene,
            scene_dimensions,
            region,
            &chain,
            global_opacity,
            node_label,
        );
    }

    /// No-backend fallback: surface the dropped effects and render the children
    /// directly, unfiltered.
    fn render_filter_unfiltered(
        &self,
        node_id: EntityId,
        node_label: &str,
        global_transform: kurbo::Affine,
        global_opacity: f32,
        allow_pending_composites: bool,
        child_layout_positions: &std::sync::Arc<crate::timeline::layout::LayoutPositions>,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        // Surface the fallback: authored filter effects are silently
        // dropped without it.
        self.eval_caches.runtime_diagnostics.borrow_mut().push(
            crate::diagnostics::Diagnostic::warning(
                crate::diagnostics::DiagnosticCode::RenderFailure,
                crate::diagnostics::DiagnosticPhase::Render,
                format!(
                    "Filter '{node_label}' has no filter backend available; \
                         rendering children unfiltered"
                ),
            ),
        );
        // Fallback: render children directly (no filtering)
        let ordered = self.ordered_siblings(
            &self.world.hierarchy(node_id).children,
            frame.time_ms,
            frame.overrides,
        );
        for &child_id in ordered.iter() {
            self.evaluate_node_by_id(
                child_id,
                global_transform,
                global_opacity,
                child_layout_positions,
                allow_pending_composites,
                frame,
                out,
            );
        }
    }

    /// Region of interest for this effect scope, in priority order:
    /// 1. an authored `bounds: (x, y, w, h)`;
    /// 2. derived from the content bounds the sub-scene evaluation just recorded
    ///    (`docs/effects.md` §3), expanded by worst-case support;
    /// 3. `None` — the full-scene path.
    ///
    /// The GPU textures stay at full scene capacity in every case, so
    /// varying regions never reallocate.
    /// Authored bounds are scene coordinates, and the camera moves the
    /// picture under them. Recompute the same affine the root subtrees were
    /// wrapped in (see the camera application in `evaluate_scene`) rather
    /// than the scope's own world transform: the authored numbers already
    /// account for the scope's placement.
    fn filter_effect_region(
        &self,
        node_id: EntityId,
        scene_dimensions: SceneDimensions,
        time_ms: u64,
        frame: &crate::primitives::RenderFrame<'_>,
    ) -> Option<EffectRegion> {
        match self.effect_scope_region(
            node_id,
            scene_dimensions,
            time_ms,
            frame.overrides.get(&self.world, crate::timeline::camera::CAMERA_TARGET),
        ) {
            Some(region) => region,
            None => {
                let mut content: Option<kurbo::Rect> = None;
                for child in self.world.child_labels(node_id) {
                    self.subtree_bounds_union(child, time_ms, frame.overrides, &mut content);
                }
                content.and_then(|rect| {
                    Self::region_from_rect(
                        rect,
                        self.world
                            .effects(node_id)
                            .map(|effects| effects.worst_case_support())
                            .unwrap_or(0.0),
                        scene_dimensions,
                    )
                })
            },
        }
    }

    /// Render sub-scene to image via backend, apply GPU filters, draw result.
    fn composite_filtered_scene(
        &self,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
        sub_scene: &crate::scene::Scene,
        scene_dimensions: SceneDimensions,
        region: Option<EffectRegion>,
        chain: &EffectChain,
        global_opacity: f32,
        node_label: &str,
    ) {
        if let Some(backend) = out.filter_backend.as_mut() {
            match backend.render_scene_to_image_gpu_filtered(
                sub_scene,
                scene_dimensions,
                region,
                chain,
            ) {
                Ok(filtered) => {
                    // A region-scoped result is composited back at its origin;
                    // a full-scene result covers the target exactly.
                    let transform = match region {
                        Some(region) => kurbo::Affine::translate((
                            region.origin[0] as f64,
                            region.origin[1] as f64,
                        )),
                        None => kurbo::Affine::IDENTITY,
                    };
                    let brush = peniko::ImageBrush::new(filtered.data.clone())
                        .with_extend(peniko::Extend::Pad)
                        .with_quality(peniko::ImageQuality::Medium)
                        .with_alpha(global_opacity);
                    out.scene.draw_image(&brush, transform);
                },
                Err(e) => {
                    tracing::warn!(
                        "Filter backend error, falling back to unfiltered rendering: {e}"
                    );
                    self.eval_caches.runtime_diagnostics.borrow_mut().push(
                        crate::diagnostics::Diagnostic::warning(
                            crate::diagnostics::DiagnosticCode::RenderFailure,
                            crate::diagnostics::DiagnosticPhase::Render,
                            format!(
                                "Filter '{node_label}' backend failed ({e}); \
                                     rendering children unfiltered"
                            ),
                        ),
                    );
                    out.scene.append(sub_scene, None);
                },
            }
        }
    }

    /// Apply the Filter strategy from a `RenderChildrenCtx`.
    pub(crate) fn render_filter_children_ctx(
        &self,
        ctx: &mut crate::primitives::RenderChildrenCtx<'_, '_, '_>,
    ) {
        let host_id = ctx.host_id;
        let node_label = ctx.node_label;
        let global_transform = ctx.global_transform;
        let global_opacity = ctx.global_opacity;
        let allow_pending_composites = ctx.allow_pending_composites;
        ctx.with_frame_outputs(|timeline, frame, out| {
            timeline.render_filter_children(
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
