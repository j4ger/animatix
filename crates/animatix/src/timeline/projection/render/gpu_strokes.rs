//! Analytic section-plane clipping for GPU strokes/arrowheads and GPU hidden-stroke pass.
use super::patches::{MAX_PATCHES, Patch, magnification, primitive};
use super::*;
use crate::scene::{SpatialLayer, SpatialPatch, SpatialShape};

fn model_point_at(camera: Camera, point: Point, depth: f64) -> V3 {
    let (origin, direction) = camera.ray(point);
    add(origin, mul(direction, depth))
}

fn canvas_vertex_from_local(camera: Camera, world: Affine, point: Point, depth: f64) -> V3 {
    let p = world * point;
    let w = camera.weight(depth);
    [p.x * w, p.y * w, depth]
}

fn attach_raw_sections(
    patch: &mut SpatialPatch,
    clip_positions: [[f64; 3]; 4],
    planes: Vec<[f64; 4]>,
) -> bool {
    if planes.len() > sections::MAX_GPU_SECTION_PLANES {
        return false;
    }
    if planes.iter().flatten().any(|v| !v.is_finite() || !(*v as f32).is_finite())
        || clip_positions.iter().flatten().any(|v| !v.is_finite())
    {
        return false;
    }
    patch.section_planes = planes;
    patch.clip_positions = clip_positions;
    true
}

fn section_plane_vec4(plane: &SectionPlane) -> [f64; 4] {
    [
        plane.normal[0],
        plane.normal[1],
        plane.normal[2],
        -plane.offset,
    ]
}

/// Analytically clip a 3D segment `(p0, p1)` against `sections`, returning the
/// retained parameter interval `[u0, u1] ⊆ [0, 1]` and the subset of planes
/// that actually trim the segment interior.
fn clip_segment_by_sections(
    p0: V3,
    p1: V3,
    sections: &[SectionPlane],
    margin: f64,
) -> Option<(f64, f64, Vec<[f64; 4]>)> {
    let mut u0 = 0.0_f64;
    let mut u1 = 1.0_f64;
    let mut boundary_planes = Vec::new();
    for plane in sections {
        let d0 = dot(plane.normal, p0) - plane.offset;
        let d1 = dot(plane.normal, p1) - plane.offset;
        if d0 < -margin && d1 < -margin {
            return None;
        }
        let dd = d1 - d0;
        if dd.abs() <= 1e-12 {
            if d0 < 0.0 && d1 < 0.0 {
                return None;
            }
            continue;
        }
        let u_cross = (-d0 / dd).clamp(0.0, 1.0);
        if dd > 0.0 {
            if d0 < 0.0 {
                u0 = u0.max(u_cross);
                boundary_planes.push(section_plane_vec4(plane));
            }
        } else if d1 < 0.0 {
            u1 = u1.min(u_cross);
            boundary_planes.push(section_plane_vec4(plane));
        }
        if u0 > u1 + 1e-9 {
            return None;
        }
    }
    Some((u0.clamp(0.0, 1.0), u1.clamp(0.0, 1.0), boundary_planes))
}

/// Clip a 3D polygon against `sections` via Sutherland-Hodgman so arrowheads
/// exceeding `MAX_GPU_SECTION_PLANES` stay on the GPU `SpatialLayer` path.
fn clip_polygon_by_sections(
    mut poly: Vec<(Point, f64, V3)>,
    sections: &[SectionPlane],
) -> Vec<(Point, f64, V3)> {
    for plane in sections {
        let Some(mut prev) = poly.last().copied() else {
            return Vec::new();
        };
        let mut prev_d = dot(plane.normal, prev.2) - plane.offset;
        let mut next = Vec::with_capacity(poly.len() + 1);
        for curr in poly {
            let curr_d = dot(plane.normal, curr.2) - plane.offset;
            if (prev_d >= 0.0) != (curr_d >= 0.0) {
                let denom = prev_d - curr_d;
                if denom.abs() > 1e-15 {
                    let t = (prev_d / denom).clamp(0.0, 1.0);
                    let pt = prev.0 + (curr.0 - prev.0) * t;
                    let z = prev.1 + (curr.1 - prev.1) * t;
                    let m = add(prev.2, mul(sub(curr.2, prev.2), t));
                    next.push((pt, z, m));
                }
            }
            if curr_d >= 0.0 {
                next.push(curr);
            }
            prev = curr;
            prev_d = curr_d;
        }
        poly = next;
        if poly.len() < 3 {
            return Vec::new();
        }
    }
    poly
}

/// Emit GPU `SpatialPatch`es for a stroke or arrowhead `Geometry` piece,
/// analytically clipping against `sections` so sectioned `Line`/`Curve`/`Arrow`
/// strokes stay on the GPU `SpatialLayer` path. Returns `false` only if
/// non-finite coordinates prevent GPU representation.
pub(super) fn push_line_piece(
    out: &mut Vec<Patch>,
    owner: EntityId,
    geo: &Geometry,
    world: Affine,
    camera: Camera,
    color: [f32; 4],
    sections: Option<&[SectionPlane]>,
) -> bool {
    let sections = sections.filter(|planes| !planes.is_empty());
    match *geo {
        Geometry::Triangle {
            origin,
            u,
            v,
            du,
            dv,
            ..
        } => {
            let (pa, za) = (origin.point, origin.depth);
            let (pb, zb) = (origin.point + u, origin.depth + du);
            let (pc, zc) = (origin.point + v, origin.depth + dv);
            let ma = model_point_at(camera, pa, za);
            let mb = model_point_at(camera, pb, zb);
            let mc = model_point_at(camera, pc, zc);
            if let Some(planes) = sections
                && planes.len() > sections::MAX_GPU_SECTION_PLANES
            {
                let clipped = clip_polygon_by_sections(
                    vec![(pa, za, ma), (pb, zb, mb), (pc, zc, mc)],
                    planes,
                );
                if clipped.len() < 3 {
                    return true;
                }
                let v0 = clipped[0];
                for edge in clipped[1..].windows(2) {
                    let a = canvas_vertex_from_local(camera, world, v0.0, v0.1);
                    let b = canvas_vertex_from_local(camera, world, edge[0].0, edge[0].1);
                    let c = canvas_vertex_from_local(camera, world, edge[1].0, edge[1].1);
                    out.push(primitive(owner, [a, b, c, c], color, SpatialShape::Face));
                }
                return true;
            }
            let a = canvas_vertex_from_local(camera, world, pa, za);
            let b = canvas_vertex_from_local(camera, world, pb, zb);
            let c = canvas_vertex_from_local(camera, world, pc, zc);
            let mut patch = primitive(owner, [a, b, c, c], color, SpatialShape::Face);
            if let Some(planes) = sections {
                let raw: Vec<[f64; 4]> = planes.iter().map(section_plane_vec4).collect();
                if !attach_raw_sections(&mut patch.ink, [ma, mb, mc, mc], raw) {
                    return false;
                }
            }
            out.push(patch);
            true
        },
        Geometry::Stroke {
            from,
            to,
            radius_sq,
            ..
        } => {
            let radius = radius_sq.sqrt();
            let mut seg_from = from;
            let mut seg_to = to;
            let mut gpu_planes: Vec<[f64; 4]> = Vec::new();
            if let Some(planes) = sections {
                let p0 = model_point_at(camera, from.point, from.depth);
                let p1 = model_point_at(camera, to.point, to.depth);
                let Some((u0, u1, boundary_planes)) =
                    clip_segment_by_sections(p0, p1, planes, radius)
                else {
                    return true;
                };
                if planes.len() <= sections::MAX_GPU_SECTION_PLANES {
                    gpu_planes = planes.iter().map(section_plane_vec4).collect();
                } else {
                    if u0 > 0.0 || u1 < 1.0 {
                        let c0 = add(p0, mul(sub(p1, p0), u0));
                        let c1 = add(p0, mul(sub(p1, p0), u1));
                        seg_from = Vertex::new(camera, c0);
                        seg_to = Vertex::new(camera, c1);
                    }
                    gpu_planes = boundary_planes
                        .into_iter()
                        .take(sections::MAX_GPU_SECTION_PLANES)
                        .collect();
                }
            }
            let seg_delta = seg_to.point - seg_from.point;
            let length = seg_delta.hypot();
            let axis = if length > 1e-8 {
                seg_delta * (radius / length)
            } else {
                kurbo::Vec2::new(radius, 0.)
            };
            let side = axis.turn_90();
            let (z0, z1) = if length > 1e-8 {
                (seg_from.depth, seg_to.depth)
            } else {
                let z = seg_from.depth.max(seg_to.depth);
                (z, z)
            };
            let left = seg_from.point - axis;
            let right = seg_to.point + axis;
            let corners = [
                canvas_vertex_from_local(camera, world, left - side, z0),
                canvas_vertex_from_local(camera, world, right - side, z1),
                canvas_vertex_from_local(camera, world, left + side, z0),
                canvas_vertex_from_local(camera, world, right + side, z1),
            ];
            let mut patch = primitive(
                owner,
                corners,
                color,
                SpatialShape::Stroke {
                    span: (length / radius) as f32,
                },
            );
            if !gpu_planes.is_empty() {
                let clip_positions = [
                    model_point_at(camera, left - side, z0),
                    model_point_at(camera, right - side, z1),
                    model_point_at(camera, left + side, z0),
                    model_point_at(camera, right + side, z1),
                ];
                if !attach_raw_sections(&mut patch.ink, clip_positions, gpu_planes) {
                    return false;
                }
            }
            out.push(patch);
            true
        },
        _ => false,
    }
}

/// Attach `items.hidden_strokes` directly into a single GPU `SpatialLayer`
/// drawn with `DepthCompare::Greater` (no depth write) after opaque solids and
/// before peeled opaque-face artwork / translucent foreground planes.
/// Returns `false` if any hidden stroke cannot be represented on the GPU.
pub(super) fn attach_hidden_strokes(
    layer: &mut SpatialLayer,
    items: &Contents,
    camera: Camera,
    world: Affine,
) -> bool {
    let mag = magnification(world);
    if !mag.is_finite() || mag <= 1e-8 {
        return false;
    }
    let mut hidden_patches = Vec::with_capacity(items.hidden_strokes.len());
    for stroke in &items.hidden_strokes {
        let radius = stroke.width * 0.5;
        if !radius.is_finite() || radius <= 1e-8 {
            continue;
        }
        let mut seg_from = stroke.from;
        let mut seg_to = stroke.to;
        let mut seg_phase = stroke.phase;
        let mut gpu_planes: Vec<[f64; 4]> = Vec::new();
        if let Some(planes) = stroke.sections.as_deref().filter(|p| !p.is_empty()) {
            let p0 = model_point_at(camera, stroke.from.point, stroke.from.depth);
            let p1 = model_point_at(camera, stroke.to.point, stroke.to.depth);
            let Some((u0, u1, boundary_planes)) = clip_segment_by_sections(p0, p1, planes, radius)
            else {
                continue;
            };
            if planes.len() <= sections::MAX_GPU_SECTION_PLANES {
                gpu_planes = planes.iter().map(section_plane_vec4).collect();
            } else {
                if u0 > 0.0 || u1 < 1.0 {
                    let full_canvas_len =
                        ((world * stroke.to.point) - (world * stroke.from.point)).hypot();
                    let c0 = add(p0, mul(sub(p1, p0), u0));
                    let c1 = add(p0, mul(sub(p1, p0), u1));
                    seg_from = Vertex::new(camera, c0);
                    seg_to = Vertex::new(camera, c1);
                    seg_phase += full_canvas_len * u0;
                }
                gpu_planes =
                    boundary_planes.into_iter().take(sections::MAX_GPU_SECTION_PLANES).collect();
            }
        }
        let seg_delta = seg_to.point - seg_from.point;
        let local_len = seg_delta.hypot();
        let canvas_len = ((world * seg_to.point) - (world * seg_from.point)).hypot();
        if !local_len.is_finite()
            || !canvas_len.is_finite()
            || local_len <= 1e-8
            || canvas_len <= 1e-8
        {
            continue;
        }
        let canvas_radius = (radius * mag).max(1e-8);
        let dash_on = hidden_stroke::DASH_ON.max(stroke.width * mag * 1.5);
        let dash_gap = hidden_stroke::DASH_GAP.max(stroke.width * mag * 1.25);
        let dash_period = dash_on + dash_gap;
        let axis = seg_delta * (radius / local_len);
        let side = axis.turn_90();
        let left = seg_from.point - axis;
        let right = seg_to.point + axis;
        let corners = [
            canvas_vertex_from_local(camera, world, left - side, seg_from.depth),
            canvas_vertex_from_local(camera, world, right - side, seg_to.depth),
            canvas_vertex_from_local(camera, world, left + side, seg_from.depth),
            canvas_vertex_from_local(camera, world, right + side, seg_to.depth),
        ];
        if !corners.iter().flatten().all(|v| v.is_finite()) {
            return false;
        }
        let mut patch = SpatialPatch {
            corners,
            color: stroke.color,
            shape: SpatialShape::HiddenStroke {
                span: (local_len / radius) as f32,
                dash_on: (dash_on / canvas_radius) as f32,
                dash_period: (dash_period / canvas_radius) as f32,
                phase: (seg_phase.rem_euclid(dash_period) / canvas_radius) as f32,
            },
            section_planes: Vec::new(),
            clip_positions: [[0.; 3]; 4],
            artwork: None,
            translucent: None,
            face_shadow: None,
        };
        if !gpu_planes.is_empty() {
            let clip_positions = [
                model_point_at(camera, left - side, seg_from.depth),
                model_point_at(camera, right - side, seg_to.depth),
                model_point_at(camera, left + side, seg_from.depth),
                model_point_at(camera, right + side, seg_to.depth),
            ];
            if !attach_raw_sections(&mut patch, clip_positions, gpu_planes) {
                return false;
            }
        }
        hidden_patches.push(patch);
    }

    let mut opaque = Vec::with_capacity(layer.patches.len());
    let mut peeled_artwork = Vec::new();
    let mut foreground = Vec::new();
    for mut patch in std::mem::take(&mut layer.patches) {
        let is_foreground =
            matches!(patch.shape, SpatialShape::Plane { .. }) || patch.translucent.is_some();
        if is_foreground {
            foreground.push(patch);
            continue;
        }
        if let Some(art) = patch.artwork.take() {
            peeled_artwork.push(SpatialPatch {
                corners: patch.corners,
                color: [0.; 4],
                shape: SpatialShape::Plane {
                    include_equal: true,
                    uv_map: None,
                },
                section_planes: patch.section_planes.clone(),
                clip_positions: patch.clip_positions,
                artwork: Some(art),
                translucent: None,
                face_shadow: None,
            });
        }
        opaque.push(patch);
    }

    let total = opaque.len() + hidden_patches.len() + peeled_artwork.len() + foreground.len();
    if total > MAX_PATCHES {
        return false;
    }
    opaque.extend(hidden_patches);
    opaque.extend(peeled_artwork);
    opaque.extend(foreground);
    layer.patches = opaque;
    true
}
