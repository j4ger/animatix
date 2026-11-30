//! Orthographic ray intersections with opaque solids. Plane artwork stays in the
//! vector scene and is composited in ray order through scan-converted clips.
use super::{Camera, EntityId, Kind, Pose, Timeline, V3, math::*};
use crate::{
    primitives::{RenderFrame, RenderOutputs},
    scene::Scene,
    timeline::TrackAccessor,
};
use kurbo::{Affine, BezPath, Circle, Point, Rect, Shape};
use std::collections::{BTreeMap, HashMap};
mod cache;
mod patches;
mod plane_order;
pub(in crate::timeline) use cache::SpatialRasterCache;
mod coverage;
mod geometry;
mod objects;
use coverage::SurfaceHit;
use geometry::{Geometry, Vertex};

#[derive(Clone, Copy, PartialEq)]
enum Paint {
    Surface(usize),
    Solid {
        start: usize,
        end: usize,
        bounds: Rect,
    },
    Isolate(f32),
    EndIsolation,
}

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
    hits: Vec<SurfaceHit>,
    clip: Option<BezPath>,
    scene: Scene,
    normal: V3,
    constant: f64,
    front: f64,
    bounds: Rect,
}
impl Surface {
    fn depth(&self, q: V3) -> f64 {
        (self.constant - dot(q, self.normal)) / self.front
    }
}
struct Contents {
    patches: Option<Vec<patches::Patch>>,
    deferred_meshes: Vec<objects::DeferredMesh>,
    solids: Vec<(usize, Solid)>,
    planes: Vec<(usize, Surface)>,
    bounds: Option<Rect>,
    serial: usize,
    authored: bool,
    light: V3,
    paint: Vec<Paint>,
}
impl Contents {
    fn include(&mut self, b: Rect) {
        self.bounds = Some(self.bounds.map_or(b, |r| r.union(b)));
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
        if world.determinant().abs() < 1e-12 {
            return;
        }
        let Some(root_sample) = self.model_sample(root, frame.time_ms, Some(frame.overrides))
        else {
            return;
        };
        let camera = Camera::new(root_sample.view);
        let mut items = Contents {
            patches: (self.eval_caches.gpu_spatial.get()
                && !settings.authored
                && !frame.debug_options.compute_hit_regions)
                .then(Vec::new),
            deferred_meshes: vec![],
            solids: vec![],
            planes: vec![],
            bounds: None,
            serial: 0,
            authored: settings.authored,
            light: settings.light,
            paint: vec![],
        };
        for &id in &self.world.hierarchy(root).children {
            self.collect_space(id, world, camera, Pose::ID, None, 1., frame, out, &mut items);
        }
        let Some(bounds) = items.bounds else { return };
        let canvas = Rect::new(
            0.,
            0.,
            frame.scene_dimensions.width as f64,
            frame.scene_dimensions.height as f64,
        );
        let bounds = bounds.inflate(1., 1.).intersect(canvas).expand();
        if bounds.width() <= 0. || bounds.height() <= 0. {
            return;
        }
        if opacity < 1. {
            out.scene.push_layer(
                peniko::Fill::NonZero,
                peniko::BlendMode::default(),
                opacity,
                Affine::IDENTITY,
                &bounds,
            );
        }
        self.paint_model(
            root,
            &mut items,
            camera,
            world,
            bounds,
            frame.debug_options.compute_hit_regions,
            out,
        );
        if opacity < 1. {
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
        out: &mut RenderOutputs,
    ) {
        if items.deferred_meshes.is_empty()
            && items.solids.is_empty()
            && items.planes.len() == 1
            && !pick
            && !items.authored
        {
            out.scene.append(&items.planes[0].1.scene, None);
            return;
        }
        let scale = if pick {
            self.raster_scale()
        } else {
            self.spatial_raster_scale()
        };
        if let Some(layer) = patches::layer(items, bounds, scale) {
            out.scene.spatial_layer(layer);
            return;
        }
        objects::materialize_meshes(items, camera, world);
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
        if items.authored {
            for &op in &items.paint {
                if let Paint::Solid {
                    start,
                    end,
                    bounds: actor_bounds,
                } = op
                {
                    let mut image = Scene::new();
                    paint_actor_solids(
                        &items.solids[start..end],
                        actor_bounds,
                        world,
                        bounds,
                        scale,
                        &mut image,
                    );
                    raster.authored.push(image);
                }
            }
        }
        if !items.authored || pick {
            // Bound each transient RGBA allocation and GPU image dimension.
            for_pixels(bounds, scale, |chunk| {
                raster
                    .chunks
                    .push(Self::raster_chunk(items, camera, world, chunk, scale, pick, out));
            });
        }
        raster.paint(items, bounds, out.scene);
        if cacheable {
            self.eval_caches.spatial_rasters.borrow_mut().insert(root, space, items, raster);
        }
    }
    fn raster_chunk(
        items: &Contents,
        camera: Camera,
        world: Affine,
        bounds: Rect,
        scale: f64,
        pick: bool,
        out: &mut RenderOutputs,
    ) -> cache::RasterChunk {
        let (w, h) = (bounds.width() as usize, bounds.height() as usize);
        let inv = world.inverse();
        let trace = |pt: Point, indices: &[usize]| {
            trace_solids(&items.solids, indices, pt, inv * pt, items.authored)
        };
        let mut tiles = Tiles::new(&items.solids, &items.planes, bounds, scale);
        let paint_pixels = !items.authored && !items.solids.is_empty();
        let mut pixels = if paint_pixels {
            vec![0u8; w * h * 4]
        } else {
            Vec::new()
        };
        if paint_pixels {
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
                    let q = if tile.surfaces.is_empty() {
                        [0.; 3]
                    } else {
                        let local = inv * pt;
                        add(mul(camera.right, local.x), mul(camera.down, local.y))
                    };
                    for &i in &tile.surfaces {
                        let (order, surface) = &items.planes[i];
                        if !surface.bounds.contains(pt) {
                            continue;
                        }
                        let depth = surface.depth(q);
                        if if items.authored {
                            solid_order.is_none_or(|v| *order > v)
                        } else {
                            depth > best + 1e-7
                                || (depth >= best - 1e-7 && solid_order.is_none_or(|n| *order > n))
                        } {
                            visible.push((if items.authored { *order as f64 } else { depth }, i));
                        }
                    }
                    visible.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                    if pick {
                        for &(_, i) in visible.iter().rev() {
                            let surface = &items.planes[i].1;
                            if surface.clip.as_ref().is_some_and(|clip| !clip.contains(pt)) {
                                continue;
                            }
                            if let Some(hit) = surface.hits.iter().rev().find(|h| h.contains(pt)) {
                                picked = Some(hit.id);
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
                if !items.authored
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
        for (id, regions) in hits {
            out.hit_regions.extend(regions.rects.into_iter().map(|r| (id, r)));
        }
        let clips = clips
            .into_iter()
            .map(|((_, id), spans)| {
                let mut path = BezPath::new();
                for rect in spans.rects {
                    path.extend(rect.path_elements(0.1));
                }
                (id, path)
            })
            .collect();
        cache::RasterChunk { image, clips }
    }
    fn collect_space(
        &self,
        id: EntityId,
        world: Affine,
        cam: Camera,
        parent: Pose,
        owner_size: Option<[f32; 3]>,
        parent_opacity: f32,
        frame: &RenderFrame,
        out: &mut RenderOutputs,
        items: &mut Contents,
    ) {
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
        let overrides = self.world.label(id).and_then(|label| frame.overrides.get(label));
        let local_opacity = match overrides.and_then(|p| p.get("opacity")) {
            Some(crate::timeline::Value::Num(a)) => *a as f32,
            _ => self.world.style(id).opacity.get(t, 1.),
        };
        if !items.authored
            && draws_self
            && overrides.is_some_and(|p| p.contains_key("opacity"))
            && matches!(
                g.kind,
                Kind::Group
                    | Kind::Box
                    | Kind::Sphere
                    | Kind::Cylinder
                    | Kind::Curve
                    | Kind::Line
                    | Kind::Arrow
                    | Kind::HeightField
                    | Kind::Mesh
            )
            && local_opacity > 0.
            && local_opacity < 1.
        {
            self.report_spatial_alpha(id, t);
            return;
        }
        let opacity = parent_opacity * local_opacity;
        if opacity <= 0. {
            return;
        }
        let Some(sample) = self.model_sample(id, t, Some(frame.overrides)) else {
            return;
        };
        let pose = sample.placed(g, parent, owner_size, cam);
        let isolate =
            items.authored && opacity < 1. && (g.kind == Kind::Group || g.kind.has_faces());
        if isolate {
            items.paint.push(Paint::Isolate(opacity));
        }
        let opacity = if isolate { 1. } else { opacity };
        items.serial += 1;
        let omit = !frame.paint_omissions.is_empty()
            && self.world.label(id).is_some_and(|label| frame.paint_omissions.contains(&label));
        match g.kind {
            Kind::Box
            | Kind::Sphere
            | Kind::Cylinder
            | Kind::Curve
            | Kind::Line
            | Kind::Arrow
            | Kind::HeightField
            | Kind::Mesh
                if draws_self && !omit =>
            {
                self.collect_solid(id, g, sample, world, cam, pose, opacity, frame, out, items);
            },
            Kind::Plane => {
                self.collect_plane(id, world, cam, pose, owner_size, opacity, frame, out, items);
                return;
            },
            Kind::Group
            | Kind::Box
            | Kind::Sphere
            | Kind::Cylinder
            | Kind::Curve
            | Kind::Line
            | Kind::Arrow
            | Kind::HeightField
            | Kind::Mesh => {},
            Kind::Space => return,
        }
        for &child in &self.world.hierarchy(id).children {
            self.collect_space(
                child,
                world,
                cam,
                pose,
                sample.face_owner(g.kind),
                opacity,
                frame,
                out,
                items,
            );
        }
        if isolate {
            items.paint.push(Paint::EndIsolation);
        }
    }
    fn report_spatial_alpha(&self, id: EntityId, time_ms: u64) {
        let mut diagnostics = self.eval_caches.runtime_diagnostics.borrow_mut();
        let d=crate::diagnostics::Diagnostic::error(crate::diagnostics::DiagnosticCode::InvalidPropertyValue,crate::diagnostics::DiagnosticPhase::Render,format!("Partial opacity on a model group or solid at {time_ms}ms requires Space3D order authored")).with_subject(self.world.label(id).unwrap_or(""));
        if !diagnostics.contains(&d) {
            diagnostics.push(d);
        }
    }
    fn collect_plane(
        &self,
        id: EntityId,
        world: Affine,
        cam: Camera,
        pose: Pose,
        owner_size: Option<[f32; 3]>,
        opacity: f32,
        frame: &RenderFrame,
        out: &mut RenderOutputs,
        items: &mut Contents,
    ) {
        let Some(g) = &self.world.geometry(id).projection else {
            return;
        };
        let order = items.serial;
        let front = dot(cam.eye, pose.n);
        if front.abs() < 1e-8 || (!g.double_sided && front < 0.) {
            return;
        }
        let transform = world * cam.affine(pose);
        let mut scene = Scene::new();
        let parent_id = self.world.hierarchy(id).parent;
        let owner = parent_id
            .and_then(|p| self.world.geometry(p).projection.as_ref())
            .filter(|p| p.kind.has_faces());
        let clip = owner_size.map(|d| {
            let [w, h] = super::face_size(&g.mount, d.map(f64::from));
            Rect::from_center_size(Point::ORIGIN, (w, h))
        });
        let clip_path = clip.map(|r| {
            if owner.is_some_and(|g| g.kind == Kind::Cylinder) {
                Circle::new(Point::ORIGIN, r.width() * 0.5).to_path(0.1)
            } else {
                r.to_path(0.1)
            }
        });
        if let Some(path) = &clip_path {
            scene.push_clip(peniko::Fill::NonZero, transform, path);
        }
        let hit_start = out.hit_regions.len();
        let hits = if frame.debug_options.compute_hit_regions {
            let mut rendered = Some(Vec::new());
            out.with_scene_and_items(&mut scene, &mut rendered, |sub| {
                self.render_node_children_by_id(id, transform, opacity, false, frame, sub)
            });
            let rendered = rendered.unwrap_or_default();
            let hits = self.surface_hits(id, &rendered, frame);
            if let Some(items) = out.program_items.as_mut() {
                items.extend(rendered);
            }
            hits
        } else {
            out.with_scene(&mut scene, |sub| {
                self.render_node_children_by_id(id, transform, opacity, false, frame, sub)
            });
            Vec::new()
        };
        out.hit_regions.truncate(hit_start);
        if let Some(casters) = self.world.contact_casters.get(id) {
            self.paint_contacts(id, casters, transform, opacity, frame, &mut scene);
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
        let bounds = clip.map(|r| transform.transform_rect_bbox(r)).unwrap_or_else(|| {
            coverage::ink_bounds(
                &scene,
                Rect::new(
                    0.,
                    0.,
                    frame.scene_dimensions.width as f64,
                    frame.scene_dimensions.height as f64,
                ),
            )
        });
        if owner.is_some_and(|g| !g.flat) {
            scene.shade_paints(diffuse(dot(pose.n, items.light)));
        }
        if let Some(patches) = &mut items.patches
            && !patches::mount(
                patches,
                parent_id,
                &g.mount,
                transform,
                clip,
                &scene,
                self.spatial_raster_scale() * patches::magnification(world),
                pose,
                cam,
                id,
            )
        {
            items.patches = None;
        }
        items.include(bounds);
        items.paint.push(Paint::Surface(items.planes.len()));
        items.planes.push((
            order,
            Surface {
                hits,
                clip: clip_path.map(|path| transform * path),
                scene,
                normal: pose.n,
                constant: dot(pose.o, pose.n),
                front,
                bounds,
            },
        ));
    }
}

#[cfg(test)]
mod tests;
