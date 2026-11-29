//! Frame presentation: evaluate a built document, rasterize it offscreen, and
//! blit the result to the canvas surface.

use animatix::composition::BuildTarget;
use animatix::scene::Scene;
use animatix::timeline::effects::FilterBackend;
use animatix::timeline::frame_signature::FrameSignature;
use animatix::timeline::{DebugRenderOptions, RuntimeInputs, SceneDimensions, Timeline};
pub(super) use animatix_render::frame_gpu::FrameGpu as FrameRenderer;
use animatix_render::transition::{
    TransitionCompositor, collect_flip_pairs, encode_flip_overlay, plan_shared_actors,
};
use serde::Serialize;
use wasm_bindgen::prelude::*;
use wgpu::CurrentSurfaceTexture;

use crate::dto::DiagnosticDto;

use super::context::with_engine;
use super::{AmxPlayer, FrameTarget, MAX_RENDER_SCALE, MIN_RENDER_SCALE, OffscreenTarget};

/// Raster target size for `scale`, rounded to whole pixels and clamped to
/// `MIN_RENDER_SCALE..=MAX_RENDER_SCALE`.
pub(super) fn raster_dims(dims: SceneDimensions, scale: f32) -> (u32, u32) {
    let s = scale.clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE);
    let w = ((dims.width as f32 * s).round() as u32).max(1);
    let h = ((dims.height as f32 * s).round() as u32).max(1);
    (w, h)
}

/// A render error from the evaluated frame, qualified for compositions.
#[derive(Serialize)]
pub(super) struct FrameDiagnostic {
    scene: Option<String>,
    diagnostic: DiagnosticDto,
}

impl FrameDiagnostic {
    pub(super) fn message(&self) -> String {
        let scene = self.scene.as_deref().map_or_else(String::new, |name| format!("{name}: "));
        let subject = self
            .diagnostic
            .subject
            .as_deref()
            .map_or_else(String::new, |subject| format!(" [{subject}]"));
        format!("{scene}{}{subject}", self.diagnostic.message)
    }
}

const MAX_FRAME_DIAGNOSTICS_PER_SCENE: usize = 8;

#[wasm_bindgen]
impl AmxPlayer {
    /// Render errors from the last presented frame, or null on a clean frame.
    /// Skipped frames and diagnostic readbacks do not change this snapshot.
    pub fn frame_diagnostics(&self) -> Result<JsValue, JsError> {
        if self.frame_diagnostics.is_empty() {
            return Ok(JsValue::NULL);
        }
        serde_wasm_bindgen::to_value(&self.frame_diagnostics)
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Render the document at `time_s` into the canvas.
    ///
    /// Returns true if the frame was submitted or matches the last submitted
    /// frame; false if there is no document or the surface skipped this draw.
    pub fn render_frame(&mut self, time_s: f64) -> Result<bool, JsError> {
        if !self.has_document() {
            return Ok(false);
        }
        if !self.has_video_samples(time_s) {
            return Err(JsError::new("prepare video samples before rendering this frame"));
        }
        if let Some(webgl) = self.webgl.clone() {
            let mut frame_gpu = webgl.frame_gpu.borrow_mut();
            return self.render_frame_inner(&webgl.device, &webgl.queue, &mut frame_gpu, time_s);
        }
        with_engine(|ctx| {
            let ctx = ctx.map_err(|error| JsError::new(&error))?;
            if self.device_generation != ctx.generation {
                return Err(JsError::new("WebGPU context generation changed"));
            }
            let mut renderer = ctx.frame_gpu.borrow_mut();
            self.render_frame_inner(&ctx.device, &ctx.queue, &mut renderer, time_s)
        })
    }

    /// Comparable inputs for the frame at `time_s`; see `animatix::timeline::frame_signature`.
    fn frame_signature(
        &self,
        time_s: f64,
        surface_width: u32,
        surface_height: u32,
    ) -> FrameSignature {
        let (raster_width, raster_height) = raster_dims(self.dims, self.render_scale);
        FrameSignature {
            time_bits: time_s.to_bits(),
            scene_width: self.dims.width,
            scene_height: self.dims.height,
            raster_width,
            raster_height,
            surface_width,
            surface_height,
            // One generation tracks both document installs and live input snapshots.
            document_generation: self.render_generation,
            content_epoch: self.target.as_ref().map_or(0, BuildTarget::content_epoch),
            // Unlike the GUI, Web has no debug overlays to track.
            debug_bits: 0,
        }
    }

    fn render_frame_inner(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &mut FrameRenderer,
        time_s: f64,
    ) -> Result<bool, JsError> {
        let width = self.canvas.width().max(1);
        let height = self.canvas.height().max(1);
        if self.config.width != width || self.config.height != height {
            self.dedup.invalidate();
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(device, &self.config);
        }

        // Unchanged frames (e.g. during a loop hold) skip surface acquisition.
        let signature = self.frame_signature(time_s, width, height);
        // Video sampling can distinguish times within a millisecond.
        if self.videos.is_empty() && self.dedup.is_presented(&signature) {
            self.frames_deduped += 1;
            return Ok(true);
        }

        // Vello needs STORAGE_BINDING, unavailable on default canvas configs
        // (requesting it is unverified beyond Chromium). Rasterize offscreen at
        // the current render scale; the presentation blit scales to the canvas.
        let blending = matches!(self.target.as_ref(), Some(BuildTarget::MultiScene(_)));
        // Keep the lazily compiled transition pipeline with the player's targets.
        if blending && self.compositor.is_none() {
            self.compositor =
                Some(TransitionCompositor::new(device).map_err(|e| JsError::new(&e))?);
        }

        // Compare resolved drawing commands across advancing time. Transitions
        // and video have additional inputs outside the vector scene.
        let plain = match self.target.as_ref() {
            Some(BuildTarget::SingleScene(tl)) => Some((tl, time_s, None)),
            Some(BuildTarget::MultiScene(comp)) => {
                let (name, local, blend) = comp.evaluate(time_s);
                comp.scenes
                    .get(&name)
                    .filter(|_| blend.is_none())
                    .map(|sc| (&sc.timeline, local, Some(name)))
            },
            None => None,
        };
        let mut diagnostics = Vec::new();
        let evaluated = if let Some((tl, t, name)) = plain.filter(|_| self.videos.is_empty()) {
            let scene = evaluate_scene(
                tl,
                t,
                self.dims,
                self.render_scale,
                self.spatial_quality,
                &self.runtime_inputs,
                &[],
            )
            .map_err(|e| JsError::new(&e))?;
            collect_diagnostics(&mut diagnostics, tl, name.as_deref());
            Some(scene)
        } else {
            None
        };
        if self.dedup.same_presentation_context(&signature)
            && evaluated
                .as_ref()
                .is_some_and(|scene| self.presented_scene.as_ref() == Some(scene))
        {
            self.frames_deduped += 1;
            // Equal pixels can hide a diagnostic change (e.g. an invisible
            // target's modifier failed). Publish the newly evaluated snapshot.
            self.frame_diagnostics = diagnostics;
            self.dedup.record(signature);
            return Ok(true);
        }

        let frame = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            },
            // Reconfigure after a resize race, then retry next tick. The new
            // swapchain may not contain the image dedup remembers.
            CurrentSurfaceTexture::Outdated => {
                self.surface.configure(device, &self.config);
                self.dedup.invalidate();
                return Ok(false);
            },
            CurrentSurfaceTexture::Lost => {
                self.dedup.invalidate();
                return Ok(false);
            },
            // Timeout/Occluded/Validation: skip this frame; the shell's
            // render loop simply tries again next tick.
            _ => return Ok(false),
        };
        let surface_view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());

        let mut frame_ctx = FrameCtx {
            renderer,
            device,
            queue,
            dims: self.dims,
            scale: self.render_scale,
            spatial_quality: self.spatial_quality,
            compositor: self.compositor.as_ref(),
            target: self.target.as_ref(),
            runtime_inputs: &self.runtime_inputs,
            diagnostics: &mut diagnostics,
            time_s,
        };
        let surface = SurfaceTarget {
            view: &surface_view,
            format: self.config.format,
        };
        let frame_result = if let Some(scene) = &evaluated {
            let primary = ensure_offscreen(
                &mut self.offscreen,
                device,
                "animatix-web offscreen target",
                raster_dims(self.dims, self.render_scale),
                wgpu::TextureUsages::COPY_DST,
            );
            draw_scene(&mut frame_ctx, scene, &primary, Some(surface)).map(|_| ())
        } else {
            render_document_for_surface(
                &mut frame_ctx,
                Targets {
                    primary: &mut self.offscreen,
                    secondary: &mut self.offscreen_to,
                    composite: &mut self.composite,
                },
                surface,
            )
        };

        match frame_result {
            Ok(()) => {
                drop(surface_view);
                queue.present(frame);
                self.presented_scene = evaluated;
                self.frames_drawn += 1;
                self.frame_diagnostics = diagnostics;
                // Only a presented image is safe to dedup against.
                self.dedup.record(signature);
                Ok(true)
            },
            Err(error) => {
                self.dedup.invalidate();
                // Never present an acquired image that was not rendered.
                drop(surface_view);
                Err(JsError::new(&format!("render failed: {error}")))
            },
        }
    }
}

/// Target-independent inputs shared by [`render_document`] and [`render_timeline`].
pub(super) struct FrameCtx<'a> {
    pub(super) renderer: &'a mut FrameRenderer,
    pub(super) device: &'a wgpu::Device,
    pub(super) queue: &'a wgpu::Queue,
    /// Scene dimensions the timeline is evaluated against (layout resolution).
    pub(super) dims: SceneDimensions,
    /// Raster scale applied to the encoded scene, `MIN_RENDER_SCALE..=MAX_RENDER_SCALE`.
    pub(super) scale: f32,
    pub(super) spatial_quality: f32,
    pub(super) compositor: Option<&'a TransitionCompositor>,
    /// The document being drawn, or `None` when nothing is loaded.
    pub(super) target: Option<&'a BuildTarget>,
    /// Current validated scalar overlay; multi-scene documents always carry an
    /// empty snapshot because the Web v1 API rejects their runtime input calls.
    pub(super) runtime_inputs: &'a RuntimeInputs,
    pub(super) diagnostics: &'a mut Vec<FrameDiagnostic>,
    pub(super) time_s: f64,
}

/// Offscreen texture slots for the scene and its transition.
pub(super) struct Targets<'a> {
    /// Outgoing/single scene.
    pub(super) primary: &'a mut Option<OffscreenTarget>,
    /// Incoming scene of a transition.
    pub(super) secondary: &'a mut Option<OffscreenTarget>,
    /// The transition compositor's blended output.
    pub(super) composite: &'a mut Option<OffscreenTarget>,
}

#[derive(Clone, Copy)]
struct SurfaceTarget<'a> {
    view: &'a wgpu::TextureView,
    format: wgpu::TextureFormat,
}

/// One timeline evaluated into one scene target.
struct ScenePass<'a> {
    target: &'a OffscreenTarget,
    timeline: &'a Timeline,
    scene: Option<&'a str>,
    time_s: f64,
    /// Actor labels hidden during a FLIP transition (their shared element is
    /// drawn once in the floating overlay instead).
    suppressed: &'a [String],
}

/// Render into `primary`, or blend `primary` and `secondary` into `composite`.
/// Like GUI preview and export, layout uses `dims`; only rasterization scales.
pub(super) fn render_document(
    ctx: &mut FrameCtx<'_>,
    targets: Targets<'_>,
) -> Result<FrameTarget, String> {
    render_document_inner(ctx, targets, None).map(|(frame, _)| frame)
}

/// Render for the live surface. For plain frames, append the blit to Vello's
/// submission; frames with GPU compositing still blit after rendering.
fn render_document_for_surface(
    ctx: &mut FrameCtx<'_>,
    targets: Targets<'_>,
    surface: SurfaceTarget<'_>,
) -> Result<(), String> {
    let (frame, already_presented) = render_document_inner(ctx, targets, Some(surface))?;
    if !already_presented {
        ctx.renderer.blit(&frame.view, surface.view, surface.format, false);
    }
    Ok(())
}

fn render_document_inner(
    ctx: &mut FrameCtx<'_>,
    targets: Targets<'_>,
    surface: Option<SurfaceTarget<'_>>,
) -> Result<(FrameTarget, bool), String> {
    let scene = raster_dims(ctx.dims, ctx.scale);
    let backend_usage = wgpu::TextureUsages::COPY_DST;
    let from = ensure_offscreen(
        targets.primary,
        ctx.device,
        "animatix-web offscreen target",
        scene,
        backend_usage,
    );

    match ctx.target {
        Some(BuildTarget::MultiScene(composition)) => {
            let (scene_name, local_time_s, blend) = composition.evaluate(ctx.time_s);
            let Some(blend) = blend else {
                let timeline = composition
                    .scenes
                    .get(&scene_name)
                    .map(|scene| &scene.timeline)
                    .ok_or_else(|| format!("composition has no scene named '{scene_name}'"))?;
                let presented = render_timeline(
                    ctx,
                    ScenePass {
                        target: &from,
                        timeline,
                        scene: Some(&scene_name),
                        time_s: local_time_s,
                        suppressed: &[],
                    },
                    surface,
                )?;
                return Ok((from.frame_target(), presented));
            };

            // Hide actors with a shared_id in both scenes; draw each shared
            // element once in a floating FLIP overlay above the blend.
            let to_local = blend.to_local;
            let from_timeline = &composition
                .scenes
                .get(&blend.from_scene)
                .ok_or_else(|| format!("composition has no scene named '{}'", blend.from_scene))?
                .timeline;
            let to_timeline = &composition
                .scenes
                .get(&blend.to_scene)
                .ok_or_else(|| format!("composition has no scene named '{}'", blend.to_scene))?
                .timeline;
            let scale = f64::from(ctx.scale);
            from_timeline.set_raster_scale(scale);
            to_timeline.set_raster_scale(scale);
            from_timeline.set_spatial_quality(f64::from(ctx.spatial_quality));
            to_timeline.set_spatial_quality(f64::from(ctx.spatial_quality));
            let shared = plan_shared_actors(from_timeline, blend.from_local, to_timeline, to_local);
            let flip_items = collect_flip_pairs(
                &shared,
                from_timeline,
                blend.from_local,
                to_timeline,
                to_local,
                ctx.dims,
                DebugRenderOptions::default(),
            );
            let to = ensure_offscreen(
                targets.secondary,
                ctx.device,
                "animatix-web offscreen target (to)",
                scene,
                backend_usage,
            );
            let composite_target = ensure_offscreen(
                targets.composite,
                ctx.device,
                "animatix-web transition target",
                scene,
                backend_usage,
            );
            let compositor =
                ctx.compositor.ok_or_else(|| "transition compositor missing".to_string())?;

            render_timeline(
                ctx,
                ScenePass {
                    target: &from,
                    timeline: from_timeline,
                    scene: Some(&blend.from_scene),
                    time_s: blend.from_local,
                    suppressed: &shared.suppressed_from,
                },
                None,
            )?;
            render_timeline(
                ctx,
                ScenePass {
                    target: &to,
                    timeline: to_timeline,
                    scene: Some(&blend.to_scene),
                    time_s: to_local,
                    suppressed: &shared.suppressed_to,
                },
                None,
            )?;
            compositor.render(
                ctx.device,
                ctx.queue,
                &from.view,
                &to.view,
                &composite_target.view,
                scene.0,
                scene.1,
                blend.progress as f32,
                &blend.id,
                blend.easing,
            )?;

            if !flip_items.is_empty() {
                composite_web_flip_overlay(
                    ctx,
                    &encode_flip_overlay(&flip_items, blend.progress as f32, blend.easing),
                    &from.view,
                    &composite_target.view,
                )?;
            }

            Ok((composite_target.frame_target(), false))
        },
        Some(BuildTarget::SingleScene(timeline)) => {
            let presented = render_timeline(
                ctx,
                ScenePass {
                    target: &from,
                    timeline,
                    scene: None,
                    time_s: ctx.time_s,
                    suppressed: &[],
                },
                surface,
            )?;
            Ok((from.frame_target(), presented))
        },
        None => Err("no document loaded".to_string()),
    }
}

fn composite_web_flip_overlay(
    ctx: &mut FrameCtx<'_>,
    overlay: &Scene,
    from: &wgpu::TextureView,
    composite: &wgpu::TextureView,
) -> Result<(), String> {
    let scale = ctx.scale.clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE);
    {
        ctx.renderer.render_into(overlay, from, kurbo::Affine::scale(scale as f64))?;
        ctx.renderer.over(composite, from, 1.0)
    }
}

/// Evaluate the timeline for the target's raster scale and draw one frame.
fn render_timeline(
    ctx: &mut FrameCtx<'_>,
    pass: ScenePass<'_>,
    surface: Option<SurfaceTarget<'_>>,
) -> Result<bool, String> {
    let ScenePass {
        target,
        timeline,
        scene: scene_name,
        time_s,
        suppressed,
    } = pass;
    let scene = evaluate_scene(
        timeline,
        time_s,
        ctx.dims,
        ctx.scale,
        ctx.spatial_quality,
        ctx.runtime_inputs,
        suppressed,
    )?;
    collect_diagnostics(ctx.diagnostics, timeline, scene_name);
    draw_scene(ctx, &scene, target, surface)
}

fn evaluate_scene(
    timeline: &Timeline,
    time_s: f64,
    dims: SceneDimensions,
    scale: f32,
    quality: f32,
    inputs: &RuntimeInputs,
    suppressed: &[String],
) -> Result<Scene, String> {
    timeline.set_gpu_spatial(true);
    timeline.set_raster_scale(f64::from(scale));
    timeline.set_spatial_quality(f64::from(quality));
    let mut recorder = animatix_render::frame_gpu::SceneRecorder;
    let mut fb: Option<&mut dyn FilterBackend> = Some(&mut recorder);

    // FLIP overlays need the suppressed program. Other frames can take the
    // clone-free presentation path because the Web player already deduplicates.
    let presentation = suppressed.is_empty();
    let scene = if presentation {
        timeline
            .evaluate_for_presentation_with_inputs(time_s, dims, &mut fb, inputs)
            .map_err(|error| error.to_string())?
    } else {
        timeline
            .evaluate_program_with_suppressed(
                time_s,
                dims,
                DebugRenderOptions::default(),
                &mut fb,
                suppressed,
            )
            .scene
    };

    Ok(scene)
}

/// Record while this exact evaluation's diagnostics still belong to the
/// supplied timeline, including when the encoded scene came from a cache.
fn collect_diagnostics(
    diagnostics: &mut Vec<FrameDiagnostic>,
    timeline: &Timeline,
    scene_name: Option<&str>,
) {
    diagnostics.extend(
        timeline
            .runtime_diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.is_error())
            .take(MAX_FRAME_DIAGNOSTICS_PER_SCENE)
            .map(|diagnostic| FrameDiagnostic {
                scene: scene_name.map(str::to_owned),
                diagnostic: DiagnosticDto::from_diagnostic(diagnostic),
            }),
    );
}

fn draw_scene(
    ctx: &mut FrameCtx<'_>,
    scene: &Scene,
    target: &OffscreenTarget,
    surface: Option<SurfaceTarget<'_>>,
) -> Result<bool, String> {
    let scale = ctx.scale.clamp(MIN_RENDER_SCALE, MAX_RENDER_SCALE);
    {
        let transform = kurbo::Affine::scale(f64::from(scale));
        if let Some(surface) = surface {
            ctx.renderer.present_frame(
                scene,
                &target.view,
                surface.view,
                transform,
                surface.format,
            )?;
            Ok(true)
        } else {
            ctx.renderer.render_frame_into(scene, &target.view, transform)?;
            Ok(false)
        }
    }
}

impl OffscreenTarget {
    /// A rendered frame keyed to this target's texture and view.
    fn frame_target(&self) -> FrameTarget {
        FrameTarget {
            texture: self.texture.clone(),
            view: self.view.clone(),
        }
    }
}

/// Offscreen attachment for composition, readback, and the selected raster backend.
fn create_offscreen(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    backend_usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | backend_usage
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

/// Create or resize an offscreen target and hand back the whole handle.
fn ensure_offscreen(
    slot: &mut Option<OffscreenTarget>,
    device: &wgpu::Device,
    label: &str,
    scene: (u32, u32),
    backend_usage: wgpu::TextureUsages,
) -> OffscreenTarget {
    if let Some(existing) = slot {
        if (existing.width, existing.height) == scene
            && existing.texture.usage().contains(backend_usage)
        {
            return existing.clone();
        }
    }
    let (texture, view) = create_offscreen(device, label, scene.0, scene.1, backend_usage);
    let target = OffscreenTarget {
        texture: texture.clone(),
        view: view.clone(),
        width: scene.0,
        height: scene.1,
    };
    *slot = Some(target.clone());
    target
}
