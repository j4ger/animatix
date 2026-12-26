use crate::timeline::{EntityId, Timeline, TrackAccessor};

impl Timeline {
    /// Apply the effect chain to the backdrop and composite the panel's child
    /// scene above the result.
    ///
    /// The order of the two queue entries is the whole trick: the drain composites
    /// in queue order, so `backdrop` then `children` reproduces the depth the walk
    /// had, which no single `crate::scene::Scene` can express (the pinned vello always
    /// clears its target, so the "above" half cannot simply be rendered into the
    /// main target afterwards).
    fn render_backdrop_children(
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

        // Backdrop input comes from the finished base even with later siblings.
        // An empty chain renders the children directly in their usual order.
        let chain = self
            .world
            .effects(node_id)
            .map(|effects| {
                effects.build_chain_with_points(time_ms, Some(scene_dimensions), |id, point| {
                    self.actor_point(id, point, frame, true)
                })
            })
            .unwrap_or_default();
        let has_backend = out.filter_backend.is_some();
        if chain.is_empty() || !has_backend {
            if !has_backend && !chain.is_empty() {
                self.eval_caches.runtime_diagnostics.borrow_mut().push(
                    crate::diagnostics::Diagnostic::warning(
                        crate::diagnostics::DiagnosticCode::RenderFailure,
                        crate::diagnostics::DiagnosticPhase::Render,
                        format!(
                            "Backdrop filter '{node_label}' has no filter backend available; \
                             rendering children without backdrop effects"
                        ),
                    ),
                );
            }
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
                    allow_pending_composites,
                    frame,
                    out,
                );
            }
            return;
        }

        // The panel rect in render-target pixels. `global_transform` already
        // carries the camera for anything under a root subtree, so mapping the
        // local half-size is enough — and it is what keeps the blur region on the
        // same pixels the panel was drawn with.
        let half = self
            .world
            .geometry(node_id)
            .size
            .get(time_ms, crate::timeline::DEFAULT_LAYOUT_HALF_SIZE);
        let panel = kurbo::Rect::new(
            -f64::from(half[0]),
            -f64::from(half[1]),
            f64::from(half[0]),
            f64::from(half[1]),
        );
        let panel = {
            let corners = [
                kurbo::Point::new(panel.x0, panel.y0),
                kurbo::Point::new(panel.x1, panel.y0),
                kurbo::Point::new(panel.x1, panel.y1),
                kurbo::Point::new(panel.x0, panel.y1),
            ];
            let mapped: Vec<kurbo::Point> = corners.iter().map(|c| global_transform * *c).collect();
            let xs: Vec<f64> = mapped.iter().map(|p| p.x).collect();
            let ys: Vec<f64> = mapped.iter().map(|p| p.y).collect();
            kurbo::Rect::new(
                xs.iter().copied().fold(f64::INFINITY, f64::min),
                ys.iter().copied().fold(f64::INFINITY, f64::min),
                xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            )
        };
        if panel.width() <= 0.0
            || panel.height() <= 0.0
            || !panel.x0.is_finite()
            || !panel.y0.is_finite()
            || !panel.x1.is_finite()
            || !panel.y1.is_finite()
            || panel.x1 <= 0.0
            || panel.y1 <= 0.0
            || panel.x0 >= f64::from(scene_dimensions.width)
            || panel.y0 >= f64::from(scene_dimensions.height)
        {
            return;
        }

        let full = crate::timeline::effects::EffectRegion {
            origin: [0.0, 0.0],
            size: scene_dimensions,
        };
        let clip = Self::region_from_rect(panel, 0.0, scene_dimensions).unwrap_or(full);
        // The blur needs source pixels from outside the panel, or its edges smear
        // against the region border; the composite is clipped back to the panel,
        // so the extra margin is never painted.
        let region = Self::region_from_rect(
            panel,
            self.world
                .effects(node_id)
                .map(|effects| effects.worst_case_support())
                .unwrap_or(0.0),
            scene_dimensions,
        )
        .unwrap_or(full);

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

        // The mask is in render-target pixels, so the authored radius scales
        // with whatever the transform did to the panel.
        let [a, b, ..] = global_transform.as_coeffs();
        let scale = (a * a + b * b).sqrt().max(0.0);
        let corner_radius =
            self.world.shape_or_default(node_id).corner_radius.get(time_ms, 0.0) as f64 * scale;
        let Some(backend) = out.filter_backend.as_mut() else {
            return;
        };
        let mut backdrop = crate::timeline::effects::PendingBackdrop {
            region,
            clip,
            chain,
            corner_radius: corner_radius as f32,
            alpha: global_opacity,
            masks: Vec::new(),
        };
        if backend.records_scene_effects() {
            out.scene.push_backdrop(backdrop, sub_scene);
            return;
        }
        if let std::borrow::Cow::Owned(chain) =
            backdrop.chain.normalized_region(Some(region), scene_dimensions)
        {
            backdrop.chain = chain;
        }
        if let Err(e) = backend.enqueue_backdrop(&backdrop) {
            tracing::warn!("Backdrop filter '{node_label}' could not be queued: {e}");
            return;
        }
        if !sub_scene.draws().is_empty()
            && let Err(e) =
                backend.enqueue_scene_composite(&sub_scene, scene_dimensions, [0.0, 0.0], 1.0)
        {
            tracing::warn!("Backdrop filter '{node_label}' children could not be queued: {e}");
        }
    }

    /// Apply the backdrop strategy from a `RenderChildrenCtx`.
    pub(crate) fn render_backdrop_children_ctx(
        &self,
        ctx: &mut crate::primitives::RenderChildrenCtx<'_, '_, '_>,
    ) {
        let host_id = ctx.host_id;
        let node_label = ctx.node_label;
        let global_transform = ctx.global_transform;
        let global_opacity = ctx.global_opacity;
        let allow_pending_composites = ctx.allow_pending_composites;
        ctx.with_frame_outputs(|timeline, frame, out| {
            timeline.render_backdrop_children(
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
