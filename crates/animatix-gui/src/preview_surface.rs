use animatix::composition::Composition;
use animatix::timeline::HitRegion;
use animatix::timeline::effects::FilterBackend;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use animatix_render::frame_gpu::{FrameGpu, SceneRecorder};
use animatix_render::transition::{PreviewHitRegions, TransitionCompositor, TransitionPlan};

pub struct PreviewSurface {
    renderer: FrameGpu,
    render_view: Option<wgpu::TextureView>,
    render_view_b: Option<wgpu::TextureView>,
    composite_view: Option<wgpu::TextureView>,
    sample_source: SampleSource,
    compositor: Option<TransitionCompositor>,
    dimensions: SceneDimensions,
    /// Per-actor world-space hit regions from the last render call.
    hit_regions: PreviewHitRegions,
}

#[derive(Clone, Copy)]
enum SampleSource {
    Render,
    Composite,
}

fn render_scene_into_target(
    renderer: &mut FrameGpu,
    timeline: &Timeline,
    time_s: f64,
    dimensions: SceneDimensions,
    debug_options: DebugRenderOptions,
    target: &wgpu::TextureView,
    suppressed: &[String],
) -> Result<Vec<HitRegion<String>>, String> {
    timeline.set_raster_scale(1.0);
    let mut recorder = SceneRecorder;
    let mut backend: Option<&mut dyn FilterBackend> = Some(&mut recorder);
    let scene = if suppressed.is_empty() {
        timeline.evaluate_with_debug(time_s, dimensions, debug_options, &mut backend)
    } else {
        timeline
            .evaluate_program_with_suppressed(
                time_s,
                dimensions,
                debug_options,
                &mut backend,
                suppressed,
            )
            .scene
    };
    renderer.render_frame_into(&scene, target, kurbo::Affine::IDENTITY)?;
    Ok(timeline.painted_hit_regions())
}

impl PreviewSurface {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self, String> {
        Ok(Self {
            renderer: FrameGpu::new(device, queue),
            render_view: None,
            render_view_b: None,
            composite_view: None,
            sample_source: SampleSource::Render,
            compositor: None,
            dimensions: SceneDimensions {
                width: 0,
                height: 0,
            },
            hit_regions: PreviewHitRegions::default(),
        })
    }

    pub fn dimensions(&self) -> SceneDimensions {
        self.dimensions
    }

    /// Returns the actor hit regions from the last render call.
    #[cfg(test)]
    pub fn hit_regions(&self) -> &PreviewHitRegions {
        &self.hit_regions
    }

    /// Takes ownership of the hit regions, leaving an empty Vec in their place.
    /// This avoids a per-frame `.to_vec()` allocation when transferring data
    /// to the document store cache.
    pub fn take_hit_regions(&mut self) -> PreviewHitRegions {
        std::mem::take(&mut self.hit_regions)
    }

    /// egui expects gamma-encoded texels before its own framebuffer conversion.
    /// Sample the render target's encoded bytes without a hardware sRGB decode.
    pub fn sample_view(&self) -> Option<&wgpu::TextureView> {
        match self.sample_source {
            SampleSource::Render => self.render_view.as_ref(),
            SampleSource::Composite => self.composite_view.as_ref(),
        }
    }

    fn set_sample_source(&mut self, source: SampleSource) {
        self.sample_source = source;
    }

    fn clear_render_target(&mut self) -> Result<(), String> {
        if let Some(render_view) = self.render_view.as_ref() {
            let empty = animatix::scene::Scene::new();
            self.renderer.render_frame_into(&empty, render_view, kurbo::Affine::IDENTITY)?;
        }
        self.set_sample_source(SampleSource::Render);
        Ok(())
    }

    pub fn set_dimensions(&mut self, device: &wgpu::Device, dimensions: SceneDimensions) {
        let max_dim = device.limits().max_texture_dimension_2d.max(1);
        let dimensions = SceneDimensions {
            width: dimensions.width.min(max_dim),
            height: dimensions.height.min(max_dim),
        };
        if dimensions.width == 0 || dimensions.height == 0 || self.dimensions == dimensions {
            return;
        }

        // Primary render target (single scene or "from" scene during transition)
        let render_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix Egui Preview Render Texture"),
            size: wgpu::Extent3d {
                width: dimensions.width,
                height: dimensions.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let render_view = render_texture.create_view(&wgpu::TextureViewDescriptor::default());

        // Secondary render target ("to" scene during transition)
        let render_texture_b = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix Egui Preview Render Texture B"),
            size: wgpu::Extent3d {
                width: dimensions.width,
                height: dimensions.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let render_view_b = render_texture_b.create_view(&wgpu::TextureViewDescriptor::default());

        // Composite output target (transition compositor writes here)
        let composite_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Animatix Egui Preview Composite Texture"),
            size: wgpu::Extent3d {
                width: dimensions.width,
                height: dimensions.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let composite_view = composite_texture.create_view(&wgpu::TextureViewDescriptor::default());

        self.render_view = Some(render_view);
        self.render_view_b = Some(render_view_b);
        self.composite_view = Some(composite_view);
        self.set_sample_source(SampleSource::Render);
        self.dimensions = dimensions;
        if let Some(compositor) = &self.compositor {
            compositor.clear_cached_textures();
        }
    }

    /// Paint a frame already evaluated on the background playback lookahead
    /// worker without re-evaluating the timeline on the UI thread.
    pub fn render_evaluated(
        &mut self,
        frame: animatix::timeline::EvaluatedFrame,
        scene_name: Option<String>,
    ) -> Result<(), String> {
        let render_view = self
            .render_view
            .as_ref()
            .ok_or_else(|| "Preview texture is not initialized".to_string())?;
        self.renderer
            .render_frame_into(&frame.scene, render_view, kurbo::Affine::IDENTITY)?;
        let regions = PreviewHitRegions::from_regions(frame.hit_regions);
        self.hit_regions = match scene_name {
            Some(name) => regions.with_scenes(Some(name), None),
            None => regions,
        };
        self.set_sample_source(SampleSource::Render);
        Ok(())
    }

    pub fn render(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
        debug_options: DebugRenderOptions,
    ) -> Result<(), String> {
        let render_view = self
            .render_view
            .as_ref()
            .ok_or_else(|| "Preview texture is not initialized".to_string())?;
        self.hit_regions = PreviewHitRegions::from_regions(render_scene_into_target(
            &mut self.renderer,
            timeline,
            time_s,
            self.dimensions,
            debug_options,
            render_view,
            &[],
        )?);

        self.set_sample_source(SampleSource::Render);
        Ok(())
    }

    pub fn render_composition(
        &mut self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        composition: &Composition,
        global_time_s: f64,
        debug_options: DebugRenderOptions,
    ) -> Result<(), String> {
        let (scene_name, local_time_s, transition_blend) = composition.evaluate(global_time_s);

        if let Some(blend) = transition_blend {
            let from_scene = composition.scenes.get(&blend.from_scene);
            let to_scene = composition.scenes.get(&blend.to_scene);

            if let (Some(from), Some(to)) = (from_scene, to_scene) {
                from.timeline.set_raster_scale(1.0);
                to.timeline.set_raster_scale(1.0);
                let frame = TransitionPlan::new(
                    (&from.timeline, blend.from_local),
                    (&to.timeline, blend.to_local),
                    self.dimensions,
                    debug_options,
                    blend.progress as f32,
                    &blend.id,
                    blend.easing,
                );

                // Lazy-init compositor
                if self.compositor.is_none() {
                    self.compositor =
                        Some(TransitionCompositor::new(device).map_err(|e| e.to_string())?);
                }
                let compositor = self
                    .compositor
                    .as_ref()
                    .ok_or_else(|| "Compositor not initialized".to_string())?;

                let render_view = self
                    .render_view
                    .as_ref()
                    .ok_or_else(|| "Preview render view is not initialized".to_string())?;
                let render_view_b = self
                    .render_view_b
                    .as_ref()
                    .ok_or_else(|| "Preview render view b is not initialized".to_string())?;
                let composite_view = self
                    .composite_view
                    .as_ref()
                    .ok_or_else(|| "Preview composite view is not initialized".to_string())?;

                let from_hit_regions = render_scene_into_target(
                    &mut self.renderer,
                    &from.timeline,
                    blend.from_local,
                    self.dimensions,
                    debug_options,
                    render_view,
                    frame.suppressed_from(),
                )?;
                let to_hit_regions = render_scene_into_target(
                    &mut self.renderer,
                    &to.timeline,
                    blend.to_local,
                    self.dimensions,
                    debug_options,
                    render_view_b,
                    frame.suppressed_to(),
                )?;
                let (overlay, hit_regions) =
                    frame.overlay_with_hit_regions(from_hit_regions, to_hit_regions);
                self.hit_regions =
                    hit_regions.with_scenes(Some(blend.from_scene), Some(blend.to_scene));
                self.renderer.render_transition(
                    compositor,
                    frame.frame(
                        render_view,
                        render_view_b,
                        composite_view,
                        overlay.as_ref().map(|scene| (scene, kurbo::Affine::IDENTITY)),
                    ),
                    None,
                )?;

                self.set_sample_source(SampleSource::Composite);
            } else {
                self.clear_render_target()?;
                self.hit_regions = PreviewHitRegions::default();
            }
        } else if let Some(scene) = composition.scenes.get(&scene_name) {
            self.render(&scene.timeline, local_time_s, debug_options)?;
            self.hit_regions =
                std::mem::take(&mut self.hit_regions).with_scenes(Some(scene_name), None);
        } else {
            self.clear_render_target()?;
            self.hit_regions = PreviewHitRegions::default();
        }

        Ok(())
    }
}

#[cfg(test)]
#[path = "preview_surface/tests.rs"]
mod tests;
