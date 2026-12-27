//! 256-byte dynamic-uniform setup and parameter packing for closed-form
//! orthographic & perspective analytic `Sphere` and `Cylinder` patches.
use std::num::NonZeroU64;

use animatix::scene::{SpatialCylinderData, SpatialPatch, SpatialShape, SpatialSphereData};
use kurbo::{Affine, Point};
use wgpu::{CompareFunction, Device, RenderPipeline};

use super::CROP_BYTES;
use super::near_clip::ClipDepth;
use super::setup::DepthPassMode;

pub(super) const ANALYTIC_UNIFORM_WORDS: usize = 64;
pub(super) const ANALYTIC_UNIFORM_BYTES: u64 = (ANALYTIC_UNIFORM_WORDS * size_of::<f32>()) as u64;
pub(super) const INITIAL_ANALYTIC_SLOTS: usize = 64;

pub(super) fn analytic_bind_group_layout(device: &Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Animatix spatial analytic layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(ANALYTIC_UNIFORM_BYTES),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(CROP_BYTES),
                },
                count: None,
            },
        ],
    })
}

pub(super) fn create_analytic_uniform_buffer(
    device: &Device,
    slots: usize,
    stride: u64,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Spatial analytic uniform pool"),
        size: (slots.max(1) as u64) * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(super) fn create_analytic_bind_group(
    device: &Device,
    layout: &wgpu::BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
    crop_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Spatial analytic bind group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: uniform_buf,
                    offset: 0,
                    size: NonZeroU64::new(ANALYTIC_UNIFORM_BYTES),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: crop_buf,
                    offset: 0,
                    size: NonZeroU64::new(CROP_BYTES),
                }),
            },
        ],
    })
}

pub(super) fn create_analytic_pipelines(
    device: &Device,
    analytic_bgl: &wgpu::BindGroupLayout,
    shadow_sample_bgl: &wgpu::BindGroupLayout,
) -> [RenderPipeline; 3] {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Animatix spatial analytic pipeline layout"),
        bind_group_layouts: &[Some(analytic_bgl), Some(shadow_sample_bgl)],
        immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Animatix spatial analytic shader"),
        source: wgpu::ShaderSource::Wgsl(
            concat!(include_str!("spatial_pbr.wgsl"), include_str!("spatial_analytic.wgsl")).into(),
        ),
    });
    [
        DepthPassMode::Opaque,
        DepthPassMode::BlendLess,
        DepthPassMode::BlendLessEqual,
    ]
    .map(|mode| {
        let (blend, depth_write, depth_compare) = match mode {
            DepthPassMode::Opaque => (None, true, CompareFunction::LessEqual),
            DepthPassMode::BlendLess => (
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                false,
                CompareFunction::Less,
            ),
            DepthPassMode::BlendLessEqual | DepthPassMode::BlendGreater => (
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                false,
                CompareFunction::LessEqual,
            ),
        };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Animatix spatial analytic"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24Plus,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(depth_compare),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: 4,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        })
    })
}

pub(super) fn pack_analytic_uniform(
    patch: &SpatialPatch,
    depth: &ClipDepth,
    projection: Affine,
) -> Option<[f32; ANALYTIC_UNIFORM_WORDS]> {
    let mut u = [0.0f32; ANALYTIC_UNIFORM_WORDS];
    match &patch.shape {
        SpatialShape::Sphere(sphere) => {
            let SpatialSphereData {
                canvas_rect,
                canvas_to_camera,
                radius,
                light,
                material,
                world_center,
                camera_center,
                camera_right,
                camera_down,
                camera_eye,
                ..
            } = sphere.as_ref();
            if !write_quad_corners(&mut u, *canvas_rect, *canvas_to_camera, projection) {
                return None;
            }
            u[16] = depth.near as f32;
            u[17] = depth.scale as f32;
            u[18] = depth.bias as f32;
            u[19] = depth.inverse_distance as f32;
            u[20..24].copy_from_slice(&patch.color);
            if let Some(l) = light {
                u[24..27].copy_from_slice(l);
                u[27] = 1.0;
            }
            u[28] = material.metallic;
            u[29] = material.roughness;
            u[30] = material.rim;
            u[31] = material.emissive;
            u[32] = 0.0; // Sphere
            u[33] = *radius;
            u[34] = 0.0;
            u[35] = camera_center[2] as f32;
            u[36] = world_center[0] as f32;
            u[37] = world_center[1] as f32;
            u[38] = world_center[2] as f32;
            u[39] = camera_center[0] as f32;
            u[43] = camera_center[1] as f32;
            u[44..47].copy_from_slice(camera_right);
            u[48..51].copy_from_slice(camera_down);
            u[52..55].copy_from_slice(camera_eye);
            Some(u)
        },
        SpatialShape::Cylinder(cyl) => {
            let SpatialCylinderData {
                canvas_rect,
                canvas_to_camera,
                radius,
                half_height,
                light,
                material,
                world_center,
                pose_axes,
                camera_in_local,
                ..
            } = cyl.as_ref();
            if !write_quad_corners(&mut u, *canvas_rect, *canvas_to_camera, projection) {
                return None;
            }
            u[16] = depth.near as f32;
            u[17] = depth.scale as f32;
            u[18] = depth.bias as f32;
            u[19] = depth.inverse_distance as f32;
            u[20..24].copy_from_slice(&patch.color);
            if let Some(l) = light {
                u[24..27].copy_from_slice(l);
                u[27] = 1.0;
            }
            u[28] = material.metallic;
            u[29] = material.roughness;
            u[30] = material.rim;
            u[31] = material.emissive;
            u[32] = 1.0; // Cylinder
            u[33] = *radius;
            u[34] = *half_height;
            let cam_ref = *canvas_to_camera * canvas_rect.center();
            let cam_ref_x = cam_ref.x as f32;
            let cam_ref_y = cam_ref.y as f32;
            let ref_x64 = f64::from(cam_ref_x);
            let ref_y64 = f64::from(cam_ref_y);
            u[36] = world_center[0] as f32;
            u[37] = world_center[1] as f32;
            u[38] = world_center[2] as f32;
            u[39] = cam_ref_x;
            let origin_local: [f64; 3] = std::array::from_fn(|i| {
                let axis = pose_axes[i];
                let base = -(world_center[0] * axis[0]
                    + world_center[1] * axis[1]
                    + world_center[2] * axis[2]);
                base + camera_in_local[0][i] * ref_x64 + camera_in_local[1][i] * ref_y64
            });
            u[40] = origin_local[0] as f32;
            u[41] = origin_local[1] as f32;
            u[42] = origin_local[2] as f32;
            u[43] = cam_ref_y;
            u[44] = camera_in_local[0][0] as f32;
            u[45] = camera_in_local[0][1] as f32;
            u[46] = camera_in_local[0][2] as f32;
            u[48] = camera_in_local[1][0] as f32;
            u[49] = camera_in_local[1][1] as f32;
            u[50] = camera_in_local[1][2] as f32;
            u[52] = camera_in_local[2][0] as f32;
            u[53] = camera_in_local[2][1] as f32;
            u[54] = camera_in_local[2][2] as f32;
            let [ax_u, ax_v, ax_n] = *pose_axes;
            let cross_uv = [
                ax_u[1] * ax_v[2] - ax_u[2] * ax_v[1],
                ax_u[2] * ax_v[0] - ax_u[0] * ax_v[2],
                ax_u[0] * ax_v[1] - ax_u[1] * ax_v[0],
            ];
            let det = cross_uv[0] * ax_n[0] + cross_uv[1] * ax_n[1] + cross_uv[2] * ax_n[2];
            let det_sign = if det < 0.0 { -1.0 } else { 1.0 };
            u[56] = ax_u[0] as f32;
            u[57] = ax_u[1] as f32;
            u[58] = ax_u[2] as f32;
            u[60] = ax_v[0] as f32;
            u[61] = ax_v[1] as f32;
            u[62] = ax_v[2] as f32;
            u[63] = det_sign;
            Some(u)
        },
        _ => None,
    }
}

fn write_quad_corners(
    u: &mut [f32; ANALYTIC_UNIFORM_WORDS],
    rect: kurbo::Rect,
    canvas_to_camera: Affine,
    projection: Affine,
) -> bool {
    if !rect.is_finite() || rect.is_zero_area() {
        return false;
    }
    let corners = [
        Point::new(rect.x0, rect.y0),
        Point::new(rect.x1, rect.y0),
        Point::new(rect.x0, rect.y1),
        Point::new(rect.x1, rect.y1),
    ];
    let ndc = corners.map(|p| projection * p);
    // Reject tiles completely missed by the projected quad.
    let min_x = ndc.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let max_x = ndc.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    let min_y = ndc.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let max_y = ndc.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    if max_x <= -1.0 || min_x >= 1.0 || max_y <= -1.0 || min_y >= 1.0 {
        return false;
    }
    let cam = corners.map(|p| canvas_to_camera * p);
    u[0] = ndc[0].x as f32;
    u[1] = ndc[0].y as f32;
    u[2] = ndc[1].x as f32;
    u[3] = ndc[1].y as f32;
    u[4] = ndc[2].x as f32;
    u[5] = ndc[2].y as f32;
    u[6] = ndc[3].x as f32;
    u[7] = ndc[3].y as f32;

    u[8] = cam[0].x as f32;
    u[9] = cam[0].y as f32;
    u[10] = cam[1].x as f32;
    u[11] = cam[1].y as f32;
    u[12] = cam[2].x as f32;
    u[13] = cam[2].y as f32;
    u[14] = cam[3].x as f32;
    u[15] = cam[3].y as f32;
    true
}
