//! Directional shadow-map pass, tight light-space framing, and camera-orbit cache for [`super::SpatialGpu`].

use animatix::scene::{SpatialLayer, SpatialPatch, SpatialShadowConfig, SpatialShape};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU64;
use wgpu::{Device, Queue, TextureView};

use super::mesh::MeshCache;
use super::near_clip::{SECTION_PLANES, mesh_section_planes};

pub(super) const SHADOW_MAP_SIZE: u32 = 1024;
const SHADOW_DRAW_UNIFORM_WORDS: usize = 32; // clip_x/y/z (12) + sections[4] (16) + flags (4)
const SHADOW_DRAW_UNIFORM_BYTES: u64 = (SHADOW_DRAW_UNIFORM_WORDS * size_of::<f32>()) as u64;
const SHADOW_SAMPLE_UNIFORM_BYTES: u64 = (16 * size_of::<f32>()) as u64;
const INITIAL_SHADOW_DRAW_SLOTS: usize = 64;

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

enum ShadowCasterDraw {
    Mesh {
        buffer: wgpu::Buffer,
        vertices: std::ops::Range<u32>,
        dyn_offset: u32,
        sectioned: bool,
    },
    Sphere {
        dyn_offset: u32,
    },
    Faces {
        vertices: std::ops::Range<u32>,
        dyn_offset: u32,
    },
}

pub(super) struct ShadowGpu {
    pub(super) sample_bgl: wgpu::BindGroupLayout,
    draw_bgl: wgpu::BindGroupLayout,
    pipeline_fast: wgpu::RenderPipeline,
    pipeline_sectioned: wgpu::RenderPipeline,
    shadow_map_view: TextureView,
    shadow_sample_buf: wgpu::Buffer,
    active_bg: wgpu::BindGroup,
    disabled_bg: wgpu::BindGroup,
    draw_uniform_stride: u64,
    draw_uniform_buf: wgpu::Buffer,
    draw_bg: wgpu::BindGroup,
    draw_uniform_scratch: Vec<u8>,
    unit_sphere_buf: wgpu::Buffer,
    unit_sphere_verts: u32,
    face_vbuf: Option<wgpu::Buffer>,
    face_vbuf_scratch: Vec<f32>,
    cache_key: Option<u64>,
    #[cfg(test)]
    render_count: u64,
}

impl ShadowGpu {
    pub(super) fn new(device: &Device) -> Self {
        let sample_bgl = create_sample_bgl(device);
        let draw_bgl = create_draw_bgl(device);
        let (pipeline_fast, pipeline_sectioned) = create_shadow_pipelines(device, &draw_bgl);

        let shadow_map_view = create_depth_texture(device, SHADOW_MAP_SIZE, SHADOW_MAP_SIZE);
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

        let shadow_sample_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Animatix spatial shadow sample uniform"),
            size: SHADOW_SAMPLE_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Zero-initialized: params.x == 0.0 disables shadow sampling cleanly.
        let disabled_sample_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Animatix spatial shadow disabled uniform"),
            size: SHADOW_SAMPLE_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });

        let active_bg = create_sample_bg(
            device,
            &sample_bgl,
            &shadow_sample_buf,
            &shadow_map_view,
            &compare_sampler,
        );
        let disabled_bg = create_sample_bg(
            device,
            &sample_bgl,
            &disabled_sample_buf,
            &fallback_depth_view,
            &compare_sampler,
        );

        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment.max(1));
        let draw_uniform_stride =
            (SHADOW_DRAW_UNIFORM_BYTES.div_ceil(align) * align).div_ceil(4) * 4;
        let draw_uniform_buf =
            create_draw_uniform_buffer(device, INITIAL_SHADOW_DRAW_SLOTS, draw_uniform_stride);
        let draw_bg = create_draw_bg(device, &draw_bgl, &draw_uniform_buf);
        let (unit_sphere_buf, unit_sphere_verts) = create_unit_sphere_buffer(device);

        Self {
            sample_bgl,
            draw_bgl,
            pipeline_fast,
            pipeline_sectioned,
            shadow_map_view,
            shadow_sample_buf,
            active_bg,
            disabled_bg,
            draw_uniform_stride,
            draw_uniform_buf,
            draw_bg,
            draw_uniform_scratch: Vec::new(),
            unit_sphere_buf,
            unit_sphere_verts,
            face_vbuf: None,
            face_vbuf_scratch: Vec::new(),
            cache_key: None,
            #[cfg(test)]
            render_count: 0,
        }
    }

    #[cfg(test)]
    pub(super) fn render_count(&self) -> u64 {
        self.render_count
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
        if self.cache_key == Some(cache_key) {
            return &self.active_bg;
        }
        let Some(proj) = compute_light_projection(cfg, &layer.patches) else {
            return &self.disabled_bg;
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
        queue.write_buffer(&self.shadow_sample_buf, 0, bytemuck::cast_slice(&sample_uniform));

        let draws = self.build_caster_draws(device, queue, layer, &proj, mesh_cache);
        if draws.is_empty() {
            return &self.disabled_bg;
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Animatix spatial shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_map_view,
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
                    dyn_offset,
                    sectioned,
                } => {
                    if active_sectioned != Some(*sectioned) {
                        pass.set_pipeline(if *sectioned {
                            &self.pipeline_sectioned
                        } else {
                            &self.pipeline_fast
                        });
                        active_sectioned = Some(*sectioned);
                    }
                    pass.set_bind_group(0, &self.draw_bg, &[*dyn_offset]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(vertices.clone(), 0..1);
                },
                ShadowCasterDraw::Sphere { dyn_offset } => {
                    if active_sectioned != Some(false) {
                        pass.set_pipeline(&self.pipeline_fast);
                        active_sectioned = Some(false);
                    }
                    pass.set_bind_group(0, &self.draw_bg, &[*dyn_offset]);
                    pass.set_vertex_buffer(0, self.unit_sphere_buf.slice(..));
                    pass.draw(0..self.unit_sphere_verts, 0..1);
                },
                ShadowCasterDraw::Faces {
                    vertices,
                    dyn_offset,
                } => {
                    let Some(face_buf) = self.face_vbuf.as_ref() else {
                        continue;
                    };
                    if active_sectioned != Some(false) {
                        pass.set_pipeline(&self.pipeline_fast);
                        active_sectioned = Some(false);
                    }
                    pass.set_bind_group(0, &self.draw_bg, &[*dyn_offset]);
                    pass.set_vertex_buffer(0, face_buf.slice(..));
                    pass.draw(vertices.clone(), 0..1);
                },
            }
        }
        drop(pass);

        self.cache_key = Some(cache_key);
        #[cfg(test)]
        {
            self.render_count += 1;
        }
        &self.active_bg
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
        self.draw_uniform_scratch.clear();
        let stride = self.draw_uniform_stride as usize;
        let mut draws = Vec::new();
        let mut slot = 0usize;

        let mut push_uniform =
            |scratch: &mut Vec<u8>, words: &[f32; SHADOW_DRAW_UNIFORM_WORDS]| -> u32 {
                let offset = slot * stride;
                scratch.resize(offset + stride, 0);
                let bytes: &[u8] = bytemuck::cast_slice(words);
                scratch[offset..offset + bytes.len()].copy_from_slice(bytes);
                slot += 1;
                offset as u32
            };

        for patch in &layer.patches {
            if !is_opaque_caster(patch) {
                continue;
            }
            match &patch.shape {
                SpatialShape::Mesh {
                    world_rows, data, ..
                } => {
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
                    let mut words = [0.0f32; SHADOW_DRAW_UNIFORM_WORDS];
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
                    let dyn_offset = push_uniform(&mut self.draw_uniform_scratch, &words);
                    if let Some(prefix) = prefix {
                        let prefix_verts = prefix.triangle_count as u32 * 3;
                        draws.push(ShadowCasterDraw::Mesh {
                            buffer: mesh_cache.buffer(device, &prefix.data),
                            vertices: 0..prefix_verts,
                            dyn_offset,
                            sectioned,
                        });
                        if data.buffer_origin == model_origin {
                            draws.push(ShadowCasterDraw::Mesh {
                                buffer: mesh_cache.buffer(device, data),
                                vertices: prefix_verts..(data.triangles.len() as u32 * 3),
                                dyn_offset,
                                sectioned,
                            });
                        } else {
                            let buf = super::mesh::pack_triangles(
                                device,
                                data,
                                prefix.triangle_count,
                                model_origin,
                            );
                            draws.push(ShadowCasterDraw::Mesh {
                                buffer: buf,
                                vertices: 0..((data.triangles.len() - prefix.triangle_count)
                                    as u32
                                    * 3),
                                dyn_offset,
                                sectioned,
                            });
                        }
                    } else {
                        draws.push(ShadowCasterDraw::Mesh {
                            buffer: mesh_cache.buffer(device, data),
                            vertices: 0..(data.triangles.len() as u32 * 3),
                            dyn_offset,
                            sectioned,
                        });
                    }
                },
                SpatialShape::Sphere {
                    radius,
                    world_center,
                    ..
                } => {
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
                    let mut words = [0.0f32; SHADOW_DRAW_UNIFORM_WORDS];
                    for row in 0..3 {
                        for col in 0..4 {
                            words[row * 4 + col] = clip_rows[row][col] as f32;
                        }
                    }
                    let dyn_offset = push_uniform(&mut self.draw_uniform_scratch, &words);
                    draws.push(ShadowCasterDraw::Sphere { dyn_offset });
                },
                SpatialShape::Face => {
                    let Some(face_shadow) = patch.face_shadow else {
                        continue;
                    };
                    let c = face_shadow.world_corners;
                    for &idx in &[0usize, 1, 2, 2, 1, 3] {
                        self.face_vbuf_scratch.extend_from_slice(&[
                            c[idx][0] as f32,
                            c[idx][1] as f32,
                            c[idx][2] as f32,
                            0.0,
                            0.0,
                            0.0,
                            0.0,
                            0.0,
                        ]);
                    }
                },
                _ => {},
            }
        }

        if !self.face_vbuf_scratch.is_empty() {
            let mut words = [0.0f32; SHADOW_DRAW_UNIFORM_WORDS];
            for r in 0..3 {
                for c in 0..4 {
                    words[r * 4 + c] = proj.clip_rows[r][c] as f32;
                }
            }
            let dyn_offset = push_uniform(&mut self.draw_uniform_scratch, &words);
            let bytes: &[u8] = bytemuck::cast_slice(&self.face_vbuf_scratch);
            let byte_len = bytes.len() as u64;
            let needs_alloc = self.face_vbuf.as_ref().is_none_or(|b| byte_len > b.size());
            if needs_alloc {
                self.face_vbuf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Animatix spatial shadow face vertices"),
                    size: byte_len.max(4096).next_power_of_two(),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
            }
            queue.write_buffer(self.face_vbuf.as_ref().unwrap(), 0, bytes);
            let vert_count = (self.face_vbuf_scratch.len() / 8) as u32;
            draws.push(ShadowCasterDraw::Faces {
                vertices: 0..vert_count,
                dyn_offset,
            });
        }

        if slot > 0 {
            let cap = (self.draw_uniform_buf.size() / self.draw_uniform_stride) as usize;
            if slot > cap {
                let new_cap = slot.max(INITIAL_SHADOW_DRAW_SLOTS).next_power_of_two();
                self.draw_uniform_buf =
                    create_draw_uniform_buffer(device, new_cap, self.draw_uniform_stride);
                self.draw_bg = create_draw_bg(device, &self.draw_bgl, &self.draw_uniform_buf);
            }
            queue.write_buffer(&self.draw_uniform_buf, 0, &self.draw_uniform_scratch);
        }

        draws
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
        SpatialShape::Mesh { data, .. } => patch.color[3] >= 0.999 && !data.triangles.is_empty(),
        SpatialShape::Sphere { radius, .. } => patch.color[3] >= 0.999 && *radius > 0.0,
        SpatialShape::Face => patch.color[3] >= 0.999 && patch.face_shadow.is_some(),
        _ => false,
    }
}

fn is_lit_receiver(patch: &SpatialPatch) -> bool {
    match &patch.shape {
        SpatialShape::Mesh { light, .. } => light.is_some() && patch.color[3] > 0.0,
        SpatialShape::Sphere { light, .. } => light.is_some() && patch.color[3] > 0.0,
        SpatialShape::Face => patch.face_shadow.is_some_and(|fs| fs.shadow_rgb.is_some()),
        _ => false,
    }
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
                SpatialShape::Mesh { .. } => mesh_casters += 1,
                SpatialShape::Face => face_casters += 1,
                SpatialShape::Sphere { .. } => sphere_casters += 1,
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
            SpatialShape::Mesh {
                world_rows, data, ..
            } => {
                0u8.hash(&mut h);
                (std::sync::Arc::as_ptr(data) as usize).hash(&mut h);
                data.triangles.len().hash(&mut h);
                data.prefix.as_ref().map(|p| p.triangle_count).hash(&mut h);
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
            SpatialShape::Sphere {
                radius,
                world_center,
                ..
            } => {
                1u8.hash(&mut h);
                radius.to_bits().hash(&mut h);
                for v in world_center {
                    v.to_bits().hash(&mut h);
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
            SpatialShape::Mesh {
                world_rows, data, ..
            } => {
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
            SpatialShape::Sphere {
                radius,
                world_center,
                ..
            } => {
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

fn create_sample_bgl(device: &Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Animatix spatial shadow sample layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(SHADOW_SAMPLE_UNIFORM_BYTES),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
        ],
    })
}

fn create_draw_bgl(device: &Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Animatix spatial shadow draw layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: NonZeroU64::new(SHADOW_DRAW_UNIFORM_BYTES),
            },
            count: None,
        }],
    })
}

fn create_shadow_pipelines(
    device: &Device,
    draw_bgl: &wgpu::BindGroupLayout,
) -> (wgpu::RenderPipeline, wgpu::RenderPipeline) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Animatix spatial shadow shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("spatial_shadow.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Animatix spatial shadow pipeline layout"),
        bind_group_layouts: &[Some(draw_bgl)],
        immediate_size: 0,
    });
    const VERTEX_ATTR: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];
    let make = |with_fragment: bool| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(if with_fragment {
                "Animatix spatial shadow sectioned"
            } else {
                "Animatix spatial shadow fast"
            }),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 32,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &VERTEX_ATTR,
                })],
            },
            fragment: with_fragment.then(|| wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                },
            }),
            multisample: wgpu::MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        })
    };
    (make(false), make(true))
}

fn create_depth_texture(device: &Device, width: u32, height: u32) -> TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix spatial shadow map"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn create_sample_bg(
    device: &Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
    depth_view: &TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Animatix spatial shadow sample bind group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: uniform_buf,
                    offset: 0,
                    size: NonZeroU64::new(SHADOW_SAMPLE_UNIFORM_BYTES),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(depth_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn create_draw_uniform_buffer(device: &Device, slots: usize, stride: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix spatial shadow draw uniform pool"),
        size: (slots as u64) * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_draw_bg(
    device: &Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Animatix spatial shadow draw bind group"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: uniform_buf,
                offset: 0,
                size: NonZeroU64::new(SHADOW_DRAW_UNIFORM_BYTES),
            }),
        }],
    })
}

fn create_unit_sphere_buffer(device: &Device) -> (wgpu::Buffer, u32) {
    use std::f32::consts::{PI, TAU};
    const STACKS: usize = 12;
    const SLICES: usize = 18;
    let mut verts: Vec<f32> = Vec::with_capacity(STACKS * SLICES * 6 * 8);
    let mut push = |p: [f32; 3]| {
        verts.extend_from_slice(&[p[0], p[1], p[2], 0.0, 0.0, 0.0, 0.0, 0.0]);
    };
    let pt = |i: usize, j: usize| -> [f32; 3] {
        let theta = (i as f32 / STACKS as f32) * PI;
        let phi = (j as f32 / SLICES as f32) * TAU;
        let (st, ct) = theta.sin_cos();
        let (sp, cp) = phi.sin_cos();
        [st * cp, st * sp, ct]
    };
    for i in 0..STACKS {
        for j in 0..SLICES {
            let p00 = pt(i, j);
            let p10 = pt(i + 1, j);
            let p01 = pt(i, j + 1);
            let p11 = pt(i + 1, j + 1);
            if i > 0 {
                push(p00);
                push(p10);
                push(p01);
            }
            if i + 1 < STACKS {
                push(p01);
                push(p10);
                push(p11);
            }
        }
    }
    let vert_count = (verts.len() / 8) as u32;
    let bytes: &[u8] = bytemuck::cast_slice(&verts);
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix spatial shadow unit sphere"),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::VERTEX,
        mapped_at_creation: true,
    });
    buf.slice(..)
        .get_mapped_range_mut()
        .expect("mapped unit sphere buffer")
        .copy_from_slice(bytes);
    buf.unmap();
    (buf, vert_count)
}
