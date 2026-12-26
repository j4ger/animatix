//! Patch-to-GPU batching helpers for `SpatialGpu`.
use super::analytic;
use super::materials::{create_mesh_bind_group, create_mesh_uniform_buffer};
use super::mesh;
use super::near_clip::{
    ClipDepth, QUAD_WORDS, SECTION_PLANES, emit_quad_instances, mesh_section_planes,
};
use super::shadows;
use super::{Batch, INITIAL_MESH_SLOTS, MESH_UNIFORM_WORDS, QUAD_BYTES, RasterTile, SpatialGpu};
use crate::raster_gpu::spatial_grid::SpatialGrid;
use animatix::scene::{SpatialLayer, SpatialPatch, SpatialShape};
use kurbo::Affine;
use wgpu::{Device, Queue, TextureView};

impl SpatialGpu {
    pub(super) fn batches(
        &mut self,
        device: &Device,
        queue: &Queue,
        layer: &SpatialLayer,
        faces: &[Option<TextureView>],
        grid: SpatialGrid,
        tile: RasterTile,
    ) -> Option<(wgpu::Buffer, u64)> {
        let mut near = f64::NEG_INFINITY;
        let mut far = f64::INFINITY;
        let mut analytic_count = 0usize;
        let mut mesh_count = 0usize;
        for patch in &layer.patches {
            match &patch.shape {
                SpatialShape::Mesh { data, .. } if !data.triangles.is_empty() => {
                    mesh_count += 1;
                },
                SpatialShape::Sphere {
                    camera_center,
                    radius,
                    ..
                } => {
                    analytic_count += 1;
                    let r = f64::from(*radius);
                    near = near.max(camera_center[2] + r);
                    far = far.min(camera_center[2] - r);
                    continue;
                },
                SpatialShape::Cylinder { .. } => {
                    analytic_count += 1;
                },
                _ => {},
            }
            for p in patch.corners {
                near = near.max(p[2]);
                far = far.min(p[2]);
            }
        }
        if analytic_count > 0 {
            let needed = self.analytic_uniform_cursor + analytic_count;
            let cap = (self.analytic_uniform_buf.size() / self.analytic_uniform_stride) as usize;
            if needed > cap {
                let new_cap = if needed > 16_384 {
                    analytic_count.max(analytic::INITIAL_ANALYTIC_SLOTS).next_power_of_two()
                } else {
                    needed.max(analytic::INITIAL_ANALYTIC_SLOTS).next_power_of_two()
                };
                self.analytic_uniform_buf = analytic::create_analytic_uniform_buffer(
                    device,
                    new_cap,
                    self.analytic_uniform_stride,
                );
                self.analytic_group = analytic::create_analytic_bind_group(
                    device,
                    &self.analytic_bgl,
                    &self.analytic_uniform_buf,
                    &self.crop_uniform_buf,
                );
                self.analytic_uniform_cursor = 0;
            }
            let staging_bytes = analytic_count * self.analytic_uniform_stride as usize;
            self.analytic_uniform_scratch.clear();
            self.analytic_uniform_scratch.resize(staging_bytes, 0);
        }
        let analytic_base_slot = self.analytic_uniform_cursor;
        let mut analytic_index = 0usize;
        if mesh_count > 0 {
            let needed = self.mesh_uniform_cursor + mesh_count;
            let cap = (self.mesh_uniform_buf.size() / self.mesh_uniform_stride) as usize;
            if needed > cap {
                let new_cap = if needed > 16_384 {
                    mesh_count.max(INITIAL_MESH_SLOTS).next_power_of_two()
                } else {
                    needed.max(INITIAL_MESH_SLOTS).next_power_of_two()
                };
                self.mesh_uniform_buf =
                    create_mesh_uniform_buffer(device, new_cap, self.mesh_uniform_stride);
                self.mesh_blank_group = create_mesh_bind_group(
                    device,
                    &self.mesh_bgl,
                    &self.mesh_uniform_buf,
                    &self.blank_view,
                    &self.sampler,
                    &self.crop_uniform_buf,
                );
                self.mesh_bind_groups.clear();
                self.mesh_uniform_cursor = 0;
            }
            let staging_bytes = mesh_count * self.mesh_uniform_stride as usize;
            self.mesh_uniform_scratch.clear();
            self.mesh_uniform_scratch.resize(staging_bytes, 0);
        }
        let mesh_base_slot = self.mesh_uniform_cursor;
        let mut mesh_index = 0usize;

        let depth = ClipDepth::new(layer.inverse_distance, near, far);
        let projection = grid.clip(tile.origin, tile.size);
        self.quad_vertex_scratch.clear();
        self.batches_scratch.clear();
        for (patch, view) in layer.patches.iter().zip(faces) {
            if matches!(patch.shape, SpatialShape::Sphere { .. } | SpatialShape::Cylinder { .. }) {
                if let Some(words) = analytic::pack_analytic_uniform(patch, &depth, projection) {
                    let stride = self.analytic_uniform_stride as usize;
                    let dst_start = analytic_index * stride;
                    let bytes: &[u8] = bytemuck::cast_slice(&words);
                    self.analytic_uniform_scratch[dst_start..dst_start + bytes.len()]
                        .copy_from_slice(bytes);
                    let dyn_offset = ((analytic_base_slot + analytic_index) as u64
                        * self.analytic_uniform_stride) as u32;
                    let kind = patch.translucent.map_or(0, |equal| 1 + usize::from(equal));
                    self.batches_scratch.push(Batch::Analytic { dyn_offset, kind });
                    analytic_index += 1;
                }
                continue;
            }
            if let SpatialShape::Mesh { data, .. } = &patch.shape {
                if !data.triangles.is_empty() {
                    self.push_mesh_batch(
                        device,
                        patch,
                        view.as_ref(),
                        &depth,
                        projection,
                        mesh_base_slot,
                        mesh_index,
                    );
                    mesh_index += 1;
                }
                continue;
            }
            self.push_quad_patch(device, patch, view.as_ref(), &depth, projection);
        }
        if analytic_index > 0 {
            let base_byte = (analytic_base_slot as u64) * self.analytic_uniform_stride;
            let upload_len = analytic_index * self.analytic_uniform_stride as usize;
            queue.write_buffer(
                &self.analytic_uniform_buf,
                base_byte,
                &self.analytic_uniform_scratch[..upload_len],
            );
            self.analytic_uniform_cursor = analytic_base_slot + analytic_index;
        }
        if mesh_index > 0 {
            let base_byte = (mesh_base_slot as u64) * self.mesh_uniform_stride;
            let upload_len = mesh_index * self.mesh_uniform_stride as usize;
            queue.write_buffer(
                &self.mesh_uniform_buf,
                base_byte,
                &self.mesh_uniform_scratch[..upload_len],
            );
            self.mesh_uniform_cursor = mesh_base_slot + mesh_index;
        }
        if self.quad_vertex_scratch.is_empty() {
            None
        } else {
            let bytes: &[u8] = bytemuck::cast_slice(&self.quad_vertex_scratch);
            let byte_len = bytes.len() as u64;
            let needs_alloc = match &self.quad_vertex_buf {
                Some(buf) => self.quad_vertex_cursor + byte_len > buf.size(),
                None => true,
            };
            if needs_alloc {
                let total = self.quad_vertex_cursor + byte_len;
                let alloc_size = if total > 16 << 20 {
                    byte_len.max(64 * QUAD_BYTES).next_power_of_two()
                } else {
                    total.max(64 * QUAD_BYTES).next_power_of_two()
                };
                self.quad_vertex_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Spatial projected geometry pool"),
                    size: alloc_size,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
                self.quad_vertex_cursor = 0;
            }
            let buf = self.quad_vertex_buf.as_ref().unwrap();
            let base_offset = self.quad_vertex_cursor;
            queue.write_buffer(buf, base_offset, bytes);
            self.quad_vertex_cursor += byte_len;
            Some((buf.clone(), base_offset))
        }
    }

    fn push_quad_patch(
        &mut self,
        device: &Device,
        patch: &SpatialPatch,
        view: Option<&TextureView>,
        depth: &ClipDepth,
        projection: Affine,
    ) {
        let mut light = None;
        let mut params = [0., -1., 0., 0.];
        let mut shadow_data = [[0.0f32; 4]; 3];
        let mut kind = patch.translucent.map_or(0, |equal| 1 + usize::from(equal));
        match &patch.shape {
            SpatialShape::Mesh { .. }
            | SpatialShape::Sphere { .. }
            | SpatialShape::Cylinder { .. } => return,
            SpatialShape::Plane { include_equal, .. } => {
                kind = 1 + usize::from(*include_equal);
                params[2] = 1.;
            },
            SpatialShape::Stroke { span } => {
                params[1] = *span;
                for i in 0..2 {
                    let z = patch.corners[i][2];
                    params[2 + i] =
                        (depth.z(z) / depth.w(z).max(animatix::scene::SPATIAL_NEAR_W)) as f32;
                }
            },
            SpatialShape::HiddenStroke {
                span,
                dash_on,
                dash_period,
                phase,
            } => {
                kind = 3;
                params[1] = *span;
                for i in 0..2 {
                    let z = patch.corners[i][2];
                    params[2 + i] =
                        (depth.z(z) / depth.w(z).max(animatix::scene::SPATIAL_NEAR_W)) as f32;
                }
                light = Some([*dash_on, *dash_period, *phase]);
            },
            SpatialShape::Face => {
                if let Some(fs) = patch.face_shadow
                    && let Some(shadow_rgb) = fs.shadow_rgb
                {
                    let tl = fs.world_corners[0];
                    let u = [
                        (fs.world_corners[1][0] - tl[0]) as f32,
                        (fs.world_corners[1][1] - tl[1]) as f32,
                        (fs.world_corners[1][2] - tl[2]) as f32,
                    ];
                    let v = [
                        (fs.world_corners[2][0] - tl[0]) as f32,
                        (fs.world_corners[2][1] - tl[1]) as f32,
                        (fs.world_corners[2][2] - tl[2]) as f32,
                    ];
                    let raw_n = [
                        u[1] * v[2] - u[2] * v[1],
                        u[2] * v[0] - u[0] * v[2],
                        u[0] * v[1] - u[1] * v[0],
                    ];
                    let dot_n = raw_n[0] * fs.world_normal[0]
                        + raw_n[1] * fs.world_normal[1]
                        + raw_n[2] * fs.world_normal[2];
                    let n_sign = if dot_n < 0.0 { -1.0 } else { 1.0 };
                    light = Some(shadow_rgb);
                    shadow_data[0] = [tl[0] as f32, tl[1] as f32, tl[2] as f32, 1.0];
                    shadow_data[1] = [u[0], u[1], u[2], n_sign];
                    shadow_data[2] = [v[0], v[1], v[2], 0.0];
                }
            },
        }
        let start = (self.quad_vertex_scratch.len() / QUAD_WORDS) as u32;
        let emitted = emit_quad_instances(
            &mut self.quad_vertex_scratch,
            patch,
            depth,
            projection,
            light,
            params,
            shadow_data,
        );
        if emitted == 0 {
            return;
        }
        let translucent = patch.translucent.is_some();
        let material = view.map(|view| self.quad_bind_group(device, view));
        if let Some(Batch::Quads {
            range,
            kind: prev_kind,
            material: prev_material,
            translucent: prev_translucent,
        }) = self.batches_scratch.last_mut()
            && *prev_kind == kind
            && *prev_material == material
            && *prev_translucent == translucent
        {
            range.end += emitted;
        } else {
            self.batches_scratch.push(Batch::Quads {
                range: start..start + emitted,
                kind,
                material,
                translucent,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_mesh_batch(
        &mut self,
        device: &Device,
        patch: &SpatialPatch,
        view: Option<&TextureView>,
        depth: &ClipDepth,
        projection: Affine,
        mesh_base_slot: usize,
        mesh_index: usize,
    ) {
        let SpatialShape::Mesh {
            data,
            rows,
            world_rows,
            light,
            view_dir,
            material: mat,
            texture,
            wireframe,
        } = &patch.shape
        else {
            return;
        };
        let prefix = data.prefix.as_ref().filter(|prefix| {
            prefix.triangle_count > 0
                && prefix.triangle_count < data.triangles.len()
                && prefix.triangle_count <= prefix.data.triangles.len()
        });
        let model_origin = prefix.map_or(data.buffer_origin, |prefix| prefix.data.buffer_origin);
        let mut uniform = [0.0f32; MESH_UNIFORM_WORDS];
        uniform[..16].copy_from_slice(&depth.mesh_rows(*rows, model_origin, projection));
        uniform[16..20].copy_from_slice(&patch.color);
        uniform[20..23].copy_from_slice(&light.unwrap_or_default());
        uniform[23] = f32::from(light.is_some());
        uniform[24] = f32::from(texture.is_some());
        uniform[25] = if data.uv.is_some() {
            0.0
        } else {
            let z_span = (data.bounds[1][2] - data.bounds[0][2]) as f32;
            if z_span > 1e-4 { 1.0 / z_span } else { 0.008 }
        };
        uniform[26] = f32::from(data.two_sided);
        uniform[27] = mat.metallic;
        uniform[28] = mat.roughness;
        uniform[29] = mat.rim;
        uniform[30] = mat.emissive;
        uniform[31] = f32::from(mat.pattern as u8);
        uniform[32..35].copy_from_slice(view_dir);
        uniform[35] = f32::from(
            patch
                .section_planes
                .iter()
                .any(|p| p[0].is_finite() && (p[0] != 0. || p[1] != 0. || p[2] != 0.)),
        );
        mesh_section_planes(
            &mut uniform[36..36 + 4 * SECTION_PLANES],
            &patch.section_planes,
            model_origin,
        );
        uniform[36 + 4 * SECTION_PLANES] = mat.pattern_phase;
        uniform[39 + 4 * SECTION_PLANES] = f32::from(mat.section_hatch);
        if let Some(wf) = wireframe {
            uniform[37 + 4 * SECTION_PLANES] = wf.width_px;
            uniform[38 + 4 * SECTION_PLANES] = wf.cells;
            uniform[40 + 4 * SECTION_PLANES..44 + 4 * SECTION_PLANES].copy_from_slice(&wf.color);
        }
        let shifted_world = shadows::shift_world_rows(*world_rows, model_origin);
        let world_base = 44 + 4 * SECTION_PLANES;
        for r in 0..3 {
            for c in 0..4 {
                uniform[world_base + r * 4 + c] = shifted_world[r][c] as f32;
            }
        }
        uniform[56 + 4 * SECTION_PLANES..60 + 4 * SECTION_PLANES]
            .copy_from_slice(&mat.section_cap_color);

        let stride = self.mesh_uniform_stride as usize;
        let dst_start = mesh_index * stride;
        let uniform_bytes: &[u8] = bytemuck::cast_slice(&uniform);
        self.mesh_uniform_scratch[dst_start..dst_start + uniform_bytes.len()]
            .copy_from_slice(uniform_bytes);
        let dyn_offset = ((mesh_base_slot + mesh_index) as u64 * self.mesh_uniform_stride) as u32;

        let effective_alpha = if patch.color[3] > 0.0 {
            patch.color[3]
        } else {
            wireframe.map_or(0.0, |wf| wf.color[3])
        };
        let translucent =
            patch.translucent.is_some() || (effective_alpha > 0.0 && effective_alpha < 1.0);
        let group = self.mesh_bind_group(device, view, texture.as_ref());
        let (buffer, vertices) = if let Some(prefix) = prefix {
            let prefix_verts = prefix.triangle_count as u32 * 3;
            self.batches_scratch.push(Batch::Mesh {
                buffer: self.geometry.buffer(device, &prefix.data),
                group: group.clone(),
                dyn_offset,
                vertices: 0..prefix_verts,
                translucent,
            });
            if data.buffer_origin == model_origin {
                (
                    self.geometry.buffer(device, data),
                    prefix_verts..(data.triangles.len() as u32 * 3),
                )
            } else {
                (
                    mesh::pack_triangles(device, data, prefix.triangle_count, model_origin),
                    0..((data.triangles.len() - prefix.triangle_count) as u32 * 3),
                )
            }
        } else {
            (self.geometry.buffer(device, data), 0..(data.triangles.len() as u32 * 3))
        };
        if !vertices.is_empty() {
            self.batches_scratch.push(Batch::Mesh {
                buffer,
                group,
                dyn_offset,
                vertices,
                translucent,
            });
        }
    }
}
