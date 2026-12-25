//! Per-node behavior evaluation: the primitive `evaluate` dispatch and its
//! render-failure diagnostic.
//!
//! Split out of `render_actor_node_impl`; the evaluation order is unchanged.

use super::*;

/// Explicit behavior draw submission handed from evaluation to drawing without side-channels.
pub(super) enum EvaluatedNodeDraw {
    Commands {
        commands: Vec<crate::primitives::RenderCommand>,
        memo_bounds: Option<Option<kurbo::Rect>>,
    },
    DirectShape(crate::timeline::caches::DirectShapeDraw),
}

impl Timeline {
    /// Evaluate the node's behavior into draw commands or a direct parametric shape submission.
    ///
    /// `Some(draw)` draws the submission and records a hit region; `None`
    /// means "no drawable content" — nothing is drawn and no hit region or
    /// precise bounds are recorded for it.
    pub(super) fn evaluate_behavior_commands(
        &self,
        node_id: EntityId,
        node_label: &str,
        frame: &crate::primitives::RenderFrame<'_>,
        local_transform: kurbo::Affine,
        opacity: f32,
        half_size: [f32; 2],
        node_overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
        vector_paths: &[VelloPath],
        prebuilt_commands: Option<Vec<crate::primitives::RenderCommand>>,
    ) -> Option<EvaluatedNodeDraw> {
        let time_ms = frame.time_ms;
        let target_resolver = crate::timeline::callout_geometry::FrameTargetResolver {
            timeline: self,
            frame,
        };
        self.behavior_for_node(node_id, time_ms).and_then(|def| {
            let ctx = crate::primitives::EvaluateCtx {
                id: node_id,
                label: node_label,
                time_ms,
                time_s: self.eval_caches.frame_time_s.get(),
                local_transform,
                opacity,
                scene_dimensions: frame.scene_dimensions,
                background_color: self.eval_caches.background_color.get(),
                overrides: node_overrides,
                vector_paths,
                asset_cache: &self.asset_cache,
                target_resolver: Some(&target_resolver),
                legend: self.world.legend(node_id),
                world: Some(&self.world),
                highlight: self.world.highlight(node_id),
                style: self.world.style(node_id),
                shape: self.world.shape(node_id),
                geometry: self.world.geometry(node_id),
                text: self.world.text(node_id),
                property_plan: self.world.property_plan(node_id),
                caps: def.caps,
                payload: None,
                shape_bounds_hint: std::cell::Cell::new(None),
            };
            if !self.eval_caches.collecting_items.get()
                && !self.eval_caches.force_slow_paths()
                && let Some(kind) = def.caps.shape
                && let Some(direct) =
                    crate::timeline::behavior::builtin::shape::try_evaluate_rect_or_ellipse_direct(
                        &ctx, kind,
                    )
            {
                return Some(EvaluatedNodeDraw::DirectShape(direct));
            }
            let needs_text_ctx = def.caps.text.is_some()
                || def.caps.callout
                || def.caps.legend_host
                || def.name.as_ref() == "Colorbar"
                || matches!(def.source, crate::timeline::behavior::BehaviorSource::Extension(_));
            let eval_result = if let Some(commands) = prebuilt_commands {
                Ok(Some(commands))
            } else if needs_text_ctx {
                let mut text_compiler = self.text_compiler.borrow_mut();
                let mut text_ctx = crate::primitives::TextCompileCtx {
                    text_compiler: &mut text_compiler,
                    font_context: self.font_context.as_ref(),
                };
                def.evaluate(&ctx, Some(&mut text_ctx))
            } else {
                def.evaluate(&ctx, None)
            };
            match eval_result {
                Ok(commands) => commands.map(|mut commands| {
                    let memo_bounds = if def.caps.is_shape {
                        ctx.shape_bounds_hint.get()
                    } else {
                        None
                    };
                    let dynamic_layout_half_size = if def.caps.layout_container
                        && crate::primitives::surface::is_enabled(&ctx)
                        && !node_overrides.is_some_and(|ov| ov.contains_key("size"))
                        && self.is_dynamic_layout_container(node_id)
                    {
                        self.compute_animated_layout_with_overrides(
                            node_id,
                            time_ms,
                            frame.overrides,
                        )
                        .container_half_size()
                    } else {
                        None
                    };
                    crate::primitives::surface::prepend(
                        &ctx,
                        half_size,
                        dynamic_layout_half_size,
                        &mut commands,
                    );
                    EvaluatedNodeDraw::Commands {
                        commands,
                        memo_bounds,
                    }
                }),
                Err(e) => {
                    self.eval_caches.runtime_diagnostics.borrow_mut().push(
                        crate::diagnostics::Diagnostic::error(
                            if matches!(e, crate::renderer::error::RenderError::VideoDecode(_)) {
                                crate::diagnostics::DiagnosticCode::VideoClipFailure
                            } else {
                                crate::diagnostics::DiagnosticCode::RenderFailure
                            },
                            crate::diagnostics::DiagnosticPhase::Render,
                            format!("failed to evaluate '{node_label}' at t={time_ms}ms: {e}"),
                        ),
                    );
                    None
                },
            }
        })
    }
}
