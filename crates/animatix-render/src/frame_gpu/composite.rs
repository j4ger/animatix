use std::collections::HashMap;
use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};

use super::{FrameGpuCounters, PixelRect};

const INITIAL_UNIFORM_CAPACITY: usize = 16;
const MAX_BIND_GROUPS: usize = 64;

const OVER_SHADER: &str = r#"
@fragment
fn fs_over(vertex: Vertex) -> @location(0) vec4f {
    let point = vertex.position.xy;
    if any(point < params.clip.xy) || any(point >= params.clip.zw) {
        return vec4f(0.0);
    }
    let uv = (point - params.source.xy) / max(params.source.zw, vec2f(1e-6));
    let half_size = (params.clip.zw - params.clip.xy) * 0.5;
    let corner = min(params.settings.z, min(half_size.x, half_size.y));
    let q = abs(point - (params.clip.xy + half_size)) - half_size + corner;
    let distance = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - corner;
    let coverage = 1.0 - smoothstep(0.0, 1.0, distance);
    let foreground = textureSampleLevel(source_texture, linear_sampler, uv, 0.0);
    let alpha = coverage * params.settings.y;
    return foreground * alpha;
}
"#;

const MASK_SHADERS: &str = r#"
@fragment
fn fs_mask_apply(vertex: Vertex) -> @location(0) vec4f {
    let matte = textureSampleLevel(source_texture, linear_sampler, vertex.uv, 0.0);
    var weight = select(
        matte.a,
        clamp(dot(matte.rgb, vec3f(0.2126, 0.7152, 0.0722)), 0.0, 1.0),
        params.settings.x > 0.5
    );
    if params.settings.y > 0.5 {
        weight = 1.0 - weight;
    }
    weight = clamp(weight, 0.0, 1.0) * params.settings.z;
    if params.settings.w > 0.5 {
        return vec4f(weight);
    }
    let content = textureSampleLevel(base_texture, linear_sampler, vertex.uv, 0.0);
    return content * weight;
}

@fragment
fn fs_masked_over(vertex: Vertex) -> @location(0) vec4f {
    let point = vertex.position.xy;
    if any(point < params.clip.xy) || any(point >= params.clip.zw) {
        return vec4f(0.0);
    }
    let uv = (point - params.source.xy) / max(params.source.zw, vec2f(1e-6));
    let half_size = (params.clip.zw - params.clip.xy) * 0.5;
    let corner = min(params.settings.z, min(half_size.x, half_size.y));
    let q = abs(point - (params.clip.xy + half_size)) - half_size + corner;
    let distance = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - corner;
    let coverage = 1.0 - smoothstep(0.0, 1.0, distance);
    let scissor_origin = floor(max(params.clip.xy, vec2f(0.0)));
    let matte_uv = (point - scissor_origin) / max(vec2f(textureDimensions(base_texture)), vec2f(1.0));
    let mask_a = textureSampleLevel(base_texture, linear_sampler, matte_uv, 0.0).a;
    let foreground = textureSampleLevel(source_texture, linear_sampler, uv, 0.0);
    let alpha = coverage * params.settings.y * clamp(mask_a, 0.0, 1.0);
    return foreground * alpha;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub(super) struct Parameters {
    pub(super) clip: [f32; 4],
    pub(super) source: [f32; 4],
    pub(super) settings: [f32; 4],
}

pub(super) struct Compositor {
    shader: wgpu::ShaderModule,
    sampler: wgpu::Sampler,
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    layer_bind_group_layout: wgpu::BindGroupLayout,
    layer_pipeline_layout: wgpu::PipelineLayout,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    layer_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    over_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    mask_apply_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    masked_over_pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    uniform_stride: u64,
    uniform_capacity: usize,
    uniform_buffer: wgpu::Buffer,
    uniform_slot: usize,
    layer_bind_groups: HashMap<wgpu::TextureView, wgpu::BindGroup>,
    dual_bind_groups: HashMap<(wgpu::TextureView, wgpu::TextureView), wgpu::BindGroup>,
    counters: FrameGpuCounters,
}

pub(super) struct CompositeLayer {
    pub(super) view: wgpu::TextureView,
    pub(super) rect: kurbo::Rect,
    pub(super) extent: [u32; 2],
}

pub(super) struct OverLayer {
    pub(super) source: wgpu::TextureView,
    pub(super) clip: kurbo::Rect,
    pub(super) params: Parameters,
}

impl Compositor {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler_entry = wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: NonZeroU64::new(std::mem::size_of::<Parameters>() as u64),
            },
            count: None,
        };
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix Vello GPU composite bind group layout"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                sampler_entry,
                uniform_entry,
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Animatix Vello GPU composite pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let layer_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Animatix Vello GPU composite layer bind group layout"),
                entries: &[texture_entry(1), sampler_entry, uniform_entry],
            });
        let layer_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Animatix Vello GPU composite layer pipeline layout"),
                bind_group_layouts: &[Some(&layer_bind_group_layout)],
                immediate_size: 0,
            });
        let shader_source = format!(
            "{}{}{}{}",
            include_str!("../raster_gpu/spatial_sample.wgsl"),
            include_str!("composite.wgsl"),
            OVER_SHADER,
            MASK_SHADERS,
        );
        let uniform_stride =
            u64::from(device.limits().min_uniform_buffer_offset_alignment).max(256);
        let uniform_buffer =
            create_uniform_buffer(device, INITIAL_UNIFORM_CAPACITY, uniform_stride);
        Self {
            shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Animatix Vello GPU composite"),
                source: wgpu::ShaderSource::Wgsl(shader_source.into()),
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            bind_group_layout,
            pipeline_layout,
            layer_bind_group_layout,
            layer_pipeline_layout,
            pipelines: HashMap::new(),
            layer_pipelines: HashMap::new(),
            over_pipelines: HashMap::new(),
            mask_apply_pipelines: HashMap::new(),
            masked_over_pipelines: HashMap::new(),
            uniform_stride,
            uniform_capacity: INITIAL_UNIFORM_CAPACITY,
            uniform_buffer,
            uniform_slot: 0,
            layer_bind_groups: HashMap::new(),
            dual_bind_groups: HashMap::new(),
            counters: FrameGpuCounters::default(),
        }
    }

    pub(super) fn begin_frame(&mut self) {
        self.uniform_slot = 0;
        self.counters = FrameGpuCounters::default();
    }

    pub(super) fn take_counters(&mut self) -> FrameGpuCounters {
        std::mem::take(&mut self.counters)
    }

    fn ensure_uniform_capacity(&mut self, device: &wgpu::Device, extra_slots: usize) {
        let needed = self.uniform_slot + extra_slots;
        if needed > self.uniform_capacity {
            self.uniform_capacity = needed.next_power_of_two();
            self.uniform_buffer =
                create_uniform_buffer(device, self.uniform_capacity, self.uniform_stride);
            self.layer_bind_groups.clear();
            self.dual_bind_groups.clear();
            self.uniform_slot = 0;
            self.counters.transient_gpu_objects += 1;
        }
    }

    fn write_params(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        params: &Parameters,
    ) -> u32 {
        if self.uniform_slot >= self.uniform_capacity {
            self.uniform_capacity *= 2;
            self.uniform_buffer =
                create_uniform_buffer(device, self.uniform_capacity, self.uniform_stride);
            self.layer_bind_groups.clear();
            self.dual_bind_groups.clear();
            self.uniform_slot = 0;
            self.counters.transient_gpu_objects += 1;
        }
        let offset = self.uniform_slot as u64 * self.uniform_stride;
        self.uniform_slot += 1;
        let bytes = bytemuck::bytes_of(params);
        queue.write_buffer(&self.uniform_buffer, offset, bytes);
        self.counters.upload_bytes += bytes.len() as u64;
        offset as u32
    }

    fn uniform_binding(&self) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.uniform_buffer,
            offset: 0,
            size: NonZeroU64::new(std::mem::size_of::<Parameters>() as u64),
        })
    }

    fn layer_bind_group(
        &mut self,
        device: &wgpu::Device,
        source: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        if let Some(bindings) = self.layer_bind_groups.get(source) {
            return bindings.clone();
        }
        if self.layer_bind_groups.len() >= MAX_BIND_GROUPS {
            self.layer_bind_groups.clear();
        }
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix composite layer"),
            layout: &self.layer_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.uniform_binding(),
                },
            ],
        });
        self.layer_bind_groups.insert(source.clone(), bindings.clone());
        self.counters.transient_gpu_objects += 1;
        bindings
    }

    fn dual_bind_group(
        &mut self,
        device: &wgpu::Device,
        base: &wgpu::TextureView,
        source: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let key = (base.clone(), source.clone());
        if let Some(bindings) = self.dual_bind_groups.get(&key) {
            return bindings.clone();
        }
        if self.dual_bind_groups.len() >= MAX_BIND_GROUPS {
            self.dual_bind_groups.clear();
        }
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix Vello GPU composite inputs"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(base),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.uniform_binding(),
                },
            ],
        });
        self.dual_bind_groups.insert(key, bindings.clone());
        self.counters.transient_gpu_objects += 1;
        bindings
    }

    /// Paint premultiplied layers in order, touching only their visible rectangles.
    pub(super) fn encode_layers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[CompositeLayer],
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        clear: wgpu::Color,
    ) {
        self.encode_layers_with_load(
            device,
            queue,
            encoder,
            layers,
            destination,
            format,
            wgpu::LoadOp::Clear(clear),
        );
    }

    /// Composite premultiplied layers onto existing `destination` pixels.
    pub(super) fn encode_layers_over(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[CompositeLayer],
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        self.encode_layers_with_load(
            device,
            queue,
            encoder,
            layers,
            destination,
            format,
            wgpu::LoadOp::Load,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_layers_with_load(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[CompositeLayer],
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        load: wgpu::LoadOp<wgpu::Color>,
    ) {
        self.ensure_uniform_capacity(device, layers.len());
        let mut prepared = Vec::with_capacity(layers.len());
        for layer in layers {
            let rect = layer.rect;
            let Some(scissor) = PixelRect::clipped(rect, destination) else {
                continue;
            };
            let aligned = rect.x0.fract() == 0. && rect.y0.fract() == 0.;
            let [width, height] = layer.extent.map(f64::from);
            let sampling = if aligned && rect.width() == width && rect.height() == height {
                1.
            } else if aligned && rect.width() * 2. == width && rect.height() * 2. == height {
                2.
            } else {
                0.
            };
            let params = Parameters {
                clip: [
                    rect.x0 as f32,
                    rect.y0 as f32,
                    rect.x1 as f32,
                    rect.y1 as f32,
                ],
                source: [
                    rect.x0 as f32,
                    rect.y0 as f32,
                    rect.width() as f32,
                    rect.height() as f32,
                ],
                settings: [sampling, 0., layer.extent[0] as f32, layer.extent[1] as f32],
            };
            let offset = self.write_params(device, queue, &params);
            let bindings = self.layer_bind_group(device, &layer.view);
            prepared.push((scissor, bindings, offset));
        }
        let pipeline = self.layer_pipelines.entry(format).or_insert_with(|| {
            self.counters.transient_gpu_objects += 1;
            pipeline(
                device,
                &self.layer_pipeline_layout,
                &self.shader,
                format,
                "fs_layer",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            )
        });
        let mut pass = begin_pass(encoder, destination, load);
        pass.set_pipeline(pipeline);
        for (scissor, bindings, offset) in &prepared {
            pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
            pass.set_bind_group(0, bindings, &[*offset]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Blend a premultiplied source directly onto `destination` inside `clip`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_over_in_place(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        clip: kurbo::Rect,
        params: Parameters,
    ) {
        let Some(scissor) = PixelRect::clipped(clip, destination) else {
            return;
        };
        let offset = self.write_params(device, queue, &params);
        let bindings = self.layer_bind_group(device, source);
        let pipeline = self.over_pipelines.entry(format).or_insert_with(|| {
            self.counters.transient_gpu_objects += 1;
            pipeline(
                device,
                &self.layer_pipeline_layout,
                &self.shader,
                format,
                "fs_over",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            )
        });
        let mut pass = begin_pass(encoder, destination, wgpu::LoadOp::Load);
        pass.set_pipeline(pipeline);
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.set_bind_group(0, &bindings, &[offset]);
        pass.draw(0..3, 0..1);
    }

    /// Blend multiple premultiplied source sub-rectangles onto `destination` in
    /// a single render pass using UV sub-rect remapping in `fs_over`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_over_batch_in_place(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[OverLayer],
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) {
        if layers.is_empty() {
            return;
        }
        self.ensure_uniform_capacity(device, layers.len());
        let mut prepared = Vec::with_capacity(layers.len());
        for layer in layers {
            let Some(scissor) = PixelRect::clipped(layer.clip, destination) else {
                continue;
            };
            let offset = self.write_params(device, queue, &layer.params);
            let bindings = self.layer_bind_group(device, &layer.source);
            prepared.push((scissor, bindings, offset));
        }
        if prepared.is_empty() {
            return;
        }
        let pipeline = self.over_pipelines.entry(format).or_insert_with(|| {
            self.counters.transient_gpu_objects += 1;
            pipeline(
                device,
                &self.layer_pipeline_layout,
                &self.shader,
                format,
                "fs_over",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            )
        });
        let mut pass = begin_pass(encoder, destination, wgpu::LoadOp::Load);
        pass.set_pipeline(pipeline);
        for (scissor, bindings, offset) in &prepared {
            pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
            pass.set_bind_group(0, bindings, &[*offset]);
            pass.draw(0..3, 0..1);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        base: &wgpu::TextureView,
        source: &wgpu::TextureView,
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        params: Parameters,
    ) {
        let offset = self.write_params(device, queue, &params);
        let bindings = self.dual_bind_group(device, base, source);
        let pipeline = self.pipelines.entry(format).or_insert_with(|| {
            self.counters.transient_gpu_objects += 1;
            pipeline(device, &self.pipeline_layout, &self.shader, format, "fs", None)
        });
        let mut pass =
            begin_pass(encoder, destination, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bindings, &[offset]);
        pass.draw(0..3, 0..1);
    }

    /// Modulate premultiplied `content` by `matte` (alpha or Rec.709 luminance,
    /// optionally inverted) into `destination`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_mask_apply(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        content: &wgpu::TextureView,
        matte: &wgpu::TextureView,
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        settings: [f32; 4],
    ) {
        let params = Parameters {
            clip: [0.0; 4],
            source: [0.0; 4],
            settings,
        };
        let offset = self.write_params(device, queue, &params);
        let bindings = self.dual_bind_group(device, content, matte);
        let pipeline = self.mask_apply_pipelines.entry(format).or_insert_with(|| {
            self.counters.transient_gpu_objects += 1;
            pipeline(device, &self.pipeline_layout, &self.shader, format, "fs_mask_apply", None)
        });
        let mut pass =
            begin_pass(encoder, destination, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bindings, &[offset]);
        pass.draw(0..3, 0..1);
    }

    /// Blend premultiplied `source` onto `destination` inside `clip`, modulated
    /// by both the panel's SDF rounded-rect and `matte` (`.a` covering `scissor`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_masked_over_in_place(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        matte: &wgpu::TextureView,
        source: &wgpu::TextureView,
        destination: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        clip: kurbo::Rect,
        params: Parameters,
    ) {
        let Some(scissor) = PixelRect::clipped(clip, destination) else {
            return;
        };
        let offset = self.write_params(device, queue, &params);
        let bindings = self.dual_bind_group(device, matte, source);
        let pipeline = self.masked_over_pipelines.entry(format).or_insert_with(|| {
            self.counters.transient_gpu_objects += 1;
            pipeline(
                device,
                &self.pipeline_layout,
                &self.shader,
                format,
                "fs_masked_over",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            )
        });
        let mut pass = begin_pass(encoder, destination, wgpu::LoadOp::Load);
        pass.set_pipeline(pipeline);
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.set_bind_group(0, &bindings, &[offset]);
        pass.draw(0..3, 0..1);
    }
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    fragment: &str,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Animatix Vello GPU composite"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn create_uniform_buffer(device: &wgpu::Device, capacity: usize, stride: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix composite parameters"),
        size: capacity as u64 * stride,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn begin_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    destination: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Animatix Vello GPU composite"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: destination,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame_gpu::target;

    fn solid_view(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: [u8; 4],
    ) -> wgpu::TextureView {
        let view = target(device, width, height);
        let row = rgba.repeat(width as usize);
        let bytes = row.repeat(height as usize);
        queue.write_texture(
            view.texture().as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        view
    }

    fn readback_pixel(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        x: u32,
        y: u32,
    ) -> [u8; 4] {
        let (width, height) = (view.texture().width(), view.texture().height());
        let padded = (width * 4).next_multiple_of(256);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("composite test readback"),
            size: u64::from(padded * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            view.texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let offset = (y * padded + x * 4) as usize;
        [
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]
    }

    #[test]
    fn compositor_grows_dynamic_uniform_pool_and_reuses_bind_groups() {
        let Some((device, queue)) =
            pollster::block_on(crate::test_support::create_headless_device("composite-pool-test"))
        else {
            return;
        };
        let mut compositor = Compositor::new(&device);
        let dest = target(&device, 64, 64);
        let src_a = solid_view(&device, &queue, 4, 4, [200, 40, 40, 255]);
        let src_b = solid_view(&device, &queue, 4, 4, [40, 200, 80, 255]);

        // Exceed INITIAL_UNIFORM_CAPACITY (16) in one encode_layers pass to verify growth.
        let mut layers = Vec::with_capacity(20);
        for i in 0..20usize {
            let x = ((i % 8) * 6) as f64;
            let y = ((i / 8) * 6) as f64;
            layers.push(CompositeLayer {
                view: if i % 2 == 0 {
                    src_a.clone()
                } else {
                    src_b.clone()
                },
                rect: kurbo::Rect::from_origin_size((x, y), (4.0, 4.0)),
                extent: [4, 4],
            });
        }
        compositor.begin_frame();
        let mut encoder = device.create_command_encoder(&Default::default());
        compositor.encode_layers(
            &device,
            &queue,
            &mut encoder,
            &layers,
            &dest,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::Color::BLACK,
        );
        queue.submit([encoder.finish()]);

        assert!(compositor.uniform_capacity >= 32);
        assert_eq!(compositor.layer_bind_groups.len(), 2);
        assert_eq!(readback_pixel(&device, &queue, &dest, 1, 1), [200, 40, 40, 255]);
        assert_eq!(readback_pixel(&device, &queue, &dest, 19, 13), [40, 200, 80, 255]);

        // Second frame reuses cached dual and layer bind groups without re-allocating.
        let presented = target(&device, 64, 64);
        compositor.begin_frame();
        let mut encoder2 = device.create_command_encoder(&Default::default());
        compositor.encode(
            &device,
            &queue,
            &mut encoder2,
            &dest,
            &dest,
            &presented,
            wgpu::TextureFormat::Rgba8Unorm,
            Parameters::default(),
        );
        queue.submit([encoder2.finish()]);
        assert_eq!(compositor.dual_bind_groups.len(), 1);
        assert_eq!(readback_pixel(&device, &queue, &presented, 1, 1), [200, 40, 40, 255]);
    }
}
