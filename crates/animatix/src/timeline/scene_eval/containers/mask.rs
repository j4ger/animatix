use kurbo::Shape;

use crate::scene::{Draw, MaskDraw, MaskMode, MaskSpec, Scene};
use crate::timeline::{
    DEFAULT_LAYOUT_HALF_SIZE, EntityId, SceneDimensions, Timeline, TrackAccessor,
};

struct ResolvedMaskParams {
    clip_child_id: Option<EntityId>,
    base_path: kurbo::BezPath,
    final_path: kurbo::BezPath,
    box_path: kurbo::BezPath,
    has_explicit_size: bool,
    invert: bool,
    keep_clip: bool,
    feather: f32,
    mask_mode: MaskMode,
}

impl Timeline {
    fn resolve_mask_params(
        &self,
        node_id: EntityId,
        global_transform: kurbo::Affine,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        warn_on_missing_geom: bool,
    ) -> ResolvedMaskParams {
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
        let box_path = box_clip();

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

        let plan = self.world.property_plan(node_id);
        let invert = match node_ov.and_then(|ov| ov.get("invert")) {
            Some(crate::timeline::Value::Bool(b)) => *b,
            _ => plan.sample_bool(
                const { animatix_core::property::const_descriptor_id("invert") },
                time_ms,
                false,
            ),
        };
        let keep_clip = match node_ov.and_then(|ov| ov.get("keep_clip")) {
            Some(crate::timeline::Value::Bool(b)) => *b,
            _ => plan.sample_bool(
                const { animatix_core::property::const_descriptor_id("keep_clip") },
                time_ms,
                false,
            ),
        };
        let feather = match node_ov.and_then(|ov| ov.get("feather")) {
            Some(crate::timeline::Value::Num(v)) if v.is_finite() => (*v as f32).max(0.0),
            _ => {
                let sampled = plan.sample_f32(
                    const { animatix_core::property::const_descriptor_id("feather") },
                    time_ms,
                    0.0,
                );
                if sampled.is_finite() {
                    sampled.max(0.0)
                } else {
                    0.0
                }
            },
        };
        let mode_raw = match node_ov.and_then(|ov| ov.get("mask_mode")) {
            Some(crate::timeline::Value::Str(s)) => std::borrow::Cow::Borrowed(s.as_str()),
            _ => plan.sample_cow_str(
                const { animatix_core::property::const_descriptor_id("mask_mode") },
                time_ms,
                "clip",
            ),
        };
        let mask_mode = match mode_raw.as_ref() {
            "alpha" => MaskMode::Alpha,
            "luminance" => MaskMode::Luminance,
            _ => MaskMode::Clip,
        };

        let base_path = match clip_child_id {
            Some(child_id) => {
                match self.clip_path_for_child(child_id, time_ms, scene_dimensions, overrides) {
                    Some(path) => path,
                    None => {
                        if warn_on_missing_geom && mask_mode == MaskMode::Clip {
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
                        box_path.clone()
                    },
                }
            },
            None => box_path.clone(),
        };

        let has_explicit_size =
            geom.size_spec.is_some() || node_ov.is_some_and(|ov| ov.contains_key("size"));
        let final_path = if invert {
            let outer_path = if has_explicit_size || global_transform.determinant().abs() <= 1e-12 {
                box_path.clone()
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
            base_path.clone()
        };

        ResolvedMaskParams {
            clip_child_id,
            base_path,
            final_path,
            box_path,
            has_explicit_size,
            invert,
            keep_clip,
            feather,
            mask_mode,
        }
    }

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
        let resolved = self.resolve_mask_params(
            node_id,
            global_transform,
            time_ms,
            scene_dimensions,
            overrides,
            warn_on_missing_geom,
        );
        (resolved.clip_child_id, resolved.final_path, resolved.keep_clip)
    }

    fn subtree_contains_backdrop(&self, slice: &[EntityId], skip_id: Option<EntityId>) -> bool {
        let mut stack: Vec<EntityId> = slice
            .iter()
            .copied()
            .filter(|&id| Some(id) != skip_id && self.world.exists(id))
            .collect();
        while let Some(id) = stack.pop() {
            if self.world.caps(id).child_processing
                == animatix_core::caps::ChildProcessingKind::Backdrop
            {
                return true;
            }
            for &child in &self.world.hierarchy(id).children {
                if self.world.exists(child) {
                    stack.push(child);
                }
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn build_mask_spec(
        &self,
        resolved: &ResolvedMaskParams,
        global_transform: kurbo::Affine,
        child_layout_positions: &std::sync::Arc<crate::timeline::layout::LayoutPositions>,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) -> MaskSpec {
        let [a, b, c, d, ..] = global_transform.as_coeffs();
        let sx = (a * a + b * b).sqrt();
        let sy = (c * c + d * d).sqrt();
        let scale = sx.max(sy).max(1e-6);
        let scaled_feather = (f64::from(resolved.feather) * scale) as f32;
        let feather_pad = f64::from(scaled_feather) * 1.5 + 2.0;

        let mut matte = Scene::new();
        let matte_raw_bounds = match resolved.mask_mode {
            MaskMode::Clip => {
                matte.fill(
                    peniko::Fill::NonZero,
                    global_transform,
                    peniko::Color::WHITE,
                    None,
                    &resolved.base_path,
                );
                Some((global_transform * resolved.base_path.clone()).bounding_box())
            },
            MaskMode::Alpha | MaskMode::Luminance => {
                if let Some(cid) = resolved.clip_child_id
                    && self.world.exists(cid)
                {
                    let pb_start = self.eval_caches.precise_bounds.borrow().written.len();
                    let scratch_hits = out.with_isolated_scene(&mut matte, |isolated| {
                        self.evaluate_node_by_id(
                            cid,
                            global_transform,
                            1.0,
                            child_layout_positions,
                            false,
                            frame,
                            isolated,
                        );
                    });
                    self.eval_caches.precise_bounds.borrow_mut().rollback_from(pb_start);
                    matte.conservative_bounds().or_else(|| {
                        scratch_hits.into_iter().map(|h| h.bounds).reduce(|acc, r| acc.union(r))
                    })
                } else {
                    matte.fill(
                        peniko::Fill::NonZero,
                        global_transform,
                        peniko::Color::WHITE,
                        None,
                        &resolved.box_path,
                    );
                    Some((global_transform * resolved.box_path.clone()).bounding_box())
                }
            },
        };

        let bounds = if resolved.invert {
            if resolved.has_explicit_size {
                Some(
                    (global_transform * resolved.box_path.clone()).bounding_box().inflate(2.0, 2.0),
                )
            } else {
                None
            }
        } else {
            matte_raw_bounds
                .filter(|r| r.is_finite())
                .map(|r| r.inflate(feather_pad, feather_pad))
        };

        MaskSpec {
            matte,
            mode: resolved.mask_mode,
            feather: scaled_feather,
            invert: resolved.invert,
            bounds,
        }
    }

    /// Mask strategy selected by `ChildProcessingKind::Mask`: children render
    /// inside the Mask's clip geometry or soft/alpha/luminance matte.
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

        let resolved = self.resolve_mask_params(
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

        let is_soft_or_matte = resolved.feather > 0.0 || resolved.mask_mode != MaskMode::Clip;
        let cached_spec = if is_soft_or_matte
            || self.subtree_contains_backdrop(&ordered, resolved.clip_child_id)
        {
            Some(self.build_mask_spec(
                &resolved,
                global_transform,
                &child_layout_positions,
                frame,
                out,
            ))
        } else {
            None
        };

        let render_clipped_slice =
            |slice: &[EntityId], out: &mut crate::primitives::RenderOutputs<'_, '_>| {
                if slice.is_empty() {
                    return;
                }
                let slice_has_backdrop =
                    self.subtree_contains_backdrop(slice, resolved.clip_child_id);
                if !is_soft_or_matte && !slice_has_backdrop {
                    out.scene.push_layer(
                        peniko::Fill::NonZero,
                        peniko::BlendMode::default(),
                        1.0,
                        global_transform,
                        &resolved.final_path,
                    );
                    let hit_start = out.hit_regions.len();
                    let bounds_start = self.eval_caches.precise_bounds.borrow().written.len();
                    for &child_id in slice {
                        if self.world.exists(child_id) && resolved.clip_child_id != Some(child_id) {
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
                    self.clip_precise_bounds_from(
                        bounds_start,
                        global_transform,
                        &resolved.final_path,
                    );
                    clip_mask_hit_regions(
                        out.hit_regions,
                        hit_start,
                        global_transform,
                        &resolved.final_path,
                    );
                    return;
                }

                let mask_spec = cached_spec
                    .as_ref()
                    .expect("mask_spec built when soft/matte or backdrop is present");
                let mut sub_scene = Scene::new();
                let hit_start = out.hit_regions.len();
                let bounds_start = self.eval_caches.precise_bounds.borrow().written.len();
                out.with_scene(&mut sub_scene, |sub_out| {
                    if is_soft_or_matte && resolved.invert && resolved.has_explicit_size {
                        sub_out.scene.push_layer(
                            peniko::Fill::NonZero,
                            peniko::BlendMode::default(),
                            1.0,
                            global_transform,
                            &resolved.box_path,
                        );
                    }
                    for &child_id in slice {
                        if self.world.exists(child_id) && resolved.clip_child_id != Some(child_id) {
                            self.evaluate_node_by_id(
                                child_id,
                                global_transform,
                                global_opacity,
                                &child_layout_positions,
                                allow_pending_composites,
                                frame,
                                sub_out,
                            );
                        }
                    }
                    if is_soft_or_matte && resolved.invert && resolved.has_explicit_size {
                        sub_out.scene.pop_layer();
                    }
                });

                if resolved.mask_mode == MaskMode::Clip {
                    self.clip_precise_bounds_from(
                        bounds_start,
                        global_transform,
                        &resolved.final_path,
                    );
                    clip_mask_hit_regions(
                        out.hit_regions,
                        hit_start,
                        global_transform,
                        &resolved.final_path,
                    );
                } else if let Some(bounds) = mask_spec.bounds {
                    let bounds_path = bounds.into_path(1e-3);
                    self.clip_precise_bounds_from(
                        bounds_start,
                        kurbo::Affine::IDENTITY,
                        &bounds_path,
                    );
                    clip_mask_hit_regions(
                        out.hit_regions,
                        hit_start,
                        kurbo::Affine::IDENTITY,
                        &bounds_path,
                    );
                }

                emit_masked_subscene(
                    sub_scene,
                    mask_spec,
                    is_soft_or_matte,
                    global_transform,
                    &resolved.final_path,
                    &resolved.box_path,
                    resolved.invert && resolved.has_explicit_size,
                    scene_dimensions,
                    out.scene,
                );
            };

        if resolved.keep_clip
            && let Some(cid) = resolved.clip_child_id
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

fn clip_mask_hit_regions(
    hit_regions: &mut Vec<crate::timeline::HitRegion<EntityId>>,
    hit_start: usize,
    global_transform: kurbo::Affine,
    clip_path: &kurbo::BezPath,
) {
    if hit_regions.len() > hit_start {
        let world_clip = std::sync::Arc::new(global_transform * clip_path.clone());
        let bounds = world_clip.bounding_box();
        let mut kept = hit_start;
        for i in hit_start..hit_regions.len() {
            if hit_regions[i].clip_to(bounds, &world_clip) {
                hit_regions.swap(kept, i);
                kept += 1;
            }
        }
        hit_regions.truncate(kept);
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_masked_subscene(
    sub_scene: Scene,
    mask_spec: &MaskSpec,
    is_soft_or_matte: bool,
    global_transform: kurbo::Affine,
    hard_clip_path: &kurbo::BezPath,
    explicit_box_path: &kurbo::BezPath,
    clip_inverted_to_explicit_box: bool,
    scene_dimensions: SceneDimensions,
    out_scene: &mut Scene,
) {
    let draws = sub_scene.draws();
    if draws.is_empty() {
        return;
    }
    if !draws.iter().any(|d| matches!(d, Draw::Backdrop(_))) {
        if is_soft_or_matte {
            out_scene.push_mask(MaskDraw {
                content: sub_scene,
                mask: mask_spec.clone(),
            });
        } else {
            out_scene.push_layer(
                peniko::Fill::NonZero,
                peniko::BlendMode::default(),
                1.0,
                global_transform,
                hard_clip_path,
            );
            out_scene.append(&sub_scene, None);
            out_scene.pop_layer();
        }
        return;
    }

    // Partition around `Draw::Backdrop` entries while keeping any enclosing
    // `Draw::Push`/`Draw::Pop` layers balanced on non-backdrop runs.
    let mut run = Scene::new();
    let mut open_pushes: Vec<Draw> = Vec::new();
    let flush_run = |run: &mut Scene, out_scene: &mut Scene| {
        if run.draws().is_empty() {
            return;
        }
        let chunk = std::mem::take(run);
        if is_soft_or_matte {
            out_scene.push_mask(MaskDraw {
                content: chunk,
                mask: mask_spec.clone(),
            });
        } else {
            out_scene.push_layer(
                peniko::Fill::NonZero,
                peniko::BlendMode::default(),
                1.0,
                global_transform,
                hard_clip_path,
            );
            out_scene.append(&chunk, None);
            out_scene.pop_layer();
        }
    };

    for draw in draws {
        match draw {
            Draw::Backdrop(bd) => {
                if !run.draws().is_empty() {
                    for _ in 0..open_pushes.len() {
                        run.pop_layer();
                    }
                    flush_run(&mut run, out_scene);
                }
                let mut bd = (**bd).clone();
                let mut backdrop_clipped_out = false;
                let intersect_backdrop_clip =
                    |clip: &mut crate::timeline::effects::EffectRegion,
                     bounds: kurbo::Rect|
                     -> bool {
                        let clip_rect = kurbo::Rect::from_origin_size(
                            (f64::from(clip.origin[0]), f64::from(clip.origin[1])),
                            (f64::from(clip.size.width), f64::from(clip.size.height)),
                        );
                        let intersected = clip_rect.intersect(bounds);
                        if intersected.width() <= 0.0 || intersected.height() <= 0.0 {
                            return false;
                        }
                        if let Some(new_clip) =
                            Timeline::region_from_rect(intersected, 0.0, scene_dimensions)
                        {
                            *clip = new_clip;
                        }
                        true
                    };
                for push in &open_pushes {
                    if let Draw::Push {
                        clip,
                        fill,
                        transform,
                        alpha,
                        ..
                    } = push
                    {
                        let clamped_alpha = alpha.clamp(0.0, 1.0);
                        if clamped_alpha <= 0.0 {
                            backdrop_clipped_out = true;
                            break;
                        }
                        let push_bounds = (*transform * (**clip).clone()).bounding_box();
                        if !intersect_backdrop_clip(&mut bd.backdrop.clip, push_bounds) {
                            backdrop_clipped_out = true;
                            break;
                        }
                        let mut push_matte = Scene::new();
                        push_matte.fill(
                            *fill,
                            *transform,
                            peniko::Color::WHITE.with_alpha(clamped_alpha),
                            None,
                            clip.as_ref(),
                        );
                        bd.backdrop.masks.push(MaskSpec {
                            matte: push_matte,
                            mode: if (clamped_alpha - 1.0).abs() < 1e-6 {
                                MaskMode::Clip
                            } else {
                                MaskMode::Alpha
                            },
                            feather: 0.0,
                            invert: false,
                            bounds: Some(push_bounds),
                        });
                    }
                }
                if backdrop_clipped_out {
                    continue;
                }
                if let Some(mask_bounds) = mask_spec.bounds
                    && !intersect_backdrop_clip(&mut bd.backdrop.clip, mask_bounds)
                {
                    continue;
                }
                bd.backdrop.masks.push(mask_spec.clone());
                if is_soft_or_matte && clip_inverted_to_explicit_box {
                    let mut box_matte = Scene::new();
                    box_matte.fill(
                        peniko::Fill::NonZero,
                        global_transform,
                        peniko::Color::WHITE,
                        None,
                        explicit_box_path,
                    );
                    bd.backdrop.masks.push(MaskSpec {
                        matte: box_matte,
                        mode: MaskMode::Clip,
                        feather: 0.0,
                        invert: false,
                        bounds: Some((global_transform * explicit_box_path.clone()).bounding_box()),
                    });
                }
                if !bd.children.draws().is_empty() {
                    let inner_children = if open_pushes.is_empty() {
                        bd.children
                    } else {
                        let mut pushed = Scene::new();
                        for p in &open_pushes {
                            pushed.push_draw(p.clone());
                        }
                        pushed.append(&bd.children, None);
                        for _ in 0..open_pushes.len() {
                            pushed.pop_layer();
                        }
                        pushed
                    };
                    let mut wrapped_children = Scene::new();
                    if is_soft_or_matte {
                        if clip_inverted_to_explicit_box {
                            let mut boxed = Scene::new();
                            boxed.push_layer(
                                peniko::Fill::NonZero,
                                peniko::BlendMode::default(),
                                1.0,
                                global_transform,
                                explicit_box_path,
                            );
                            boxed.append(&inner_children, None);
                            boxed.pop_layer();
                            wrapped_children.push_mask(MaskDraw {
                                content: boxed,
                                mask: mask_spec.clone(),
                            });
                        } else {
                            wrapped_children.push_mask(MaskDraw {
                                content: inner_children,
                                mask: mask_spec.clone(),
                            });
                        }
                    } else {
                        wrapped_children.push_layer(
                            peniko::Fill::NonZero,
                            peniko::BlendMode::default(),
                            1.0,
                            global_transform,
                            hard_clip_path,
                        );
                        wrapped_children.append(&inner_children, None);
                        wrapped_children.pop_layer();
                    }
                    bd.children = wrapped_children;
                }
                out_scene.push_backdrop(bd.backdrop, bd.children);
            },
            Draw::Push { .. } => {
                open_pushes.push(draw.clone());
                if !run.draws().is_empty() {
                    run.push_draw(draw.clone());
                }
            },
            Draw::Pop => {
                open_pushes.pop();
                if !run.draws().is_empty() {
                    run.pop_layer();
                }
            },
            other => {
                if run.draws().is_empty() && !open_pushes.is_empty() {
                    for p in &open_pushes {
                        run.push_draw(p.clone());
                    }
                }
                run.push_draw(other.clone());
            },
        }
    }
    flush_run(&mut run, out_scene);
}
