//! Disjoint sibling `Draw::Filter` ROI atlas coalescing.
//!
//! Greedily coalesces maximal contiguous runs of pairwise-disjoint, pure-2D,
//! translation-invariant `Draw::Filter` scopes into a shared shelf-packed
//! scratch atlas so all tiles rasterize in 1 Vello pass, run 1 effect chain
//! (or scissored passes per distinct chain), and composite back in 1 pass.

use std::sync::Arc;

use animatix::scene::{CompositePlacement, Draw, Scene, SceneFlags};
use animatix::timeline::SceneDimensions;
use animatix::timeline::effects::{EffectChain, EffectRegion, effect};
use kurbo::{Affine, Rect, Shape};
use vello_gpu::{ClearSettings, TargetInit};

use crate::effects_gpu::EffectsExtent;
use crate::raster_gpu::ExternalTextures;

use super::composite::{OverLayer, Parameters};
use super::{
    FORMAT, FrameCommands, FrameGpu, PaintTarget, PixelRect, dimensions, encode_copy,
    raster_bounds, raster_scale, transform_draw,
};

/// Maximum width or height (in pixels) of a coalesced filter atlas.
pub(super) const MAX_ATLAS_DIM: u32 = 4096;
/// Maximum pixel area (8 MP) of a coalesced filter atlas.
pub(super) const MAX_ATLAS_PIXELS: u64 = 8_000_000;
/// Maximum total fragment effect passes across distinct chains in one atlas run.
pub(super) const MAX_DISTINCT_CHAIN_PASSES: usize = 32;
/// Atlas dimension quantization step (pixels) so scratch textures stay resident.
pub(super) const ATLAS_BUCKET_PX: u32 = 64;

const DISALLOWED_SCENE_FLAGS: SceneFlags = SceneFlags::HAS_EFFECTS
    .union(SceneFlags::HAS_SPATIAL)
    .union(SceneFlags::HAS_SAMPLED)
    .union(SceneFlags::HAS_TEXTURE)
    .union(SceneFlags::HAS_FILTER);

/// Whether a built-in effect is strictly translation-invariant (local or
/// pointwise) and therefore safe to execute inside a packed atlas tile.
pub(super) fn is_translation_invariant_effect(id: &str) -> bool {
    matches!(
        id,
        "Blur"
            | "Bloom"
            | "DropShadow"
            | "ColorGrade"
            | "Duotone"
            | "Levels"
            | "Posterize"
            | "Edge"
            | "Sharpen"
            | "MotionBlur"
    )
}

/// Whether `chain` can be safely coalesced into a shared filter atlas.
pub(super) fn is_chain_atlas_eligible(chain: &EffectChain) -> bool {
    if !chain.point_centers.is_empty() {
        return false;
    }
    for instance in chain.instances.iter().filter(|inst| inst.enabled) {
        if !is_translation_invariant_effect(instance.id.as_str()) {
            return false;
        }
        let Some(handle) = effect(&instance.id) else {
            return false;
        };
        let support = handle.as_effect().support(&instance.params);
        if !support.is_finite() || support < 0.0 {
            return false;
        }
    }
    true
}

/// Whether `scene` is a pure 2D Vello sub-scene with balanced clip pushes/pops.
pub(super) fn is_scene_atlas_eligible(scene: &Scene) -> bool {
    if scene.flags().intersects(DISALLOWED_SCENE_FLAGS) {
        return false;
    }
    let mut clip_depth = 0usize;
    for draw in scene.draws() {
        match draw {
            Draw::Push { .. } => clip_depth += 1,
            Draw::Pop => {
                let Some(next) = clip_depth.checked_sub(1) else {
                    return false;
                };
                clip_depth = next;
            },
            _ => {},
        }
    }
    clip_depth == 0
}

/// Compute the transparent per-side guard band in pixels around a tile.
///
/// Zero-support pointwise or empty chains reserve `1` px per side for bilinear
/// edge isolation; spatial-support chains reserve `ceil(sum(support * scale)) + 2` px.
pub(super) fn chain_guard_band_px(chain: &EffectChain, raster_scale: f32) -> u32 {
    let scale = if raster_scale.is_finite() {
        raster_scale.clamp(0.05, 2.0)
    } else {
        1.0
    };
    let mut total_support = 0.0f32;
    for instance in chain.instances.iter().filter(|inst| inst.enabled) {
        if let Some(handle) = effect(&instance.id) {
            let support = handle.as_effect().support(&instance.params);
            if support.is_finite() && support > 0.0 {
                total_support += support * scale;
            }
        }
    }
    if total_support <= 0.0 {
        1
    } else {
        (total_support.ceil() as u32).saturating_add(2)
    }
}

/// Total fragment passes `EffectsGpu` will encode for `chain`.
pub(super) fn chain_pass_count(chain: &EffectChain) -> usize {
    let mut raw_passes = 0usize;
    let mut all_premul = true;
    for instance in chain.instances.iter().filter(|inst| inst.enabled) {
        let Some(handle) = effect(&instance.id) else {
            return usize::MAX;
        };
        let descriptor = handle.as_effect();
        let passes = descriptor.passes().len();
        if passes == 0 {
            continue;
        }
        raw_passes = raw_passes.saturating_add(passes);
        if descriptor.premultiplied_fragment_shader().is_none() {
            all_premul = false;
        }
    }
    if raw_passes == 0 {
        0
    } else if all_premul {
        raw_passes
    } else {
        raw_passes.saturating_add(2)
    }
}

/// Whether two integer-snapped destination ROIs are strictly disjoint.
#[inline]
pub(super) fn pixel_rects_disjoint(a: PixelRect, b: PixelRect) -> bool {
    a.x.saturating_add(a.width) <= b.x
        || b.x.saturating_add(b.width) <= a.x
        || a.y.saturating_add(a.height) <= b.y
        || b.y.saturating_add(b.height) <= a.y
}

/// Quantize an atlas dimension up to 64-pixel buckets, capped at `max_dim`.
#[inline]
pub(super) fn quantize_atlas_dim(v: u32, max_dim: u32) -> u32 {
    (v.div_ceil(ATLAS_BUCKET_PX).max(1) * ATLAS_BUCKET_PX).min(max_dim.max(1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PackInput {
    pub(super) content_width: u32,
    pub(super) content_height: u32,
    pub(super) guard: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PackedTile {
    pub(super) cell_x: u32,
    pub(super) cell_y: u32,
    pub(super) cell_width: u32,
    pub(super) cell_height: u32,
    pub(super) content_x: u32,
    pub(super) content_y: u32,
    pub(super) content_width: u32,
    pub(super) content_height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PackedAtlas {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) tiles: Vec<PackedTile>,
}

/// Pack height-sorted guarded cells with a deterministic shelf packer and
/// quantize atlas dimensions to 64-pixel buckets.
pub(super) fn pack_shelf_atlas(
    inputs: &[PackInput],
    max_dim: u32,
    max_pixels: u64,
) -> Option<PackedAtlas> {
    if inputs.is_empty() || max_dim == 0 || max_pixels == 0 {
        return None;
    }
    let mut cells = Vec::with_capacity(inputs.len());
    let mut total_area = 0u64;
    let mut max_cell_w = 0u32;
    for (idx, input) in inputs.iter().enumerate() {
        if input.content_width == 0 || input.content_height == 0 {
            return None;
        }
        let pad = input.guard.checked_mul(2)?;
        let cell_w = input.content_width.checked_add(pad)?;
        let cell_h = input.content_height.checked_add(pad)?;
        if cell_w > max_dim || cell_h > max_dim {
            return None;
        }
        total_area = total_area.checked_add(u64::from(cell_w) * u64::from(cell_h))?;
        max_cell_w = max_cell_w.max(cell_w);
        cells.push((idx, cell_w, cell_h, *input));
    }
    if total_area > max_pixels {
        return None;
    }

    // Deterministic height-descending, width-descending, original-index-ascending order.
    cells.sort_unstable_by(|a, b| {
        b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)).then_with(|| a.0.cmp(&b.0))
    });

    let ideal_w = (total_area as f64).sqrt().ceil() as u32;
    let near_square_target = quantize_atlas_dim(ideal_w.max(max_cell_w), max_dim);

    let candidate_a = run_shelf_layout(&cells, near_square_target, max_dim, max_pixels);
    let candidate_b = if near_square_target < max_dim {
        run_shelf_layout(&cells, max_dim, max_dim, max_pixels)
    } else {
        None
    };

    match (candidate_a, candidate_b) {
        (Some(a), Some(b)) => {
            let area_a = u64::from(a.width) * u64::from(a.height);
            let area_b = u64::from(b.width) * u64::from(b.height);
            if area_a <= area_b { Some(a) } else { Some(b) }
        },
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn run_shelf_layout(
    sorted_cells: &[(usize, u32, u32, PackInput)],
    target_width: u32,
    max_dim: u32,
    max_pixels: u64,
) -> Option<PackedAtlas> {
    let mut cursor_x = 0u32;
    let mut cursor_y = 0u32;
    let mut shelf_h = 0u32;
    let mut used_w = 0u32;
    let mut tiles = vec![
        PackedTile {
            cell_x: 0,
            cell_y: 0,
            cell_width: 0,
            cell_height: 0,
            content_x: 0,
            content_y: 0,
            content_width: 0,
            content_height: 0,
        };
        sorted_cells.len()
    ];

    for &(orig_idx, cell_w, cell_h, input) in sorted_cells {
        if cursor_x > 0 && cursor_x.saturating_add(cell_w) > target_width {
            cursor_y = cursor_y.checked_add(shelf_h)?;
            cursor_x = 0;
            shelf_h = 0;
        }
        let cell_x = cursor_x;
        let cell_y = cursor_y;
        cursor_x = cursor_x.checked_add(cell_w)?;
        used_w = used_w.max(cursor_x);
        shelf_h = shelf_h.max(cell_h);
        if used_w > max_dim || cursor_y.checked_add(shelf_h)? > max_dim {
            return None;
        }
        tiles[orig_idx] = PackedTile {
            cell_x,
            cell_y,
            cell_width: cell_w,
            cell_height: cell_h,
            content_x: cell_x + input.guard,
            content_y: cell_y + input.guard,
            content_width: input.content_width,
            content_height: input.content_height,
        };
    }

    let used_h = cursor_y.checked_add(shelf_h)?;
    let width = quantize_atlas_dim(used_w, max_dim);
    let height = quantize_atlas_dim(used_h, max_dim);
    if used_w > width || used_h > height || width > max_dim || height > max_dim {
        return None;
    }
    if u64::from(width) * u64::from(height) > max_pixels {
        return None;
    }
    Some(PackedAtlas {
        width,
        height,
        tiles,
    })
}

#[derive(Clone, Debug)]
pub(super) struct FilterRunTile {
    pub(super) draw_index: usize,
    pub(super) area: Rect,
    pub(super) dest_roi: PixelRect,
    pub(super) tile_width: u32,
    pub(super) tile_height: u32,
    pub(super) chain_group: usize,
}

#[derive(Clone, Debug)]
pub(super) struct PlannedFilterRun {
    pub(super) consumed: usize,
    pub(super) tiles: Vec<FilterRunTile>,
    pub(super) atlas: PackedAtlas,
    pub(super) distinct_chains: usize,
}

/// Greedily plan a maximal contiguous run of eligible, pairwise-disjoint
/// sibling `Draw::Filter` scopes starting at `draws[0]`.
///
/// Returns `None` when fewer than 2 visible eligible tiles can be coalesced
/// (signaling fallback to the existing per-scope path).
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_filter_run(
    draws: &[&Draw],
    inline_only: bool,
    raster: Affine,
    canvas: SceneDimensions,
    dest_width: u32,
    dest_height: u32,
    max_dim: u32,
) -> Option<PlannedFilterRun> {
    if draws.len() < 2 {
        return None;
    }
    let scale = raster_scale(raster);
    let mut tiles: Vec<FilterRunTile> = Vec::new();
    let mut pack_inputs: Vec<PackInput> = Vec::new();
    let mut unique_chains: Vec<&EffectChain> = Vec::new();
    let mut distinct_passes = 0usize;
    let mut best_atlas: Option<PackedAtlas> = None;
    let mut consumed = 0usize;

    for (idx, draw) in draws.iter().enumerate() {
        let Draw::Filter(filter) = draw else {
            break;
        };
        let placement_ok = if inline_only {
            filter.placement == CompositePlacement::Inline
        } else {
            filter.placement != CompositePlacement::Inline
        };
        if !placement_ok
            || !is_scene_atlas_eligible(&filter.scene)
            || !is_chain_atlas_eligible(&filter.chain)
        {
            break;
        }
        let region = filter.region.unwrap_or(EffectRegion {
            origin: [0.0; 2],
            size: canvas,
        });
        let bounds = raster_bounds(region, raster);
        if !bounds.is_finite() {
            break;
        }
        let tile_width = (bounds.width().round() as u32).max(1);
        let tile_height = (bounds.height().round() as u32).max(1);
        let area = Rect::from_origin_size(
            bounds.origin(),
            (f64::from(tile_width), f64::from(tile_height)),
        );
        let Some(dest_roi) = PixelRect::clipped_extent(area, dest_width, dest_height) else {
            // Completely offscreen filter is a no-op; keep scanning the run.
            consumed = idx + 1;
            continue;
        };
        if tiles.iter().any(|existing| !pixel_rects_disjoint(existing.dest_roi, dest_roi)) {
            break;
        }

        let (chain_group, added_passes, added_chain) =
            if let Some(pos) = unique_chains.iter().position(|c| **c == filter.chain) {
                (pos, 0usize, false)
            } else {
                let passes = chain_pass_count(&filter.chain);
                if distinct_passes.saturating_add(passes) > MAX_DISTINCT_CHAIN_PASSES {
                    break;
                }
                (unique_chains.len(), passes, true)
            };

        let guard = chain_guard_band_px(&filter.chain, scale);
        pack_inputs.push(PackInput {
            content_width: tile_width,
            content_height: tile_height,
            guard,
        });
        let Some(packed) = pack_shelf_atlas(&pack_inputs, max_dim, MAX_ATLAS_PIXELS) else {
            pack_inputs.pop();
            break;
        };

        if added_chain {
            unique_chains.push(&filter.chain);
            distinct_passes += added_passes;
        }
        tiles.push(FilterRunTile {
            draw_index: idx,
            area,
            dest_roi,
            tile_width,
            tile_height,
            chain_group,
        });
        best_atlas = Some(packed);
        consumed = idx + 1;
    }

    if tiles.len() < 2 {
        return None;
    }
    Some(PlannedFilterRun {
        consumed,
        tiles,
        atlas: best_atlas?,
        distinct_chains: unique_chains.len(),
    })
}

impl FrameGpu {
    fn max_atlas_dim(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d.min(MAX_ATLAS_DIM)
    }

    /// Execute a slice of deferred `Draw::Filter` / `Draw::Backdrop` draws,
    /// coalescing contiguous disjoint eligible `Draw::Filter` runs into atlases.
    pub(super) fn paint_deferred_draws(
        &mut self,
        draws: &[Draw],
        target: PaintTarget<'_>,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let refs: Vec<&Draw> = draws.iter().collect();
        self.paint_deferred_draw_refs(&refs, target, commands)
    }

    /// Execute a slice of deferred draw references, coalescing eligible runs.
    pub(super) fn paint_deferred_draw_refs(
        &mut self,
        draws: &[&Draw],
        target: PaintTarget<'_>,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let (dest_w, dest_h) = dimensions(target.view);
        let max_dim = self.max_atlas_dim();
        let deferred_checkpoint = self.used;
        let mut idx = 0;
        while idx < draws.len() {
            if let Some(plan) = plan_filter_run(
                &draws[idx..],
                false,
                target.raster,
                target.canvas,
                dest_w,
                dest_h,
                max_dim,
            ) {
                self.paint_deferred_atlas_run(&draws[idx..], &plan, target, commands)?;
                self.used = deferred_checkpoint;
                idx += plan.consumed;
            } else {
                self.paint_deferred_draw(draws[idx], target, commands)?;
                self.used = deferred_checkpoint;
                idx += 1;
            }
        }
        Ok(())
    }

    fn paint_deferred_atlas_run(
        &mut self,
        draws: &[&Draw],
        plan: &PlannedFilterRun,
        target: PaintTarget<'_>,
        commands: &mut FrameCommands,
    ) -> Result<(), String> {
        let (_seed, group_views) = self.execute_atlas_effects(draws, plan, target, commands)?;
        let mut over_layers = Vec::with_capacity(plan.tiles.len());
        for (tile, packed) in plan.tiles.iter().zip(&plan.atlas.tiles) {
            let Draw::Filter(filter) = draws[tile.draw_index] else {
                unreachable!("planned tile references Draw::Filter");
            };
            let area = tile.area;
            over_layers.push(OverLayer {
                source: group_views[tile.chain_group].clone(),
                clip: area,
                params: Parameters {
                    clip: [
                        area.x0 as f32,
                        area.y0 as f32,
                        area.x1 as f32,
                        area.y1 as f32,
                    ],
                    source: [
                        (area.x0 - f64::from(packed.content_x)) as f32,
                        (area.y0 - f64::from(packed.content_y)) as f32,
                        plan.atlas.width as f32,
                        plan.atlas.height as f32,
                    ],
                    settings: [3.0, filter.opacity, 0.0, 0.0],
                },
            });
        }
        let encoder = commands.encoder(&self.device);
        self.compositor.encode_over_batch_in_place(
            &self.device,
            &self.queue,
            encoder,
            &over_layers,
            target.view,
            FORMAT,
        );
        Ok(())
    }

    /// Process a contiguous prefix of `Inline` `Draw::Filter` scopes starting at
    /// `draws[0]`, returning the number of draws consumed.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn collect_inline_filter_run(
        &mut self,
        draws: &[Draw],
        target: PaintTarget<'_>,
        pass_raster_directly: bool,
        raster_inv: Affine,
        base: &mut Vec<Draw>,
        textures: &mut ExternalTextures,
        commands: &mut FrameCommands,
    ) -> Result<usize, String> {
        let inline_len = draws
            .iter()
            .take_while(
                |d| matches!(d, Draw::Filter(f) if f.placement == CompositePlacement::Inline),
            )
            .count();
        debug_assert!(inline_len >= 1);
        let inline_refs: Vec<&Draw> = draws[..inline_len].iter().collect();
        let (dest_w, dest_h) = dimensions(target.view);
        let max_dim = self.max_atlas_dim();

        let Some(plan) = plan_filter_run(
            &inline_refs,
            true,
            target.raster,
            target.canvas,
            dest_w,
            dest_h,
            max_dim,
        ) else {
            let Draw::Filter(filter) = &draws[0] else {
                unreachable!("caller verified Inline Draw::Filter");
            };
            if let Some((view, area)) =
                self.filtered_scene(&filter.scene, filter.region, &filter.chain, target, commands)?
            {
                let id = u64::try_from(base.len()).map_err(|error| error.to_string())?;
                textures.insert(id, view);
                base.push(Draw::Texture {
                    id,
                    rect: area,
                    opacity: filter.opacity,
                    transform: if pass_raster_directly {
                        raster_inv
                    } else {
                        Affine::IDENTITY
                    },
                    static_revision: None,
                });
            }
            return Ok(1);
        };

        // Allocate per-tile result textures first so `self.used` protects them
        // across any subsequent inline runs in the same frame.
        let mut tile_results = Vec::with_capacity(plan.tiles.len());
        for tile in &plan.tiles {
            tile_results.push(self.scratch(tile.tile_width, tile.tile_height));
        }
        let atlas_checkpoint = self.used;
        let (_seed, group_views) =
            self.execute_atlas_effects(&inline_refs, &plan, target, commands)?;

        let encoder = commands.encoder(&self.device);
        for ((tile, packed), result_view) in
            plan.tiles.iter().zip(&plan.atlas.tiles).zip(tile_results)
        {
            let Draw::Filter(filter) = inline_refs[tile.draw_index] else {
                unreachable!("planned tile references Draw::Filter");
            };
            encode_copy(
                encoder,
                &group_views[tile.chain_group],
                PixelRect {
                    x: packed.content_x,
                    y: packed.content_y,
                    width: packed.content_width,
                    height: packed.content_height,
                },
                &result_view,
            );
            let id = u64::try_from(base.len()).map_err(|error| error.to_string())?;
            textures.insert(id, result_view);
            base.push(Draw::Texture {
                id,
                rect: tile.area,
                opacity: filter.opacity,
                transform: if pass_raster_directly {
                    raster_inv
                } else {
                    Affine::IDENTITY
                },
                static_revision: None,
            });
        }
        self.used = atlas_checkpoint;
        Ok(plan.consumed)
    }

    fn execute_atlas_effects(
        &mut self,
        draws: &[&Draw],
        plan: &PlannedFilterRun,
        target: PaintTarget<'_>,
        commands: &mut FrameCommands,
    ) -> Result<(wgpu::TextureView, Vec<wgpu::TextureView>), String> {
        let atlas_seed = self.scratch(plan.atlas.width, plan.atlas.height);
        let mut atlas_draws = Vec::new();
        let mut atlas_flags = SceneFlags::EMPTY;

        for (tile, packed) in plan.tiles.iter().zip(&plan.atlas.tiles) {
            let Draw::Filter(filter) = draws[tile.draw_index] else {
                unreachable!("planned tile references Draw::Filter");
            };
            atlas_flags = atlas_flags.union(filter.scene.flags());
            let clip_rect = Rect::from_origin_size(
                (f64::from(packed.content_x), f64::from(packed.content_y)),
                (f64::from(packed.content_width), f64::from(packed.content_height)),
            );
            atlas_draws.push(Draw::Push {
                clip: Arc::new(clip_rect.to_path(0.1)),
                fill: peniko::Fill::NonZero,
                transform: Affine::IDENTITY,
                blend: None,
                alpha: 1.0,
            });
            let tile_transform = Affine::translate((
                f64::from(packed.content_x) - tile.area.x0,
                f64::from(packed.content_y) - tile.area.y0,
            )) * target.raster;
            for draw in filter.scene.draws() {
                atlas_draws.push(transform_draw(draw.clone(), tile_transform));
            }
            atlas_draws.push(Draw::Pop);
        }

        // Rasterize all tiles in 1 Vello pass into the shared scratch atlas.
        self.raster
            .encode_draws_with_flags(
                &atlas_draws,
                atlas_flags,
                &atlas_seed,
                Affine::IDENTITY,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: peniko::Color::TRANSPARENT,
                }),
                commands.raster(&self.device, &self.queue, &mut self.effects),
            )
            .map_err(|error| error.to_string())?;

        let extent = EffectsExtent {
            width: plan.atlas.width,
            height: plan.atlas.height,
            origin: [0.0, 0.0],
        };
        let scale = raster_scale(target.raster);

        let mut group_views = Vec::with_capacity(plan.distinct_chains);
        if plan.distinct_chains == 1 {
            let Draw::Filter(first) = draws[plan.tiles[0].draw_index] else {
                unreachable!();
            };
            if first.chain.is_empty() {
                group_views.push(atlas_seed.clone());
            } else {
                let output = self.effects.encode(
                    &atlas_seed,
                    &first.chain,
                    extent,
                    scale,
                    commands.effects(&self.device),
                )?;
                group_views.push(output.view);
            }
        } else {
            let has_non_empty = (0..plan.distinct_chains).any(|g| {
                plan.tiles.iter().find(|t| t.chain_group == g).is_some_and(
                    |t| matches!(draws[t.draw_index], Draw::Filter(f) if !f.chain.is_empty()),
                )
            });
            if has_non_empty {
                self.effects.clear_scratch_for(
                    plan.atlas.width,
                    plan.atlas.height,
                    commands.effects(&self.device),
                );
            }
            for group in 0..plan.distinct_chains {
                let first_tile = plan
                    .tiles
                    .iter()
                    .find(|t| t.chain_group == group)
                    .expect("chain group has at least one tile");
                let Draw::Filter(first) = draws[first_tile.draw_index] else {
                    unreachable!();
                };
                if first.chain.is_empty() {
                    group_views.push(atlas_seed.clone());
                    continue;
                }
                let scissors: Vec<[u32; 4]> = plan
                    .tiles
                    .iter()
                    .zip(&plan.atlas.tiles)
                    .filter(|(tile, _)| tile.chain_group == group)
                    .map(|(_, packed)| {
                        [
                            packed.cell_x,
                            packed.cell_y,
                            packed.cell_width,
                            packed.cell_height,
                        ]
                    })
                    .collect();
                let output = self.effects.encode_scissored(
                    &atlas_seed,
                    &first.chain,
                    extent,
                    scale,
                    &scissors,
                    commands.effects(&self.device),
                )?;
                group_views.push(output.view);
            }
        }

        Ok((atlas_seed, group_views))
    }
}
