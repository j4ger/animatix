//! Collect depth geometry once per actor and camera sample.
use super::super::{ModelSample, ProjectedGeometry};
use super::*;
use crate::primitives::{
    sample_shape_style,
    styling::{override_color, sample_stroke_progress},
};
use crate::timeline::Value;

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
        let overrides = self.world.label(id).and_then(|label| frame.overrides.get(label));
        let stroke = g.path.is_some();
        let Some((color, hidden_stroke)) =
            self.model_colors(id, t, stroke, opacity, items.authored, overrides)
        else {
            return;
        };
        let env = frame.frame_env.unwrap_or(&self.env);
        let mesh = sample_mesh(g, t, env, overrides, tracks, sample.radius);
        let mesh = match mesh.transpose() {
            Ok(mesh) => mesh,
            Err(message) => {
                self.report_model_geometry(id, t, message);
                return;
            },
        };
        let cut_planes = cuts.map(|cuts| cuts.as_ref());
        let cut = if let Some(mesh) = &mesh {
            if mesh.triangles.is_empty() {
                return;
            }
            sections::classify_mesh(cut_planes, pose, mesh.bounds)
        } else {
            classify_analytic(cut_planes, g.kind, sample, pose)
        };
        if cut == Cut::Drop {
            return;
        }
        if cut == Cut::Intersects {
            items.patches = None;
        }
        if color[3] > 0.
            && let Some(patches) = &mut items.patches
        {
            // Use the common reference raster when a cylinder needs to share depth.
            if color[3] != 1. || g.kind == Kind::Cylinder {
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
        let mut hidden_phase = 0.0;
        let mut add_geometry = |(geometry, piece_bounds): (Geometry, Rect)| {
            if !piece_bounds.is_finite() || piece_bounds.is_zero_area() {
                return;
            }
            let piece_cut = if stroke {
                sections::classify_piece(cut_planes, &geometry)
            } else {
                cut
            };
            if let Some(hidden_color) = hidden_stroke.filter(|_| color[3] > 0.) {
                // A discarded span still contributes its length to the dash phase.
                let start = items.hidden_strokes.len();
                hidden_stroke::record(items, id, &geometry, world, hidden_color, &mut hidden_phase);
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
            if piece_cut == Cut::Drop {
                return;
            }
            bounds = Some(bounds.map_or(piece_bounds, |b| b.union(piece_bounds)));
            if color[3] > 0. {
                if piece_cut == Cut::Intersects {
                    items.patches = None;
                } else if stroke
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
                        sections: if piece_cut == Cut::Intersects {
                            cuts.cloned()
                        } else {
                            None
                        },
                        paint: SolidPaint::new(
                            color,
                            stroke || g.flat,
                            &geometry,
                            items.light,
                            cam,
                        ),
                        geometry,
                    },
                ));
            }
        };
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
                        &mut add_geometry,
                    );
                },
                Err(message) => self.report_model_geometry(id, t, message),
            }
        } else if let Some(mesh) = mesh {
            if gpu_mesh {
                bounds = Some(defer_mesh(id, mesh, color, g.flat, pose, cam, world, items));
            } else {
                collect_mesh(&mesh.vertices, &mesh.triangles, cam, pose, world, &mut add_geometry);
            }
        } else if g.kind == Kind::Cylinder {
            add_geometry(Geometry::cylinder(
                pose,
                f64::from(sample.radius),
                f64::from(sample.height) * 0.5,
                cam,
                world,
            ));
        } else if matches!(g.kind, Kind::Box | Kind::Sphere) {
            let half = if g.kind == Kind::Box {
                sample.dimensions.map(|v| f64::from(v) / 2.)
            } else {
                [f64::from(sample.radius); 3]
            };
            add_geometry(Geometry::box_or_sphere(g.kind, pose, half, cam, world));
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
            if frame.debug_options.compute_hit_regions
                && frame.debug_options.spatial_hits == SpatialHitMode::Bounds
                && color[3] > 0.
            {
                out.hit_regions.push(HitRegion::new(id, bounds));
            }
            items.include(bounds);
            let end = items.solids.len();
            if start < end && items.authored {
                items.paint.push(Paint::Solid { start, end, bounds });
            }
        }
    }

    fn model_colors(
        &self,
        id: EntityId,
        t: u64,
        stroke: bool,
        opacity: f32,
        authored: bool,
        overrides: Option<&HashMap<String, Value>>,
    ) -> Option<([f32; 4], Option<[f32; 4]>)> {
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
            .or_else(|| tracks.hidden_stroke.as_ref().map(|track| track.evaluate(t)));
        if let Some(hidden) = &mut hidden_stroke {
            hidden[3] *= opacity;
        }
        if authored && hidden_stroke.is_some_and(|color| color[3] > 0.0) {
            self.report_model_geometry(
                id,
                t,
                "hidden_stroke requires Space3D order:\"depth\"".into(),
            );
            hidden_stroke = None;
        }
        if !authored && color_override.is_some() && color[3] > 0. && color[3] < 1. {
            self.report_spatial_alpha(id, t);
            return None;
        }
        color[3] *= opacity;
        Some((color, hidden_stroke))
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

fn sample_mesh(
    g: &ProjectedGeometry,
    time: u64,
    env: &super::super::Environment,
    overrides: Option<&HashMap<String, Value>>,
    tracks: &crate::timeline::StyleTracks,
    radius: f32,
) -> Option<Result<Arc<crate::scene::SpatialMesh>, String>> {
    if let Some(surface) = &g.surface {
        Some(surface.mesh(time, env, overrides.and_then(|p| p.get("func"))))
    } else if let Some(tube) = &g.tube {
        let progress = sample_stroke_progress(tracks, time, overrides);
        Some(tube.mesh(time, env, overrides, f64::from(radius), progress))
    } else {
        None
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

fn collect_mesh(
    vertices: &[V3],
    triangles: &[[usize; 3]],
    camera: Camera,
    pose: Pose,
    world: Affine,
    add_geometry: &mut impl FnMut((Geometry, Rect)),
) {
    let projected: Vec<_> = vertices
        .iter()
        .map(|&p| Vertex::new(camera, add(pose.o, pose.vector(p))))
        .collect();
    for &[a, b, c] in triangles {
        let normal =
            pose.vector(unit(cross(sub(vertices[b], vertices[a]), sub(vertices[c], vertices[a]))));
        // Keep the signed top normal on both faces, so orbiting below the
        // mesh does not abruptly flip the lighting.
        if let Some(piece) =
            Geometry::triangle([projected[a], projected[b], projected[c]], normal, world)
        {
            add_geometry(piece);
        }
    }
}

fn defer_mesh(
    id: EntityId,
    mesh: std::sync::Arc<crate::scene::SpatialMesh>,
    color: [f32; 4],
    flat: bool,
    pose: Pose,
    camera: Camera,
    world: Affine,
    items: &mut Contents,
) -> Rect {
    let (patch, area) =
        patches::mesh(id, mesh.clone(), pose, camera, world, color, (!flat).then_some(items.light));
    items
        .patches
        .as_mut()
        .expect("GPU mesh collection requires a patch list")
        .push(patch);
    items.deferred_meshes.push(DeferredMesh {
        mesh,
        pose,
        color,
        flat,
        order: items.serial,
        id,
    });
    area
}

pub(super) struct DeferredMesh {
    mesh: std::sync::Arc<crate::scene::SpatialMesh>,
    pose: Pose,
    color: [f32; 4],
    flat: bool,
    order: usize,
    id: EntityId,
}

// A later actor or the layer size limit may require the reference raster.
pub(super) fn materialize_meshes(items: &mut Contents, cam: Camera, world: Affine) {
    if items.deferred_meshes.is_empty() {
        return;
    }
    for m in items.deferred_meshes.drain(..) {
        collect_mesh(&m.mesh.vertices, &m.mesh.triangles, cam, m.pose, world, &mut |(
            geometry,
            bounds,
        )| {
            let paint = SolidPaint::new(m.color, m.flat, &geometry, items.light, cam);
            items.solids.push((
                m.order,
                Solid {
                    id: m.id,
                    bounds,
                    sections: None,
                    paint,
                    geometry,
                },
            ));
        });
    }
    items.solids.sort_by_key(|s| s.0);
}
