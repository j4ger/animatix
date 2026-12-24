//! Per-node drawing, hit regions, precise bounds, and debug overlays.

use super::*;

impl Timeline {
    /// Solids share a composited image. Expose each contributing actor's
    /// projected bounds and pose to the scene program and measurement tools.
    pub(in crate::timeline) fn record_spatial_solid(
        &self,
        id: EntityId,
        transform: kurbo::Affine,
        opacity: f32,
        bounds: kurbo::Rect,
        out: &mut crate::primitives::RenderOutputs,
    ) {
        let Some(label) = self.world.label(id) else {
            return;
        };
        self.record_precise_bounds(id.0, label, bounds);
        if let Some(items) = out.program_items.as_mut() {
            items.push(crate::timeline::scene_program::SceneItem {
                label: label.to_owned(),
                transform,
                opacity,
                commands: Vec::new(),
                composited: true,
            });
        }
    }

    /// Draw the evaluated commands and record bounds. Container shells without
    /// commands use their layout box for picking.
    pub(super) fn draw_node_commands(
        &self,
        node_id: EntityId,
        node_label: &str,
        time_ms: u64,
        debug_options: DebugRenderOptions,
        local_transform: kurbo::Affine,
        opacity: f32,
        omit_paint: bool,
        half_size: [f32; 2],
        vector_paths: &[VelloPath],
        draw: super::actor_behavior::EvaluatedNodeDraw,
        scene: &mut crate::scene::Scene,
        hit_regions: &mut Vec<crate::timeline::HitRegion<EntityId>>,
        program_items: &mut Option<Vec<crate::timeline::scene_program::SceneItem>>,
    ) {
        let first_draw = scene.draws().len();
        let commands = match draw {
            super::actor_behavior::EvaluatedNodeDraw::DirectShape(direct) => {
                self.draw_direct_shape(
                    node_id,
                    node_label,
                    debug_options,
                    local_transform,
                    opacity,
                    omit_paint,
                    first_draw,
                    direct,
                    scene,
                    hit_regions,
                    program_items,
                );
                return;
            },
            super::actor_behavior::EvaluatedNodeDraw::Commands(commands) => commands,
        };
        if !omit_paint {
            for cmd in &commands {
                cmd.execute(scene, &local_transform, opacity);
            }
        }
        // Shape memo hits reuse command-derived bounds, avoiding per-node Bézier unions.
        let caps = self.world.caps(node_id);
        let memo_bounds = if caps.is_shape {
            self.world.take_shape_command_bounds(node_id)
        } else {
            None
        };
        let local_bounds: Option<kurbo::Rect> = match memo_bounds {
            Some(bounds) => bounds,
            None => {
                // Declaration bounds are valid for text only with the exact cached glyph
                // allocation. Animated text, typography, or layout needs current commands;
                // glyph bounds are already cached on each `TextPath`.
                let uses_static_text_paths = caps.text.is_some()
                    && self
                        .world
                        .text(node_id)
                        .and_then(|text| text.static_paths.as_ref())
                        .is_some_and(|static_paths| match commands.as_slice() {
                            // Extra paint (e.g. Math highlights) and clips also affect bounds.
                            [
                                crate::primitives::RenderCommand::Text {
                                    paths,
                                    clip_path: None,
                                    ..
                                },
                            ] => std::sync::Arc::ptr_eq(paths, static_paths),
                            _ => false,
                        });
                if (caps.text.is_none() || uses_static_text_paths)
                    && (!caps.layout_container || commands.is_empty())
                    && let Some(lb) = self.world.local_bounds(node_id)
                {
                    Some(lb)
                } else {
                    let image_size = if caps.image_payload {
                        self.world
                            .image_track(node_id)
                            .is_some_and(|t| t.evaluate(time_ms).is_some())
                            .then_some(half_size)
                    } else {
                        None
                    };
                    let mut bounds: Option<kurbo::Rect> = None;
                    for cmd in &commands {
                        if let Some(cmd_bounds) = cmd.local_bounds(image_size) {
                            bounds = Some(match bounds {
                                Some(existing) => existing.union(cmd_bounds),
                                None => cmd_bounds,
                            });
                        }
                    }
                    bounds
                }
            },
        };
        // An empty command list keeps container shells pickable; `evaluate() == None`
        // records no bounds (see `runtime_empty_text_override_clears_stale_glyphs`).
        let world_bounds = if let Some(lb) = local_bounds {
            transform_rect_bbox(&local_transform, lb)
        } else {
            let default_bounds = kurbo::Rect::new(
                (-half_size[0]) as f64,
                (-half_size[1]) as f64,
                half_size[0] as f64,
                half_size[1] as f64,
            );
            transform_rect_bbox(&local_transform, default_bounds)
        };
        // Picking stores entity IDs, avoiding per-frame label materialization.
        // A Mask is an editing scope; its children provide the visual hit regions.
        let is_mask = caps.child_processing == animatix_core::caps::ChildProcessingKind::Mask;
        if debug_options.compute_hit_regions && opacity > 0.0 && !omit_paint && !is_mask {
            let draws = &scene.draws()[first_draw..];
            let mut outlines = crate::scene::Scene::new();
            let draws = if crate::timeline::paint_coverage::uses_glyph_runs(draws) {
                for command in &commands {
                    command.execute_for_picking(&mut outlines, &local_transform, opacity);
                }
                outlines.draws()
            } else {
                draws
            };
            let hit = if draws.is_empty() && !commands.is_empty() {
                None
            } else {
                crate::timeline::HitRegion::from_draws(node_id, Some(world_bounds), draws)
            };
            hit_regions.extend(hit);
        }
        if caps.is_shape {
            if let Some(items) = program_items.as_mut() {
                items.push(crate::timeline::scene_program::SceneItem {
                    label: node_label.to_string(),
                    transform: local_transform,
                    opacity,
                    commands: commands.clone(),
                    composited: false,
                });
            }
            self.world.recycle_shape_commands(node_id, commands);
        } else if let Some(items) = program_items.as_mut() {
            items.push(crate::timeline::scene_program::SceneItem {
                label: node_label.to_string(),
                transform: local_transform,
                opacity,
                commands,
                composited: false,
            });
        }

        // EntityId index directly addresses the precise-bounds slot table.
        self.record_precise_bounds(node_id.0, node_label, world_bounds);

        if debug_options.draw_bounds {
            let svg_paths = self.world.svg_paths_at(node_id, time_ms).unwrap_or_default();
            let text_paths = self
                .world
                .text_or_default(node_id)
                .evaluate_paths(self.world.style(node_id), time_ms);
            let has_image = caps.image_payload
                && self.world.image_track(node_id).is_some_and(|t| t.evaluate(time_ms).is_some());
            let _ = self.add_node_debug_overlays(
                &svg_paths,
                half_size,
                &local_transform,
                scene,
                vector_paths,
                &text_paths,
                has_image,
            );
        }
    }

    fn draw_direct_shape(
        &self,
        node_id: EntityId,
        node_label: &str,
        debug_options: DebugRenderOptions,
        local_transform: kurbo::Affine,
        opacity: f32,
        omit_paint: bool,
        first_draw: usize,
        direct: crate::timeline::caches::DirectShapeDraw,
        scene: &mut crate::scene::Scene,
        hit_regions: &mut Vec<crate::timeline::HitRegion<EntityId>>,
        program_items: &mut Option<Vec<crate::timeline::scene_program::SceneItem>>,
    ) {
        if !omit_paint {
            let fill = direct.fill.map(|fc| fc.with_alpha(fc.components[3] * opacity));
            let stroke = direct.stroke.map(|(sc, sw)| {
                let style = crate::primitives::commands::stroke_from_codes(
                    sw,
                    direct.line_cap,
                    direct.line_join,
                );
                (style, sc.with_alpha(sc.components[3] * opacity))
            });
            match &direct.geometry {
                crate::timeline::caches::DirectShapeGeometry::Rect(rect) => {
                    if let Some(fc) = fill {
                        scene.fill_rect(peniko::Fill::NonZero, local_transform, fc, None, *rect);
                    }
                    if let Some((style, sc)) = stroke {
                        scene.stroke_rect(&style, local_transform, sc, None, *rect);
                    }
                },
                crate::timeline::caches::DirectShapeGeometry::Path(path) => {
                    if let Some(fc) = fill {
                        scene.fill_path(
                            peniko::Fill::NonZero,
                            local_transform,
                            fc,
                            None,
                            std::sync::Arc::clone(path),
                        );
                    }
                    if let Some((style, sc)) = stroke {
                        scene.stroke_path(
                            &style,
                            local_transform,
                            sc,
                            None,
                            std::sync::Arc::clone(path),
                        );
                    }
                },
            }
        }
        if let Some(items) = program_items.as_mut() {
            use kurbo::Shape as _;
            let path = match &direct.geometry {
                crate::timeline::caches::DirectShapeGeometry::Rect(rect) => {
                    std::sync::Arc::new(rect.to_path(0.1))
                },
                crate::timeline::caches::DirectShapeGeometry::Path(path) => {
                    std::sync::Arc::clone(path)
                },
            };
            items.push(crate::timeline::scene_program::SceneItem {
                label: node_label.to_string(),
                transform: local_transform,
                opacity,
                commands: vec![crate::primitives::RenderCommand::Paths {
                    paths: vec![VelloPath {
                        path,
                        fill: direct.fill,
                        stroke: direct.stroke,
                        line_cap: direct.line_cap,
                        line_join: direct.line_join,
                        dash_pattern: None,
                        dash_offset: 0.0,
                        fill_gradient: None,
                        stroke_gradient: None,
                    }],
                }],
                composited: false,
            });
        }
        let world_bounds = transform_rect_bbox(&local_transform, direct.local_bounds);
        let is_mask = self.world.caps(node_id).child_processing
            == animatix_core::caps::ChildProcessingKind::Mask;
        if debug_options.compute_hit_regions && opacity > 0.0 && !omit_paint && !is_mask {
            let draws = &scene.draws()[first_draw..];
            let hit = crate::timeline::HitRegion::from_draws(node_id, Some(world_bounds), draws);
            hit_regions.extend(hit);
        }
        self.record_precise_bounds(node_id.0, node_label, world_bounds);
        if debug_options.draw_bounds {
            let stroke = kurbo::Stroke::new(1.25);
            let debug_color = peniko::Color::from_rgba8(255, 214, 102, 220);
            scene.stroke_rect(&stroke, local_transform, debug_color, None, direct.local_bounds);
        }
    }
}
