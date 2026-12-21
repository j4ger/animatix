//! Collect depth geometry once per actor and camera sample.
use super::super::{ModelSample, ProjectedGeometry, model::MeshInstance};
use super::*;
use crate::primitives::{
    sample_shape_style,
    styling::{override_color, sample_stroke_progress},
};
use crate::scene::{SpatialMesh, SpatialTexture, SpatialWireframe};
use crate::timeline::Value;
use std::sync::Arc;

impl Timeline {
    pub(super) fn collect_solid(
        &self,
        id: EntityId,
        g: &ProjectedGeometry,
        sample: ModelSample,
        world: Affine,
        cam: Camera,
        pose: Pose,
        opacity: f32,
        frame: &RenderFrame,
        out: &mut RenderOutputs,
        items: &mut Contents,
        cuts: Option<&Arc<[SectionPlane]>>,
    ) {
        let t = frame.time_ms;
        let tracks = self.world.style(id);
        let overrides = frame.overrides.get_by_id(&self.world, id);
        let stroke = g.path.is_some();
        let (color, hidden_stroke) = self.model_colors(id, t, stroke, opacity, overrides);
        if g.kind == Kind::Boolean {
            self.collect_boolean_solid(
                id, g, sample, color, world, cam, pose, opacity, frame, out, items, cuts,
            );
            return;
        }
        let env = frame.frame_env.unwrap_or(&self.env);
        let Ok(mesh) = self.resolve_solid_mesh(id, g, sample, t, env, overrides, tracks, frame)
        else {
            return;
        };
        let cut_planes = cuts.map(|cuts| cuts.as_ref());
        let Some(cut) = classify_solid_cut(cut_planes, g, sample, pose, mesh.as_deref()) else {
            return;
        };
        configure_gpu_solid_patches(
            items,
            id,
            sample,
            g,
            pose,
            cam,
            world,
            color,
            cuts,
            cut,
            mesh.is_some(),
        );
        let surface_wireframe = g.surface.as_ref().and_then(|surface| {
            let style = sample_shape_style(tracks, self.world.caps(id), t, overrides);
            let width = style.stroke_width;
            if !(width.is_finite() && width > 0.0) {
                return None;
            }
            let (stroke_color, _) = self.model_colors(id, t, true, opacity, overrides);
            if stroke_color[3] <= 0.0 {
                return None;
            }
            let scale_px = (items.raster_scale * patches::magnification(world)).max(1e-3) as f32;
            Some((
                f64::from(width),
                SpatialWireframe {
                    color: stroke_color,
                    width_px: width * scale_px,
                    cells: surface.resolution().saturating_sub(1) as f32,
                },
            ))
        });
        let any_surface_ink = color[3] > 0. || surface_wireframe.is_some();
        let start = items.solids.len();
        let mut bounds: Option<Rect> = None;
        let gpu_mesh = items.patches.is_some() && any_surface_ink;
        let mut hidden_phase = 0.0;
        let light = items.light;
        let raster_scale = items.raster_scale;
        let pick_bounds = items.pick_bounds;
        let mut add_geometry = |(geometry, piece_bounds): (Geometry, Rect),
                                paint: Option<SolidPaint>| {
            if !piece_bounds.is_finite() || piece_bounds.is_zero_area() {
                return;
            }
            let piece_cut = if stroke {
                sections::classify_piece(cut_planes, &geometry, cam)
            } else {
                cut
            };
            if let Some(hidden_color) = hidden_stroke.filter(|_| color[3] > 0.) {
                record_hidden_stroke_piece(
                    items,
                    id,
                    &geometry,
                    world,
                    hidden_color,
                    piece_cut,
                    cuts,
                    &mut hidden_phase,
                );
            }
            if piece_cut == Cut::Drop {
                return;
            }
            bounds = Some(bounds.map_or(piece_bounds, |b| b.union(piece_bounds)));
            if color[3] > 0. {
                if stroke && let Some(patches) = &mut items.patches {
                    let piece_sections =
                        cuts.filter(|_| piece_cut == Cut::Intersects).map(Arc::as_ref);
                    if gpu_strokes::push_line_piece(
                        patches,
                        id,
                        &geometry,
                        world,
                        cam,
                        color,
                        piece_sections,
                    ) {
                        if patches.len() > patches::MAX_PATCHES {
                            items.patches = None;
                        }
                    } else {
                        items.patches = None;
                    }
                }
                items.solids.push((
                    items.serial,
                    Solid {
                        id,
                        bounds: piece_bounds,
                        sections: cuts.filter(|_| piece_cut == Cut::Intersects).cloned(),
                        paint: paint.unwrap_or_else(|| {
                            SolidPaint::new(color, stroke || g.flat, &geometry, light, cam)
                        }),
                        geometry,
                    },
                ));
            }
        };
        if let Some(path) = &g.path {
            self.collect_model_path(
                id,
                g.kind,
                path,
                t,
                env,
                overrides,
                cam,
                pose,
                world,
                &mut |piece| add_geometry(piece, None),
            );
        } else if let Some(instance) = &g.mesh {
            let sections = cuts.filter(|_| cut == Cut::Intersects).cloned();
            if gpu_mesh {
                bounds = submit_imported_mesh(
                    instance,
                    id,
                    cam,
                    pose,
                    world,
                    color,
                    g.flat,
                    sample.material,
                    sections,
                    items,
                );
            } else {
                collect_imported_mesh(
                    instance,
                    cam,
                    pose,
                    world,
                    color,
                    g.flat,
                    light,
                    raster_scale,
                    pick_bounds,
                    &mut |piece, paint| add_geometry(piece, Some(paint)),
                );
            }
        } else if let Some(mesh) = mesh {
            if gpu_mesh {
                let sections = cuts.filter(|_| cut == Cut::Intersects).cloned();
                bounds = Some(submit_procedural_mesh(
                    mesh,
                    id,
                    g.flat,
                    sample.material,
                    pose,
                    cam,
                    world,
                    color,
                    surface_wireframe,
                    sections,
                    items,
                ));
            } else {
                collect_mesh(&mesh, cam, pose, world, 1., pick_bounds, &mut |piece, _, _| {
                    add_geometry(piece, None)
                });
                if let Some((wire_width, wf)) = surface_wireframe {
                    collect_surface_wireframe_cpu(
                        &mesh,
                        wire_width,
                        wf,
                        id,
                        cam,
                        pose,
                        world,
                        cut_planes,
                        cuts,
                        light,
                        items,
                        &mut bounds,
                    );
                }
            }
        } else if let Some(piece) = analytic_geometry(g.kind, sample, pose, cam, world) {
            add_geometry(piece, None);
        }
        if let Some(bounds) = bounds {
            items.translucent |= (color[3] > 0. && color[3] < 1.)
                || surface_wireframe.is_some_and(|(_, wf)| color[3] < 1. && wf.color[3] < 1.);
            self.finalize_solid_bounds(
                id,
                cam,
                pose,
                world,
                opacity,
                bounds,
                any_surface_ink,
                start,
                frame,
                out,
                items,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_solid_mesh(
        &self,
        id: EntityId,
        g: &ProjectedGeometry,
        sample: ModelSample,
        t: u64,
        env: &super::super::Environment,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
        tracks: &crate::timeline::StyleTracks,
        frame: &RenderFrame,
    ) -> Result<Option<Arc<SpatialMesh>>, ()> {
        match sample_mesh(g, t, env, overrides, tracks, sample.radius).transpose() {
            Ok(Some(mesh)) => Ok(Some(mesh)),
            Ok(None) => Ok(self.procedural_mesh_for(
                id,
                g,
                sample,
                t,
                frame.scene_dimensions,
                frame.overrides,
            )),
            Err(message) => {
                self.report_model_geometry(id, t, message);
                Err(())
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finalize_solid_bounds(
        &self,
        id: EntityId,
        cam: Camera,
        pose: Pose,
        world: Affine,
        opacity: f32,
        bounds: Rect,
        visible: bool,
        start: usize,
        frame: &RenderFrame,
        out: &mut RenderOutputs,
        items: &mut Contents,
    ) {
        let [cx, cy] = cam.project(pose.o).unwrap_or([0.; 2]);
        self.record_spatial_solid(id, world * Affine::translate((cx, cy)), opacity, bounds, out);
        if frame.debug_options.compute_hit_regions
            && frame.debug_options.spatial_hits == SpatialHitMode::Bounds
            && visible
        {
            out.hit_regions.push(HitRegion::new(id, bounds));
        }
        items.include(bounds);
        let _ = start;
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_boolean_solid(
        &self,
        id: EntityId,
        g: &ProjectedGeometry,
        sample: ModelSample,
        parent_color: [f32; 4],
        world: Affine,
        cam: Camera,
        pose: Pose,
        opacity: f32,
        frame: &RenderFrame,
        out: &mut RenderOutputs,
        items: &mut Contents,
        cuts: Option<&Arc<[SectionPlane]>>,
    ) {
        let batches = self.evaluate_3d_boolean_batches(id, g, sample, parent_color, opacity, frame);
        if batches.is_empty() {
            return;
        }
        let cut_planes = cuts.map(|cuts| cuts.as_ref());
        let batch_cuts: Vec<Cut> = batches
            .iter()
            .map(|b| sections::classify_mesh(cut_planes, pose, b.mesh.bounds))
            .collect();
        if batch_cuts.iter().all(|&c| c == Cut::Drop) {
            return;
        }
        let any_intersects = batch_cuts.contains(&Cut::Intersects);
        if any_intersects
            && !cuts.is_some_and(|planes| {
                sections::gpu_clip_planes(Some(planes.as_ref()), pose, 1.).is_some()
            })
        {
            items.patches = None;
        }
        let start = items.solids.len();
        let mut bounds: Option<Rect> = None;
        let mut any_visible = false;
        let light = items.light;
        for (batch, batch_cut) in batches.into_iter().zip(batch_cuts) {
            if batch_cut == Cut::Drop || batch.mesh.triangles.is_empty() {
                continue;
            }
            let batch_color = batch.style.color;
            if batch_color[3] <= 0. {
                continue;
            }
            any_visible = true;
            items.translucent |= batch_color[3] < 1.;
            if items.patches.is_some() {
                let batch_bounds = DeferredMesh {
                    mesh: batch.mesh,
                    pose,
                    color: batch_color,
                    flat: batch.style.flat,
                    material: batch.style.material,
                    order: items.serial,
                    id,
                    scale: 1.,
                    texture: None,
                    wireframe: None,
                    sections: cuts.filter(|_| batch_cut == Cut::Intersects).cloned(),
                }
                .submit(items, cam, world);
                if batch_bounds.is_finite() && !batch_bounds.is_zero_area() {
                    bounds = Some(bounds.map_or(batch_bounds, |b| b.union(batch_bounds)));
                }
            } else {
                let batch_sections = cuts.filter(|_| batch_cut == Cut::Intersects).cloned();
                collect_mesh(
                    &batch.mesh,
                    cam,
                    pose,
                    world,
                    1.,
                    items.pick_bounds,
                    &mut |(geometry, piece_bounds), _, _| {
                        if !piece_bounds.is_finite() || piece_bounds.is_zero_area() {
                            return;
                        }
                        bounds = Some(bounds.map_or(piece_bounds, |b| b.union(piece_bounds)));
                        items.solids.push((
                            items.serial,
                            Solid {
                                id,
                                bounds: piece_bounds,
                                sections: batch_sections.clone(),
                                paint: SolidPaint::new(
                                    batch_color,
                                    batch.style.flat,
                                    &geometry,
                                    light,
                                    cam,
                                ),
                                geometry,
                            },
                        ));
                    },
                );
            }
        }
        if let Some(bounds) = bounds {
            self.finalize_solid_bounds(
                id,
                cam,
                pose,
                world,
                opacity,
                bounds,
                any_visible,
                start,
                frame,
                out,
                items,
            );
        }
    }

    fn collect_model_path(
        &self,
        id: EntityId,
        kind: Kind,
        path: &super::super::plot::ModelPath,
        t: u64,
        env: &super::super::Environment,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
        cam: Camera,
        pose: Pose,
        world: Affine,
        add_geometry: &mut impl FnMut((Geometry, Rect)),
    ) {
        let tracks = self.world.style(id);
        match path.segments(t, env, overrides) {
            Ok(segments) => {
                let progress = sample_stroke_progress(tracks, t, overrides);
                let style = sample_shape_style(tracks, self.world.caps(id), t, overrides);
                let width = f64::from(style.stroke_width);
                let arrow = (kind == Kind::Arrow).then(|| {
                    overrides
                        .and_then(|p| match p.get("head_size") {
                            Some(Value::Num(n)) if n.is_finite() => Some(*n),
                            _ => None,
                        })
                        .unwrap_or_else(|| {
                            f64::from(self.world.shape_or_default(id).head_size.get(t, 10.))
                        })
                        .max(1.)
                });
                collect_strokes(&segments, progress, width, arrow, cam, pose, world, add_geometry);
            },
            Err(message) => self.report_model_geometry(id, t, message),
        }
    }

    pub(in crate::timeline::projection) fn model_colors(
        &self,
        id: EntityId,
        t: u64,
        stroke: bool,
        opacity: f32,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> ([f32; 4], Option<[f32; 4]>) {
        let tracks = self.world.style(id);
        let color_override = overrides.and_then(|values| {
            if stroke {
                override_color(values, "stroke")
                    .or_else(|| override_color(values, "stroke_color"))
                    .or_else(|| override_color(values, "color"))
            } else {
                override_color(values, "color")
            }
        });
        // Authored colors and both stroke aliases are written to the shared
        // track by the usual actor declaration and assignment paths.
        let mut color = color_override.unwrap_or_else(|| {
            if stroke {
                tracks.stroke_color.get(t, [1.; 4])
            } else {
                tracks.color.get(t, [1.; 4])
            }
        });
        let mut hidden_stroke = overrides
            .and_then(|values| override_color(values, "hidden_stroke"))
            .or_else(|| {
                tracks
                    .extras()
                    .and_then(|e| e.hidden_stroke.as_ref())
                    .map(|track| track.evaluate(t))
            });
        if let Some(hidden) = &mut hidden_stroke {
            hidden[3] *= opacity;
        }
        color[3] *= opacity;
        (color, hidden_stroke)
    }

    fn report_model_geometry(&self, id: EntityId, time_ms: u64, message: String) {
        use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
        let diagnostic = Diagnostic::error(
            DiagnosticCode::InvalidPropertyValue,
            DiagnosticPhase::Render,
            format!("{message} at {time_ms}ms"),
        )
        .with_subject(self.world.label(id).unwrap_or(""));
        let mut diagnostics = self.eval_caches.runtime_diagnostics.borrow_mut();
        if !diagnostics.contains(&diagnostic) {
            diagnostics.push(diagnostic);
        }
    }
}

fn classify_solid_cut(
    cut_planes: Option<&[SectionPlane]>,
    g: &ProjectedGeometry,
    sample: ModelSample,
    pose: Pose,
    mesh: Option<&SpatialMesh>,
) -> Option<Cut> {
    let cut = if let Some(mesh) = mesh {
        if mesh.triangles.is_empty() {
            return None;
        }
        sections::classify_mesh(cut_planes, pose, mesh.bounds)
    } else if let Some((instance, planes)) = g.mesh.as_deref().zip(cut_planes) {
        sections::classify_mesh(Some(planes), pose, instance.scaled_bounds())
    } else {
        classify_analytic(cut_planes, g.kind, sample, pose)
    };
    (cut != Cut::Drop).then_some(cut)
}

#[allow(clippy::too_many_arguments)]
fn record_hidden_stroke_piece(
    items: &mut Contents,
    id: EntityId,
    geometry: &Geometry,
    world: Affine,
    hidden_color: [f32; 4],
    piece_cut: Cut,
    cuts: Option<&Arc<[SectionPlane]>>,
    hidden_phase: &mut f64,
) {
    // A discarded span still contributes its length to the dash phase.
    let start = items.hidden_strokes.len();
    hidden_stroke::record(items, id, geometry, world, hidden_color, hidden_phase);
    match piece_cut {
        Cut::Drop => items.hidden_strokes.truncate(start),
        Cut::Intersects => {
            for stroke in &mut items.hidden_strokes[start..] {
                stroke.sections = cuts.cloned();
            }
        },
        Cut::Keep => {},
    }
}

#[allow(clippy::too_many_arguments)]
fn submit_procedural_mesh(
    mesh: Arc<SpatialMesh>,
    id: EntityId,
    flat: bool,
    material: crate::scene::SpatialMaterial,
    pose: Pose,
    cam: Camera,
    world: Affine,
    color: [f32; 4],
    wireframe: Option<(f64, SpatialWireframe)>,
    sections: Option<Arc<[SectionPlane]>>,
    items: &mut Contents,
) -> Rect {
    DeferredMesh {
        mesh,
        pose,
        color,
        flat,
        material,
        order: items.serial,
        id,
        scale: 1.,
        texture: None,
        wireframe,
        sections,
    }
    .submit(items, cam, world)
}

#[allow(clippy::too_many_arguments)]
fn configure_gpu_solid_patches(
    items: &mut Contents,
    id: EntityId,
    sample: ModelSample,
    geometry: &ProjectedGeometry,
    pose: Pose,
    camera: Camera,
    world: Affine,
    color: [f32; 4],
    cuts: Option<&Arc<[SectionPlane]>>,
    cut: Cut,
    has_mesh: bool,
) {
    let sectioned_gpu_supported = cut != Cut::Intersects
        || (matches!(geometry.kind, Kind::Box | Kind::Sphere | Kind::Cylinder)
            || geometry.mesh.is_some()
            || geometry.surface.is_some()
            || geometry.tube.is_some()
            || has_mesh)
            && cuts.is_some_and(|planes| {
                let scale = match geometry.kind {
                    Kind::Sphere => f64::from(sample.radius),
                    _ => geometry.mesh.as_ref().map_or(1., |instance| instance.scale),
                };
                sections::gpu_clip_planes(Some(planes.as_ref()), pose, scale).is_some()
            });
    if !sectioned_gpu_supported {
        items.patches = None;
    }
    if color[3] > 0.
        && !has_mesh
        && let Some(patches) = &mut items.patches
        && matches!(geometry.kind, Kind::Box | Kind::Sphere | Kind::Cylinder)
    {
        patches::collect(
            patches,
            id,
            sample,
            geometry,
            pose,
            camera,
            world,
            items.light,
            color,
            cuts.filter(|_| cut == Cut::Intersects).map(|planes| planes.as_ref()),
        );
        if patches.len() > patches::MAX_PATCHES {
            items.patches = None;
        }
    }
}

fn sample_mesh(
    g: &ProjectedGeometry,
    time: u64,
    env: &super::super::Environment,
    overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    tracks: &crate::timeline::StyleTracks,
    radius: f32,
) -> Option<Result<Arc<crate::scene::SpatialMesh>, String>> {
    if let Some(surface) = &g.surface {
        Some(surface.mesh(time, env, overrides.and_then(|p| p.get("func"))))
    } else if let Some(tube) = &g.tube {
        let progress = sample_stroke_progress(tracks, time, overrides);
        let taper = g.taper_at(time, overrides);
        Some(tube.mesh(time, env, overrides, f64::from(radius), progress, taper))
    } else {
        None
    }
}

pub(in crate::timeline::projection) fn perspective_bounds(
    kind: Kind,
    sample: ModelSample,
    pose: Pose,
    camera: Camera,
    world: Affine,
) -> Option<Rect> {
    analytic_geometry(kind, sample, pose, camera, world).map(|(_, bounds)| bounds)
}

fn analytic_geometry(
    kind: Kind,
    sample: ModelSample,
    pose: Pose,
    cam: Camera,
    world: Affine,
) -> Option<(Geometry, Rect)> {
    match kind {
        Kind::Cylinder => Some(Geometry::cylinder(
            pose,
            f64::from(sample.radius),
            f64::from(sample.height) * 0.5,
            cam,
            world,
        )),
        Kind::Box | Kind::Sphere => {
            let half = if kind == Kind::Box {
                sample.dimensions.map(|v| f64::from(v) / 2.)
            } else {
                [f64::from(sample.radius); 3]
            };
            Some(Geometry::box_or_sphere(kind, pose, half, cam, world))
        },
        _ => None,
    }
}

fn classify_analytic(
    cuts: Option<&[SectionPlane]>,
    kind: Kind,
    sample: ModelSample,
    pose: Pose,
) -> Cut {
    match kind {
        Kind::Box => sections::classify_model(cuts, pose, [0.; 3], |n| {
            dot(n.map(f64::abs), sample.dimensions.map(|v| f64::from(v) * 0.5))
        }),
        Kind::Sphere => sections::classify_model(cuts, pose, [0.; 3], |_| f64::from(sample.radius)),
        Kind::Cylinder => sections::classify_model(cuts, pose, [0.; 3], |[x, y, z]| {
            x.hypot(y) * f64::from(sample.radius) + z.abs() * f64::from(sample.height) * 0.5
        }),
        _ => Cut::Keep, // Strokes classify each projected span and arrowhead.
    }
}

fn collect_strokes(
    segments: &[[V3; 2]],
    progress: f64,
    width: f64,
    arrow: Option<f64>,
    cam: Camera,
    pose: Pose,
    world: Affine,
    add_geometry: &mut impl FnMut((Geometry, Rect)),
) {
    if !width.is_finite() || width <= 0. || progress <= 0. {
        return;
    }
    let length = |[a, b]: [V3; 2]| {
        let delta = sub(b, a);
        dot(delta, delta).sqrt()
    };
    // Compute reveal distance before projection, so orbiting the camera does
    // not move the reveal tip or change where a dash-free stroke starts.
    let mut remain = if progress < 1. {
        progress * segments.iter().copied().map(length).sum::<f64>()
    } else {
        f64::INFINITY
    };
    let model = |p| add(pose.o, pose.vector(p));
    let radius = width * 0.5;
    for &[a, b] in segments {
        if remain <= 0. {
            break;
        }
        let span = if progress < 1. { length([a, b]) } else { 0. };
        let end = if remain < span {
            add(a, mul(sub(b, a), remain / span))
        } else {
            b
        };
        remain -= span;
        let Some((span, [_, last])) = cam.segment(model(a), model(end)) else {
            continue;
        };
        let [from, mut to] = span.map(|point| Vertex::new(cam, point));
        if let Some(head) = arrow.filter(|_| last == 1.)
            && let Some((base, head_geometry)) = arrow_head(from, to, head, world)
        {
            to = base;
            add_geometry(head_geometry);
        }
        add_geometry(Geometry::stroke(from, to, radius, world));
    }
}

fn arrow_head(
    from: Vertex,
    tip: Vertex,
    size: f64,
    world: Affine,
) -> Option<(Vertex, (Geometry, Rect))> {
    let delta = tip.point - from.point;
    let length = delta.hypot();
    if length <= 1e-8 {
        return None;
    }
    let size = size.min(length);
    let ratio = size / length;
    let base = Vertex {
        point: tip.point - delta * ratio,
        depth: tip.depth_at(from, ratio),
        inverse_w: tip.inverse_w * (1. - ratio) + from.inverse_w * ratio,
    };
    let side = delta.turn_90() * (0.4 * ratio);
    let left = Vertex {
        point: base.point + side,
        ..base
    };
    let right = Vertex {
        point: base.point - side,
        ..base
    };
    Some((base, Geometry::triangle([tip, left, right], [0.; 3], world)?))
}

const MAX_GPU_MESH_TEXTURE_EXTENT: u32 = 2048;

pub(super) fn clamp_gpu_texture(texture: &SpatialTexture) -> SpatialTexture {
    let image = &texture.image;
    if image.width <= MAX_GPU_MESH_TEXTURE_EXTENT && image.height <= MAX_GPU_MESH_TEXTURE_EXTENT {
        return texture.clone();
    }
    let id = image.data.id();
    type TextureCache = std::sync::Mutex<Vec<(u64, peniko::ImageData)>>;
    static CACHE: std::sync::OnceLock<TextureCache> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, cached)) = guard.iter().find(|(key, _)| *key == id) {
            return SpatialTexture {
                image: cached.clone(),
                wrap: texture.wrap,
                filter: texture.filter,
            };
        }
    }
    let scale = f64::from(MAX_GPU_MESH_TEXTURE_EXTENT) / f64::from(image.width.max(image.height));
    let dst_w = (f64::from(image.width) * scale)
        .round()
        .clamp(1., f64::from(MAX_GPU_MESH_TEXTURE_EXTENT)) as u32;
    let dst_h = (f64::from(image.height) * scale)
        .round()
        .clamp(1., f64::from(MAX_GPU_MESH_TEXTURE_EXTENT)) as u32;
    let downsampled = downsample_rgba8(image, dst_w, dst_h);
    {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.iter().any(|(key, _)| *key == id) {
            if guard.len() >= 16 {
                guard.remove(0);
            }
            guard.push((id, downsampled.clone()));
        }
    }
    SpatialTexture {
        image: downsampled,
        wrap: texture.wrap,
        filter: texture.filter,
    }
}

fn downsample_rgba8(image: &peniko::ImageData, dst_w: u32, dst_h: u32) -> peniko::ImageData {
    let src_w = image.width as usize;
    let src_h = image.height as usize;
    let src = image.data.data();
    let dst_w_usize = dst_w as usize;
    let dst_h_usize = dst_h as usize;
    let mut out = vec![0u8; dst_w_usize * dst_h_usize * 4];
    if src_w == 0 || src_h == 0 || src.len() < src_w * src_h * 4 {
        return peniko::ImageData {
            data: out.into(),
            format: image.format,
            alpha_type: image.alpha_type,
            width: dst_w,
            height: dst_h,
        };
    }
    let scale_x = src_w as f64 / dst_w_usize as f64;
    let scale_y = src_h as f64 / dst_h_usize as f64;
    let max_x = (src_w - 1) as f64;
    let max_y = (src_h - 1) as f64;
    for y in 0..dst_h_usize {
        let sy = ((y as f64 + 0.5) * scale_y - 0.5).clamp(0., max_y);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let fy = (sy - y0 as f64) as f32;
        let row0 = y0 * src_w * 4;
        let row1 = y1 * src_w * 4;
        for x in 0..dst_w_usize {
            let sx = ((x as f64 + 0.5) * scale_x - 0.5).clamp(0., max_x);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let fx = (sx - x0 as f64) as f32;
            let i00 = row0 + x0 * 4;
            let i10 = row0 + x1 * 4;
            let i01 = row1 + x0 * 4;
            let i11 = row1 + x1 * 4;
            let dst = (y * dst_w_usize + x) * 4;
            for c in 0..4 {
                let top = f32::from(src[i00 + c]) * (1. - fx) + f32::from(src[i10 + c]) * fx;
                let bot = f32::from(src[i01 + c]) * (1. - fx) + f32::from(src[i11 + c]) * fx;
                out[dst + c] = (top * (1. - fy) + bot * fy).round().clamp(0., 255.) as u8;
            }
        }
    }
    peniko::ImageData {
        data: out.into(),
        format: image.format,
        alpha_type: image.alpha_type,
        width: dst_w,
        height: dst_h,
    }
}

fn mesh_tint(mut color: [f32; 4], factors: [f32; 3]) -> [f32; 4] {
    for (channel, factor) in color[..3].iter_mut().zip(factors) {
        *channel *= factor;
    }
    color
}

fn submit_imported_mesh(
    instance: &MeshInstance,
    id: EntityId,
    camera: Camera,
    pose: Pose,
    world: Affine,
    color: [f32; 4],
    flat: bool,
    material: crate::scene::SpatialMaterial,
    sections: Option<Arc<[SectionPlane]>>,
    items: &mut Contents,
) -> Option<Rect> {
    instance
        .draw_parts()
        .map(|(part, mesh)| {
            DeferredMesh {
                mesh: mesh.clone(),
                pose: part_pose(instance, part, pose),
                color: mesh_tint(color, part.color),
                flat,
                material,
                order: items.serial,
                id,
                scale: instance.scale,
                texture: instance
                    .replacement
                    .as_ref()
                    .or(part.texture.as_ref())
                    .map(clamp_gpu_texture),
                wireframe: None,
                sections: sections.clone(),
            }
            .submit(items, camera, world)
        })
        .reduce(|a, b| a.union(b))
}

#[allow(clippy::too_many_arguments)]
fn collect_imported_mesh(
    instance: &MeshInstance,
    camera: Camera,
    pose: Pose,
    world: Affine,
    color: [f32; 4],
    flat: bool,
    light: V3,
    raster_scale: f64,
    clip_bounds: Option<Rect>,
    add_geometry: &mut impl FnMut((Geometry, Rect), SolidPaint),
) {
    let raster = Affine::scale(2. * raster_scale) * world;
    for (part, mesh) in instance.draw_parts() {
        let tint = mesh_tint(color, part.color);
        let texture = instance.replacement.as_ref().or(part.texture.as_ref());
        let pose = part_pose(instance, part, pose);
        collect_mesh(
            mesh,
            camera,
            pose,
            world,
            instance.scale,
            clip_bounds,
            &mut |piece, triangle, weights| {
                let paint = mesh_paint(
                    tint, flat, light, pose, &piece.0, mesh, texture, triangle, weights, raster,
                );
                add_geometry(piece, paint);
            },
        );
    }
}

fn part_pose(
    instance: &MeshInstance,
    part: &crate::timeline::model_asset::ModelPart,
    pose: Pose,
) -> Pose {
    if instance.node.is_some() {
        return pose;
    }
    let Some(node) = part.node_pose else {
        return pose;
    };
    pose.compose(Pose {
        o: node.origin.map(|value| value * instance.scale),
        u: node.u,
        v: node.v,
        n: node.n,
    })
}

#[allow(clippy::too_many_arguments)]
fn mesh_paint(
    tint: [f32; 4],
    flat: bool,
    light: V3,
    pose: Pose,
    geometry: &Geometry,
    mesh: &SpatialMesh,
    texture: Option<&SpatialTexture>,
    triangle: [usize; 3],
    weights: [[f64; 3]; 3],
    raster: Affine,
) -> SolidPaint {
    let normals = mesh.normals.as_ref().map(|normals| {
        weights.map(|weights| {
            let local: V3 = std::array::from_fn(|axis| {
                weights
                    .iter()
                    .zip(triangle)
                    .map(|(w, i)| *w * f64::from(normals[i][axis]))
                    .sum()
            });
            pose.vector(unit(local))
        })
    });
    if let Some((texture, uv)) = texture.zip(mesh.uv.as_ref()) {
        SolidPaint::textured(
            tint,
            flat,
            geometry,
            light,
            normals,
            mesh.two_sided,
            weights.map(|weights| {
                std::array::from_fn(|axis| {
                    weights.iter().zip(triangle).map(|(w, i)| (*w as f32) * uv[i][axis]).sum()
                })
            }),
            texture.clone(),
            raster,
        )
    } else {
        SolidPaint::triangle(tint, flat, geometry, light, normals, mesh.two_sided)
    }
}

#[inline]
fn rects_disjoint(a: Rect, b: Rect) -> bool {
    a.x1 < b.x0 || a.x0 > b.x1 || a.y1 < b.y0 || a.y0 > b.y1
}

fn collect_mesh(
    mesh: &SpatialMesh,
    camera: Camera,
    pose: Pose,
    world: Affine,
    scale: f64,
    clip_bounds: Option<Rect>,
    add_geometry: &mut impl FnMut((Geometry, Rect), [usize; 3], [[f64; 3]; 3]),
) {
    let vertices = &mesh.vertices;
    if vertices.is_empty() || mesh.triangles.is_empty() {
        return;
    }
    let model = |p| add(pose.o, pose.vector(mul(p, scale)));
    let near = camera.near_depth();
    let projected: Vec<_> = vertices.iter().map(|&p| Vertex::new(camera, model(p))).collect();
    if let Some(clip) = clip_bounds
        && projected.iter().all(|v| v.depth <= near && v.point.is_finite())
    {
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for v in &projected {
            let p = world * v.point;
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
            min_y = min_y.min(p.y);
            max_y = max_y.max(p.y);
        }
        if rects_disjoint(Rect::new(min_x, min_y, max_x, max_y), clip) {
            return;
        }
    }
    const WEIGHTS: [[f64; 3]; 3] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    for &triangle in &mesh.triangles {
        let [a, b, c] = triangle;
        let v = triangle.map(|i| projected[i]);
        // Keep the signed top normal on both faces, so orbiting below the
        // mesh does not abruptly flip the lighting.
        if v.iter().all(|v| v.depth <= near) {
            if let Some(clip) = clip_bounds {
                let p0 = world * v[0].point;
                let p1 = world * v[1].point;
                let p2 = world * v[2].point;
                let tri_aabb = Rect::new(
                    p0.x.min(p1.x).min(p2.x),
                    p0.y.min(p1.y).min(p2.y),
                    p0.x.max(p1.x).max(p2.x),
                    p0.y.max(p1.y).max(p2.y),
                );
                if tri_aabb.is_finite() && rects_disjoint(tri_aabb, clip) {
                    continue;
                }
            }
            let normal = pose
                .vector(unit(cross(sub(vertices[b], vertices[a]), sub(vertices[c], vertices[a]))));
            if let Some(piece) = Geometry::triangle(v, normal, world) {
                add_geometry(piece, triangle, WEIGHTS);
            }
        } else if v.iter().any(|v| v.depth <= near) {
            let normal = pose
                .vector(unit(cross(sub(vertices[b], vertices[a]), sub(vertices[c], vertices[a]))));
            let points = triangle.map(|i| model(vertices[i]));
            let mut polygon = [(v[0], WEIGHTS[0]); 4];
            let mut len = 0;
            for (a, b) in [(2, 0), (0, 1), (1, 2)] {
                if let Some(([start, end], [lo, hi])) = camera.segment(points[a], points[b]) {
                    if lo > 0. {
                        polygon[len] = (
                            Vertex::new(camera, start),
                            add(mul(WEIGHTS[a], 1. - lo), mul(WEIGHTS[b], lo)),
                        );
                        len += 1;
                    }
                    polygon[len] = (
                        Vertex::new(camera, end),
                        add(mul(WEIGHTS[a], 1. - hi), mul(WEIGHTS[b], hi)),
                    );
                    len += 1;
                }
            }
            for i in 1..len.saturating_sub(1) {
                let corners = [polygon[0], polygon[i], polygon[i + 1]];
                if let Some(piece) = Geometry::triangle(corners.map(|(v, _)| v), normal, world) {
                    add_geometry(piece, triangle, corners.map(|(_, w)| w));
                }
            }
        }
    }
}

pub(super) struct DeferredMesh {
    mesh: Arc<SpatialMesh>,
    pose: Pose,
    color: [f32; 4],
    flat: bool,
    material: crate::scene::SpatialMaterial,
    order: usize,
    id: EntityId,
    scale: f64,
    texture: Option<SpatialTexture>,
    wireframe: Option<(f64, SpatialWireframe)>,
    sections: Option<Arc<[SectionPlane]>>,
}

impl DeferredMesh {
    fn submit(self, items: &mut Contents, camera: Camera, world: Affine) -> Rect {
        let (mut patch, bounds) = patches::mesh(
            self.id,
            self.mesh.clone(),
            self.pose,
            camera,
            world,
            self.color,
            (!self.flat).then_some(items.light),
            self.material,
            self.scale,
            self.texture.clone(),
            self.sections.as_deref(),
        );
        if let Some((_, wf)) = self.wireframe {
            if let crate::scene::SpatialShape::Mesh { wireframe, .. } = &mut patch.ink.shape {
                *wireframe = Some(wf);
            }
            if self.color[3] <= 0.0 {
                patch.ink.translucent = (wf.color[3] < 1.0).then_some(true);
            }
        }
        items.patches.as_mut().expect("GPU mesh requires a patch list").push(patch);
        items.deferred_meshes.push(self);
        bounds
    }
}

fn quad_wireframe_segments(mesh: &SpatialMesh, cells: usize) -> Vec<[V3; 2]> {
    if cells == 0 || mesh.vertices.is_empty() {
        return Vec::new();
    }
    let count = cells + 1;
    let mut segments = Vec::with_capacity(2 * count * cells);
    if mesh.vertices.len() == count * count {
        for r in 0..count {
            let base = r * count;
            for c in 0..cells {
                segments.push([mesh.vertices[base + c], mesh.vertices[base + c + 1]]);
            }
        }
        for r in 0..cells {
            let base = r * count;
            let next = base + count;
            for c in 0..count {
                segments.push([mesh.vertices[base + c], mesh.vertices[next + c]]);
            }
        }
        return segments;
    }
    let Some(uvs) = mesh.uv.as_ref() else {
        return segments;
    };
    let mut grid = vec![None; count * count];
    let scale = cells as f32;
    for (idx, uv) in uvs.iter().enumerate() {
        let c = (uv[0] * scale).round() as usize;
        let r = (uv[1] * scale).round() as usize;
        if r < count && c < count {
            grid[r * count + c] = Some(idx);
        }
    }
    for r in 0..count {
        let base = r * count;
        for c in 0..cells {
            if let (Some(a), Some(b)) = (grid[base + c], grid[base + c + 1]) {
                segments.push([mesh.vertices[a], mesh.vertices[b]]);
            }
        }
    }
    for r in 0..cells {
        let base = r * count;
        let next = base + count;
        for c in 0..count {
            if let (Some(a), Some(b)) = (grid[base + c], grid[next + c]) {
                segments.push([mesh.vertices[a], mesh.vertices[b]]);
            }
        }
    }
    segments
}

#[allow(clippy::too_many_arguments)]
fn collect_surface_wireframe_cpu(
    mesh: &SpatialMesh,
    wire_width: f64,
    wf: SpatialWireframe,
    id: EntityId,
    cam: Camera,
    pose: Pose,
    world: Affine,
    cut_planes: Option<&[SectionPlane]>,
    cuts: Option<&Arc<[SectionPlane]>>,
    light: V3,
    items: &mut Contents,
    bounds: &mut Option<Rect>,
) {
    let cells = wf.cells.round().max(0.0) as usize;
    let segments = quad_wireframe_segments(mesh, cells);
    if segments.is_empty() {
        return;
    }
    let mut biased_pose = pose;
    biased_pose.o = add(pose.o, mul(cam.eye, 1e-3 + 0.3 * wire_width));
    collect_strokes(&segments, 1.0, wire_width, None, cam, biased_pose, world, &mut |(
        geometry,
        piece_bounds,
    )| {
        if !piece_bounds.is_finite() || piece_bounds.is_zero_area() {
            return;
        }
        let piece_cut = sections::classify_piece(cut_planes, &geometry, cam);
        if piece_cut == Cut::Drop {
            return;
        }
        *bounds = Some(bounds.map_or(piece_bounds, |b| b.union(piece_bounds)));
        items.solids.push((
            items.serial,
            Solid {
                id,
                bounds: piece_bounds,
                sections: cuts.filter(|_| piece_cut == Cut::Intersects).cloned(),
                paint: SolidPaint::new(wf.color, true, &geometry, light, cam),
                geometry,
            },
        ));
    });
}

// A later actor or the layer size limit may require the reference raster.
pub(super) fn materialize_meshes(items: &mut Contents, cam: Camera, world: Affine) {
    if items.deferred_meshes.is_empty() {
        return;
    }
    let raster = Affine::scale(2. * items.raster_scale) * world;
    let deferred_meshes = std::mem::take(&mut items.deferred_meshes);
    for m in deferred_meshes {
        if m.color[3] > 0.0 {
            collect_mesh(
                &m.mesh,
                cam,
                m.pose,
                world,
                m.scale,
                items.pick_bounds,
                &mut |(geometry, bounds), triangle, weights| {
                    let paint = mesh_paint(
                        m.color,
                        m.flat,
                        items.light,
                        m.pose,
                        &geometry,
                        &m.mesh,
                        m.texture.as_ref(),
                        triangle,
                        weights,
                        raster,
                    );
                    items.solids.push((
                        m.order,
                        Solid {
                            id: m.id,
                            bounds,
                            sections: m.sections.clone(),
                            paint,
                            geometry,
                        },
                    ));
                },
            );
        }
        if let Some((wire_width, wf)) = m.wireframe {
            let mut dummy_bounds = None;
            let prev_serial = items.serial;
            items.serial = m.order;
            collect_surface_wireframe_cpu(
                &m.mesh,
                wire_width,
                wf,
                m.id,
                cam,
                m.pose,
                world,
                m.sections.as_deref(),
                m.sections.as_ref(),
                items.light,
                items,
                &mut dummy_bounds,
            );
            items.serial = prev_serial;
        }
    }
    items.solids.sort_by_key(|s| s.0);
}
