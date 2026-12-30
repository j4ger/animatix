use super::readback_ring::AcquiredSlot;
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
        pollster::block_on(Self::new_async(false, false))
    }

    /// Create an offscreen renderer for final output or render-smoke checks.
    /// Error diagnostics abort the frame before its pixels can be published,
    /// and conservative static-frame deduplication is enabled by default.
    pub fn new_strict() -> Result<Self, String> {
        pollster::block_on(Self::new_async(true, true))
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
        let mut renderer = Self::from_parts(false, false, device, queue, core);
        renderer.ensure_targets(SceneDimensions { width, height })?;
        Ok(renderer)
    }

    fn from_parts(
        strict_frame_errors: bool,
        enable_static_dedup: bool,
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
            readback_ring: ReadbackRing::new(DEFAULT_READBACK_RING_SLOTS),
            frame_dedup: FrameDedupCache::new(enable_static_dedup),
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
            readback_pool: Vec::with_capacity(DEFAULT_READBACK_RING_SLOTS + 2),
        }
    }

    async fn new_async(
        strict_frame_errors: bool,
        enable_static_dedup: bool,
    ) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());

        let (device, queue, core) = Self::initialize_renderer(&instance).await?;

        Ok(Self::from_parts(strict_frame_errors, enable_static_dedup, device, queue, core))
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

    /// Configured staging readback ring depth (`1..=4`).
    pub fn readback_ring_slots(&self) -> usize {
        self.readback_ring.capacity()
    }

    /// Configure the staging readback ring depth (clamped to `1..=4`).
    ///
    /// Drains any in-flight GPU work and reallocates staging buffers if targets
    /// have already been initialized.
    pub fn set_readback_ring_slots(&mut self, slots: usize) {
        if self.readback_ring.in_flight_count() > 0 {
            self.drain_readback_ring();
        }
        if self.readback_ring.set_capacity(slots)
            && self.dimensions.width > 0
            && self.dimensions.height > 0
        {
            self.readback_ring
                .ensure_allocated(&self.device, self.dimensions, self.bytes_per_row);
        }
    }

    /// Number of staging ring slots currently occupied by uncompleted readbacks.
    pub fn readback_ring_in_flight(&self) -> usize {
        self.readback_ring.in_flight_count()
    }

    /// Block until all submitted GPU work on the offscreen device finishes.
    pub fn drain_readback_ring(&mut self) {
        self.readback_ring.drain(&self.device);
    }

    /// Whether conservative static-frame deduplication is enabled.
    pub fn static_frame_dedup_enabled(&self) -> bool {
        self.frame_dedup.is_enabled()
    }

    /// Enable or disable conservative static-frame deduplication.
    pub fn set_static_frame_dedup(&mut self, enabled: bool) {
        self.frame_dedup.set_enabled(enabled);
    }

    /// Total number of consecutive static frames short-circuited without GPU work.
    pub fn static_frame_dedup_hits(&self) -> u64 {
        self.frame_dedup.hits()
    }

    /// Clear cached static-frame deduplication state (e.g. on export rollback).
    pub fn reset_static_frame_dedup(&mut self) {
        self.frame_dedup.reset();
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
        self.frame_dedup.mark_ineligible();
        let mapping = CanvasMapping::new(dimensions, dimensions);
        self.prepare_canvas(mapping, false)?;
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
        self.frame_dedup.mark_ineligible();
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

    /// Queue a render and readback without blocking. Submit subsequent frames
    /// before calling [`Self::wait_frame`] (up to [`Self::readback_ring_slots`]
    /// in flight) to overlap GPU rendering and readback with CPU encoding:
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

        let pending =
            self.submit_canvas_scene_with_mapping(&program.scene, mapping, t_eval, probe_eval_ms)?;
        Ok((pending, program))
    }

    /// Whether runtime frame diagnostics fail the frame during export.
    pub fn strict_frame_errors(&self) -> bool {
        self.strict_frame_errors
    }

    /// Evaluate a single export frame on a CPU producer thread without touching
    /// GPU resources. Produces the encoded `Scene` and logical canvas size to
    /// pass into [`Self::begin_canvas_scene`].
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn evaluate_canvas_scene(
        timeline: &Timeline,
        time_s: f64,
        output: SceneDimensions,
        debug_options: DebugRenderOptions,
        strict_frame_errors: bool,
    ) -> Result<(animatix::scene::Scene, SceneDimensions), String> {
        let logical = timeline.canvas_dimensions();
        let mapping = CanvasMapping::new(logical, output);
        timeline.set_raster_scale(mapping.transform.as_coeffs()[0]);
        let debug_options = super::native_depth_options(debug_options);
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
        super::timeline_render::check_frame_diagnostics(&program, strict_frame_errors)?;
        Ok((program.scene, logical))
    }

    /// Queue GPU encoding and readback for a pre-evaluated [`animatix::scene::Scene`]
    /// produced by a background CPU stage, preserving static-frame deduplication.
    pub fn begin_canvas_scene(
        &mut self,
        scene: &animatix::scene::Scene,
        logical: SceneDimensions,
        output: SceneDimensions,
    ) -> Result<PendingFrame, String> {
        self.begin_canvas_scene_with_transparency(scene, logical, output, false)
    }

    /// Like [`Self::begin_canvas_scene`], clearing to transparent and running the
    /// GPU premultiplied-to-straight alpha unpremultiply pass when `transparent` is true.
    pub fn begin_canvas_scene_with_transparency(
        &mut self,
        scene: &animatix::scene::Scene,
        logical: SceneDimensions,
        output: SceneDimensions,
        transparent: bool,
    ) -> Result<PendingFrame, String> {
        let mapping = CanvasMapping::new(logical, output);
        self.prepare_canvas(mapping, false)?;
        let t_render = crate::probe::timing_probe();
        self.submit_canvas_scene_with_mapping_and_transparency(
            scene,
            mapping,
            t_render,
            0.0,
            transparent,
        )
    }

    fn submit_canvas_scene_with_mapping(
        &mut self,
        scene: &animatix::scene::Scene,
        mapping: CanvasMapping,
        t_eval: Option<std::time::Instant>,
        probe_eval_ms: f64,
    ) -> Result<PendingFrame, String> {
        self.submit_canvas_scene_with_mapping_and_transparency(
            scene,
            mapping,
            t_eval,
            probe_eval_ms,
            false,
        )
    }

    fn submit_canvas_scene_with_mapping_and_transparency(
        &mut self,
        scene: &animatix::scene::Scene,
        mapping: CanvasMapping,
        t_eval: Option<std::time::Instant>,
        probe_eval_ms: f64,
        transparent: bool,
    ) -> Result<PendingFrame, String> {
        let dedup_decision = self.frame_dedup.check(mapping, scene, transparent);
        if let Some(render_id) = dedup_decision.hit_render_id() {
            if t_eval.is_some() {
                tracing::debug!(
                    "[frame-phases] evaluate={:.2}ms static_dedup_hit=true",
                    probe_eval_ms,
                );
            }
            return Ok(PendingFrame::reused(render_id));
        }

        let output_view = self.canvas_views(mapping)?.output.clone();
        let clear_color = if transparent {
            peniko::Color::TRANSPARENT
        } else {
            peniko::Color::BLACK
        };
        let alpha = if transparent {
            ReadbackAlpha::MayBePremultiplied
        } else {
            ReadbackAlpha::Opaque
        };

        let mut commands = self.core.frame.begin_commands();
        let result = self.core.frame.encode_frame(
            scene,
            &output_view,
            mapping.transform,
            clear_color,
            &mut commands,
        );
        let pending = match self.submit_canvas_readback_with_render_id(
            mapping,
            transparent,
            alpha,
            commands,
            result,
            dedup_decision.pending_render_id(),
        ) {
            Ok(pending) => {
                self.frame_dedup.commit_submitted(dedup_decision, mapping, scene, transparent);
                pending
            },
            Err(err) => {
                self.frame_dedup.mark_ineligible();
                return Err(err);
            },
        };
        if t_eval.is_some() {
            tracing::debug!(
                "[frame-phases] evaluate={:.2}ms render_and_queue_copy={:.2}ms",
                probe_eval_ms,
                crate::probe::probe_ms(t_eval) - probe_eval_ms,
            );
        }

        Ok(pending)
    }

    /// Queue a copy into the rotating readback ring. Use [`Self::wait_frame`]
    /// for the result, or [`Self::readback_output`] for a blocking one-shot.
    pub fn begin_readback(&mut self, dimensions: SceneDimensions) -> Result<PendingFrame, String> {
        self.frame_dedup.mark_ineligible();
        let acquired = self.readback_ring.acquire()?;
        let mut commands = self.core.frame.begin_commands();
        let encoder = commands.encoder(&self.device);
        let readback = self.encode_readback(
            dimensions,
            ReadbackAlpha::MayBePremultiplied,
            acquired.buffer(),
            encoder,
        );
        self.submit_readback(dimensions, commands, acquired, readback, None)
    }

    pub(super) fn submit_canvas_readback(
        &mut self,
        mapping: CanvasMapping,
        transparent: bool,
        alpha: ReadbackAlpha,
        commands: FrameCommands,
        render_result: Result<(), String>,
    ) -> Result<PendingFrame, String> {
        self.submit_canvas_readback_with_render_id(
            mapping,
            transparent,
            alpha,
            commands,
            render_result,
            None,
        )
    }

    fn submit_canvas_readback_with_render_id(
        &mut self,
        mapping: CanvasMapping,
        transparent: bool,
        alpha: ReadbackAlpha,
        mut commands: FrameCommands,
        render_result: Result<(), String>,
        render_id: Option<u64>,
    ) -> Result<PendingFrame, String> {
        let acquired = self.readback_ring.acquire()?;
        let readback = render_result.and_then(|()| {
            let encoder = commands.encoder(&self.device);
            self.encode_canvas(mapping, transparent, encoder)?;
            self.encode_readback(mapping.output, alpha, acquired.buffer(), encoder)
        });
        self.submit_readback(mapping.output, commands, acquired, readback, render_id)
    }

    fn encode_readback(
        &mut self,
        dimensions: SceneDimensions,
        alpha: ReadbackAlpha,
        output_buffer: &wgpu::Buffer,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(), String> {
        let output_texture = self
            .output_texture
            .as_ref()
            .ok_or_else(|| "Missing offscreen output texture".to_string())?;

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

        Ok(())
    }

    fn submit_readback(
        &mut self,
        dimensions: SceneDimensions,
        commands: FrameCommands,
        acquired: AcquiredSlot,
        readback: Result<(), String>,
        render_id: Option<u64>,
    ) -> Result<PendingFrame, String> {
        // If `readback` or submission fails, `acquired` drops and releases its slot.
        let ((), submission) = self.core.frame.finish_commands(commands, readback)?;
        let pending_gpu = self.readback_ring.commit(
            acquired,
            submission,
            &self.device,
            dimensions,
            self.bytes_per_row,
        );
        Ok(PendingFrame::gpu(pending_gpu, render_id))
    }

    /// Copy pixels to CPU memory after this frame's submission completes, or
    /// resolve a short-circuited static hold frame via `Arc::clone`.
    /// Later submissions keep running on the GPU.
    pub fn wait_frame(&mut self, pending: PendingFrame) -> Result<RenderedFrame, String> {
        match pending.kind {
            PendingFrameKind::Gpu {
                readback,
                render_id,
            } => {
                let max_pool_slots = self.readback_ring.capacity() + 2;
                let frame =
                    readback.complete(&self.device, &mut self.readback_pool, max_pool_slots)?;
                if let Some(id) = render_id {
                    self.frame_dedup.record_completed(id, frame.clone());
                }
                Ok(frame)
            },
            PendingFrameKind::Reused { render_id, .. } => {
                self.frame_dedup.get_completed(render_id).ok_or_else(|| {
                    format!(
                        "Cached static frame for render_id {render_id} is unavailable \
                         (preceding GPU readback failed or was dropped)"
                    )
                })
            },
        }
    }

    /// Blocking one-shot readback (queue + wait).
    pub fn readback_output(
        &mut self,
        dimensions: SceneDimensions,
    ) -> Result<RenderedFrame, String> {
        let pending = self.begin_readback(dimensions)?;
        self.wait_frame(pending)
    }

    pub(super) fn ensure_targets(&mut self, dimensions: SceneDimensions) -> Result<(), String> {
        if dimensions.width == 0 || dimensions.height == 0 {
            return Err("offscreen target dimensions must be greater than zero".to_string());
        }
        let limits = self.device.limits();
        let max_dim = limits.max_texture_dimension_2d.min(u32::from(u16::MAX));
        if dimensions.width > max_dim || dimensions.height > max_dim {
            return Err(format!(
                "offscreen target {}x{} exceeds device texture limit (1..={max_dim})",
                dimensions.width, dimensions.height
            ));
        }
        let bytes_per_row = u64::from(dimensions.width)
            .checked_mul(4)
            .and_then(|b| b.checked_next_multiple_of(256))
            .and_then(|b| u32::try_from(b).ok())
            .ok_or_else(|| "dimensions exceed u32 aligned row stride".to_string())?;
        let buffer_size = u64::from(bytes_per_row)
            .checked_mul(u64::from(dimensions.height))
            .ok_or_else(|| "dimensions overflow readback buffer size".to_string())?;
        if buffer_size > limits.max_buffer_size {
            return Err(format!(
                "offscreen target {}x{} readback buffer ({buffer_size} bytes) exceeds device max_buffer_size ({})",
                dimensions.width, dimensions.height, limits.max_buffer_size
            ));
        }
        if self.dimensions == dimensions
            && self.output_texture.is_some()
            && self.texture_a.is_some()
            && self.texture_b.is_some()
            && self.readback_ring.matches(dimensions, bytes_per_row)
        {
            return Ok(());
        }

        if self.readback_ring.in_flight_count() > 0 {
            self.drain_readback_ring();
        }

        self.dimensions = dimensions;
        self.bytes_per_row = bytes_per_row;
        self.readback_pool.clear();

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

        self.readback_ring
            .ensure_allocated(&self.device, dimensions, self.bytes_per_row);

        let (texture_a, view_a) =
            create_rgba_target(&self.device, dimensions, "Animatix Offscreen Texture A");
        self.texture_a = Some(texture_a);
        self.view_a = Some(view_a);

        let (texture_b, view_b) =
            create_rgba_target(&self.device, dimensions, "Animatix Offscreen Texture B");
        self.texture_b = Some(texture_b);
        self.view_b = Some(view_b);
        Ok(())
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod dimension_guard_tests {
    use super::*;

    #[test]
    fn ensure_targets_rejects_zero_oversized_texture_and_oversized_readback_buffer() {
        let mut renderer = OffscreenRenderer::new_noop(64, 64).expect("init noop renderer");
        assert!(
            renderer
                .ensure_targets(SceneDimensions {
                    width: 0,
                    height: 64
                })
                .is_err()
        );
        assert!(
            renderer
                .ensure_targets(SceneDimensions {
                    width: 64,
                    height: 0
                })
                .is_err()
        );
        assert!(
            renderer
                .ensure_targets(SceneDimensions {
                    width: u32::from(u16::MAX) + 1,
                    height: 64,
                })
                .is_err()
        );
        let limits = renderer.device.limits();
        let max_dim = limits.max_texture_dimension_2d.min(u32::from(u16::MAX));
        let max_bytes = u64::from(max_dim) * 4 * u64::from(max_dim);
        if max_bytes > limits.max_buffer_size {
            assert!(
                renderer
                    .ensure_targets(SceneDimensions {
                        width: max_dim,
                        height: max_dim,
                    })
                    .is_err()
            );
        }
    }
}
