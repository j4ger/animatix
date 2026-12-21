//! Built-ins use fragment passes so the same chains run on native, WebGPU, and WebGL2.
//!
//! Vello exchanges premultiplied RGBA8. Convert to straight alpha once at
//! chain entry for the effect ABI, then premultiply again at exit.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};

use animatix::timeline::effects::{Effect, EffectChain, effect};

use crate::frame_gpu::FrameGpuCounters;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

mod helpers;
#[cfg(test)]
mod tests;

use helpers::{
    create_alpha_pipelines, create_effect_bind_group_layout, create_scratch_set,
    encode_effect_pass, encode_fullscreen_pass, scale_pixel_parameters,
};
const MAX_CHAIN_PASSES: usize = 64;
const CONTEXT_STRIDE: u64 = 256;
const MAX_SCRATCH_SETS: usize = 16;
const MAX_BIND_GROUPS: usize = 256;
const AUTHOR_STRIDE_MIN: u64 = 16;
const INITIAL_AUTHOR_CAPACITY: usize = 8;
const FULLSCREEN_VERTEX: &str = "fullscreen_vs";
const FRAGMENT_ENTRY: &str = "fragment_main";

/// Crop dimensions and scene-space origin. Shaders use crop-local pixels;
/// callers retain the origin for placement and diagnostics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectsExtent {
    pub width: u32,
    pub height: u32,
    pub origin: [f32; 2],
}

/// Filtered result borrowed from the executor's reusable scratch textures.
pub struct EffectsGpuOutput {
    /// Premultiplied RGBA8 view, with `COPY_SRC` usage, valid until its scratch
    /// size is reused by a later call to [`EffectsGpu::apply`].
    pub view: wgpu::TextureView,
}

/// Executes the built-in effect catalog as ordered full-screen render passes.
///
/// One instance belongs to one `(Device, Queue)` pair and can be reused across
/// frames. Scratch sets are keyed by exact extent and bounded to sixteen sizes.
pub struct EffectsGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    sampler: wgpu::Sampler,
    context_buffer: wgpu::Buffer,
    context_capacity: usize,
    context_cursor: usize,
    alpha_bind_group_layout: wgpu::BindGroupLayout,
    alpha_to_straight: wgpu::RenderPipeline,
    alpha_to_premultiplied: wgpu::RenderPipeline,
    pipelines: HashMap<Box<str>, EffectPipeline>,
    bind_group_cache: HashMap<EffectBindGroupCacheKey, wgpu::BindGroup>,
    alpha_bind_group_cache: HashMap<wgpu::TextureView, wgpu::BindGroup>,
    scratch: HashMap<(u32, u32), ScratchSet>,
    scratch_order: VecDeque<(u32, u32)>,
    counters: FrameGpuCounters,
}

struct EffectPipeline {
    pipeline: wgpu::RenderPipeline,
    premul_pipeline: Option<wgpu::RenderPipeline>,
    needs_original: bool,
    uniform_buffer: wgpu::Buffer,
    author_uniform_size: u64,
    author_uniform_stride: u64,
    capacity: usize,
    author_cursor: usize,
}

#[derive(Clone)]
struct ScratchSet {
    input: Target,
    ping: Target,
    output: Target,
}

#[derive(Clone)]
struct Target {
    #[allow(dead_code)]
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct EffectBindGroupCacheKey {
    src: wgpu::TextureView,
    original: wgpu::TextureView,
    uniform_buffer: wgpu::Buffer,
    author_uniform_size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct EffectContextUniform {
    tex_size: [u32; 2],
    _pad0: [u32; 2],
    inv_size: [f32; 2],
    _pad1: [f32; 2],
    pass_index: u32,
    pass_count: u32,
    time_ms: f32,
    _pad2: f32,
}

const CONTEXT_SIZE: u64 = std::mem::size_of::<EffectContextUniform>() as u64;

struct PlannedEffect {
    effect_type: Box<str>,
    pass_count: usize,
    author_slot: usize,
    uniforms: Vec<u8>,
}

struct PlannedPass {
    effect_type: Box<str>,
    pass_index: u32,
    pass_count: u32,
    author_slot: usize,
}

impl EffectsGpu {
    /// Creates a reusable executor for one GPU device and queue.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let bind_group_layout = create_effect_bind_group_layout(&device);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Animatix Portable Effect Pipeline Layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Animatix Portable Effect Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let context_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Animatix Portable Effect Context Uniforms"),
            size: CONTEXT_STRIDE * MAX_CHAIN_PASSES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (alpha_bind_group_layout, alpha_to_straight, alpha_to_premultiplied) =
            create_alpha_pipelines(&device);
        Self {
            device,
            queue,
            bind_group_layout,
            pipeline_layout,
            sampler,
            context_buffer,
            context_capacity: MAX_CHAIN_PASSES,
            context_cursor: 0,
            alpha_bind_group_layout,
            alpha_to_straight,
            alpha_to_premultiplied,
            pipelines: HashMap::new(),
            bind_group_cache: HashMap::new(),
            alpha_bind_group_cache: HashMap::new(),
            scratch: HashMap::new(),
            scratch_order: VecDeque::new(),
            counters: FrameGpuCounters::default(),
        }
    }

    /// Reset per-submit dynamic uniform slot cursors after a queue submission.
    pub(crate) fn begin_submit(&mut self) {
        self.context_cursor = 0;
        for pipeline in self.pipelines.values_mut() {
            pipeline.author_cursor = 0;
        }
    }

    /// Drain accumulated effect counters for the current frame.
    pub(crate) fn take_counters(&mut self) -> FrameGpuCounters {
        std::mem::take(&mut self.counters)
    }

    /// Apply a chain to an already-cropped, sampleable premultiplied RGBA8
    /// texture on this device. The extent must match the input dimensions.
    /// The result is premultiplied RGBA8. `raster_scale` scales scene-pixel
    /// parameters; chain time and pass index populate the host context.
    pub fn apply(
        &mut self,
        input: &wgpu::TextureView,
        chain: &EffectChain,
        extent: EffectsExtent,
        raster_scale: f32,
    ) -> Result<EffectsGpuOutput, String> {
        self.apply_inner(input, chain, extent, raster_scale, None, None)
    }

    /// Record one chain in a frame encoder using dynamic uniform slot cursors
    /// so multiple chains can share a single command encoder and queue submit.
    pub(crate) fn encode(
        &mut self,
        input: &wgpu::TextureView,
        chain: &EffectChain,
        extent: EffectsExtent,
        raster_scale: f32,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<EffectsGpuOutput, String> {
        self.apply_inner(input, chain, extent, raster_scale, None, Some(encoder))
    }

    /// Clear the reusable scratch set for `(width, height)` to transparent once
    /// before executing multiple disjoint scissored chains into the same atlas.
    pub(crate) fn clear_scratch_for(
        &mut self,
        width: u32,
        height: u32,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let scratch = self.scratch_for(width, height);
        for target in [
            &scratch.input.view,
            &scratch.ping.view,
            &scratch.output.view,
        ] {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Animatix Clear Effect Atlas Scratch"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
    }

    /// Record one chain into `scissors` sub-rectangles of `extent` using
    /// `LoadOp::Load` so disjoint chain groups can share the same atlas scratch set.
    pub(crate) fn encode_scissored(
        &mut self,
        input: &wgpu::TextureView,
        chain: &EffectChain,
        extent: EffectsExtent,
        raster_scale: f32,
        scissors: &[[u32; 4]],
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<EffectsGpuOutput, String> {
        self.apply_inner(input, chain, extent, raster_scale, Some(scissors), Some(encoder))
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_inner(
        &mut self,
        input: &wgpu::TextureView,
        chain: &EffectChain,
        extent: EffectsExtent,
        raster_scale: f32,
        scissors: Option<&[[u32; 4]]>,
        encoder: Option<&mut wgpu::CommandEncoder>,
    ) -> Result<EffectsGpuOutput, String> {
        validate_extent(input, extent)?;
        if chain.is_empty() || scissors.is_some_and(|rects| rects.is_empty()) {
            return Ok(EffectsGpuOutput {
                view: input.clone(),
            });
        }
        let full_scissor = [[0, 0, extent.width, extent.height]];
        let (load, active_scissors, shaded_pixels_per_pass) = match scissors {
            Some(rects) => {
                let area: u64 = rects.iter().map(|r| u64::from(r[2]) * u64::from(r[3])).sum();
                (wgpu::LoadOp::Load, rects, area)
            },
            None => (
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                &full_scissor[..],
                u64::from(extent.width) * u64::from(extent.height),
            ),
        };

        let pass_plan = self.plan_effect_passes(chain, raster_scale)?;
        if pass_plan.is_empty() {
            return Ok(EffectsGpuOutput {
                view: input.clone(),
            });
        }
        let scratch = self.scratch_for(extent.width, extent.height);
        let context_base =
            self.write_contexts(&pass_plan, extent.width, extent.height, chain.time_ms);

        let mut standalone_encoder = None;
        let encoder = match encoder {
            Some(encoder) => encoder,
            None => standalone_encoder.insert(self.device.create_command_encoder(
                &wgpu::CommandEncoderDescriptor {
                    label: Some("Animatix Portable Effect Encoder"),
                },
            )),
        };
        let mut straight_span = None::<(usize, usize)>;
        for (idx, pass) in pass_plan.iter().enumerate() {
            let needs_straight = self
                .pipelines
                .get(pass.effect_type.as_ref())
                .is_some_and(|cached| cached.premul_pipeline.is_none());
            if needs_straight {
                straight_span = Some(match straight_span {
                    None => (idx, idx),
                    Some((first, _)) => (first, idx),
                });
            }
        }
        // If a pass inside the straight span reads `original` (pre-chain input)
        // and the span does not start at 0, widen `first` to 0 so we convert
        // `input` once into `scratch.input` (2 alpha passes total instead of 3).
        let (straight_span, needs_straight_orig) = match straight_span {
            None => (None, false),
            Some((first, last)) => {
                let needs_orig = pass_plan[first..=last].iter().any(|pass| {
                    self.pipelines
                        .get(pass.effect_type.as_ref())
                        .is_some_and(|cached| cached.needs_original)
                });
                let first = if needs_orig && first > 0 { 0 } else { first };
                (Some((first, last)), needs_orig)
            },
        };

        let mut src_view = input.clone();
        let mut dst_is_ping = true;
        let mut alpha_passes = 0usize;

        for (slot, pass) in pass_plan.iter().enumerate() {
            if let Some((first, last)) = straight_span
                && slot == first
            {
                if first == 0 {
                    let alpha_in_bg = self.alpha_bind_group_cached(input);
                    encode_fullscreen_pass(
                        encoder,
                        &self.alpha_to_straight,
                        &alpha_in_bg,
                        &scratch.input.view,
                        extent.width,
                        extent.height,
                        load,
                        active_scissors,
                    );
                    // Keep `scratch.input` read-only as `original` for straight passes.
                    src_view = scratch.input.view.clone();
                    dst_is_ping = true;
                } else {
                    let dst_view = if dst_is_ping {
                        &scratch.ping.view
                    } else {
                        &scratch.output.view
                    };
                    let alpha_in_bg = self.alpha_bind_group_cached(&src_view);
                    encode_fullscreen_pass(
                        encoder,
                        &self.alpha_to_straight,
                        &alpha_in_bg,
                        dst_view,
                        extent.width,
                        extent.height,
                        load,
                        active_scissors,
                    );
                    src_view = dst_view.clone();
                    dst_is_ping = !dst_is_ping;
                }
                alpha_passes += 1;
                let _ = last;
            }

            let in_straight =
                straight_span.is_some_and(|(first, last)| slot >= first && slot <= last);
            let (pipeline, uniform_buffer, author_uniform_size, author_offset) = {
                let cached = self
                    .pipelines
                    .get(pass.effect_type.as_ref())
                    .expect("pipeline is created while planning the chain");
                let pipeline = if in_straight {
                    cached.pipeline.clone()
                } else {
                    cached
                        .premul_pipeline
                        .as_ref()
                        .expect("passes outside straight_span have premul_pipeline")
                        .clone()
                };
                (
                    pipeline,
                    cached.uniform_buffer.clone(),
                    cached.author_uniform_size,
                    cached
                        .author_uniform_offset(pass.author_slot)
                        .map_err(|error| format!("{}: {error}", pass.effect_type))?,
                )
            };
            let dst_view = if dst_is_ping {
                &scratch.ping.view
            } else {
                &scratch.output.view
            };
            let orig_view = if in_straight && needs_straight_orig {
                &scratch.input.view
            } else {
                input
            };
            let bind_group = self.effect_bind_group_for(
                &src_view,
                orig_view,
                &uniform_buffer,
                author_uniform_size,
            );
            let context_offset = u32::try_from((context_base + slot) as u64 * CONTEXT_STRIDE)
                .map_err(|error| error.to_string())?;
            encode_effect_pass(
                encoder,
                &bind_group,
                &pipeline,
                dst_view,
                extent.width,
                extent.height,
                author_offset,
                context_offset,
                load,
                active_scissors,
            );
            src_view = dst_view.clone();
            dst_is_ping = !dst_is_ping;

            if let Some((_, last)) = straight_span
                && slot == last
            {
                let dst_view = if dst_is_ping {
                    &scratch.ping.view
                } else {
                    &scratch.output.view
                };
                let alpha_out_bg = self.alpha_bind_group_cached(&src_view);
                encode_fullscreen_pass(
                    encoder,
                    &self.alpha_to_premultiplied,
                    &alpha_out_bg,
                    dst_view,
                    extent.width,
                    extent.height,
                    load,
                    active_scissors,
                );
                src_view = dst_view.clone();
                dst_is_ping = !dst_is_ping;
                alpha_passes += 1;
            }
        }
        let final_view = src_view;
        let passes_encoded = (pass_plan.len() + alpha_passes) as u32;
        self.counters.effect_passes += passes_encoded;
        self.counters.effect_pixels += u64::from(passes_encoded) * shaded_pixels_per_pass;
        if let Some(encoder) = standalone_encoder {
            self.queue.submit([encoder.finish()]);
            self.counters.queue_submits += 1;
            self.begin_submit();
        }
        Ok(EffectsGpuOutput { view: final_view })
    }

    fn plan_effect_passes(
        &mut self,
        chain: &EffectChain,
        raster_scale: f32,
    ) -> Result<Vec<PlannedPass>, String> {
        let scale = if raster_scale.is_finite() {
            raster_scale.clamp(0.05, 2.0)
        } else {
            1.0
        };
        let mut instances = Vec::new();
        let mut slots_by_type: HashMap<Box<str>, usize> = HashMap::new();
        let mut total_passes = 0usize;
        for instance in chain.instances.iter().filter(|instance| instance.enabled) {
            let handle = effect(&instance.id).ok_or_else(|| {
                format!("effect '{}' is no longer registered", instance.id.as_str())
            })?;
            let descriptor = handle.as_effect();
            let passes = descriptor.passes();
            if passes.is_empty() {
                continue;
            }
            self.ensure_pipeline(descriptor)?;
            total_passes = total_passes
                .checked_add(passes.len())
                .ok_or_else(|| "effect pass count overflowed".to_string())?;
            let author_slot = slots_by_type.entry(descriptor.type_name().into()).or_default();
            let slot = *author_slot;
            *author_slot += 1;
            let mut uniforms = vec![0u8; descriptor.author_uniform_size().max(16) as usize];
            descriptor.pack(&instance.params, &mut uniforms);
            scale_pixel_parameters(descriptor.params(), scale, &mut uniforms);
            instances.push(PlannedEffect {
                effect_type: descriptor.type_name().into(),
                pass_count: passes.len(),
                author_slot: slot,
                uniforms,
            });
        }
        if total_passes > MAX_CHAIN_PASSES {
            return Err(format!(
                "effect chain requires {total_passes} fragment passes; the host context buffer supports {MAX_CHAIN_PASSES}"
            ));
        }

        let mut base_by_type: HashMap<Box<str>, usize> =
            HashMap::with_capacity(slots_by_type.len());
        for (effect_type, slots) in &slots_by_type {
            let pipeline = self
                .pipelines
                .get_mut(effect_type.as_ref())
                .expect("pipeline is created before planning uniforms");
            let needed = pipeline.author_cursor + *slots;
            if pipeline.ensure_capacity(&self.device, needed)? {
                self.bind_group_cache.clear();
                pipeline.author_cursor = 0;
                self.counters.transient_gpu_objects += 1;
            }
            let base = pipeline.author_cursor;
            pipeline.author_cursor += *slots;
            base_by_type.insert(effect_type.clone(), base);
        }

        let mut plan = Vec::with_capacity(total_passes);
        for PlannedEffect {
            effect_type,
            pass_count,
            author_slot: local_slot,
            uniforms,
        } in instances
        {
            let author_slot = base_by_type[&effect_type] + local_slot;
            let pipeline = self
                .pipelines
                .get(effect_type.as_ref())
                .expect("pipeline is created before writing uniforms");
            let offset = pipeline.author_uniform_offset(author_slot)?;
            self.queue.write_buffer(&pipeline.uniform_buffer, u64::from(offset), &uniforms);
            self.counters.upload_bytes += uniforms.len() as u64;
            for pass_index in 0..pass_count {
                plan.push(PlannedPass {
                    effect_type: effect_type.clone(),
                    pass_index: pass_index as u32,
                    pass_count: pass_count as u32,
                    author_slot,
                });
            }
        }
        Ok(plan)
    }

    fn ensure_pipeline(&mut self, effect: &(dyn Effect + 'static)) -> Result<(), String> {
        if self.pipelines.contains_key(effect.type_name()) {
            return Ok(());
        }
        let shader_source = effect.fragment_shader().ok_or_else(|| {
            format!("effect '{}' has no portable fragment shader", effect.type_name())
        })?;
        let build_pipeline = |label: &str, wgsl: &str| {
            let shader = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(wgsl)),
            });
            self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(FULLSCREEN_VERTEX),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(FRAGMENT_ENTRY),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = build_pipeline(effect.type_name(), shader_source);
        let premul_pipeline = effect
            .premultiplied_fragment_shader()
            .map(|wgsl| build_pipeline(effect.type_name(), wgsl));
        let author_uniform_size = u64::from(effect.author_uniform_size().max(16));
        let alignment = u64::from(self.device.limits().min_uniform_buffer_offset_alignment.max(1));
        let author_uniform_stride =
            author_uniform_size.max(AUTHOR_STRIDE_MIN).div_ceil(alignment) * alignment;
        let uniform_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Animatix Portable Effect Instance Uniforms"),
            size: author_uniform_stride * INITIAL_AUTHOR_CAPACITY as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.pipelines.insert(
            effect.type_name().into(),
            EffectPipeline {
                pipeline,
                premul_pipeline,
                needs_original: effect.needs_original(),
                uniform_buffer,
                author_uniform_size,
                author_uniform_stride,
                capacity: INITIAL_AUTHOR_CAPACITY,
                author_cursor: 0,
            },
        );
        self.counters.transient_gpu_objects += 1;
        Ok(())
    }

    fn write_contexts(
        &mut self,
        plan: &[PlannedPass],
        width: u32,
        height: u32,
        time_ms: f32,
    ) -> usize {
        if plan.is_empty() {
            return 0;
        }
        let needed = self.context_cursor + plan.len();
        if needed > self.context_capacity {
            let new_capacity = needed.next_power_of_two();
            self.context_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Animatix Portable Effect Context Uniforms"),
                size: CONTEXT_STRIDE * new_capacity as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.context_capacity = new_capacity;
            self.context_cursor = 0;
            self.bind_group_cache.clear();
            self.counters.transient_gpu_objects += 1;
        }
        let base_slot = self.context_cursor;
        self.context_cursor += plan.len();
        let mut bytes = vec![0u8; plan.len() * CONTEXT_STRIDE as usize];
        for (slot, pass) in plan.iter().enumerate() {
            let context = EffectContextUniform {
                tex_size: [width, height],
                _pad0: [0, 0],
                inv_size: [1.0 / width as f32, 1.0 / height as f32],
                _pad1: [0.0, 0.0],
                pass_index: pass.pass_index,
                pass_count: pass.pass_count,
                time_ms,
                _pad2: 0.0,
            };
            let offset = slot * CONTEXT_STRIDE as usize;
            bytes[offset..offset + CONTEXT_SIZE as usize]
                .copy_from_slice(bytemuck::bytes_of(&context));
        }
        self.queue
            .write_buffer(&self.context_buffer, base_slot as u64 * CONTEXT_STRIDE, &bytes);
        self.counters.upload_bytes += bytes.len() as u64;
        base_slot
    }

    fn scratch_for(&mut self, width: u32, height: u32) -> ScratchSet {
        let key = (width, height);
        if !self.scratch.contains_key(&key) {
            while self.scratch.len() >= MAX_SCRATCH_SETS {
                if let Some(evict) = self.scratch_order.pop_front() {
                    self.scratch.remove(&evict);
                    self.bind_group_cache.clear();
                    self.alpha_bind_group_cache.clear();
                } else {
                    break;
                }
            }
            self.scratch.insert(key, create_scratch_set(&self.device, width, height));
            self.scratch_order.push_back(key);
            self.counters.transient_gpu_objects += 3;
        } else {
            self.scratch_order.retain(|candidate| *candidate != key);
            self.scratch_order.push_back(key);
        }
        self.scratch.get(&key).expect("scratch set inserted").clone()
    }

    fn alpha_bind_group_cached(&mut self, src: &wgpu::TextureView) -> wgpu::BindGroup {
        if let Some(cached) = self.alpha_bind_group_cache.get(src) {
            return cached.clone();
        }
        if self.alpha_bind_group_cache.len() >= MAX_BIND_GROUPS {
            self.alpha_bind_group_cache.clear();
        }
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix Alpha Conversion Bind Group"),
            layout: &self.alpha_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(src),
            }],
        });
        self.alpha_bind_group_cache.insert(src.clone(), bind_group.clone());
        self.counters.transient_gpu_objects += 1;
        bind_group
    }

    fn effect_bind_group_for(
        &mut self,
        src: &wgpu::TextureView,
        original: &wgpu::TextureView,
        uniform_buffer: &wgpu::Buffer,
        author_uniform_size: u64,
    ) -> wgpu::BindGroup {
        let key = EffectBindGroupCacheKey {
            src: src.clone(),
            original: original.clone(),
            uniform_buffer: uniform_buffer.clone(),
            author_uniform_size,
        };
        if let Some(cached) = self.bind_group_cache.get(&key) {
            return cached.clone();
        }
        if self.bind_group_cache.len() >= MAX_BIND_GROUPS {
            self.bind_group_cache.clear();
        }
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Animatix Portable Effect Bind Group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: uniform_buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(author_uniform_size),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.context_buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(CONTEXT_SIZE),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(original),
                },
            ],
        });
        self.bind_group_cache.insert(key, bind_group.clone());
        self.counters.transient_gpu_objects += 1;
        bind_group
    }
}

impl EffectPipeline {
    fn ensure_capacity(&mut self, device: &wgpu::Device, slots: usize) -> Result<bool, String> {
        if slots <= self.capacity {
            return Ok(false);
        }
        let capacity = slots
            .checked_next_power_of_two()
            .ok_or_else(|| "portable effect uniform capacity overflowed".to_string())?;
        let size = self
            .author_uniform_stride
            .checked_mul(capacity as u64)
            .ok_or_else(|| "portable effect uniform buffer size overflowed".to_string())?;
        self.uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Animatix Portable Effect Instance Uniforms"),
            size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.capacity = capacity;
        Ok(true)
    }

    fn author_uniform_offset(&self, slot: usize) -> Result<u32, String> {
        let offset = self
            .author_uniform_stride
            .checked_mul(slot as u64)
            .ok_or_else(|| "portable effect uniform offset overflowed".to_string())?;
        u32::try_from(offset).map_err(|_| "portable effect uniform offset exceeds u32".into())
    }
}

fn validate_extent(input: &wgpu::TextureView, extent: EffectsExtent) -> Result<(), String> {
    let texture = input.texture();
    if texture.format() != FORMAT {
        return Err("portable effects require an RGBA8 input".into());
    }
    if !texture.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING) {
        return Err("portable effect input must support texture sampling".into());
    }
    if extent.width == 0 || extent.height == 0 {
        return Err("portable effect extent must be nonzero".into());
    }
    if (texture.width(), texture.height()) != (extent.width, extent.height) {
        return Err(format!(
            "portable effect input is {}x{}, but extent is {}x{}",
            texture.width(),
            texture.height(),
            extent.width,
            extent.height
        ));
    }
    Ok(())
}
