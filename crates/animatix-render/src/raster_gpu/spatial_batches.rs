//! Patch-to-GPU batching helpers for `SpatialGpu`.
use super::analytic;
use super::materials::{create_mesh_bind_group, create_mesh_uniform_buffer};
use super::mesh;
use super::near_clip::{
    ClipDepth, QUAD_WORDS, SECTION_PLANES, emit_quad_instances, mesh_section_planes,
};
use super::shadows;
use super::{
    Batch, INITIAL_MESH_SLOTS, MESH_INSTANCE_BYTES, MESH_INSTANCE_WORDS, MESH_UNIFORM_WORDS,
    QUAD_BYTES, RasterTile, SpatialGpu,
};
use crate::raster_gpu::spatial_grid::SpatialGrid;
use animatix::scene::{SpatialLayer, SpatialMeshData, SpatialPatch, SpatialShape};
use kurbo::Affine;
use std::collections::HashMap;
use std::ops::Range;
use wgpu::{Device, Queue, TextureView};

#[derive(Clone, PartialEq, Eq, Hash)]
struct MeshBatchKey {
    buffer: wgpu::Buffer,
    start: u32,
    end: u32,
    group: Option<wgpu::BindGroup>,
    material_bits: [u32; MESH_UNIFORM_WORDS],
}

struct PendingMeshBatch {
    batch_idx: usize,
    key: MeshBatchKey,
    translucent: bool,
    uniform: [f32; MESH_UNIFORM_WORDS],
    instances: Vec<[f32; MESH_INSTANCE_WORDS]>,
}

fn pack_mesh_material_and_instance(
    patch: &SpatialPatch,
    mesh_data: &SpatialMeshData,
    model_origin: [f64; 3],
    depth: &ClipDepth,
    projection: Affine,
) -> ([f32; MESH_UNIFORM_WORDS], [f32; MESH_INSTANCE_WORDS]) {
    let SpatialMeshData {
        data,
        rows,
        world_rows,
        light,
        view_dir,
        material: mat,
        texture,
        wireframe,
    } = mesh_data;

    let mut uniform = [0.0f32; MESH_UNIFORM_WORDS];
    // [0..4] material: has_tex, inv_z_span, two_sided, metallic
    uniform[0] = f32::from(texture.is_some());
    uniform[1] = if data.uv.is_some() {
        0.0
    } else {
        let z_span = (data.bounds[1][2] - data.bounds[0][2]) as f32;
        if z_span > 1e-4 { 1.0 / z_span } else { 0.008 }
    };
    uniform[2] = f32::from(data.two_sided);
    uniform[3] = mat.metallic;
    // [4..8] surface: roughness, rim, emissive, pattern_id
    uniform[4] = mat.roughness;
    uniform[5] = mat.rim;
    uniform[6] = mat.emissive;
    uniform[7] = f32::from(mat.pattern as u8);
    // [8..24] sections[4]
    mesh_section_planes(
        &mut uniform[8..8 + 4 * SECTION_PLANES],
        &patch.section_planes,
        model_origin,
    );
    // [24..28] extra: pattern_phase, wf_width, wf_cells, section_hatch
    let extra_base = 8 + 4 * SECTION_PLANES;
    uniform[extra_base] = mat.pattern_phase;
    uniform[extra_base + 3] = f32::from(mat.section_hatch);
    if let Some(wf) = wireframe {
        uniform[extra_base + 1] = wf.width_px;
        uniform[extra_base + 2] = wf.cells;
        uniform[extra_base + 4..extra_base + 8].copy_from_slice(&wf.color);
    }
    // [32..36] section_cap_color
    uniform[extra_base + 8..extra_base + 12].copy_from_slice(&mat.section_cap_color);

    let mut instance = [0.0f32; MESH_INSTANCE_WORDS];
    // [0..16] row_x..row_w
    instance[..16].copy_from_slice(&depth.mesh_rows(*rows, model_origin, projection));
    // [16..28] world_x..world_z
    let shifted_world = shadows::shift_world_rows(*world_rows, model_origin);
    for r in 0..3 {
        for c in 0..4 {
            instance[16 + r * 4 + c] = shifted_world[r][c] as f32;
        }
    }
    // [28..32] color
    instance[28..32].copy_from_slice(&patch.color);
    // [32..36] light
    instance[32..35].copy_from_slice(&light.unwrap_or_default());
    instance[35] = f32::from(light.is_some());
    // [36..40] view_dir + has_section_planes
    instance[36..39].copy_from_slice(view_dir);
    instance[39] = f32::from(
        patch
            .section_planes
            .iter()
            .any(|p| p[0].is_finite() && (p[0] != 0. || p[1] != 0. || p[2] != 0.)),
    );

    (uniform, instance)
}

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
        let mut mesh_draw_upper = 0usize;
        for patch in &layer.patches {
            match &patch.shape {
                SpatialShape::Mesh(mesh) if !mesh.data.triangles.is_empty() => {
                    mesh_draw_upper += if mesh.data.prefix.is_some() { 2 } else { 1 };
                },
                SpatialShape::Sphere(sphere) => {
                    analytic_count += 1;
                    let r = f64::from(sphere.radius);
                    near = near.max(sphere.camera_center[2] + r);
                    far = far.min(sphere.camera_center[2] - r);
                    continue;
                },
                SpatialShape::Cylinder(_) => {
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
        if mesh_draw_upper > 0 {
            self.ensure_mesh_uniform_capacity(device, mesh_draw_upper);
        }

        let depth = ClipDepth::new(layer.inverse_distance, near, far);
        let projection = grid.clip(tile.origin, tile.size);
        self.quad_vertex_scratch.clear();
        self.batches_scratch.clear();
        let mut pending_meshes: Vec<PendingMeshBatch> = Vec::new();
        #[allow(clippy::mutable_key_type)]
        let mut opaque_mesh_map: HashMap<MeshBatchKey, usize> = HashMap::new();

        for (patch, view) in layer.patches.iter().zip(faces) {
            if matches!(patch.shape, SpatialShape::Sphere(_) | SpatialShape::Cylinder(_)) {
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
            if let SpatialShape::Mesh(mesh) = &patch.shape {
                if !mesh.data.triangles.is_empty() {
                    self.push_mesh_batch(
                        device,
                        patch,
                        view.as_ref(),
                        &depth,
                        projection,
                        &mut pending_meshes,
                        &mut opaque_mesh_map,
                    );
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
        if !pending_meshes.is_empty() {
            self.upload_pending_meshes(device, queue, &pending_meshes);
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
            let buf = self.quad_vertex_buf.as_ref()?;
            let base_offset = self.quad_vertex_cursor;
            queue.write_buffer(buf, base_offset, bytes);
            self.quad_vertex_cursor += byte_len;
            Some((buf.clone(), base_offset))
        }
    }

    fn ensure_mesh_uniform_capacity(&mut self, device: &Device, count: usize) {
        let needed = self.mesh_uniform_cursor + count;
        let cap = (self.mesh_uniform_buf.size() / self.mesh_uniform_stride) as usize;
        if needed > cap {
            let new_cap = if needed > 16_384 {
                count.max(INITIAL_MESH_SLOTS).next_power_of_two()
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
    }

    fn upload_pending_meshes(
        &mut self,
        device: &Device,
        queue: &Queue,
        pending: &[PendingMeshBatch],
    ) {
        let mesh_base_slot = self.mesh_uniform_cursor;
        let stride = self.mesh_uniform_stride as usize;
        let uniform_bytes_total = pending.len() * stride;
        self.mesh_uniform_scratch.clear();
        self.mesh_uniform_scratch.resize(uniform_bytes_total, 0);
        self.mesh_instance_scratch.clear();

        let mut instance_starts = Vec::with_capacity(pending.len());
        for (i, pm) in pending.iter().enumerate() {
            let dst_start = i * stride;
            let ubytes: &[u8] = bytemuck::cast_slice(&pm.uniform);
            self.mesh_uniform_scratch[dst_start..dst_start + ubytes.len()].copy_from_slice(ubytes);

            let inst_start = (self.mesh_instance_scratch.len() / MESH_INSTANCE_WORDS) as u64;
            instance_starts.push(inst_start);
            for inst in &pm.instances {
                self.mesh_instance_scratch.extend_from_slice(inst);
            }
        }

        let base_uniform_byte = (mesh_base_slot as u64) * self.mesh_uniform_stride;
        queue.write_buffer(
            &self.mesh_uniform_buf,
            base_uniform_byte,
            &self.mesh_uniform_scratch[..uniform_bytes_total],
        );
        self.mesh_uniform_cursor = mesh_base_slot + pending.len();

        let inst_bytes: &[u8] = bytemuck::cast_slice(&self.mesh_instance_scratch);
        let byte_len = inst_bytes.len() as u64;
        let needs_alloc = match &self.mesh_instance_buf {
            Some(buf) => self.mesh_instance_cursor + byte_len > buf.size(),
            None => true,
        };
        if needs_alloc {
            let total = self.mesh_instance_cursor + byte_len;
            let alloc_size = if total > 16 << 20 {
                byte_len.max(64 * MESH_INSTANCE_BYTES).next_power_of_two()
            } else {
                total.max(64 * MESH_INSTANCE_BYTES).next_power_of_two()
            };
            self.mesh_instance_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Spatial mesh instance pool"),
                size: alloc_size,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.mesh_instance_cursor = 0;
        }
        let base_inst_offset = self.mesh_instance_cursor;
        if let Some(buf) = self.mesh_instance_buf.as_ref() {
            queue.write_buffer(buf, base_inst_offset, inst_bytes);
        }
        self.mesh_instance_cursor += byte_len;

        for (i, pm) in pending.iter().enumerate() {
            if let Batch::Mesh {
                dyn_offset,
                instance_offset,
                instance_count,
                ..
            } = &mut self.batches_scratch[pm.batch_idx]
            {
                *dyn_offset = ((mesh_base_slot + i) as u64 * self.mesh_uniform_stride) as u32;
                *instance_offset = base_inst_offset + instance_starts[i] * MESH_INSTANCE_BYTES;
                *instance_count = pm.instances.len() as u32;
            }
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
            SpatialShape::Mesh(_) | SpatialShape::Sphere(_) | SpatialShape::Cylinder(_) => return,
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

    #[allow(clippy::too_many_arguments, clippy::mutable_key_type)]
    fn push_mesh_batch(
        &mut self,
        device: &Device,
        patch: &SpatialPatch,
        view: Option<&TextureView>,
        depth: &ClipDepth,
        projection: Affine,
        pending_meshes: &mut Vec<PendingMeshBatch>,
        opaque_mesh_map: &mut HashMap<MeshBatchKey, usize>,
    ) {
        let SpatialShape::Mesh(mesh) = &patch.shape else {
            return;
        };
        let data = &mesh.data;
        let prefix = data.prefix.as_ref().filter(|prefix| {
            prefix.triangle_count > 0
                && prefix.triangle_count < data.triangles.len()
                && prefix.triangle_count <= prefix.data.triangles.len()
        });
        let model_origin = prefix.map_or(data.buffer_origin, |prefix| prefix.data.buffer_origin);
        let (uniform, instance) =
            pack_mesh_material_and_instance(patch, mesh.as_ref(), model_origin, depth, projection);
        let effective_alpha = if patch.color[3] > 0.0 {
            patch.color[3]
        } else {
            mesh.wireframe.map_or(0.0, |wf| wf.color[3])
        };
        let translucent =
            patch.translucent.is_some() || (effective_alpha > 0.0 && effective_alpha < 1.0);
        let group = self.mesh_bind_group(device, view, mesh.texture.as_ref());
        let (buffer, vertices) = if let Some(prefix) = prefix {
            let prefix_verts = prefix.triangle_count as u32 * 3;
            let prefix_buf = self.geometry.buffer(device, &prefix.data);
            self.record_mesh_draw(
                prefix_buf,
                group.clone(),
                0..prefix_verts,
                translucent,
                uniform,
                instance,
                pending_meshes,
                opaque_mesh_map,
            );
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
            self.record_mesh_draw(
                buffer,
                group,
                vertices,
                translucent,
                uniform,
                instance,
                pending_meshes,
                opaque_mesh_map,
            );
        }
    }

    #[allow(clippy::too_many_arguments, clippy::mutable_key_type)]
    fn record_mesh_draw(
        &mut self,
        buffer: wgpu::Buffer,
        group: Option<wgpu::BindGroup>,
        vertices: Range<u32>,
        translucent: bool,
        uniform: [f32; MESH_UNIFORM_WORDS],
        instance: [f32; MESH_INSTANCE_WORDS],
        pending_meshes: &mut Vec<PendingMeshBatch>,
        opaque_mesh_map: &mut HashMap<MeshBatchKey, usize>,
    ) {
        let key = MeshBatchKey {
            buffer: buffer.clone(),
            start: vertices.start,
            end: vertices.end,
            group: group.clone(),
            material_bits: uniform.map(f32::to_bits),
        };
        if !translucent {
            if let Some(&pm_idx) = opaque_mesh_map.get(&key) {
                pending_meshes[pm_idx].instances.push(instance);
                return;
            }
            let batch_idx = self.batches_scratch.len();
            self.batches_scratch.push(Batch::Mesh {
                buffer,
                group,
                dyn_offset: 0,
                vertices,
                instance_offset: 0,
                instance_count: 0,
                translucent: false,
            });
            let pm_idx = pending_meshes.len();
            pending_meshes.push(PendingMeshBatch {
                batch_idx,
                key: key.clone(),
                translucent: false,
                uniform,
                instances: vec![instance],
            });
            opaque_mesh_map.insert(key, pm_idx);
        } else {
            if let Some(last) = pending_meshes.last_mut()
                && last.translucent
                && last.batch_idx + 1 == self.batches_scratch.len()
                && last.key == key
            {
                last.instances.push(instance);
                return;
            }
            let batch_idx = self.batches_scratch.len();
            self.batches_scratch.push(Batch::Mesh {
                buffer,
                group,
                dyn_offset: 0,
                vertices,
                instance_offset: 0,
                instance_count: 0,
                translucent: true,
            });
            pending_meshes.push(PendingMeshBatch {
                batch_idx,
                key,
                translucent: true,
                uniform,
                instances: vec![instance],
            });
        }
    }
}
