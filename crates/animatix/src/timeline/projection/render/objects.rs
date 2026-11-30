//! Collect depth geometry once per actor and camera sample.
use super::super::{ModelSample, ProjectedGeometry, model::MeshInstance};
use super::*;
use crate::primitives::{
    sample_shape_style,
    styling::{override_color, sample_stroke_progress},
};
use crate::scene::{SpatialMesh, SpatialTexture};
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
    ) {
        let t = frame.time_ms;
        let tracks = self.world.style(id);
        let overrides = self.world.label(id).and_then(|label| frame.overrides.get(label));
        let stroke = g.path.is_some();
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
        if !items.authored && color_override.is_some() && color[3] > 0. && color[3] < 1. {
            self.report_spatial_alpha(id, t);
            return;
        }
        color[3] *= opacity;
        if color[3] > 0.
            && let Some(patches) = &mut items.patches
        {
            // These shapes share depth through the reference raster.
            if color[3] != 1.
                || g.kind == Kind::Cylinder
                || g.mesh.as_deref().is_some_and(mesh_needs_reference)
            {
                items.patches = None;
            } else if matches!(g.kind, Kind::Box | Kind::Sphere) {
                patches::collect(patches, id, sample, g, pose, cam, world, items.light, color);
                if patches.len() > patches::MAX_PATCHES {
                    items.patches = None;
                }
            }
        }
        let start = items.solids.len();
        let mut bounds: Option<Rect> = None;
        let gpu_mesh = items.patches.is_some() && color[3] > 0.;
        let light = items.light;
        let mut add_geometry = |(geometry, piece_bounds): (Geometry, Rect),
                                paint: Option<SolidPaint>| {
            if !piece_bounds.is_finite() || piece_bounds.is_zero_area() {
                return;
            }
            bounds = Some(bounds.map_or(piece_bounds, |b| b.union(piece_bounds)));
            if color[3] > 0. {
                if stroke
                    && let Some(patches) = &mut items.patches
                    && let Some(piece) = patches::line_piece(id, &geometry, world, color)
                {
                    patches.push(piece);
                    if patches.len() > patches::MAX_PATCHES {
                        items.patches = None;
                    }
                }
                items.solids.push((
                    items.serial,
                    Solid {
                        id,
                        bounds: piece_bounds,
                        paint: paint.unwrap_or_else(|| {
                            SolidPaint::new(color, stroke || g.flat, &geometry, light, cam)
                        }),
                        geometry,
                    },
                ));
            }
        };
        let env = frame.frame_env.unwrap_or(&self.env);
        if let Some(path) = &g.path {
            match path.segments(t, env, overrides) {
                Ok(segments) => {
                    let progress = sample_stroke_progress(tracks, t, overrides);
                    let style = sample_shape_style(tracks, self.world.caps(id), t, overrides);
                    let width = f64::from(style.stroke_width);
                    let arrow = (g.kind == Kind::Arrow).then(|| {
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
                    collect_strokes(
                        &segments,
                        progress,
                        width,
                        arrow,
                        cam,
                        pose,
                        world,
                        &mut |piece| add_geometry(piece, None),
                    );
                },
                Err(message) => self.report_model_geometry(id, t, message),
            }
        } else if let Some(surface) = &g.surface {
            match surface.mesh(t, env, overrides.and_then(|p| p.get("func"))) {
                Ok(mesh) if mesh.triangles.is_empty() => {},
                Ok(mesh) if gpu_mesh => {
                    bounds = Some(
                        DeferredMesh {
                            mesh,
                            pose,
                            color,
                            flat: g.flat,
                            order: items.serial,
                            id,
                            scale: 1.,
                            texture: None,
                        }
                        .submit(items, cam, world),
                    );
                },
                Ok(mesh) => collect_mesh(&mesh, cam, pose, world, 1., &mut |piece, _| {
                    add_geometry(piece, None)
                }),
                Err(message) => self.report_model_geometry(id, t, message),
            }
        } else if let Some(mesh) = &g.mesh {
            if gpu_mesh {
                bounds = submit_imported_mesh(mesh, id, cam, pose, world, color, g.flat, items);
            } else {
                collect_imported_mesh(
                    mesh,
                    cam,
                    pose,
                    world,
                    color,
                    g.flat,
                    light,
                    &mut |piece, paint| {
                        add_geometry(piece, Some(paint));
                    },
                );
            }
        } else if g.kind == Kind::Cylinder {
            add_geometry(
                Geometry::cylinder(
                    pose,
                    f64::from(sample.radius),
                    f64::from(sample.height) * 0.5,
                    cam,
                    world,
                ),
                None,
            );
        } else if matches!(g.kind, Kind::Box | Kind::Sphere) {
            let half = if g.kind == Kind::Box {
                sample.dimensions.map(|v| f64::from(v) / 2.)
            } else {
                [f64::from(sample.radius); 3]
            };
            add_geometry(Geometry::box_or_sphere(g.kind, pose, half, cam, world), None);
        }
        if let Some(bounds) = bounds {
            let [cx, cy] = cam.xy(pose.o);
            self.record_spatial_solid(
                id,
                world * Affine::translate((cx, cy)),
                opacity,
                bounds,
                out,
            );
            items.include(bounds);
            let end = items.solids.len();
            if start < end && items.authored {
                items.paint.push(Paint::Solid { start, end, bounds });
            }
        }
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
    let project = |p| Vertex::new(cam, add(pose.o, pose.vector(p)));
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
        let from = project(a);
        let mut to = project(end);
        if let Some(head) = arrow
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
        depth: tip.depth - (tip.depth - from.depth) * ratio,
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

fn mesh_needs_reference(instance: &MeshInstance) -> bool {
    instance.asset.parts.iter().any(|part| {
        instance.replacement.as_ref().or(part.texture.as_ref()).is_some_and(|texture| {
            // Guaranteed by the WebGL2 downlevel limits.
            texture.image.width.max(texture.image.height) > 2048
        })
    })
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
    items: &mut Contents,
) -> Option<Rect> {
    instance
        .asset
        .parts
        .iter()
        .map(|part| {
            DeferredMesh {
                mesh: part.mesh.clone(),
                pose,
                color: mesh_tint(color, part.color),
                flat,
                order: items.serial,
                id,
                scale: instance.scale,
                texture: instance.replacement.as_ref().or(part.texture.as_ref()).cloned(),
            }
            .submit(items, camera, world)
        })
        .reduce(|a, b| a.union(b))
}

fn collect_imported_mesh(
    instance: &MeshInstance,
    camera: Camera,
    pose: Pose,
    world: Affine,
    color: [f32; 4],
    flat: bool,
    light: V3,
    add_geometry: &mut impl FnMut((Geometry, Rect), SolidPaint),
) {
    for part in &instance.asset.parts {
        let tint = mesh_tint(color, part.color);
        let texture = instance.replacement.as_ref().or(part.texture.as_ref());
        collect_mesh(&part.mesh, camera, pose, world, instance.scale, &mut |piece, triangle| {
            let paint =
                mesh_paint(tint, flat, light, camera, &piece.0, &part.mesh, texture, triangle);
            add_geometry(piece, paint);
        });
    }
}

fn mesh_paint(
    tint: [f32; 4],
    flat: bool,
    light: V3,
    camera: Camera,
    geometry: &Geometry,
    mesh: &SpatialMesh,
    texture: Option<&SpatialTexture>,
    triangle: [usize; 3],
) -> SolidPaint {
    if let Some((texture, uv)) = texture.zip(mesh.uv.as_ref()) {
        SolidPaint::textured(tint, flat, geometry, light, triangle.map(|i| uv[i]), texture.clone())
    } else {
        SolidPaint::new(tint, flat, geometry, light, camera)
    }
}

fn collect_mesh(
    mesh: &SpatialMesh,
    camera: Camera,
    pose: Pose,
    world: Affine,
    scale: f64,
    add_geometry: &mut impl FnMut((Geometry, Rect), [usize; 3]),
) {
    let vertices = &mesh.vertices;
    let projected: Vec<_> = vertices
        .iter()
        .map(|&p| Vertex::new(camera, add(pose.o, pose.vector(mul(p, scale)))))
        .collect();
    for &[a, b, c] in &mesh.triangles {
        let normal =
            pose.vector(unit(cross(sub(vertices[b], vertices[a]), sub(vertices[c], vertices[a]))));
        // Keep the signed top normal on both faces, so orbiting below the
        // mesh does not abruptly flip the lighting.
        if let Some(piece) =
            Geometry::triangle([projected[a], projected[b], projected[c]], normal, world)
        {
            add_geometry(piece, [a, b, c]);
        }
    }
}

pub(super) struct DeferredMesh {
    mesh: Arc<SpatialMesh>,
    pose: Pose,
    color: [f32; 4],
    flat: bool,
    order: usize,
    id: EntityId,
    scale: f64,
    texture: Option<SpatialTexture>,
}

impl DeferredMesh {
    fn submit(self, items: &mut Contents, camera: Camera, world: Affine) -> Rect {
        let (patch, bounds) = patches::mesh(
            self.id,
            self.mesh.clone(),
            self.pose,
            camera,
            world,
            self.color,
            (!self.flat).then_some(items.light),
            self.scale,
            self.texture.clone(),
        );
        items.patches.as_mut().expect("GPU mesh requires a patch list").push(patch);
        items.deferred_meshes.push(self);
        bounds
    }
}

// A later actor or the layer size limit may require the reference raster.
pub(super) fn materialize_meshes(items: &mut Contents, cam: Camera, world: Affine) {
    if items.deferred_meshes.is_empty() {
        return;
    }
    for m in items.deferred_meshes.drain(..) {
        collect_mesh(&m.mesh, cam, m.pose, world, m.scale, &mut |(geometry, bounds), triangle| {
            let paint = mesh_paint(
                m.color,
                m.flat,
                items.light,
                cam,
                &geometry,
                &m.mesh,
                m.texture.as_ref(),
                triangle,
            );
            items.solids.push((
                m.order,
                Solid {
                    id: m.id,
                    bounds,
                    paint,
                    geometry,
                },
            ));
        });
    }
    items.solids.sort_by_key(|s| s.0);
}
