//! Directional shadow-map pass, tight light-space framing, and camera-orbit cache for [`super::SpatialGpu`].

use animatix::scene::{
    SpatialCylinderData, SpatialFog, SpatialLayer, SpatialLightingPreset, SpatialMeshData,
    SpatialPatch, SpatialPointLight, SpatialPointLightsUniform, SpatialShadowConfig, SpatialShape,
    SpatialSphereData,
};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use wgpu::{Device, Queue, TextureView};

use super::mesh::MeshCache;
#[path = "spatial_shadows_setup.rs"]
mod setup;
use super::near_clip::{SECTION_PLANES, mesh_section_planes};
use setup::{
    ShadowCasterDraw, ShadowMeshGroupKey, append_instanced_caster_draws, create_depth_texture,
    create_instance_buffer, create_lighting_profiles_buffer, create_point_lights_buffer,
    create_sample_bg, create_sample_bgl, create_shadow_pipeline, create_shadow_pipeline_layout,
    create_shadow_shader, create_shadow_slot, create_unit_cylinder_buffer,
    create_unit_sphere_buffer,
};

pub(super) const SHADOW_MAP_SIZE: u32 = 1024;
pub(super) const SHADOW_INSTANCE_WORDS: usize = 32; // clip_x/y/z (12) + sections[4] (16) + flags (4)
pub(super) const SHADOW_INSTANCE_BYTES: u64 = (SHADOW_INSTANCE_WORDS * size_of::<f32>()) as u64;
const SHADOW_SAMPLE_UNIFORM_BYTES: u64 = (16 * size_of::<f32>()) as u64;
const LIGHTING_PROFILE_BYTES: u64 = (16 * size_of::<f32>()) as u64;
pub(super) const POINT_LIGHTS_BYTES: u64 = size_of::<SpatialPointLightsUniform>() as u64;
const INITIAL_POINT_LIGHT_SLOTS: usize = 16;
const INITIAL_SHADOW_INSTANCE_CAPACITY_BYTES: u64 = 64 * SHADOW_INSTANCE_BYTES;

#[derive(Clone, Copy)]
struct LightBasis {
    lx: [f64; 3],
    ly: [f64; 3],
    lz: [f64; 3],
}

#[derive(Clone, Copy)]
struct LightProjection {
    clip_rows: [[f64; 4]; 3],
    uv_rows: [[f32; 4]; 3],
    normal_bias: f32,
}

struct ShadowSlot {
    shadow_map_view: TextureView,
    shadow_sample_buf: wgpu::Buffer,
    active_bg: wgpu::BindGroup,
    cache_key: Option<u64>,
    last_used_epoch: u64,
}

pub(super) struct ShadowGpu {
    pub(super) sample_bgl: wgpu::BindGroupLayout,
    draw_layout: wgpu::PipelineLayout,
    shadow_shader: Option<wgpu::ShaderModule>,
    pipeline_fast: Option<wgpu::RenderPipeline>,
    pipeline_sectioned: Option<wgpu::RenderPipeline>,
    compare_sampler: wgpu::Sampler,
    lighting_profiles_buf: wgpu::Buffer,
    lighting_profile_stride: u64,
    point_lights_buf: wgpu::Buffer,
    point_lights_stride: u64,
    point_lights_capacity: usize,
    point_lights_cursor: usize,
    disabled_sample_buf: wgpu::Buffer,
    fallback_depth_view: TextureView,
    shadow_slots: Vec<ShadowSlot>,
    disabled_bg: wgpu::BindGroup,
    frame_epoch: u64,
    instance_buf: Option<wgpu::Buffer>,
    instance_cursor: u64,
    instance_scratch: Vec<f32>,
    unit_sphere: Option<(wgpu::Buffer, u32)>,
    unit_cylinder: Option<(wgpu::Buffer, u32)>,
    face_vbuf: Option<wgpu::Buffer>,
    face_vbuf_cursor: u64,
    face_vbuf_scratch: Vec<f32>,
    #[cfg(test)]
    render_count: u64,
    #[cfg(test)]
    last_caster_draw_calls: usize,
    #[cfg(test)]
    last_caster_instances: u32,
}

impl ShadowGpu {
    pub(super) fn new(device: &Device) -> Self {
        let sample_bgl = create_sample_bgl(device);
        let draw_layout = create_shadow_pipeline_layout(device);

        let fallback_depth_view = create_depth_texture(device, 1, 1);
        let compare_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Animatix spatial shadow comparison sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });

        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment.max(1));
        let lighting_profile_stride =
            (LIGHTING_PROFILE_BYTES.div_ceil(align) * align).div_ceil(4) * 4;
        let lighting_profiles_buf =
            create_lighting_profiles_buffer(device, lighting_profile_stride);

        let point_lights_stride = (POINT_LIGHTS_BYTES.div_ceil(align) * align).div_ceil(4) * 4;
        // Slot 0 permanently holds all-zero disabled point lights.
        let point_lights_buf =
            create_point_lights_buffer(device, INITIAL_POINT_LIGHT_SLOTS, point_lights_stride);

        // Zero-initialized: params.x == 0.0 disables shadow sampling cleanly.
        let disabled_sample_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Animatix spatial shadow disabled uniform"),
            size: SHADOW_SAMPLE_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });

        let disabled_bg = create_sample_bg(
            device,
            &sample_bgl,
            &disabled_sample_buf,
            &fallback_depth_view,
            &compare_sampler,
            &lighting_profiles_buf,
            &point_lights_buf,
        );

        Self {
            sample_bgl,
            draw_layout,
            shadow_shader: None,
            pipeline_fast: None,
            pipeline_sectioned: None,
            compare_sampler,
            lighting_profiles_buf,
            lighting_profile_stride,
            point_lights_buf,
            point_lights_stride,
            point_lights_capacity: INITIAL_POINT_LIGHT_SLOTS,
            point_lights_cursor: 1,
            disabled_sample_buf,
            fallback_depth_view,
            shadow_slots: Vec::new(),
            disabled_bg,
            frame_epoch: 1,
            instance_buf: None,
            instance_cursor: 0,
            instance_scratch: Vec::new(),
            unit_sphere: None,
            unit_cylinder: None,
            face_vbuf: None,
            face_vbuf_cursor: 0,
            face_vbuf_scratch: Vec::new(),
            #[cfg(test)]
            render_count: 0,
            #[cfg(test)]
            last_caster_draw_calls: 0,
            #[cfg(test)]
            last_caster_instances: 0,
        }
    }

    pub(super) fn begin_frame(&mut self) {
        self.frame_epoch = self.frame_epoch.wrapping_add(1).max(1);
        self.instance_cursor = 0;
        self.point_lights_cursor = 1;
        self.face_vbuf_cursor = 0;
    }

    pub(super) fn lighting_offset(&self, preset: SpatialLightingPreset) -> u32 {
        (preset.index() as u64 * self.lighting_profile_stride) as u32
    }

    pub(super) fn alloc_point_lights_offset(
        &mut self,
        device: &Device,
        queue: &Queue,
        lights: [SpatialPointLight; 4],
        fog: SpatialFog,
        depth_decode: [f32; 4],
        ref_z: f32,
    ) -> u32 {
        if !lights.iter().any(|l| l.is_active()) && !fog.is_active() {
            return 0;
        }
        if self.point_lights_cursor >= self.point_lights_capacity {
            let new_capacity = self.point_lights_capacity * 2;
            self.point_lights_buf =
                create_point_lights_buffer(device, new_capacity, self.point_lights_stride);
            self.point_lights_capacity = new_capacity;
            self.disabled_bg = create_sample_bg(
                device,
                &self.sample_bgl,
                &self.disabled_sample_buf,
                &self.fallback_depth_view,
                &self.compare_sampler,
                &self.lighting_profiles_buf,
                &self.point_lights_buf,
            );
            for slot in &mut self.shadow_slots {
                slot.active_bg = create_sample_bg(
                    device,
                    &self.sample_bgl,
                    &slot.shadow_sample_buf,
                    &slot.shadow_map_view,
                    &self.compare_sampler,
                    &self.lighting_profiles_buf,
                    &self.point_lights_buf,
                );
            }
        }
        let slot = self.point_lights_cursor;
        self.point_lights_cursor += 1;
        let offset = (slot as u64) * self.point_lights_stride;
        let data = SpatialPointLightsUniform::from_lights_and_fog(lights, fog, depth_decode, ref_z)
            .to_f32_array();
        queue.write_buffer(&self.point_lights_buf, offset, bytemuck::cast_slice(&data));
        offset as u32
    }

    #[cfg(test)]
    pub(super) fn render_count(&self) -> u64 {
        self.render_count
    }

    #[cfg(test)]
    pub(super) fn compiled_pipelines(&self) -> (bool, bool) {
        (self.pipeline_fast.is_some(), self.pipeline_sectioned.is_some())
    }

    #[cfg(test)]
    pub(super) fn slot_count(&self) -> usize {
        self.shadow_slots.len()
    }

    #[cfg(test)]
    pub(super) fn last_caster_draw_stats(&self) -> (usize, u32) {
        (self.last_caster_draw_calls, self.last_caster_instances)
    }

    /// Prepare or reuse the directional shadow map for `layer` and return the `@group(1)` bind group.
    pub(super) fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut wgpu::CommandEncoder,
        layer: &SpatialLayer,
        mesh_cache: &mut MeshCache,
    ) -> &wgpu::BindGroup {
        let Some(cfg) = layer.shadows else {
            return &self.disabled_bg;
        };
        if !should_render_shadows(layer) {
            return &self.disabled_bg;
        }
        let cache_key = shadow_cache_key(cfg, &layer.patches);
        if let Some(hit_idx) = self.shadow_slots.iter().position(|s| s.cache_key == Some(cache_key))
        {
            self.shadow_slots[hit_idx].last_used_epoch = self.frame_epoch;
            return &self.shadow_slots[hit_idx].active_bg;
        }
        let Some(proj) = compute_light_projection(cfg, &layer.patches) else {
            return &self.disabled_bg;
        };

        let draws = self.build_caster_draws(device, queue, layer, &proj, mesh_cache);
        if draws.is_empty() {
            return &self.disabled_bg;
        }

        let slot_idx = if let Some((idx, _)) = self
            .shadow_slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.last_used_epoch != self.frame_epoch)
            .min_by_key(|(_, s)| s.last_used_epoch)
        {
            idx
        } else {
            let slot = create_shadow_slot(
                device,
                &self.sample_bgl,
                &self.compare_sampler,
                &self.lighting_profiles_buf,
                &self.point_lights_buf,
            );
            self.shadow_slots.push(slot);
            self.shadow_slots.len() - 1
        };

        let sample_uniform: [f32; 16] = [
            proj.uv_rows[0][0],
            proj.uv_rows[0][1],
            proj.uv_rows[0][2],
            proj.uv_rows[0][3],
            proj.uv_rows[1][0],
            proj.uv_rows[1][1],
            proj.uv_rows[1][2],
            proj.uv_rows[1][3],
            proj.uv_rows[2][0],
            proj.uv_rows[2][1],
            proj.uv_rows[2][2],
            proj.uv_rows[2][3],
            1.0,
            cfg.bias.clamp(0.0, 0.05),
            proj.normal_bias,
            1.0 / SHADOW_MAP_SIZE as f32,
        ];
        queue.write_buffer(
            &self.shadow_slots[slot_idx].shadow_sample_buf,
            0,
            bytemuck::cast_slice(&sample_uniform),
        );

        let mut need_fast = false;
        let mut need_sectioned = false;
        let mut need_sphere = false;
        let mut need_cylinder = false;
        for draw in &draws {
            match draw {
                ShadowCasterDraw::Mesh { sectioned, .. }
                | ShadowCasterDraw::Faces { sectioned, .. } => {
                    if *sectioned {
                        need_sectioned = true;
                    } else {
                        need_fast = true;
                    }
                },
                ShadowCasterDraw::Sphere { .. } => {
                    need_fast = true;
                    need_sphere = true;
                },
                ShadowCasterDraw::Cylinder { .. } => {
                    need_fast = true;
                    need_cylinder = true;
                },
            }
        }
        if need_sphere && self.unit_sphere.is_none() {
            self.unit_sphere = Some(create_unit_sphere_buffer(device));
        }
        if need_cylinder && self.unit_cylinder.is_none() {
            self.unit_cylinder = Some(create_unit_cylinder_buffer(device));
        }
        if (need_fast && self.pipeline_fast.is_none())
            || (need_sectioned && self.pipeline_sectioned.is_none())
        {
            let shader = self.shadow_shader.get_or_insert_with(|| create_shadow_shader(device));
            if need_fast && self.pipeline_fast.is_none() {
                self.pipeline_fast =
                    Some(create_shadow_pipeline(device, &self.draw_layout, shader, false));
            }
            if need_sectioned && self.pipeline_sectioned.is_none() {
                self.pipeline_sectioned =
                    Some(create_shadow_pipeline(device, &self.draw_layout, shader, true));
            }
        }

        let instance_buf = self.instance_buf.as_ref().expect("shadow instance buffer allocated");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix spatial shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_slots[slot_idx].shadow_map_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_viewport(0.0, 0.0, SHADOW_MAP_SIZE as f32, SHADOW_MAP_SIZE as f32, 0.0, 1.0);
        pass.set_scissor_rect(0, 0, SHADOW_MAP_SIZE, SHADOW_MAP_SIZE);

        let mut active_sectioned: Option<bool> = None;
        for draw in &draws {
            match draw {
                ShadowCasterDraw::Mesh {
                    buffer,
                    vertices,
                    instance_offset,
                    instances,
                    sectioned,
                } => {
                    if active_sectioned != Some(*sectioned) {
                        pass.set_pipeline(if *sectioned {
                            self.pipeline_sectioned
                                .as_ref()
                                .expect("sectioned shadow pipeline compiled")
                        } else {
                            self.pipeline_fast.as_ref().expect("fast shadow pipeline compiled")
                        });
                        active_sectioned = Some(*sectioned);
                    }
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.set_vertex_buffer(1, instance_buf.slice(*instance_offset..));
                    pass.draw(vertices.clone(), 0..*instances);
                },
                ShadowCasterDraw::Sphere {
                    instance_offset,
                    instances,
                } => {
                    if active_sectioned != Some(false) {
                        pass.set_pipeline(
                            self.pipeline_fast.as_ref().expect("fast shadow pipeline compiled"),
                        );
                        active_sectioned = Some(false);
                    }
                    let (sphere_buf, sphere_verts) =
                        self.unit_sphere.as_ref().expect("unit sphere buffer allocated");
                    pass.set_vertex_buffer(0, sphere_buf.slice(..));
                    pass.set_vertex_buffer(1, instance_buf.slice(*instance_offset..));
                    pass.draw(0..*sphere_verts, 0..*instances);
                },
                ShadowCasterDraw::Cylinder {
                    instance_offset,
                    instances,
                } => {
                    if active_sectioned != Some(false) {
                        pass.set_pipeline(
                            self.pipeline_fast.as_ref().expect("fast shadow pipeline compiled"),
                        );
                        active_sectioned = Some(false);
                    }
                    let (cylinder_buf, cylinder_verts) =
                        self.unit_cylinder.as_ref().expect("unit cylinder buffer allocated");
                    pass.set_vertex_buffer(0, cylinder_buf.slice(..));
                    pass.set_vertex_buffer(1, instance_buf.slice(*instance_offset..));
                    pass.draw(0..*cylinder_verts, 0..*instances);
                },
                ShadowCasterDraw::Faces {
                    vertices,
                    instance_offset,
                    sectioned,
                } => {
                    let Some(face_buf) = self.face_vbuf.as_ref() else {
                        continue;
                    };
                    if active_sectioned != Some(*sectioned) {
                        pass.set_pipeline(if *sectioned {
                            self.pipeline_sectioned
                                .as_ref()
                                .expect("sectioned shadow pipeline compiled")
                        } else {
                            self.pipeline_fast.as_ref().expect("fast shadow pipeline compiled")
                        });
                        active_sectioned = Some(*sectioned);
                    }
                    pass.set_vertex_buffer(0, face_buf.slice(..));
                    pass.set_vertex_buffer(1, instance_buf.slice(*instance_offset..));
                    pass.draw(vertices.clone(), 0..1);
                },
            }
        }
        drop(pass);

        self.shadow_slots[slot_idx].cache_key = Some(cache_key);
        self.shadow_slots[slot_idx].last_used_epoch = self.frame_epoch;
        #[cfg(test)]
        {
            self.render_count += 1;
            self.last_caster_draw_calls = draws.len();
            self.last_caster_instances = draws
                .iter()
                .map(|d| match d {
                    ShadowCasterDraw::Mesh { instances, .. }
                    | ShadowCasterDraw::Sphere { instances, .. }
                    | ShadowCasterDraw::Cylinder { instances, .. } => *instances,
                    ShadowCasterDraw::Faces { .. } => 1,
                })
                .sum();
        }
        &self.shadow_slots[slot_idx].active_bg
    }

    fn build_caster_draws(
        &mut self,
        device: &Device,
        queue: &Queue,
        layer: &SpatialLayer,
        proj: &LightProjection,
        mesh_cache: &mut MeshCache,
    ) -> Vec<ShadowCasterDraw> {
        self.face_vbuf_scratch.clear();
        self.instance_scratch.clear();
        let mut draws = Vec::new();
        let mut any_face_sectioned = false;
        let mut sphere_instances: Vec<[f32; SHADOW_INSTANCE_WORDS]> = Vec::new();
        let mut cylinder_instances: Vec<[f32; SHADOW_INSTANCE_WORDS]> = Vec::new();
        let mut mesh_groups: Vec<(ShadowMeshGroupKey, Vec<[f32; SHADOW_INSTANCE_WORDS]>)> =
            Vec::new();
        #[allow(clippy::mutable_key_type)]
        let mut mesh_group_index: HashMap<ShadowMeshGroupKey, usize> = HashMap::new();
        let mut push_mesh_instance =
            |buffer: wgpu::Buffer,
             vertices: std::ops::Range<u32>,
             sectioned: bool,
             words: [f32; SHADOW_INSTANCE_WORDS]| {
                if vertices.is_empty() {
                    return;
                }
                let key = (buffer, vertices.start, vertices.end, sectioned);
                if let Some(&idx) = mesh_group_index.get(&key) {
                    mesh_groups[idx].1.push(words);
                } else {
                    let idx = mesh_groups.len();
                    mesh_group_index.insert(key.clone(), idx);
                    mesh_groups.push((key, vec![words]));
                }
            };

        for patch in &layer.patches {
            if !is_opaque_caster(patch) {
                continue;
            }
            match &patch.shape {
                SpatialShape::Mesh(mesh) => {
                    let SpatialMeshData {
                        world_rows, data, ..
                    } = mesh.as_ref();
                    if data.triangles.is_empty() {
                        continue;
                    }
                    let prefix = data.prefix.as_ref().filter(|p| {
                        p.triangle_count > 0
                            && p.triangle_count < data.triangles.len()
                            && p.triangle_count <= p.data.triangles.len()
                    });
                    let model_origin = prefix.map_or(data.buffer_origin, |p| p.data.buffer_origin);
                    let shifted_world = shift_world_rows(*world_rows, model_origin);
                    let clip_rows = compose_affine_3x4(&proj.clip_rows, &shifted_world);
                    let sectioned = has_section_planes(patch);
                    let mut words = [0.0f32; SHADOW_INSTANCE_WORDS];
                    for r in 0..3 {
                        for c in 0..4 {
                            words[r * 4 + c] = clip_rows[r][c] as f32;
                        }
                    }
                    if sectioned {
                        mesh_section_planes(
                            &mut words[12..12 + 4 * SECTION_PLANES],
                            &patch.section_planes,
                            model_origin,
                        );
                        words[28] = 1.0;
                    }
                    if let Some(prefix) = prefix {
                        let prefix_verts = prefix.triangle_count as u32 * 3;
                        push_mesh_instance(
                            mesh_cache.buffer(device, &prefix.data),
                            0..prefix_verts,
                            sectioned,
                            words,
                        );
                        if data.buffer_origin == model_origin {
                            push_mesh_instance(
                                mesh_cache.buffer(device, data),
                                prefix_verts..(data.triangles.len() as u32 * 3),
                                sectioned,
                                words,
                            );
                        } else {
                            let buf = super::mesh::pack_triangles(
                                device,
                                data,
                                prefix.triangle_count,
                                model_origin,
                            );
                            push_mesh_instance(
                                buf,
                                0..((data.triangles.len() - prefix.triangle_count) as u32 * 3),
                                sectioned,
                                words,
                            );
                        }
                    } else {
                        push_mesh_instance(
                            mesh_cache.buffer(device, data),
                            0..(data.triangles.len() as u32 * 3),
                            sectioned,
                            words,
                        );
                    }
                },
                SpatialShape::Sphere(sphere) => {
                    let SpatialSphereData {
                        radius,
                        world_center,
                        ..
                    } = sphere.as_ref();
                    let r = f64::from(*radius);
                    if !r.is_finite() || r <= 0.0 {
                        continue;
                    }
                    let sphere_world = [
                        [r, 0.0, 0.0, world_center[0]],
                        [0.0, r, 0.0, world_center[1]],
                        [0.0, 0.0, r, world_center[2]],
                    ];
                    let clip_rows = compose_affine_3x4(&proj.clip_rows, &sphere_world);
                    let mut words = [0.0f32; SHADOW_INSTANCE_WORDS];
                    for row in 0..3 {
                        for col in 0..4 {
                            words[row * 4 + col] = clip_rows[row][col] as f32;
                        }
                    }
                    sphere_instances.push(words);
                },
                SpatialShape::Cylinder(cyl) => {
                    let SpatialCylinderData {
                        radius,
                        half_height,
                        world_center,
                        pose_axes,
                        ..
                    } = cyl.as_ref();
                    let r = f64::from(*radius);
                    let hh = f64::from(*half_height).max(1e-4);
                    if !r.is_finite() || r <= 0.0 || !hh.is_finite() {
                        continue;
                    }
                    let [u, v, n] = *pose_axes;
                    let cyl_world = [
                        [u[0] * r, v[0] * r, n[0] * hh, world_center[0]],
                        [u[1] * r, v[1] * r, n[1] * hh, world_center[1]],
                        [u[2] * r, v[2] * r, n[2] * hh, world_center[2]],
                    ];
                    let clip_rows = compose_affine_3x4(&proj.clip_rows, &cyl_world);
                    let mut words = [0.0f32; SHADOW_INSTANCE_WORDS];
                    for row in 0..3 {
                        for col in 0..4 {
                            words[row * 4 + col] = clip_rows[row][col] as f32;
                        }
                    }
                    cylinder_instances.push(words);
                },
                SpatialShape::Face => {
                    let Some(face_shadow) = patch.face_shadow else {
                        continue;
                    };
                    let sectioned = has_section_planes(patch);
                    let secs = if sectioned {
                        any_face_sectioned = true;
                        face_corner_section_distances(patch)
                    } else {
                        [[1.0; SECTION_PLANES]; 4]
                    };
                    let c = face_shadow.world_corners;
                    for &idx in &[0usize, 1, 2, 2, 1, 3] {
                        let s = secs[idx];
                        self.face_vbuf_scratch.extend_from_slice(&[
                            c[idx][0] as f32,
                            c[idx][1] as f32,
                            c[idx][2] as f32,
                            s[0],
                            s[1],
                            s[2],
                            s[3],
                            0.0,
                        ]);
                    }
                },
                _ => {},
            }
        }

        append_instanced_caster_draws(
            &mut self.instance_scratch,
            mesh_groups,
            &sphere_instances,
            &cylinder_instances,
            &mut draws,
        );

        if !self.face_vbuf_scratch.is_empty() {
            let mut words = [0.0f32; SHADOW_INSTANCE_WORDS];
            for r in 0..3 {
                for c in 0..4 {
                    words[r * 4 + c] = proj.clip_rows[r][c] as f32;
                }
            }
            if any_face_sectioned {
                words[29] = 1.0;
            }
            let instance_offset = (self.instance_scratch.len() * size_of::<f32>()) as u64;
            self.instance_scratch.extend_from_slice(&words);
            self.flush_face_shadow_draw(
                device,
                queue,
                instance_offset,
                any_face_sectioned,
                &mut draws,
            );
        }

        self.upload_shadow_instances(device, queue, &mut draws);
        draws
    }

    fn flush_face_shadow_draw(
        &mut self,
        device: &Device,
        queue: &Queue,
        instance_offset: u64,
        sectioned: bool,
        draws: &mut Vec<ShadowCasterDraw>,
    ) {
        let bytes: &[u8] = bytemuck::cast_slice(&self.face_vbuf_scratch);
        let byte_len = bytes.len() as u64;
        let needs_alloc = self
            .face_vbuf
            .as_ref()
            .is_none_or(|b| self.face_vbuf_cursor + byte_len > b.size());
        if needs_alloc {
            let total = self.face_vbuf_cursor + byte_len;
            self.face_vbuf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Animatix spatial shadow face vertices"),
                size: total.max(4096).next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.face_vbuf_cursor = 0;
        }
        let Some(face_vbuf) = self.face_vbuf.as_ref() else {
            return;
        };
        let base_byte = self.face_vbuf_cursor;
        queue.write_buffer(face_vbuf, base_byte, bytes);
        self.face_vbuf_cursor = base_byte + byte_len;
        let base_vert = (base_byte / 32) as u32;
        let vert_count = (self.face_vbuf_scratch.len() / 8) as u32;
        draws.push(ShadowCasterDraw::Faces {
            vertices: base_vert..(base_vert + vert_count),
            instance_offset,
            sectioned,
        });
    }

    fn upload_shadow_instances(
        &mut self,
        device: &Device,
        queue: &Queue,
        draws: &mut [ShadowCasterDraw],
    ) {
        if self.instance_scratch.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.instance_scratch);
        let byte_len = bytes.len() as u64;
        let mut base_byte = self.instance_cursor;
        let current_cap = self.instance_buf.as_ref().map_or(0, wgpu::Buffer::size);
        if base_byte + byte_len > current_cap {
            let new_cap = (base_byte + byte_len)
                .max(current_cap.saturating_mul(2))
                .max(INITIAL_SHADOW_INSTANCE_CAPACITY_BYTES)
                .next_power_of_two();
            self.instance_buf = Some(create_instance_buffer(device, new_cap));
            base_byte = 0;
        }
        let instance_buf = self.instance_buf.as_ref().expect("shadow instance buffer allocated");
        queue.write_buffer(instance_buf, base_byte, bytes);
        self.instance_cursor = base_byte + byte_len;
        if base_byte > 0 {
            for draw in draws {
                match draw {
                    ShadowCasterDraw::Mesh {
                        instance_offset, ..
                    }
                    | ShadowCasterDraw::Sphere {
                        instance_offset, ..
                    }
                    | ShadowCasterDraw::Cylinder {
                        instance_offset, ..
                    }
                    | ShadowCasterDraw::Faces {
                        instance_offset, ..
                    } => {
                        *instance_offset += base_byte;
                    },
                }
            }
        }
    }
}

pub(super) fn shift_world_rows(world_rows: [[f64; 4]; 3], origin: [f64; 3]) -> [[f64; 4]; 3] {
    std::array::from_fn(|r| {
        let row = world_rows[r];
        [
            row[0],
            row[1],
            row[2],
            row[3] + row[0] * origin[0] + row[1] * origin[1] + row[2] * origin[2],
        ]
    })
}

fn is_opaque_caster(patch: &SpatialPatch) -> bool {
    if patch.translucent.is_some() {
        return false;
    }
    match &patch.shape {
        SpatialShape::Mesh(m) => patch.color[3] >= 0.999 && !m.data.triangles.is_empty(),
        SpatialShape::Sphere(s) => patch.color[3] >= 0.999 && s.radius > 0.0,
        SpatialShape::Cylinder(c) => {
            patch.color[3] >= 0.999 && c.radius > 0.0 && c.half_height >= 0.0
        },
        SpatialShape::Face => patch.color[3] >= 0.999 && patch.face_shadow.is_some(),
        _ => false,
    }
}

fn is_lit_receiver(patch: &SpatialPatch) -> bool {
    match &patch.shape {
        SpatialShape::Mesh(m) => m.light.is_some() && patch.color[3] > 0.0,
        SpatialShape::Sphere(s) => s.light.is_some() && patch.color[3] > 0.0,
        SpatialShape::Cylinder(c) => c.light.is_some() && patch.color[3] > 0.0,
        SpatialShape::Face => patch.face_shadow.is_some_and(|fs| fs.shadow_rgb.is_some()),
        _ => false,
    }
}

fn face_corner_section_distances(patch: &SpatialPatch) -> [[f32; SECTION_PLANES]; 4] {
    std::array::from_fn(|corner| {
        let pos = patch.clip_positions[corner];
        std::array::from_fn(|plane_idx| {
            if let Some([a, b, c, d]) = patch.section_planes.get(plane_idx).copied() {
                (a * pos[0] + b * pos[1] + c * pos[2] + d) as f32
            } else {
                1.0
            }
        })
    })
}

fn has_section_planes(patch: &SpatialPatch) -> bool {
    patch
        .section_planes
        .iter()
        .any(|p| p[0].is_finite() && (p[0] != 0.0 || p[1] != 0.0 || p[2] != 0.0))
}

fn should_render_shadows(layer: &SpatialLayer) -> bool {
    let mut mesh_casters = 0usize;
    let mut face_casters = 0usize;
    let mut sphere_casters = 0usize;
    let mut lit_receivers = 0usize;
    for patch in &layer.patches {
        if is_lit_receiver(patch) {
            lit_receivers += 1;
        }
        if is_opaque_caster(patch) {
            match &patch.shape {
                SpatialShape::Mesh(_) => mesh_casters += 1,
                SpatialShape::Face => face_casters += 1,
                SpatialShape::Sphere(_) | SpatialShape::Cylinder(_) => sphere_casters += 1,
                _ => {},
            }
        }
    }
    let total_casters = mesh_casters + face_casters + sphere_casters;
    if lit_receivers == 0 || total_casters == 0 {
        return false;
    }
    // A single isolated convex sphere or single 6-face box cannot cast shadows onto itself.
    if mesh_casters == 0 && sphere_casters <= 1 && face_casters == 0 {
        return false;
    }
    if mesh_casters == 0 && sphere_casters == 0 && face_casters <= 6 {
        return false;
    }
    true
}

fn shadow_cache_key(cfg: SpatialShadowConfig, patches: &[SpatialPatch]) -> u64 {
    let mut h = DefaultHasher::new();
    for v in cfg.light_dir {
        v.to_bits().hash(&mut h);
    }
    cfg.bias.to_bits().hash(&mut h);
    for patch in patches {
        if !is_opaque_caster(patch) {
            continue;
        }
        match &patch.shape {
            SpatialShape::Mesh(mesh) => {
                let SpatialMeshData {
                    world_rows, data, ..
                } = mesh.as_ref();
                0u8.hash(&mut h);
                data.id.hash(&mut h);
                data.triangles.len().hash(&mut h);
                if let Some(p) = &data.prefix {
                    1u8.hash(&mut h);
                    p.data.id.hash(&mut h);
                    p.triangle_count.hash(&mut h);
                } else {
                    0u8.hash(&mut h);
                }
                for row in world_rows {
                    for v in row {
                        v.to_bits().hash(&mut h);
                    }
                }
                for plane in &patch.section_planes {
                    for v in plane {
                        v.to_bits().hash(&mut h);
                    }
                }
            },
            SpatialShape::Sphere(sphere) => {
                let SpatialSphereData {
                    radius,
                    world_center,
                    ..
                } = sphere.as_ref();
                1u8.hash(&mut h);
                radius.to_bits().hash(&mut h);
                for v in world_center {
                    v.to_bits().hash(&mut h);
                }
            },
            SpatialShape::Cylinder(cyl) => {
                let SpatialCylinderData {
                    radius,
                    half_height,
                    world_center,
                    pose_axes,
                    ..
                } = cyl.as_ref();
                3u8.hash(&mut h);
                radius.to_bits().hash(&mut h);
                half_height.to_bits().hash(&mut h);
                for v in world_center {
                    v.to_bits().hash(&mut h);
                }
                for axis in pose_axes {
                    for v in axis {
                        v.to_bits().hash(&mut h);
                    }
                }
            },
            SpatialShape::Face => {
                if let Some(fs) = patch.face_shadow {
                    2u8.hash(&mut h);
                    for corner in fs.world_corners {
                        for v in corner {
                            v.to_bits().hash(&mut h);
                        }
                    }
                    for plane in &patch.section_planes {
                        for v in plane {
                            v.to_bits().hash(&mut h);
                        }
                    }
                }
            },
            _ => {},
        }
    }
    h.finish()
}

fn light_basis(light_dir: [f32; 3]) -> Option<LightBasis> {
    let raw = light_dir.map(f64::from);
    let len = dot3(raw, raw).sqrt();
    if !len.is_finite() || len <= 1e-6 {
        return None;
    }
    let lz = [raw[0] / len, raw[1] / len, raw[2] / len];
    let up = if lz[2].abs() < 0.99 {
        [0.0, 0.0, 1.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let lx_raw = cross3(up, lz);
    let lx_len = dot3(lx_raw, lx_raw).sqrt().max(1e-6);
    let lx = [lx_raw[0] / lx_len, lx_raw[1] / lx_len, lx_raw[2] / lx_len];
    let ly = cross3(lz, lx);
    Some(LightBasis { lx, ly, lz })
}

fn compute_light_projection(
    cfg: SpatialShadowConfig,
    patches: &[SpatialPatch],
) -> Option<LightProjection> {
    let basis = light_basis(cfg.light_dir)?;
    let mut min_l = [f64::INFINITY; 3];
    let mut max_l = [f64::NEG_INFINITY; 3];
    fn include_light_point(
        basis: LightBasis,
        p: [f64; 3],
        min_l: &mut [f64; 3],
        max_l: &mut [f64; 3],
    ) {
        let lp = [dot3(basis.lx, p), dot3(basis.ly, p), dot3(basis.lz, p)];
        if lp.iter().all(|v| v.is_finite()) {
            for i in 0..3 {
                min_l[i] = min_l[i].min(lp[i]);
                max_l[i] = max_l[i].max(lp[i]);
            }
        }
    }

    for patch in patches {
        if !is_opaque_caster(patch) && !is_lit_receiver(patch) {
            continue;
        }
        match &patch.shape {
            SpatialShape::Mesh(mesh) => {
                let SpatialMeshData {
                    world_rows, data, ..
                } = mesh.as_ref();
                let b = data.bounds;
                for i in 0..8 {
                    let mp = [b[i & 1][0], b[(i >> 1) & 1][1], b[(i >> 2) & 1][2]];
                    let wp = [
                        world_rows[0][0] * mp[0]
                            + world_rows[0][1] * mp[1]
                            + world_rows[0][2] * mp[2]
                            + world_rows[0][3],
                        world_rows[1][0] * mp[0]
                            + world_rows[1][1] * mp[1]
                            + world_rows[1][2] * mp[2]
                            + world_rows[1][3],
                        world_rows[2][0] * mp[0]
                            + world_rows[2][1] * mp[1]
                            + world_rows[2][2] * mp[2]
                            + world_rows[2][3],
                    ];
                    include_light_point(basis, wp, &mut min_l, &mut max_l);
                }
            },
            SpatialShape::Sphere(sphere) => {
                let SpatialSphereData {
                    radius,
                    world_center,
                    ..
                } = sphere.as_ref();
                let r = f64::from(*radius);
                let lp = [
                    dot3(basis.lx, *world_center),
                    dot3(basis.ly, *world_center),
                    dot3(basis.lz, *world_center),
                ];
                if lp.iter().all(|v| v.is_finite()) && r.is_finite() {
                    for i in 0..3 {
                        min_l[i] = min_l[i].min(lp[i] - r);
                        max_l[i] = max_l[i].max(lp[i] + r);
                    }
                }
            },
            SpatialShape::Cylinder(cyl) => {
                let SpatialCylinderData {
                    radius,
                    half_height,
                    world_center,
                    pose_axes,
                    ..
                } = cyl.as_ref();
                let r = f64::from(*radius);
                let hh = f64::from(*half_height);
                let [u, v, n] = *pose_axes;
                for i in 0..8usize {
                    let sx = if i & 1 == 0 { -r } else { r };
                    let sy = if i & 2 == 0 { -r } else { r };
                    let sz = if i & 4 == 0 { -hh } else { hh };
                    let wp = [
                        world_center[0] + u[0] * sx + v[0] * sy + n[0] * sz,
                        world_center[1] + u[1] * sx + v[1] * sy + n[1] * sz,
                        world_center[2] + u[2] * sx + v[2] * sy + n[2] * sz,
                    ];
                    include_light_point(basis, wp, &mut min_l, &mut max_l);
                }
            },
            SpatialShape::Face => {
                if let Some(fs) = patch.face_shadow {
                    for corner in fs.world_corners {
                        include_light_point(basis, corner, &mut min_l, &mut max_l);
                    }
                }
            },
            _ => {},
        }
    }

    if !min_l.iter().chain(max_l.iter()).all(|v| v.is_finite()) {
        return None;
    }

    let raw_xy = (max_l[0] - min_l[0]).max(max_l[1] - min_l[1]).max(1.0);
    let pad_xy = (raw_xy * 0.04).max(2.0);
    let span = raw_xy + 2.0 * pad_xy;
    let texel_world = span / f64::from(SHADOW_MAP_SIZE);
    let cx = ((min_l[0] + max_l[0]) * 0.5 / texel_world).floor() * texel_world;
    let cy = ((min_l[1] + max_l[1]) * 0.5 / texel_world).floor() * texel_world;
    let min_x = cx - 0.5 * span;
    let max_y = cy + 0.5 * span;
    let min_y = cy - 0.5 * span;

    let raw_z = (max_l[2] - min_l[2]).max(1.0);
    let pad_z = (raw_z * 0.05).max(4.0);
    let min_z = min_l[2] - pad_z;
    let max_z = max_l[2] + pad_z;
    let depth_span = (max_z - min_z).max(1e-3);

    let inv_span = 1.0 / span;
    let inv_depth = 1.0 / depth_span;

    // Clip space for shadow depth pass: X, Y in [-1, 1], Z in [0, 1] (0 = closest to light).
    let clip_rows = [
        [
            basis.lx[0] * (2.0 * inv_span),
            basis.lx[1] * (2.0 * inv_span),
            basis.lx[2] * (2.0 * inv_span),
            -2.0 * min_x * inv_span - 1.0,
        ],
        [
            basis.ly[0] * (2.0 * inv_span),
            basis.ly[1] * (2.0 * inv_span),
            basis.ly[2] * (2.0 * inv_span),
            -2.0 * min_y * inv_span - 1.0,
        ],
        [
            -basis.lz[0] * inv_depth,
            -basis.lz[1] * inv_depth,
            -basis.lz[2] * inv_depth,
            max_z * inv_depth,
        ],
    ];

    // UV space for fragment sampling: u in [0, 1], v in [0, 1] (Y flipped to match WebGPU texture coords), d in [0, 1].
    let uv_rows = [
        [
            (basis.lx[0] * inv_span) as f32,
            (basis.lx[1] * inv_span) as f32,
            (basis.lx[2] * inv_span) as f32,
            (-min_x * inv_span) as f32,
        ],
        [
            (-basis.ly[0] * inv_span) as f32,
            (-basis.ly[1] * inv_span) as f32,
            (-basis.ly[2] * inv_span) as f32,
            (max_y * inv_span) as f32,
        ],
        [
            (-basis.lz[0] * inv_depth) as f32,
            (-basis.lz[1] * inv_depth) as f32,
            (-basis.lz[2] * inv_depth) as f32,
            (max_z * inv_depth) as f32,
        ],
    ];

    Some(LightProjection {
        clip_rows,
        uv_rows,
        normal_bias: (texel_world * 1.25) as f32,
    })
}

fn compose_affine_3x4(a: &[[f64; 4]; 3], b: &[[f64; 4]; 3]) -> [[f64; 4]; 3] {
    std::array::from_fn(|r| {
        [
            a[r][0] * b[0][0] + a[r][1] * b[1][0] + a[r][2] * b[2][0],
            a[r][0] * b[0][1] + a[r][1] * b[1][1] + a[r][2] * b[2][1],
            a[r][0] * b[0][2] + a[r][1] * b[1][2] + a[r][2] * b[2][2],
            a[r][0] * b[0][3] + a[r][1] * b[1][3] + a[r][2] * b[2][3] + a[r][3],
        ]
    })
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
