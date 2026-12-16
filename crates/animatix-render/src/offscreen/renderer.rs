use super::*;
use crate::frame_gpu::FrameCommands;

#[derive(Clone, Copy)]
pub(super) enum ReadbackAlpha {
    Opaque,
    MayBePremultiplied,
}

#[cfg(target_os = "linux")]
fn linux_adapter_order(device_type: wgpu::DeviceType) -> u8 {
    match device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn linux_offscreen_prefers_gpus_regardless_of_discovery_order() {
    use wgpu::DeviceType::{Cpu, DiscreteGpu, IntegratedGpu, Other, VirtualGpu};
    let mut adapters = [Cpu, Other, IntegratedGpu, VirtualGpu, DiscreteGpu];
    adapters.sort_by_key(|&kind| linux_adapter_order(kind));
    assert_eq!(adapters, [DiscreteGpu, IntegratedGpu, VirtualGpu, Other, Cpu]);
}

impl OffscreenRenderer {
    /// Create a new offscreen renderer with an automatically-selected GPU adapter.
    pub fn new() -> Result<Self, String> {
        pollster::block_on(Self::new_async(false))
    }

    /// Create an offscreen renderer for final output or render-smoke checks.
    /// Error diagnostics abort the frame before its pixels can be published.
    pub fn new_strict() -> Result<Self, String> {
        pollster::block_on(Self::new_async(true))
    }

    /// Create a driver-free offscreen renderer backed by `wgpu::Backends::NOOP`
    /// and preallocate targets for `width`x`height`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new_noop(width: u32, height: u32) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("Noop offscreen renderer dimensions must be non-zero".into());
        }
        let (device, queue, core) =
            RendererCore::new_noop().map_err(|err| format!("Noop renderer init failed: {err}"))?;
        let mut renderer = Self::from_parts(false, device, queue, core);
        renderer.ensure_targets(SceneDimensions { width, height });
        Ok(renderer)
    }

    fn from_parts(
        strict_frame_errors: bool,
        device: wgpu::Device,
        queue: wgpu::Queue,
        core: RendererCore,
    ) -> Self {
        Self {
            strict_frame_errors,
            device,
            queue,
            core,
            output_texture: None,
            output_view: None,
            readback_texture_gpu: None,
            readback_view_gpu: None,
            readback_buffers: [None, None],
            texture_a: None,
            view_a: None,
            texture_b: None,
            view_b: None,
            fitted_targets: None,
            compositor: None,
            dimensions: SceneDimensions {
                width: 0,
                height: 0,
            },
            bytes_per_row: 0,
            readback_buffer: None,
            readback_slot: 0,
        }
    }

    async fn new_async(strict_frame_errors: bool) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());

        let (device, queue, core) = Self::initialize_renderer(&instance).await?;

        Ok(Self::from_parts(strict_frame_errors, device, queue, core))
    }

    async fn initialize_renderer(
        instance: &wgpu::Instance,
    ) -> Result<(wgpu::Device, wgpu::Queue, RendererCore), String> {
        #[cfg(target_os = "linux")]
        {
            // Try every GPU before software; a discovered device can fail to open in a container.
            let mut adapters = instance.enumerate_adapters(wgpu::Backends::all()).await;
            adapters.sort_by_key(|adapter| linux_adapter_order(adapter.get_info().device_type));
            if !adapters.is_empty() {
                let mut errors = Vec::new();
                for adapter in &adapters {
                    match Self::initialize_adapter(adapter).await {
                        Ok(initialized) => return Ok(initialized),
                        Err(error) => errors.push(error),
                    }
                }
                return Err(errors.join("; "));
            }
        }

        // Keep wgpu's no-adapter diagnostics on Linux and its selection policy elsewhere.
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: None,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|err| format!("Failed to find an appropriate adapter: {err}"))?;
        Self::initialize_adapter(&adapter).await
    }

    async fn initialize_adapter(
        adapter: &wgpu::Adapter,
    ) -> Result<(wgpu::Device, wgpu::Queue, RendererCore), String> {
        let info = adapter.get_info();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Animatix Offscreen Device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: Default::default(),
                ..Default::default()
            })
            .await
            .map_err(|err| format!("Failed to create device on {}: {err}", info.name))?;
        let core = RendererCore::new(&device, &queue)
            .map_err(|err| format!("Renderer init failed on {}: {err}", info.name))?;
        tracing::debug!(name = %info.name, backend = ?info.backend, device_type = ?info.device_type, "selected offscreen adapter");
        Ok((device, queue, core))
    }

    /// Reference to the underlying WGPU device.
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Reference to the underlying WGPU queue.
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Reference to the inner [`RendererCore`].
    pub fn core(&self) -> &RendererCore {
        &self.core
    }

    /// Return the GPU work ledger recorded for the most recent completed frame.
    pub fn last_counters(&self) -> crate::frame_gpu::FrameGpuCounters {
        self.core.last_counters()
    }

    /// Execute the full host-side GPU encoding and submission path for `scene`
    /// without CPU pixel readback, returning the recorded frame counters.
    pub fn dry_run_scene(
        &mut self,
        scene: &animatix::scene::Scene,
        dimensions: SceneDimensions,
    ) -> Result<crate::frame_gpu::FrameGpuCounters, String> {
        self.ensure_targets(dimensions);
        let output_view = self
            .output_view
            .as_ref()
            .ok_or_else(|| "Missing offscreen output view".to_string())?
            .clone();
        self.core
            .frame
            .render_frame_into(scene, &output_view, kurbo::Affine::IDENTITY)?;
        Ok(self.core.last_counters())
    }

    /// Evaluate `timeline` at `time_s` and execute the full host-side GPU
    /// encoding and submission path without CPU pixel readback.
    pub fn dry_run_timeline(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        dimensions: SceneDimensions,
    ) -> Result<crate::frame_gpu::FrameGpuCounters, String> {
        let mapping = CanvasMapping::new(dimensions, dimensions);
        self.prepare_canvas(mapping, false)?;
        timeline.set_raster_scale(mapping.transform.as_coeffs()[0]);
        let debug_options = super::native_depth_options(DebugRenderOptions::default());
        let mut recorder = crate::frame_gpu::SceneRecorder;
        let mut backend: Option<&mut dyn animatix::timeline::effects::FilterBackend> =
            Some(&mut recorder);
        let program = timeline.evaluate_program_with_paint_omissions(
            time_s,
            mapping.logical,
            debug_options,
            &mut backend,
            &[],
            &[],
        );
        super::timeline_render::check_frame_diagnostics(&program, self.strict_frame_errors)?;
        let output_view = self.canvas_views(mapping)?.output.clone();
        self.core
            .frame
            .render_frame_into(&program.scene, &output_view, mapping.transform)?;
        Ok(self.core.last_counters())
    }

    /// Render a single frame of `timeline` at `time_s` with the given dimensions.
    pub fn render_timeline(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        dimensions: SceneDimensions,
    ) -> Result<RenderedFrame, String> {
        self.render_timeline_with_debug(timeline, time_s, dimensions, DebugRenderOptions::default())
    }

    /// Render a single frame of `timeline` at `time_s` with the given dimensions
    /// and debug visualization options.
    pub fn render_timeline_with_debug(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<RenderedFrame, String> {
        // Env-gated timing separates enqueueing from waiting for pixels.
        let t0 = crate::probe::timing_probe();
        let pending = self.begin_frame_with_debug(timeline, time_s, dimensions, debug_options)?;
        let enqueue_ms = crate::probe::probe_ms(t0);
        let frame = self.wait_frame(pending)?;
        if t0.is_some() {
            tracing::debug!(
                "[frame-timing] {}x{} enqueue={:.2}ms wait_for_pixels={:.2}ms",
                dimensions.width,
                dimensions.height,
                enqueue_ms,
                crate::probe::probe_ms(t0) - enqueue_ms,
            );
        }
        Ok(frame)
    }

    /// Render the authored canvas to export pixels, fitting it into the requested output.
    pub fn render_canvas(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        output: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<RenderedFrame, String> {
        let pending = self.begin_canvas_frame(timeline, time_s, output, debug_options)?;
        self.wait_frame(pending)
    }

    /// Queue a fitted export frame and its readback without waiting for the GPU.
    pub fn begin_canvas_frame(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        output: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<PendingFrame, String> {
        let mapping = CanvasMapping::new(timeline.canvas_dimensions(), output);
        self.queue_canvas_frame(timeline, time_s, mapping, debug_options, &[])
            .map(|(pending, _)| pending)
    }

    /// Queue a render and readback without blocking. Submit the next frame before
    /// calling [`Self::wait_frame`] to overlap GPU rendering with CPU encoding:
    ///
    /// ```text
    /// let mut pending = renderer.begin_frame_with_debug(&t, 0.0, dims, opts)?;
    /// for time in rest {
    ///     let next = renderer.begin_frame_with_debug(&t, time, dims, opts)?;
    ///     let frame = renderer.wait_frame(pending)?;   // overlaps with `time`'s GPU work
    ///     encode(frame);
    ///     pending = next;
    /// }
    /// let frame = renderer.wait_frame(pending)?;
    /// ```
    pub fn begin_frame_with_debug(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<PendingFrame, String> {
        let mapping = CanvasMapping::new(dimensions, dimensions);
        self.queue_canvas_frame(timeline, time_s, mapping, debug_options, &[])
            .map(|(pending, _)| pending)
    }

    /// Return rendered pixels and the program's bounds, items, and diagnostics
    /// from the same evaluation, so `animatix audit` compares consistent data.
    pub fn render_timeline_observable(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<(RenderedFrame, animatix::timeline::scene_program::SceneProgram), String> {
        let mapping = CanvasMapping::new(dimensions, dimensions);
        let (pending, program) =
            self.queue_canvas_frame(timeline, time_s, mapping, debug_options, &[])?;
        let frame = self.wait_frame(pending)?;
        Ok((frame, program))
    }

    /// Render a fitted export frame and return the program in logical coordinates.
    pub fn render_canvas_observable(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        output: SceneDimensions,
        debug_options: DebugRenderOptions,
    ) -> Result<(RenderedFrame, animatix::timeline::scene_program::SceneProgram), String> {
        let mapping = CanvasMapping::new(timeline.canvas_dimensions(), output);
        let (pending, program) =
            self.queue_canvas_frame(timeline, time_s, mapping, debug_options, &[])?;
        let frame = self.wait_frame(pending)?;
        Ok((frame, program))
    }

    /// Render the audit counterfactual at the same time without the named primitive draws.
    #[doc(hidden)]
    pub fn render_canvas_omitting_paint(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        output: SceneDimensions,
        omit: &[&str],
    ) -> Result<RenderedFrame, String> {
        let mapping = CanvasMapping::new(timeline.canvas_dimensions(), output);
        let (pending, _) = self.queue_canvas_frame(
            timeline,
            time_s,
            mapping,
            DebugRenderOptions::default(),
            omit,
        )?;
        self.wait_frame(pending)
    }

    /// Queue rendering and readback together and return the evaluated program.
    fn queue_canvas_frame(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        mapping: CanvasMapping,
        debug_options: DebugRenderOptions,
        omit: &[&str],
    ) -> Result<(PendingFrame, animatix::timeline::scene_program::SceneProgram), String> {
        self.prepare_canvas(mapping, false)?;
        timeline.set_raster_scale(mapping.transform.as_coeffs()[0]);

        let debug_options = super::native_depth_options(debug_options);
        let t_eval = crate::probe::timing_probe();
        let mut recorder = crate::frame_gpu::SceneRecorder;
        let mut backend: Option<&mut dyn animatix::timeline::effects::FilterBackend> =
            Some(&mut recorder);
        let program = timeline.evaluate_program_with_paint_omissions(
            time_s,
            mapping.logical,
            debug_options,
            &mut backend,
            &[],
            omit,
        );
        super::timeline_render::check_frame_diagnostics(&program, self.strict_frame_errors)?;
        let probe_eval_ms = crate::probe::probe_ms(t_eval);

        let output_view = self.canvas_views(mapping)?.output.clone();

        let mut commands = self.core.frame.begin_commands();
        let result = self.core.frame.encode_frame(
            &program.scene,
            &output_view,
            mapping.transform,
            peniko::Color::BLACK,
            &mut commands,
        );
        let pending =
            self.submit_canvas_readback(mapping, ReadbackAlpha::Opaque, commands, result)?;
        if t_eval.is_some() {
            tracing::debug!(
                "[frame-phases] evaluate={:.2}ms render_and_queue_copy={:.2}ms",
                probe_eval_ms,
                crate::probe::probe_ms(t_eval) - probe_eval_ms,
            );
        }

        Ok((pending, program))
    }

    /// Queue a copy into the rotating readback buffer. Use [`Self::wait_frame`]
    /// for the result, or [`Self::readback_output`] for a blocking one-shot.
    pub fn begin_readback(&mut self, dimensions: SceneDimensions) -> Result<PendingFrame, String> {
        let mut commands = self.core.frame.begin_commands();
        let encoder = commands.encoder(&self.device);
        let readback = self.encode_readback(dimensions, ReadbackAlpha::MayBePremultiplied, encoder);
        self.submit_readback(dimensions, commands, readback)
    }

    pub(super) fn submit_canvas_readback(
        &mut self,
        mapping: CanvasMapping,
        alpha: ReadbackAlpha,
        mut commands: FrameCommands,
        render_result: Result<(), String>,
    ) -> Result<PendingFrame, String> {
        let readback = render_result.and_then(|()| {
            let encoder = commands.encoder(&self.device);
            self.encode_canvas(mapping, encoder)?;
            self.encode_readback(mapping.output, alpha, encoder)
        });
        self.submit_readback(mapping.output, commands, readback)
    }

    fn encode_readback(
        &mut self,
        dimensions: SceneDimensions,
        alpha: ReadbackAlpha,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<wgpu::Buffer, String> {
        let output_texture = self
            .output_texture
            .as_ref()
            .ok_or_else(|| "Missing offscreen output texture".to_string())?;
        let output_buffer = self.readback_buffers[self.readback_slot]
            .as_ref()
            .ok_or_else(|| "Missing offscreen readback buffer".to_string())?;

        // Single-scene frames clear to opaque black and accumulate with SrcOver.
        // Their premultiplied colors are already valid straight-alpha pixels.
        let output_texture = if matches!(alpha, ReadbackAlpha::MayBePremultiplied) {
            let source = self
                .output_view
                .as_ref()
                .ok_or_else(|| "Missing offscreen output view".to_string())?;
            let target = self
                .readback_view_gpu
                .as_ref()
                .ok_or_else(|| "Missing straight-alpha readback view".to_string())?;
            self.core.frame.encode_blit(
                encoder,
                source,
                target,
                wgpu::TextureFormat::Rgba8Unorm,
                true,
            );
            self.readback_texture_gpu
                .as_ref()
                .ok_or_else(|| "Missing straight-alpha readback texture".to_string())?
        } else {
            output_texture
        };

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: output_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: output_buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.bytes_per_row),
                    rows_per_image: Some(dimensions.height),
                },
            },
            wgpu::Extent3d {
                width: dimensions.width,
                height: dimensions.height,
                depth_or_array_layers: 1,
            },
        );

        Ok(output_buffer.clone())
    }

    fn submit_readback(
        &mut self,
        dimensions: SceneDimensions,
        commands: FrameCommands,
        readback: Result<wgpu::Buffer, String>,
    ) -> Result<PendingFrame, String> {
        let (buffer, submission) = self.core.frame.finish_commands(commands, readback)?;
        self.readback_slot = (self.readback_slot + 1) % self.readback_buffers.len();
        Ok(PendingFrame {
            buffer,
            submission,
            dims: dimensions,
            bytes_per_row: self.bytes_per_row,
        })
    }

    /// Copy pixels to CPU memory after this frame's submission completes.
    /// Later submissions keep running on the GPU.
    pub fn wait_frame(&mut self, pending: PendingFrame) -> Result<RenderedFrame, String> {
        let dimensions = pending.dims;
        let buffer_slice = pending.buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
            tx.send(result).ok();
        });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(pending.submission),
                timeout: None,
            })
            .map_err(|err| format!("Failed to poll GPU device: {err}"))?;
        rx.recv()
            .map_err(|err| format!("Failed to receive mapped frame: {err}"))?
            .map_err(|err| format!("Failed to map preview frame: {err}"))?;

        let data = buffer_slice
            .get_mapped_range()
            .map_err(|err| format!("Failed to map preview frame: {err}"))?;
        // Reuse the readback allocation unless the previous frame is still held.
        let mut rgba = match self.readback_buffer.take() {
            Some(prev) if std::sync::Arc::strong_count(&prev) == 1 => {
                let mut prev = std::sync::Arc::try_unwrap(prev).expect("count checked above");
                prev.clear();
                prev.resize((dimensions.width * dimensions.height * 4) as usize, 0);
                std::sync::Arc::new(prev)
            },
            _ => std::sync::Arc::new(vec![0; (dimensions.width * dimensions.height * 4) as usize]),
        };
        {
            let rgba_mut = std::sync::Arc::make_mut(&mut rgba);
            for y in 0..dimensions.height as usize {
                let src_row = &data[y * pending.bytes_per_row as usize
                    ..y * pending.bytes_per_row as usize + dimensions.width as usize * 4];
                let dst_row = &mut rgba_mut
                    [y * dimensions.width as usize * 4..(y + 1) * dimensions.width as usize * 4];
                dst_row.copy_from_slice(src_row);
            }
        }
        drop(data);
        pending.buffer.unmap();

        // Share the allocation with the returned frame until the next readback.
        self.readback_buffer = Some(std::sync::Arc::clone(&rgba));

        Ok(RenderedFrame {
            width: dimensions.width,
            height: dimensions.height,
            rgba,
        })
    }

    /// Blocking one-shot readback (queue + wait).
    pub fn readback_output(
        &mut self,
        dimensions: SceneDimensions,
    ) -> Result<RenderedFrame, String> {
        let pending = self.begin_readback(dimensions)?;
        self.wait_frame(pending)
    }

    pub(super) fn ensure_targets(&mut self, dimensions: SceneDimensions) {
        if self.dimensions == dimensions
            && self.output_texture.is_some()
            && self.texture_a.is_some()
            && self.texture_b.is_some()
        {
            return;
        }

        self.dimensions = dimensions;
        self.bytes_per_row = (dimensions.width * 4 + 255) & !255;

        let (output_texture, output_view) =
            create_rgba_target(&self.device, dimensions, "Animatix Offscreen Output Texture");
        self.output_texture = Some(output_texture);
        self.output_view = Some(output_view);

        {
            let (readback_texture, readback_view_gpu) = create_rgba_target(
                &self.device,
                dimensions,
                "Animatix Straight Alpha Readback Texture",
            );
            self.readback_texture_gpu = Some(readback_texture);
            self.readback_view_gpu = Some(readback_view_gpu);
        }

        // Alternate slots so one readback can be mapped while the next copy runs.
        for (i, slot) in self.readback_buffers.iter_mut().enumerate() {
            *slot = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                size: (self.bytes_per_row * dimensions.height) as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                label: Some(&format!("Animatix Offscreen Readback Buffer {i}")),
                mapped_at_creation: false,
            }));
        }

        let (texture_a, view_a) =
            create_rgba_target(&self.device, dimensions, "Animatix Offscreen Texture A");
        self.texture_a = Some(texture_a);
        self.view_a = Some(view_a);

        let (texture_b, view_b) =
            create_rgba_target(&self.device, dimensions, "Animatix Offscreen Texture B");
        self.texture_b = Some(texture_b);
        self.view_b = Some(view_b);
    }
}

fn create_rgba_target(
    device: &wgpu::Device,
    dimensions: SceneDimensions,
    label: &str,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        size: wgpu::Extent3d {
            width: dimensions.width,
            height: dimensions.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING,
        label: Some(label),
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}
