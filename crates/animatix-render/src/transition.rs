use std::borrow::Cow;
use std::cell::RefCell;

mod frame;
pub use frame::TransitionPlan;

mod picking;
pub use picking::PreviewHitRegions;

mod shared_shape;
mod shared_text;

use animatix::easing::Easing;
use animatix::primitives::RenderCommand;
use animatix::timeline::scene_program::SceneItem;
use animatix::timeline::utils::sample_tick_millis;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};

/// WGSL compositor for cuts, fades, directional wipes/pushes, iris, clock wipes,
/// and zoom-through transitions.
pub struct TransitionCompositor {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    bind_group_cache: RefCell<Option<((wgpu::TextureView, wgpu::TextureView), wgpu::BindGroup)>>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct TransitionUniforms {
    progress: f32,
    transition_type: u32,
    /// Physical aspect ratio (`width / height`) for the aspect-corrected
    /// radial/angular transitions.
    aspect: f32,
    visibility_boundary: f32,
}

impl TransitionUniforms {
    fn new(progress: f32, transition_id: &str, aspect: f32) -> Self {
        let transition_type = animatix_syntax::transition_registry::shader_case(transition_id);
        Self {
            progress: progress.clamp(0.0, 1.0),
            transition_type,
            aspect: if aspect.is_finite() && aspect > 0.0 {
                aspect
            } else {
                1.0
            },
            visibility_boundary: match transition_type {
                0 => 0.5,                // Cut: replace the outgoing source here.
                12 => 0.55,              // ZoomThrough: begin blending after the hold.
                2..=5 | 10..=11 => 0.04, // Spatial wipe mask feather.
                _ => 0.0,
            },
        }
    }

    /// Whole-source visibility, matching the compositor's endpoint guards
    /// and the cut/zoom branches. Spatial masks further restrict selection
    /// where only part of a contributing scene is visible.
    fn visible_sources(&self) -> (bool, bool) {
        if self.progress <= 0.0 {
            (true, false)
        } else if self.progress >= 1.0 {
            (false, true)
        } else {
            match self.transition_type {
                0 => (
                    self.progress < self.visibility_boundary,
                    self.progress >= self.visibility_boundary,
                ),
                12 => (true, self.progress > self.visibility_boundary),
                _ => (true, true),
            }
        }
    }
}

const TRANSITION_SHADER_WGSL: &str = r#"
struct Uniforms {
    progress: f32,
    transition_type: u32,
    aspect: f32,
    visibility_boundary: f32,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@group(0) @binding(0) var from_texture: texture_2d<f32>;
@group(0) @binding(1) var to_texture: texture_2d<f32>;
@group(0) @binding(2) var texture_sampler: sampler;
@group(0) @binding(3) var<uniform> uniforms: Uniforms;

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
    );
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
    );

    var out: VertexOutput;
    out.position = vec4<f32>(positions[vertex_index], 0.0, 1.0);
    out.uv = uvs[vertex_index];
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Exact endpoint guards: before any transition math (and regardless of the
    // easing curve) progress 0 is the outgoing scene and 1 is the incoming one.
    if (uniforms.progress <= 0.0) {
        return textureSampleLevel(from_texture, texture_sampler, in.uv, 0.0);
    }
    if (uniforms.progress >= 1.0) {
        return textureSampleLevel(to_texture, texture_sampler, in.uv, 0.0);
    }

    let feather = uniforms.visibility_boundary;
    var alpha: f32 = uniforms.progress;

    switch uniforms.transition_type {
        case 0u: { // Cut
            alpha = select(0.0, 1.0, uniforms.progress >= uniforms.visibility_boundary);
        }
        case 1u: { // Fade
            alpha = uniforms.progress;
        }
        case 2u: { // WipeLeft
            alpha = 1.0 - smoothstep(uniforms.progress - feather, uniforms.progress + feather, in.uv.x);
        }
        case 3u: { // WipeRight
            alpha = smoothstep(1.0 - uniforms.progress - feather, 1.0 - uniforms.progress + feather, in.uv.x);
        }
        case 4u: { // WipeUp
            alpha = 1.0 - smoothstep(uniforms.progress - feather, uniforms.progress + feather, in.uv.y);
        }
        case 5u: { // WipeDown
            alpha = smoothstep(1.0 - uniforms.progress - feather, 1.0 - uniforms.progress + feather, in.uv.y);
        }
        case 6u: { // PushLeft
            let p = uniforms.progress;
            let uv_from = in.uv + vec2<f32>(p, 0.0);
            let uv_to = in.uv - vec2<f32>(1.0 - p, 0.0);
            if (uv_from.x <= 1.0) {
                return textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            } else {
                return textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            }
        }
        case 7u: { // PushRight
            let p = uniforms.progress;
            let uv_from = in.uv - vec2<f32>(p, 0.0);
            let uv_to = in.uv + vec2<f32>(1.0 - p, 0.0);
            if (uv_from.x >= 0.0) {
                return textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            } else {
                return textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            }
        }
        case 8u: { // PushUp
            let p = uniforms.progress;
            let uv_from = in.uv + vec2<f32>(0.0, p);
            let uv_to = in.uv - vec2<f32>(0.0, 1.0 - p);
            if (uv_from.y <= 1.0) {
                return textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            } else {
                return textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            }
        }
        case 9u: { // PushDown
            let p = uniforms.progress;
            let uv_from = in.uv - vec2<f32>(0.0, p);
            let uv_to = in.uv + vec2<f32>(0.0, 1.0 - p);
            if (uv_from.y >= 0.0) {
                return textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            } else {
                return textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            }
        }
        case 10u: { // Iris
            let centered = in.uv - vec2<f32>(0.5, 0.5);
            // Aspect-corrected distance from the centre (physical pixels, not
            // UV units); the radius reaches the farthest corner at progress 1.
            let dist = length(vec2<f32>(centered.x * uniforms.aspect, centered.y));
            let max_radius = 0.5 * length(vec2<f32>(uniforms.aspect, 1.0));
            let radius = uniforms.progress * max_radius;
            alpha = 1.0 - smoothstep(radius - feather, radius + feather, dist);
        }
        case 11u: { // ClockWipe
            let centered = in.uv - vec2<f32>(0.5, 0.5);
            // Clockwise angle from 12 o'clock, measured with the x axis
            // aspect-corrected so the sweep rate is angular in physical space.
            let angle = atan2(centered.x * uniforms.aspect, -centered.y);
            let angle01 = fract(angle / 6.28318530718 + 1.0);
            alpha = 1.0 - smoothstep(uniforms.progress - feather, uniforms.progress + feather, angle01);
        }
        case 12u: { // ZoomThrough
            let p = uniforms.progress;
            let center = vec2<f32>(0.5, 0.5);
            // Dividing the UV offset by the zoom magnifies the scene, so the
            // outgoing shot pushes in (1.0 -> 1.35) while the incoming one
            // settles from a wider framing (0.8 -> 1.0). Clamping keeps every
            // sample inside the source textures at both extremes.
            let zoom_from = mix(1.0, 1.35, p);
            let zoom_to = mix(0.8, 1.0, p);
            let uv_from = clamp(center + (in.uv - center) / zoom_from, vec2<f32>(0.0), vec2<f32>(1.0));
            let uv_to = clamp(center + (in.uv - center) / zoom_to, vec2<f32>(0.0), vec2<f32>(1.0));
            let from_color = textureSampleLevel(from_texture, texture_sampler, uv_from, 0.0);
            let to_color = textureSampleLevel(to_texture, texture_sampler, uv_to, 0.0);
            // Hold the outgoing scene while it zooms, then crossfade over the
            // last 45% so the incoming scene lands on its own zoom.
            let crossfade = smoothstep(uniforms.visibility_boundary, 1.0, p);
            return mix(from_color, to_color, crossfade);
        }
        default: {
            alpha = uniforms.progress;
        }
    }

    let from_color = textureSampleLevel(from_texture, texture_sampler, in.uv, 0.0);
    let to_color = textureSampleLevel(to_texture, texture_sampler, in.uv, 0.0);
    return mix(from_color, to_color, alpha);
}
"#;

impl TransitionCompositor {
    /// Build the transition pipeline, bind-group layout, and sampler on `device`.
    pub fn new(device: &wgpu::Device) -> Result<Self, String> {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Animatix Transition Shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(TRANSITION_SHADER_WGSL)),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Animatix Transition Bind Group Layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Animatix Transition Pipeline Layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Animatix Transition Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Animatix Transition Uniforms"),
            size: std::mem::size_of::<TransitionUniforms>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Animatix Transition Sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Ok(Self {
            pipeline,
            bind_group_layout,
            uniform_buffer,
            sampler,
            bind_group_cache: RefCell::new(None),
        })
    }

    /// Drop old full-frame input views after a resize without rebuilding the pipeline.
    pub fn clear_cached_textures(&self) {
        *self.bind_group_cache.borrow_mut() = None;
    }

    /// Composite two scene textures into the output texture using the given
    /// transition progress, type, and easing.
    pub fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        from_view: &wgpu::TextureView,
        to_view: &wgpu::TextureView,
        output_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        progress: f32,
        transition_id: &str,
        easing: animatix::easing::Easing,
    ) -> Result<(), String> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Animatix Transition Encoder"),
        });
        self.encode(
            device,
            queue,
            &mut encoder,
            from_view,
            to_view,
            output_view,
            [width, height],
            progress,
            transition_id,
            easing,
        );
        queue.submit([encoder.finish()]);
        Ok(())
    }

    pub(crate) fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        from_view: &wgpu::TextureView,
        to_view: &wgpu::TextureView,
        output_view: &wgpu::TextureView,
        [width, height]: [u32; 2],
        progress: f32,
        transition_id: &str,
        easing: animatix::easing::Easing,
    ) {
        let eased_progress = animatix::easing::apply_easing(progress, easing);
        // Keep aspect finite for degenerate surfaces; offscreen already rejects zero sizes.
        let aspect = width as f32 / height.max(1) as f32;
        let uniforms = TransitionUniforms::new(eased_progress, transition_id, aspect);
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        let bind_group = {
            let mut cache = self.bind_group_cache.borrow_mut();
            match cache.as_ref() {
                Some(((cached_from, cached_to), bg))
                    if cached_from == from_view && cached_to == to_view =>
                {
                    bg.clone()
                },
                _ => {
                    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("Animatix Transition Bind Group"),
                        layout: &self.bind_group_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(from_view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(to_view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::Sampler(&self.sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: self.uniform_buffer.as_entire_binding(),
                            },
                        ],
                    });
                    *cache = Some(((from_view.clone(), to_view.clone()), bg.clone()));
                    bg
                },
            }
        };

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Animatix Transition Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });

            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &bind_group, &[]);
            render_pass.draw(0..6, 0..1);
        }
    }
}

/// Labels matched by `shared_id` across the two scenes of a transition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedActorPlan {
    /// `(from_label, to_label)` pairs, ordered by `shared_id` for deterministic matching.
    pub pairs: Vec<(String, String)>,
    /// Labels to suppress in the outgoing scene.
    pub suppressed_from: Vec<String>,
    /// Labels to suppress in the incoming scene.
    pub suppressed_to: Vec<String>,
}

impl SharedActorPlan {
    /// No actors matched, so neither suppression nor an overlay is needed.
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }
}

/// One matched outgoing/incoming item pair drawn in the floating FLIP overlay.
pub struct FlipItem {
    from: SceneItem,
    to: SceneItem,
    text_geometry: Option<(f64, kurbo::Vec2)>,
    fade_through: bool,
    pick_bounds: Option<(kurbo::Rect, kurbo::Rect)>,
}

const FLIP_MIN_OPACITY: f32 = 0.001;

enum FlipPaint {
    Text { incoming: bool, opacity: f32 },
    SharedShape(f32),
    Crossfade { from: f32, to: f32 },
}

impl FlipPaint {
    fn is_visible(&self) -> bool {
        match *self {
            Self::Text { opacity, .. } | Self::SharedShape(opacity) => opacity > FLIP_MIN_OPACITY,
            Self::Crossfade { from, to } => from > FLIP_MIN_OPACITY || to > FLIP_MIN_OPACITY,
        }
    }
}

impl FlipItem {
    pub(crate) fn is_omitted(&self, from: &[&str], to: &[&str]) -> bool {
        from.contains(&self.from.label.as_str()) || to.contains(&self.to.label.as_str())
    }

    fn paint(&self, progress: f32, eased: f32) -> FlipPaint {
        let from = (1.0 - eased) * self.from.opacity;
        let to = eased * self.to.opacity;
        let mix = (from + to).clamp(0.0, 1.0);
        if has_text(&self.from) && has_text(&self.to) {
            // Paint glyphs once. This handoff deliberately crosses zero in the
            // middle and must also disable picking when there is no glyph ink.
            let handoff = if self.fade_through {
                ((progress - 0.5).abs() / 0.15).min(1.0)
            } else {
                1.0
            };
            FlipPaint::Text {
                incoming: progress >= 0.5,
                opacity: mix * handoff,
            }
        } else if shared_shape::same_artwork(&self.from.commands, &self.to.commands) {
            // Two half-opacity copies leave the backdrop visible through a solid shape.
            FlipPaint::SharedShape(mix)
        } else {
            FlipPaint::Crossfade { from, to }
        }
    }
}

/// Match non-empty `shared_id`s at the two local scene times. The plan hides
/// original draws so [`collect_flip_pairs`] can emit one overlay in outgoing paint order.
pub fn plan_shared_actors(
    from_timeline: &Timeline,
    from_time_s: f64,
    to_timeline: &Timeline,
    to_time_s: f64,
) -> SharedActorPlan {
    let from_shared = from_timeline.shared_id_actors(sample_tick_millis(from_time_s));
    let to_shared = to_timeline.shared_id_actors(sample_tick_millis(to_time_s));

    let mut shared_ids: Vec<&String> = from_shared.keys().collect();
    shared_ids.sort();

    let mut plan = SharedActorPlan::default();
    for shared_id in shared_ids {
        let Some(to_label) = to_shared.get(shared_id) else {
            continue;
        };
        let from_label = &from_shared[shared_id];
        plan.pairs.push((from_label.clone(), to_label.clone()));
        plan.suppressed_from.push(from_label.clone());
        plan.suppressed_to.push(to_label.clone());
    }
    plan
}

/// Resolve FLIP pairs to unsuppressed [`SceneItem`]s. Skip evaluation when
/// the plan contains no matches.
pub fn collect_flip_pairs(
    plan: &SharedActorPlan,
    from_timeline: &Timeline,
    from_time_s: f64,
    to_timeline: &Timeline,
    to_time_s: f64,
    dimensions: SceneDimensions,
    debug_options: DebugRenderOptions,
) -> Vec<FlipItem> {
    if plan.is_empty() {
        return Vec::new();
    }
    let from_program = from_timeline.evaluate_program_with_debug(
        from_time_s,
        dimensions,
        debug_options,
        &mut None,
    );
    let to_program =
        to_timeline.evaluate_program_with_debug(to_time_s, dimensions, debug_options, &mut None);

    let mut matches: std::collections::HashMap<_, _> =
        plan.pairs.iter().map(|(from, to)| (from.as_str(), to.as_str())).collect();
    let mut items = Vec::with_capacity(matches.len());
    // Keep the authored stacking order for touching or layered shared parts.
    for from in from_program.items {
        let Some(to_label) = matches.remove(from.label.as_str()) else {
            continue;
        };
        if let Some(to) = to_program.items.iter().find(|item| item.label == to_label) {
            let text_geometry = shared_text::text_geometry(&from, to);
            let fade_through = text_geometry.is_none()
                && to_timeline.shared_text_fade_through(to_label, sample_tick_millis(to_time_s));
            let pick_bounds = if debug_options.compute_hit_regions {
                from_program
                    .precise_bounds
                    .get(&from.label)
                    .copied()
                    .zip(to_program.precise_bounds.get(&to.label).copied())
            } else {
                None
            };
            items.push(FlipItem {
                from,
                to: to.clone(),
                text_geometry,
                fade_through,
                pick_bounds,
            });
        }
    }
    items
}

/// Encode the floating FLIP overlay scene: each pair's transform is linearly
/// interpolated with the eased progress. Shared text paints once using the
/// matching endpoint's commands and the interpolated actor opacity.
pub fn encode_flip_overlay(
    pairs: &[FlipItem],
    progress: f32,
    easing: Easing,
) -> animatix::scene::Scene {
    encode_flip_overlay_observing(
        pairs,
        progress,
        animatix::easing::apply_easing(progress, easing),
        |_, _| {},
    )
}

fn encode_flip_overlay_observing(
    pairs: &[FlipItem],
    progress: f32,
    p_eased: f32,
    mut on_paint: impl FnMut(&FlipItem, &[animatix::scene::Draw]),
) -> animatix::scene::Scene {
    let mut overlay = animatix::scene::Scene::new();
    let p = p_eased as f64;
    for item in pairs {
        let from_coeffs = item.from.transform.as_coeffs();
        let to_coeffs = item.to.transform.as_coeffs();
        let mut coeffs = [0.0; 6];
        for (index, coeff) in coeffs.iter_mut().enumerate() {
            *coeff = (1.0 - p) * from_coeffs[index] + p * to_coeffs[index];
        }
        let transform = kurbo::Affine::new(coeffs);
        let paint = item.paint(progress, p_eased);
        if !paint.is_visible() {
            continue;
        }
        let first_draw = overlay.draws().len();
        match paint {
            FlipPaint::Text { incoming, opacity } => {
                let endpoint = if incoming { &item.to } else { &item.from };
                let transform = item.text_geometry.map_or(transform, |(scale, offset)| {
                    transform
                        * shared_text::interpolate_local(scale, offset, p.clamp(0.0, 1.0), incoming)
                });
                for command in &endpoint.commands {
                    command.execute(&mut overlay, &transform, opacity);
                }
            },
            FlipPaint::SharedShape(opacity) => {
                for command in &item.from.commands {
                    command.execute(&mut overlay, &transform, opacity);
                }
            },
            FlipPaint::Crossfade { from, to } => {
                for (endpoint, opacity) in [(&item.from, from), (&item.to, to)] {
                    if opacity > FLIP_MIN_OPACITY {
                        for command in &endpoint.commands {
                            command.execute(&mut overlay, &transform, opacity);
                        }
                    }
                }
            },
        }
        on_paint(item, &overlay.draws()[first_draw..]);
    }
    overlay
}

fn has_text(item: &SceneItem) -> bool {
    item.commands
        .iter()
        .any(|command| matches!(command, RenderCommand::Text { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `case Nu:` arm in the shader, in source order.
    fn wgsl_switch_cases(shader: &str) -> Vec<u32> {
        shader
            .match_indices("case ")
            .filter_map(|(index, _)| {
                let rest = &shader[index + "case ".len()..];
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                if digits.is_empty() {
                    return None;
                }
                rest[digits.len()..].strip_prefix('u')?.strip_prefix(':')?;
                digits.parse().ok()
            })
            .collect()
    }

    /// Registry-only check (no GPU): every transition id must point at a
    /// real WGSL switch arm, and the arm numbers must be unique and
    /// contiguous from zero. Without this a new registry row would silently
    /// fall through to the shader's default fade.
    #[test]
    fn registry_shader_cases_match_wgsl_switch_arms() {
        use animatix_syntax::transition_registry::REGISTRY;

        let mut registry_cases: Vec<u32> = REGISTRY.iter().map(|def| def.shader_case).collect();
        registry_cases.sort_unstable();
        assert_eq!(
            registry_cases,
            (0..registry_cases.len() as u32).collect::<Vec<_>>(),
            "REGISTRY shader cases must be unique and contiguous from 0"
        );

        let mut shader_cases = wgsl_switch_cases(TRANSITION_SHADER_WGSL);
        shader_cases.sort_unstable();
        assert_eq!(
            shader_cases, registry_cases,
            "every REGISTRY shader_case needs exactly one `case Nu:` arm in TRANSITION_SHADER_WGSL"
        );

        for def in REGISTRY {
            assert!(
                TRANSITION_SHADER_WGSL.contains(&format!("case {}u:", def.shader_case)),
                "transition '{}' has shader_case {} but no matching WGSL arm",
                def.id,
                def.shader_case
            );
        }
    }

    /// The CPU-side uniform must stay byte-compatible with the WGSL struct:
    /// 16 bytes, `aspect` occupying the old padding slot at offset 8.
    #[test]
    fn transition_uniforms_match_wgsl_layout() {
        use std::mem::{offset_of, size_of};

        assert_eq!(size_of::<TransitionUniforms>(), 16);
        assert_eq!(offset_of!(TransitionUniforms, progress), 0);
        assert_eq!(offset_of!(TransitionUniforms, transition_type), 4);
        assert_eq!(offset_of!(TransitionUniforms, aspect), 8);
        assert_eq!(offset_of!(TransitionUniforms, visibility_boundary), 12);
        assert!(TRANSITION_SHADER_WGSL.contains("aspect: f32"));
        assert!(TRANSITION_SHADER_WGSL.contains("visibility_boundary: f32"));

        let uniforms = TransitionUniforms::new(2.0, "iris", f32::NAN);
        assert_eq!(uniforms.progress, 1.0, "progress is clamped to [0, 1]");
        assert_eq!(uniforms.transition_type, 10);
        assert_eq!(uniforms.aspect, 1.0, "invalid aspect falls back to square");
    }

    fn timeline(source: &str) -> Timeline {
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        let ast = ast.expect("AST");
        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        assert!(report.diagnostics.is_empty(), "diagnostics: {:?}", report.diagnostics);
        report.output
    }

    fn dims() -> SceneDimensions {
        SceneDimensions {
            width: 800,
            height: 600,
        }
    }

    #[test]
    fn shared_actor_plan_matches_and_suppresses_both_labels() {
        let from = timeline(
            r#"
#0s
card: Rect, at: (100, 100), size: (50, 50), color: (1, 0, 0, 1), shared_id: "hero"
bystander: Rect, at: (0, 0), size: (10, 10), color: (0, 1, 0, 1)
"#,
        );
        let to = timeline(
            r#"
#0s
card_large: Rect, at: (400, 300), size: (150, 150), color: (1, 0, 0, 1), shared_id: "hero"
"#,
        );

        let plan = plan_shared_actors(&from, 0.0, &to, 0.0);
        assert_eq!(plan.pairs, vec![("card".to_string(), "card_large".to_string())]);
        assert_eq!(plan.suppressed_from, vec!["card".to_string()]);
        assert_eq!(plan.suppressed_to, vec!["card_large".to_string()]);

        let pairs =
            collect_flip_pairs(&plan, &from, 0.0, &to, 0.0, dims(), DebugRenderOptions::default());
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].from.label, "card");
        assert_eq!(pairs[0].to.label, "card_large");
        assert_ne!(pairs[0].from.transform, pairs[0].to.transform);

        let overlay = encode_flip_overlay(&pairs, 0.5, Easing::Linear);
        assert!(!overlay.draws().is_empty(), "mid-transition overlay must draw");
    }

    #[test]
    fn unmatched_or_empty_shared_ids_produce_no_plan() {
        let unsynced = timeline(
            r#"
#0s
a: Rect, at: (0, 0), size: (10, 10), color: (1, 1, 1, 1), shared_id: "only-here"
"#,
        );
        let plain_from = timeline(
            r#"
#0s
a: Rect, at: (0, 0), size: (10, 10), color: (1, 1, 1, 1)
"#,
        );
        let plain_to = timeline(
            r#"
#0s
b: Rect, at: (50, 50), size: (20, 20), color: (1, 1, 1, 1), shared_id: ""
"#,
        );

        for (from, to) in [(&unsynced, &plain_to), (&plain_from, &plain_to)] {
            let plan = plan_shared_actors(from, 0.0, to, 0.0);
            assert!(plan.is_empty());
            assert!(plan.suppressed_from.is_empty());
            assert!(plan.suppressed_to.is_empty());
            assert!(
                collect_flip_pairs(
                    &plan,
                    from,
                    0.0,
                    to,
                    0.0,
                    dims(),
                    DebugRenderOptions::default(),
                )
                .is_empty()
            );
        }
    }

    #[test]
    fn multiple_shared_ids_are_planned_in_deterministic_order() {
        let from = timeline(
            r#"
#0s
z_actor: Rect, at: (0, 0), size: (10, 10), color: (1, 1, 1, 1), shared_id: "z"
a_actor: Rect, at: (0, 50), size: (10, 10), color: (1, 1, 1, 1), shared_id: "a"
"#,
        );
        let to = timeline(
            r#"
#0s
z_next: Rect, at: (100, 0), size: (20, 20), color: (1, 1, 1, 1), shared_id: "z"
a_next: Rect, at: (100, 50), size: (20, 20), color: (1, 1, 1, 1), shared_id: "a"
"#,
        );

        let plan = plan_shared_actors(&from, 0.0, &to, 0.0);
        assert_eq!(
            plan.pairs,
            vec![
                ("a_actor".to_string(), "a_next".to_string()),
                ("z_actor".to_string(), "z_next".to_string()),
            ]
        );
    }
}
