//! Surface wireframe segment extraction and deferred CPU mesh materialization.

use super::*;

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
pub(super) fn collect_surface_wireframe_cpu(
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
pub(in super::super) fn materialize_meshes(items: &mut Contents, cam: Camera, world: Affine) {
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
