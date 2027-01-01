//! Local model-space rendering. The reference path combines ray intersections
//! with mounted artwork in camera depth order.
use super::math::unit;
use super::{Camera, EntityId, Kind, ModelSample, Pose, ProjectedGeometry, Timeline, V3, math::*};
use crate::{
    primitives::{RenderFrame, RenderOutputs},
    scene::Scene,
    timeline::{SpatialDepthMode, SpatialHitMode, TrackAccessor},
};
use kurbo::{Affine, BezPath, Circle, Point, Rect, Shape};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};
mod artwork;
mod blend;
mod cache;
mod gpu_strokes;
mod hidden_stroke;
mod near_clip;
mod patches;
mod plane_order;
mod sections;
pub(in crate::timeline) use cache::SpatialRasterCache;
use sections::{Cut, SectionPlane, section_planes};
mod coverage;
mod geometry;
mod objects;
use crate::timeline::HitRegion;
use geometry::{Geometry, Vertex};
pub(super) use objects::perspective_bounds;

mod raster;
use raster::*;
// Adjacent scanlines of a flat face usually have identical spans. Emit one
// rectangle for the run so clips and editor selection stay compact.
#[derive(Default)]
struct Runs {
    rects: Vec<Rect>,
    last: HashMap<(usize, usize), (usize, usize)>,
}
impl Runs {
    fn add(&mut self, start: usize, end: usize, y: usize, chunk: Rect, scale: f64) {
        if let Some((row, index)) = self.last.get_mut(&(start, end))
            && *row + 1 == y
        {
            self.rects[*index].y1 = (chunk.y0 + (y + 1) as f64) / scale;
            *row = y;
            return;
        }
        self.last.insert((start, end), (y, self.rects.len()));
        self.rects.push(Rect::new(
            (chunk.x0 + start as f64) / scale,
            (chunk.y0 + y as f64) / scale,
            (chunk.x0 + end as f64) / scale,
            (chunk.y0 + (y + 1) as f64) / scale,
        ));
    }
}

struct Surface {
    hits: Vec<HitRegion<EntityId>>,
    clip: Option<BezPath>,
    projection: Option<artwork::Projection>,
    pending_projection: Option<(Scene, Rect)>,
    unbaked_opacity: f32,
    canvas: Rect,
    scene: Scene,
    normal: V3,
    constant: f64,
    front: f64,
    bounds: Rect,
    sections: Option<Arc<[SectionPlane]>>,
}
impl Surface {
    fn materialize(&mut self, scale: f64, quality: f64) {
        if let Some((ink, rect)) = self.pending_projection.take() {
            let opacity = std::mem::replace(&mut self.unbaked_opacity, 1.);
            if let Some(p) = &self.projection {
                self.scene = p.project(
                    ink,
                    rect,
                    self.bounds,
                    scale,
                    quality,
                    self.sections.as_deref().unwrap_or_default(),
                    opacity,
                );
            }
        } else if self.unbaked_opacity < 1. {
            let opacity = std::mem::replace(&mut self.unbaked_opacity, 1.);
            let ink = coverage::known_ink_bounds(&self.scene).unwrap_or(self.canvas);
            let mut isolated = Scene::new();
            isolated.push_layer(
                peniko::Fill::NonZero,
                peniko::BlendMode::default(),
                opacity,
                Affine::IDENTITY,
                &ink,
            );
            isolated.append(&self.scene, None);
            isolated.pop_layer();
            self.scene = isolated;
        }
    }

    fn depth(&self, q: V3) -> f64 {
        (self.constant - dot(q, self.normal)) / self.front
    }

    fn sample_depth(&self, point: Point, camera: Camera) -> Option<f64> {
        let (origin, direction) = camera.ray(point);
        let slope = dot(direction, self.normal);
        if slope.abs() <= 1e-12 {
            return None;
        }
        let depth = (self.constant - dot(origin, self.normal)) / slope;
        (depth.is_finite()
            && depth <= camera.near_depth()
            && self.sections.as_deref().is_none_or(|sections| {
                sections.iter().all(|plane| plane.keeps(point, depth, camera.inverse_distance))
            }))
        .then_some(depth)
    }

    fn pick(&self, canvas: Point, depth: f64) -> Option<EntityId> {
        let p = self
            .projection
            .as_ref()
            .map_or(canvas, |projection| projection.local_hit_point(canvas, depth));
        if self.clip.as_ref().is_some_and(|clip| !clip.contains(p)) {
            return None;
        }
        self.hits.iter().rev().find(|hit| hit.contains(p)).map(|hit| hit.actor)
    }
}
struct Contents {
    patches: Option<Vec<patches::Patch>>,
    deferred_meshes: Vec<objects::DeferredMesh>,
    solids: Vec<(usize, Solid)>,
    hidden_strokes: Vec<hidden_stroke::HiddenStroke>,
    planes: Vec<(usize, Surface)>,
    bounds: Option<Rect>,
    serial: usize,
    translucent: bool,
    opacity_scopes: Vec<blend::OpacityScope>,
    art_opacity: Option<blend::OpacityScope>,
    light: V3,
    lighting: crate::scene::SpatialLightingPreset,
    shadows: Option<crate::scene::SpatialShadowConfig>,
    point_lights: [crate::scene::SpatialPointLight; 4],
    fog: crate::scene::SpatialFog,
    dof: crate::scene::SpatialDof,
    npr: crate::scene::SpatialNpr,
    raster_scale: f64,
    pick_bounds: Option<Rect>,
}

impl Contents {
    fn include(&mut self, b: Rect) {
        self.bounds = Some(self.bounds.map_or(b, |r| r.union(b)));
    }
}
struct SpaceTraversalFilter<'a> {
    target: Option<EntityId>,
    hide_ids: &'a [EntityId],
    derived: bool,
}

impl<'a> SpaceTraversalFilter<'a> {
    fn none() -> Self {
        Self {
            target: None,
            hide_ids: &[],
            derived: false,
        }
    }

    fn is_hidden(&self, id: EntityId) -> bool {
        self.hide_ids.contains(&id)
    }
}

impl Timeline {
    pub(in crate::timeline) fn render_space(
        &self,
        root: EntityId,
        world: Affine,
        opacity: f32,
        frame: &RenderFrame,
        out: &mut RenderOutputs,
    ) {
        let Some(settings) = self.world.geometry(root).projection.as_ref() else {
            return;
        };
        let visible =
            match frame.overrides.get_by_id(&self.world, root).and_then(|p| p.get("visible")) {
                Some(crate::timeline::Value::Bool(b)) => *b,
                _ => settings.is_visible_at(frame.time_ms),
            };
        if !visible {
            return;
        }
        if world.determinant().abs() < 1e-12 {
            return;
        }
        let Some(root_sample) = self.model_sample(root, frame.time_ms, frame.overrides) else {
            return;
        };
        let derived = settings.space_source().and_then(|src| {
            let owner = src.owner_space?;
            let target = src.source_target?;
            let owner_settings = self.world.geometry(owner).projection.as_ref()?;
            let owner_sample = self.model_sample(owner, frame.time_ms, frame.overrides)?;
            Some((src, owner, target, owner_settings, owner_sample))
        });
        let camera = root_sample.camera();
        let hits = frame
            .debug_options
            .compute_hit_regions
            .then_some(frame.debug_options.spatial_hits);
        let pick = hits.is_some_and(|mode| mode != SpatialHitMode::Bounds);
        let gpu_spatial = match frame.debug_options.spatial_depth {
            SpatialDepthMode::Auto => self.eval_caches.gpu_spatial.get(),
            SpatialDepthMode::Gpu => true,
            SpatialDepthMode::Reference => false,
        };
        let hit_only = matches!(hits, Some(SpatialHitMode::Pixel(_) | SpatialHitMode::Coverage));
        let scale = if hit_only {
            1.
        } else if pick {
            self.raster_scale()
        } else {
            self.spatial_raster_scale()
        };
        let canvas = Rect::new(
            0.,
            0.,
            frame.scene_dimensions.width as f64,
            frame.scene_dimensions.height as f64,
        );
        let Some(space) = settings.space() else {
            return;
        };
        let viewport_clip = space
            .clip_viewport
            .then_some(root_sample.viewport_size)
            .flatten()
            .map(|[w, h]| Rect::from_center_size(Point::ORIGIN, (w, h)));
        let pick_bounds = hit_only.then(|| {
            let mut b = canvas;
            if let Some(viewport) = viewport_clip {
                b = b.intersect(world.transform_rect_bbox(viewport).expand());
            }
            if let Some(SpatialHitMode::Pixel([x, y])) = hits {
                let (x, y) = (f64::from(x), f64::from(y));
                b = b.intersect(Rect::new(x, y, x + 1., y + 1.));
            }
            b
        });
        if pick_bounds.is_some_and(|b| b.width() <= 0. || b.height() <= 0.) {
            return;
        }
        let mut items = Contents {
            patches: (gpu_spatial && !pick).then(Vec::new),
            deferred_meshes: vec![],
            solids: vec![],
            hidden_strokes: vec![],
            planes: vec![],
            bounds: None,
            serial: 0,
            translucent: false,
            opacity_scopes: vec![],
            art_opacity: None,
            light: if space.light.is_some() {
                root_sample.light_dir
            } else {
                derived.map_or(root_sample.light_dir, |(_, _, _, _, os)| os.light_dir)
            },
            lighting: if space.lighting_explicit {
                root_sample.lighting
            } else {
                derived.map_or(root_sample.lighting, |(_, _, _, _, os)| os.lighting)
            },
            shadows: {
                let eff_lighting = if space.lighting_explicit {
                    root_sample.lighting
                } else {
                    derived.map_or(root_sample.lighting, |(_, _, _, _, os)| os.lighting)
                };
                let eff_shadows = if space.shadows.is_some() {
                    root_sample.shadows
                } else {
                    derived.map_or(root_sample.shadows, |(_, _, _, _, os)| os.shadows)
                };
                let eff_light_dir = if space.light.is_some() {
                    root_sample.light_dir
                } else {
                    derived.map_or(root_sample.light_dir, |(_, _, _, _, os)| os.light_dir)
                };
                let eff_bias = if space.shadow_bias.is_some() {
                    root_sample.shadow_bias
                } else {
                    derived.map_or(root_sample.shadow_bias, |(_, _, _, _, os)| os.shadow_bias)
                };
                (eff_shadows && eff_lighting != crate::scene::SpatialLightingPreset::None).then(
                    || crate::scene::SpatialShadowConfig {
                        light_dir: eff_light_dir.map(|v| v as f32),
                        bias: eff_bias,
                    },
                )
            },
            point_lights: Default::default(),
            fog: if space.fog.is_some() {
                root_sample.fog
            } else {
                derived.map_or(root_sample.fog, |(_, _, _, _, os)| os.fog)
            },
            dof: root_sample.dof,
            npr: root_sample.npr,
            raster_scale: scale,
            pick_bounds,
        };
        let root_pose = root_sample.root_pose();
        let owner_sections = derived.and_then(|(_, _, _, owner_settings, owner_sample)| {
            section_planes(owner_settings, owner_sample, root_pose, camera, None)
        });
        let root_sections =
            section_planes(settings, root_sample, root_pose, camera, owner_sections);
        let (traverse_root, in_target, filter) = if let Some((src, owner, target, _, _)) = derived {
            (
                owner,
                target == owner,
                SpaceTraversalFilter {
                    target: (target != owner).then_some(target),
                    hide_ids: &src.hide_ids,
                    derived: true,
                },
            )
        } else {
            (root, true, SpaceTraversalFilter::none())
        };
        for &id in &self.world.hierarchy(traverse_root).children {
            self.collect_space(
                id,
                world,
                camera,
                root_pose,
                None,
                root_sections.clone(),
                1.,
                1.,
                in_target,
                &filter,
                frame,
                out,
                &mut items,
            );
        }
        let Some(bounds) = items.bounds else { return };
        let opacity = if items.opacity_scopes.is_empty() {
            opacity
        } else {
            let plane_scale = self.spatial_raster_scale() * patches::magnification(world);
            let plane_quality = self.spatial_quality();
            for (_, surface) in &mut items.planes {
                surface.materialize(plane_scale, plane_quality);
            }
            objects::materialize_meshes(&mut items, camera, world);
            opacity * blend::extract_outer_opacity(&mut items)
        };
        let mut bounds = bounds.inflate(1., 1.).intersect(canvas).expand();
        if let Some(viewport) = viewport_clip {
            bounds = bounds.intersect(world.transform_rect_bbox(viewport).expand());
        }
        if let Some(SpatialHitMode::Pixel([x, y])) = hits {
            let (x, y) = (f64::from(x), f64::from(y));
            bounds = bounds.intersect(Rect::new(x, y, x + 1., y + 1.));
        }
        if bounds.width() <= 0. || bounds.height() <= 0. {
            return;
        }
        if !hit_only && let Some(root_label) = self.world.label(root) {
            self.record_precise_bounds(root.0, root_label, bounds);
        }
        if let Some(viewport) = viewport_clip
            && !hit_only
        {
            out.scene.push_clip(peniko::Fill::NonZero, world, &viewport);
        }
        if opacity < 1. && !hit_only {
            out.scene.push_layer(
                peniko::Fill::NonZero,
                peniko::BlendMode::default(),
                opacity,
                Affine::IDENTITY,
                &bounds,
            );
        }
        self.paint_model(root, &mut items, camera, world, bounds, pick, hit_only, out);
        if opacity < 1. && !hit_only {
            out.scene.pop_layer();
        }
        if viewport_clip.is_some() && !hit_only {
            out.scene.pop_layer();
        }
    }
    fn paint_model(
        &self,
        root: EntityId,
        items: &mut Contents,
        camera: Camera,
        world: Affine,
        bounds: Rect,
        pick: bool,
        hit_only: bool,
        out: &mut RenderOutputs,
    ) {
        if items.deferred_meshes.is_empty()
            && items.solids.is_empty()
            && items.planes.len() == 1
            && items.planes[0].1.sections.is_none()
            && !pick
        {
            items.planes[0].1.materialize(
                self.spatial_raster_scale() * patches::magnification(world),
                self.spatial_quality(),
            );
            out.scene.append(&items.planes[0].1.scene, None);
            return;
        }
        let scale = items.raster_scale;
        if let Some(mut layer) =
            patches::layer(items, bounds, scale, self.spatial_quality(), camera)
        {
            if !items.hidden_strokes.is_empty()
                && gpu_strokes::attach_hidden_strokes(&mut layer, items, camera, world)
            {
                out.scene.spatial_layer(layer);
                return;
            }
            if !items.hidden_strokes.is_empty() && !items.planes.is_empty() {
                let (solids, foreground) = patches::split_for_hidden_strokes(layer);
                if let Some(solids) = solids {
                    out.scene.spatial_layer(solids);
                }
                objects::materialize_meshes(items, camera, world);
                let bins = hidden_stroke::SolidBins::build(&items.solids, &items.opacity_scopes);
                for_pixels(bounds, scale, |chunk| {
                    hidden_stroke::paint_chunk(
                        items,
                        Some(&bins),
                        camera,
                        world,
                        chunk,
                        scale,
                        out.scene,
                    );
                });
                if let Some(foreground) = foreground {
                    out.scene.spatial_layer(foreground);
                }
            } else {
                if !layer.patches.is_empty() {
                    out.scene.spatial_layer(layer);
                }
                if !items.hidden_strokes.is_empty() {
                    objects::materialize_meshes(items, camera, world);
                    let bins =
                        hidden_stroke::SolidBins::build(&items.solids, &items.opacity_scopes);
                    for_pixels(bounds, scale, |chunk| {
                        hidden_stroke::paint_chunk(
                            items,
                            Some(&bins),
                            camera,
                            world,
                            chunk,
                            scale,
                            out.scene,
                        );
                    });
                }
            }
            return;
        }
        let plane_scale = self.spatial_raster_scale() * patches::magnification(world);
        let plane_quality = self.spatial_quality();
        for (_, surface) in &mut items.planes {
            surface.materialize(plane_scale, plane_quality);
        }
        objects::materialize_meshes(items, camera, world);
        let hidden_bins = (!hit_only && !items.hidden_strokes.is_empty())
            .then(|| hidden_stroke::SolidBins::build(&items.solids, &items.opacity_scopes));
        let space = cache::RasterSpace {
            world,
            camera,
            bounds,
            scale,
        };
        let cacheable = !pick && cache::cacheable(items, bounds, scale);
        if cacheable
            && self.eval_caches.spatial_rasters.borrow().paint(root, space, items, out.scene)
        {
            return;
        }

        let mut raster = cache::ModelRaster::default();
        let sample_artwork = blend::sample_artwork(items);
        let blend = items.translucent || !items.opacity_scopes.is_empty() || sample_artwork;
        let extent = if blend {
            // All solid intervals sharing a chunk use a 4 MiB working set.
            let side = if sample_artwork && !hit_only {
                512.
            } else {
                1024.
            };
            (side / blend::interval_budget(items).sqrt()).floor().max(1.) as usize
        } else {
            1024
        };
        pixel_chunks(bounds, scale, extent, |chunk| {
            let rasterize = if blend {
                blend::raster_chunk
            } else {
                Self::raster_chunk
            };
            raster.chunks.push(rasterize(
                items,
                hidden_bins.as_ref(),
                camera,
                world,
                chunk,
                scale,
                pick,
                hit_only,
                out,
            ));
        });
        if !hit_only {
            raster.paint(items, out.scene);
        }
        if cacheable {
            self.eval_caches.spatial_rasters.borrow_mut().insert(root, space, items, raster);
        }
    }
    fn raster_chunk(
        items: &Contents,
        hidden_bins: Option<&hidden_stroke::SolidBins>,
        camera: Camera,
        world: Affine,
        bounds: Rect,
        scale: f64,
        pick: bool,
        hit_only: bool,
        out: &mut RenderOutputs,
    ) -> cache::RasterChunk {
        let (w, h) = (bounds.width() as usize, bounds.height() as usize);
        let inv = world.inverse();
        let trace = |pt: Point, indices: &[usize]| {
            trace_solids(&items.solids, indices, pt, inv * pt, camera.inverse_distance)
        };
        let mut tiles = Tiles::new(&items.solids, &items.planes, bounds, scale);
        let paint_pixels = !hit_only && !items.solids.is_empty();
        let mut pixels = if paint_pixels {
            vec![0u8; w * h * 4]
        } else {
            Vec::new()
        };
        if paint_pixels && !camera.is_perspective() {
            tiles.classify_interiors(&items.solids, bounds, scale, inv);
        }
        let mut clips: BTreeMap<(usize, usize), Runs> = BTreeMap::new();
        let mut hits: BTreeMap<EntityId, Runs> = BTreeMap::new();

        let mut visible = Vec::with_capacity(items.planes.len());
        let mut previous = Vec::with_capacity(items.planes.len());
        for y in 0..h {
            let sy = (y as f64 + bounds.y0) / scale;
            let mut run = 0;
            let mut hit_start = 0;
            let mut last_hit = None;
            previous.clear();
            for x in 0..=w {
                visible.clear();
                let mut picked = None;
                if x < w {
                    let sx = (x as f64 + bounds.x0) / scale;
                    let pt = Point::new(sx + 0.5 / scale, sy + 0.5 / scale);
                    let tile = tiles.get(x, y);
                    let (best, center) = if pick || !tile.surfaces.is_empty() {
                        let candidates = if let Some(ref interior) = tile.interior {
                            std::slice::from_ref(&interior.index)
                        } else {
                            &tile.solids
                        };
                        trace(pt, candidates)
                    } else {
                        (f64::NEG_INFINITY, None)
                    };
                    let solid_order = center.map(|(order, _, _)| order);
                    picked = center.map(|(_, s, _)| s.id);
                    if paint_pixels && !tile.solids.is_empty() {
                        let color = if let Some(interior) = tile.interior {
                            interior.color
                        } else {
                            sample_rgba(sx, sy, 1. / scale, |p| {
                                trace(p, &tile.solids).1.map(|(_, s, n)| s.paint.rgba(n))
                            })
                        };
                        let offset = (y * w + x) * 4;
                        pixels[offset..offset + 4].copy_from_slice(&color);
                    }
                    for &i in &tile.surfaces {
                        let (order, surface) = &items.planes[i];
                        if !surface.bounds.contains(pt) {
                            continue;
                        }
                        let Some(depth) = surface.sample_depth(inv * pt, camera) else {
                            continue;
                        };
                        if depth > best + 1e-7
                            || (depth >= best - 1e-7 && solid_order.is_none_or(|n| *order > n))
                        {
                            visible.push((depth, i));
                        }
                    }
                    visible.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                    if pick {
                        for &(_, i) in visible.iter().rev() {
                            let surface = &items.planes[i].1;
                            if let Some(id) = surface
                                .sample_depth(inv * pt, camera)
                                .and_then(|depth| surface.pick(pt, depth))
                            {
                                picked = Some(id);
                                break;
                            }
                        }
                    }
                }
                if pick && picked != last_hit {
                    if let Some(id) = last_hit {
                        hits.entry(id).or_default().add(hit_start, x, y, bounds, scale);
                    }
                    hit_start = x;
                    last_hit = picked;
                }
                if !hit_only
                    && (x == w || !visible.iter().map(|p| p.1).eq(previous.iter().copied()))
                {
                    for (rank, &id) in previous.iter().enumerate() {
                        clips.entry((rank, id)).or_default().add(run, x, y, bounds, scale);
                    }
                    previous.clear();
                    previous.extend(visible.iter().map(|p| p.1));
                    run = x;
                }
            }
        }
        let mut image = Scene::new();
        if paint_pixels {
            draw_pixels(&mut image, bounds, scale, pixels);
        }
        hidden_stroke::paint_chunk(items, hidden_bins, camera, world, bounds, scale, &mut image);
        for (id, regions) in hits {
            out.hit_regions
                .extend(regions.rects.into_iter().map(|r| crate::timeline::HitRegion::new(id, r)));
        }
        let mut layers = vec![cache::RasterLayer::Image(image)];
        layers.extend(clips.into_iter().map(|((_, id), spans)| {
            let mut path = BezPath::new();
            for rect in spans.rects {
                path.extend(rect.path_elements(0.1));
            }
            cache::RasterLayer::Artwork(id, path)
        }));
        cache::RasterChunk {
            layers,
            samples: None,
            without_scope: None,
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn collect_space(
        &self,
        id: EntityId,
        world: Affine,
        cam: Camera,
        parent: Pose,
        owner_size: Option<[f32; 3]>,
        inherited_sections: Option<Arc<[SectionPlane]>>,
        parent_opacity: f32,
        parent_scale: f64,
        in_target: bool,
        filter: &SpaceTraversalFilter<'_>,
        frame: &RenderFrame,
        out: &mut RenderOutputs,
        items: &mut Contents,
    ) {
        if filter.is_hidden(id) {
            return;
        }
        let in_target_here = in_target || filter.target == Some(id);
        let t = frame.time_ms;
        let Some(g) = &self.world.geometry(id).projection else {
            return;
        };
        if t < self.world.first_seen(id) {
            return;
        }
        let draws_self = if self.eval_caches.solo_active.get() {
            let solo = self.eval_caches.solo.borrow();
            if !solo.is_reachable(id) {
                return;
            }
            solo.is_soloed(id)
        } else {
            true
        } && self.world.meta(id).visible;
        let overrides = frame.overrides.get_by_id(&self.world, id);
        let local_opacity = match overrides.and_then(|p| p.get("opacity")) {
            Some(crate::timeline::Value::Num(a)) => *a as f32,
            _ => self.world.style(id).opacity.get(t, 1.),
        };
        let opacity = parent_opacity * local_opacity;
        if opacity <= 0. {
            return;
        }
        let Some(sample) = self.model_sample_with_lighting(id, t, frame.overrides, items.lighting)
        else {
            return;
        };
        let mut visited = std::collections::HashSet::new();
        visited.insert(id);
        let pose = self.resolve_placed_pose(
            id,
            g,
            &sample,
            parent,
            owner_size,
            cam,
            parent_scale,
            t,
            frame.overrides,
            &mut visited,
        );
        let accumulated_scale = parent_scale
            * if g.kind() == Kind::Group {
                f64::from(sample.scale)
            } else {
                1.
            };
        let scaled_sample = if (accumulated_scale - 1.).abs() > 1e-12 {
            sample.with_scale(accumulated_scale)
        } else {
            sample
        };
        let sections = section_planes(g, scaled_sample, pose, cam, inherited_sections);
        let depth_scope = (items.patches.is_none() && opacity < 1. && g.kind() != Kind::Plane)
            .then_some(items.serial + 1);
        let layer_opacity = opacity;
        let opacity = if depth_scope.is_some() { 1. } else { opacity };
        items.serial += 1;
        let omit = !frame.paint_omissions.is_empty()
            && self.world.label(id).is_some_and(|label| frame.paint_omissions.contains(&label));
        match g.kind() {
            Kind::Box
            | Kind::Sphere
            | Kind::Cylinder
            | Kind::Curve
            | Kind::Line
            | Kind::Arrow
            | Kind::Tube
            | Kind::HeightField
            | Kind::Mesh
            | Kind::Torus
            | Kind::Extrude
            | Kind::Lathe
            | Kind::Sweep
            | Kind::Loft
            | Kind::Boolean
                if draws_self && in_target_here && !omit =>
            {
                self.collect_solid(
                    id,
                    g,
                    scaled_sample,
                    world,
                    cam,
                    pose,
                    opacity,
                    frame,
                    out,
                    items,
                    sections.as_ref(),
                );
            },
            Kind::Plane => {
                if draws_self && in_target_here && !omit {
                    self.collect_plane(
                        id,
                        world,
                        cam,
                        pose,
                        owner_size,
                        opacity,
                        accumulated_scale,
                        !filter.derived,
                        frame,
                        out,
                        items,
                        sections,
                    );
                }
                return;
            },
            Kind::Light if draws_self => {
                let (color, _) = self.model_colors(id, t, false, 1.0, overrides);
                let light = super::lighting::build_local_light(
                    pose,
                    scaled_sample.radius,
                    [color[0], color[1], color[2]],
                    scaled_sample.intensity,
                    scaled_sample.spot_dir,
                    scaled_sample.cone,
                    scaled_sample.penumbra,
                    opacity,
                );
                super::lighting::push_local_light(&mut items.point_lights, light);
                return;
            },
            Kind::Light => return,
            Kind::Group
            | Kind::Anchor
            | Kind::Box
            | Kind::Sphere
            | Kind::Cylinder
            | Kind::Curve
            | Kind::Line
            | Kind::Arrow
            | Kind::Tube
            | Kind::HeightField
            | Kind::Mesh
            | Kind::Torus
            | Kind::Extrude
            | Kind::Lathe
            | Kind::Sweep
            | Kind::Loft
            | Kind::Boolean => {},
            Kind::Space => return,
        }
        if g.kind() == Kind::Extrude {
            for &child in &self.world.hierarchy(id).children {
                if self.world.provenance(child).is_some_and(|p| {
                    p.synthesized == Some(crate::timeline::world::SynthesizedOrigin::ExtrudedFace)
                }) {
                    self.collect_space(
                        child,
                        world,
                        cam,
                        pose,
                        scaled_sample.face_owner(g.kind()),
                        sections.clone(),
                        opacity,
                        accumulated_scale,
                        in_target_here,
                        filter,
                        frame,
                        out,
                        items,
                    );
                }
            }
        } else if !matches!(g.kind(), Kind::Lathe | Kind::Sweep | Kind::Loft | Kind::Boolean) {
            for &child in &self.world.hierarchy(id).children {
                self.collect_space(
                    child,
                    world,
                    cam,
                    pose,
                    scaled_sample.face_owner(g.kind()),
                    sections.clone(),
                    opacity,
                    accumulated_scale,
                    in_target_here,
                    filter,
                    frame,
                    out,
                    items,
                );
            }
        }
        if let Some(first) = depth_scope {
            items.opacity_scopes.push(blend::OpacityScope {
                first,
                last: items.serial,
                opacity: layer_opacity,
            });
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn collect_plane(
        &self,
        id: EntityId,
        world: Affine,
        cam: Camera,
        pose: Pose,
        owner_size: Option<[f32; 3]>,
        opacity: f32,
        scale: f64,
        record_bounds: bool,
        frame: &RenderFrame,
        out: &mut RenderOutputs,
        items: &mut Contents,
        sections: Option<Arc<[SectionPlane]>>,
    ) {
        let Some(g) = &self.world.geometry(id).projection else {
            return;
        };
        let order = items.serial;
        let front = dot(cam.toward_eye(pose.o), pose.n);
        if front.abs() < 1e-10 || (!g.double_sided() && front < 0.) {
            return;
        }
        let surface_transform = world * cam.surface_affine(pose);
        let transform = if (scale - 1.).abs() > 1e-12 {
            surface_transform * Affine::scale(scale)
        } else {
            surface_transform
        };
        let mut scene = Scene::new();
        let parent_id = self.world.hierarchy(id).parent;
        let owner = parent_id
            .and_then(|p| self.world.geometry(p).projection.as_ref())
            .filter(|p| p.kind().has_faces());
        let (clip, clip_path) = if owner.is_some_and(|o| o.kind() == Kind::Extrude)
            && let Some(pid) = parent_id
        {
            let mut path = self.collect_2d_profile_path(
                pid,
                frame.time_ms,
                frame.scene_dimensions,
                frame.overrides,
            );
            if path.elements().is_empty() {
                (None, None)
            } else {
                if g.mount() == "bottom" {
                    path.apply_affine(Affine::scale_non_uniform(1.0, -1.0));
                }
                let bbox = path.bounding_box();
                (Some(bbox), Some(path))
            }
        } else {
            let clip = owner_size.map(|d| {
                let [w, h] = super::face_size(g.mount(), d.map(f64::from));
                Rect::from_center_size(Point::ORIGIN, (w, h))
            });
            let clip_path = clip.map(|r| {
                if owner.is_some_and(|g| g.kind() == Kind::Cylinder) {
                    Circle::new(Point::ORIGIN, r.width() * 0.5).to_path(0.1)
                } else {
                    r.to_path(0.1)
                }
            });
            (clip, clip_path)
        };
        if let Some(path) = &clip_path {
            scene.push_clip(peniko::Fill::NonZero, surface_transform, path);
        }
        let hit_start = out.hit_regions.len();
        let hits = if frame.debug_options.compute_hit_regions {
            let mut rendered = Some(Vec::new());
            out.with_scene_and_items(&mut scene, &mut rendered, |sub| {
                self.render_node_children_by_id(id, transform, 1., false, frame, sub)
            });
            let rendered = rendered.unwrap_or_default();
            let hits = self.surface_hits(id, &rendered, frame);
            if let Some(items) = out.program_items.as_mut() {
                items.extend(rendered);
            }
            hits
        } else {
            out.with_scene(&mut scene, |sub| {
                self.render_node_children_by_id(id, transform, 1., false, frame, sub)
            });
            Vec::new()
        };
        out.hit_regions.truncate(hit_start);
        if let Some(casters) = self.world.contact_casters.get(id) {
            self.paint_contacts(id, casters, transform, 1., frame, &mut scene);
        }
        if clip.is_some() {
            scene.pop_layer();
        }
        if scene
            .draws()
            .iter()
            .all(|d| matches!(d, crate::scene::Draw::Pop | crate::scene::Draw::Push { .. }))
        {
            return;
        }
        let canvas = Rect::new(
            0.,
            0.,
            frame.scene_dimensions.width as f64,
            frame.scene_dimensions.height as f64,
        );
        let unbaked_opacity = if clip.is_some() && opacity < 1. {
            let ink = coverage::known_ink_bounds(&scene).unwrap_or(canvas);
            let mut isolated = Scene::new();
            isolated.push_layer(
                peniko::Fill::NonZero,
                peniko::BlendMode::default(),
                opacity,
                Affine::IDENTITY,
                &ink,
            );
            isolated.append(&scene, None);
            isolated.pop_layer();
            scene = isolated;
            1.
        } else {
            opacity
        };
        let projection = cam.is_perspective().then_some(artwork::Projection {
            camera: cam,
            canvas: world,
            pose,
            ink_transform: transform,
        });
        if owner.is_some_and(|g| !g.flat) {
            scene.shade_paints(diffuse(dot(pose.n, items.light)));
        }
        let local = projection.as_ref().map(|p| {
            let ink = p.local_ink(&scene);
            let rect = clip
                .or_else(|| coverage::known_ink_bounds(&ink))
                .unwrap_or_else(|| transform.inverse().transform_rect_bbox(canvas));
            (ink, rect)
        });
        let bounds = projection.as_ref().zip(local.as_ref()).map_or_else(
            || {
                clip.map(|r| transform.transform_rect_bbox(r))
                    .unwrap_or_else(|| coverage::ink_bounds(&scene, canvas))
            },
            |(p, (_, rect))| p.bounds(*rect).intersect(canvas),
        );
        if !bounds.is_finite() || bounds.is_zero_area() {
            return;
        }
        let mut surface = Surface {
            hits,
            clip: clip_path.map(|path| transform * path),
            projection,
            pending_projection: local,
            unbaked_opacity,
            canvas,
            scene,
            normal: pose.n,
            constant: dot(pose.o, pose.n),
            front,
            bounds,
            sections: None,
        };
        let cut = sections::classify_surface(sections.as_deref(), &surface, cam, world.inverse());
        match cut {
            Cut::Drop => return,
            Cut::Intersects => surface.sections = sections,
            Cut::Keep => {},
        }
        if let Some(patches) = &mut items.patches
            && !patches::mount(
                patches,
                parent_id,
                g.mount(),
                transform,
                clip,
                &surface.scene,
                surface.unbaked_opacity,
                self.spatial_raster_scale() * patches::magnification(world),
                pose,
                cam,
                world,
                id,
                surface.sections.as_deref().filter(|_| cut == Cut::Intersects),
                g.section().is_some(),
            )
        {
            items.patches = None;
        }
        if frame.debug_options.compute_hit_regions
            && frame.debug_options.spatial_hits == SpatialHitMode::Bounds
        {
            if let Some(p) = &surface.projection {
                for hit in &surface.hits {
                    let face = transform.inverse().transform_rect_bbox(hit.bounds);
                    let extent = p.bounds(face).intersect(canvas);
                    if !extent.is_zero_area() {
                        out.hit_regions.push(HitRegion::new(hit.actor, extent));
                    }
                }
            } else {
                out.hit_regions.append(&mut surface.hits);
            }
        }
        if record_bounds && let Some(label) = self.world.label(id) {
            self.record_precise_bounds(id.0, label, bounds);
        }
        items.include(bounds);
        items.planes.push((order, surface));
    }
}

#[cfg(test)]
mod tests;
