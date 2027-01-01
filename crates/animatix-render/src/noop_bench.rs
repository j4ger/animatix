//! Driver-free `wgpu::Backends::NOOP` full-host dry-run harness for
//! deterministic GPU work accounting in headless/GPU-less containers.

use animatix::scene::Scene;
use animatix::timeline::{SceneDimensions, Timeline};

use crate::frame_gpu::{FrameGpuCounters, HardwareProfile};
use crate::offscreen::OffscreenRenderer;

/// Create a driver-free `wgpu::Device` and `wgpu::Queue` using `wgpu::Backends::NOOP`
/// with conservative default limits and empty feature set.
pub fn create_noop_device(label: &str) -> Result<(wgpu::Device, wgpu::Queue), String> {
    pollster::block_on(create_noop_device_async(label))
}

async fn create_noop_device_async(label: &str) -> Result<(wgpu::Device, wgpu::Queue), String> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::NOOP;
    desc.backend_options.noop = wgpu::NoopBackendOptions {
        enable: true,
        limits: Some(wgpu::Limits::default()),
        features: Some(wgpu::Features::empty()),
        ..Default::default()
    };
    let instance = wgpu::Instance::new(desc);
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })
        .await
        .map_err(|err| format!("Failed to obtain wgpu NOOP adapter: {err}"))?;
    adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some(label),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            memory_hints: Default::default(),
            ..Default::default()
        })
        .await
        .map_err(|err| format!("Failed to create wgpu NOOP device: {err}"))
}

/// Full-host dry-run harness backed by `wgpu::Backends::NOOP`.
///
/// Exercises the complete CPU/wgpu encoding, Vello scene preparation, effect
/// planning, retained caching, and spatial face-cache pipeline without requiring
/// a hardware or software GPU driver.
pub struct NoopHarness {
    renderer: OffscreenRenderer,
    dimensions: SceneDimensions,
}

impl NoopHarness {
    /// Initialize a new NOOP dry-run harness for the given target resolution.
    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        let renderer = OffscreenRenderer::new_noop(width, height)?;
        Ok(Self {
            renderer,
            dimensions: SceneDimensions { width, height },
        })
    }

    /// Execute the full host-side GPU path for an already-evaluated [`Scene`].
    pub fn dry_run_scene(&mut self, scene: &Scene) -> Result<FrameGpuCounters, String> {
        self.renderer.dry_run_scene(scene, self.dimensions)
    }

    /// Evaluate `timeline` at `time_s` and execute the full host-side GPU path.
    pub fn dry_run_timeline(
        &mut self,
        timeline: &Timeline,
        time_s: f64,
    ) -> Result<FrameGpuCounters, String> {
        self.renderer.dry_run_timeline(timeline, time_s, self.dimensions)
    }

    /// Evaluate and dry-run a sequence of timestamps, collecting per-frame counters.
    pub fn dry_run_frames(
        &mut self,
        timeline: &Timeline,
        times_s: &[f64],
    ) -> Result<Vec<FrameGpuCounters>, String> {
        let mut out = Vec::with_capacity(times_s.len());
        for &t in times_s {
            out.push(self.dry_run_timeline(timeline, t)?);
        }
        Ok(out)
    }

    /// Counters recorded by the most recent dry-run frame.
    pub fn last_counters(&self) -> FrameGpuCounters {
        self.renderer.last_counters()
    }

    /// Estimated GPU frame time in milliseconds for the most recent dry-run frame.
    pub fn estimate_ms(&self, profile: HardwareProfile) -> f64 {
        profile.estimated_gpu_ms(&self.last_counters())
    }

    /// Immutable reference to the underlying NOOP [`OffscreenRenderer`].
    pub fn renderer(&self) -> &OffscreenRenderer {
        &self.renderer
    }

    /// Mutable reference to the underlying NOOP [`OffscreenRenderer`].
    pub fn renderer_mut(&mut self) -> &mut OffscreenRenderer {
        &mut self.renderer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix::scene::{CompositePlacement, Scene};
    use animatix::timeline::effects::{
        EffectChain, EffectId, EffectInstance, EffectParamValue, EffectParams, EffectRegion,
        PendingBackdrop,
    };
    use kurbo::{Affine, BezPath, Rect, Stroke};
    use peniko::{Color, Fill};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn build_timeline(source: &str) -> Timeline {
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        let ast = ast.expect("test AMX should produce AST");
        Timeline::build_with_diagnostics(&ast, &HashMap::new()).output
    }

    fn blur_chain(radius: f32) -> EffectChain {
        EffectChain {
            instances: vec![EffectInstance {
                id: EffectId::new("Blur"),
                enabled: true,
                params: EffectParams {
                    values: vec![EffectParamValue::F32(radius)],
                },
            }],
            time_ms: 0.0,
            ..Default::default()
        }
    }

    fn pending_backdrop(panel: Rect) -> PendingBackdrop {
        let region = EffectRegion {
            origin: [panel.x0 as f32, panel.y0 as f32],
            size: SceneDimensions {
                width: panel.width() as u32,
                height: panel.height() as u32,
            },
        };
        PendingBackdrop {
            region,
            clip: region,
            chain: blur_chain(6.0),
            alpha: 0.9,
            corner_radius: 12.0,
            masks: Vec::new(),
        }
    }

    #[test]
    fn noop_dry_run_multi_frame_2d_text_filter_backdrop_space3d() {
        let source = r#"
config { canvas_size: (1280, 720) }
#0s
bg: Rect, size: (1280, 720), at: (640, 360), color: (0.06, 0.08, 0.12, 1.0)
title: Text("Animatix Dry-Run"), font_size: 36, at: (320, 120), color: (1.0, 1.0, 1.0, 1.0)
stage: Space3D, at: (640, 360), view: ortho(20deg, 30deg) {
    box3d: Box3D, at: (0, 0, 0), size: (160, 110, 40), color: (0.3, 0.6, 1.0, 1.0) {
        @top {
            badge: Rect, size: (90, 44), color: (1.0, 0.85, 0.3, 1.0)
            face_txt: Text("3D"), font_size: 16, color: (0.05, 0.08, 0.12, 1.0)
        }
    }
}
fx: Filter, bounds: (160, 180, 260, 260) {
    soft: Blur, radius: 6
    hero: Circle, radius: 70, at: (290, 310), color: (0.94, 0.39, 0.31, 1.0)
}
panel: Filter, at: (960, 520), size: (240, 120), corner_radius: 12 {
    BackdropBlur, radius: 8
    card: Rect, size: (220, 100), color: (1.0, 1.0, 1.0, 0.2)
    label: Text("HUD"), font_size: 20, color: (1.0, 1.0, 1.0, 1.0)
}
#1s
stage.view = ortho(65deg, 35deg) [1s]
"#;
        let timeline = build_timeline(source);

        // Two independent harnesses must produce bit-identical counter ledgers.
        let mut h1 = NoopHarness::new(1280, 720).expect("NOOP harness 1");
        let mut h2 = NoopHarness::new(1280, 720).expect("NOOP harness 2");

        let times = [0.0, 1.2, 1.4, 1.6];
        let run1 = h1.dry_run_frames(&timeline, &times).expect("run 1");
        let run2 = h2.dry_run_frames(&timeline, &times).expect("run 2");
        assert_eq!(run1, run2, "NOOP counters must be deterministic across identical runs");

        // Warm-up frame populates pipelines, scratch pool, and 3D face cache.
        let cold = run1[0];
        assert!(cold.queue_submits > 0);
        assert!(cold.vello_passes > 0);
        assert!(cold.vello_pixels > 0);
        assert!(cold.effect_passes > 0);
        assert!(cold.effect_pixels > 0);
        assert!(cold.spatial_passes > 0);
        assert!(cold.spatial_pixels > 0);
        assert!(cold.transient_gpu_objects > 0);

        // Steady-state frames (after warm-up): zero transient GPU allocations and zero face misses.
        let steady = run1[3];
        assert_eq!(
            steady.transient_gpu_objects, 0,
            "steady-state frame should allocate zero transient GPU objects: {steady:?}"
        );
        assert_eq!(
            steady.face_cache_misses, 0,
            "steady-state 3D face artwork should hit cache: {steady:?}"
        );
        assert!(
            steady.face_cache_hits > 0,
            "steady-state 3D face artwork should record cache hits: {steady:?}"
        );

        let dgpu = h1.estimate_ms(HardwareProfile::DesktopDgpu);
        let igpu = h1.estimate_ms(HardwareProfile::LaptopIgpu);
        let mobile = h1.estimate_ms(HardwareProfile::MobileWebGl2);
        assert!(dgpu > 0.0 && dgpu < igpu && igpu < mobile);
    }

    #[test]
    fn noop_multiple_backdrops_share_single_submit() {
        let mut scene = Scene::new();
        scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgb8(20, 30, 50),
            None,
            Rect::new(0.0, 0.0, 640.0, 360.0),
        );
        // Three deferred Backdrops with empty children execute three effect chains
        // back-to-back without an intervening Vello raster pass, so dynamic uniform
        // slot cursors keep them inside a single CommandEncoder and queue.submit().
        scene.push_backdrop(pending_backdrop(Rect::new(40.0, 40.0, 180.0, 140.0)), Scene::new());
        scene.push_backdrop(pending_backdrop(Rect::new(240.0, 40.0, 380.0, 140.0)), Scene::new());
        scene.push_backdrop(pending_backdrop(Rect::new(440.0, 40.0, 580.0, 140.0)), Scene::new());

        let mut harness = NoopHarness::new(640, 360).expect("NOOP harness");
        let _warm = harness.dry_run_scene(&scene).expect("warm-up");
        let steady = harness.dry_run_scene(&scene).expect("steady");

        assert_eq!(
            steady.queue_submits, 1,
            "multiple effect chains should share one queue submit: {steady:?}"
        );
        assert!(steady.effect_passes >= 6);
        assert_eq!(steady.transient_gpu_objects, 0);
    }

    #[test]
    fn noop_nested_effects_do_not_clobber_retained_prefix() {
        let make_scene = |child_x: f64| {
            let mut s = Scene::new();
            s.fill_rect(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(10, 14, 24),
                None,
                Rect::new(0.0, 0.0, 640.0, 360.0),
            );
            // Add enough static rects (> 8 draws) so the prefix is nontrivial and retained.
            for i in 0..12 {
                let x = 20.0 + f64::from(i) * 45.0;
                s.fill_rect(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgb8(90, 140, 220),
                    None,
                    Rect::new(x, 20.0, x + 30.0, 90.0),
                );
            }
            let mut child = Scene::new();
            child.fill_rect(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::WHITE,
                None,
                Rect::new(child_x, 200.0, child_x + 80.0, 260.0),
            );
            s.push_filter(
                child,
                Some(EffectRegion {
                    origin: [child_x as f32, 200.0],
                    size: SceneDimensions {
                        width: 80,
                        height: 60,
                    },
                }),
                blur_chain(4.0),
                1.0,
                CompositePlacement::AfterScene,
            );
            s
        };

        let mut harness = NoopHarness::new(640, 360).expect("NOOP harness");
        let _f0 = harness.dry_run_scene(&make_scene(100.0)).expect("f0");
        let _f1 = harness.dry_run_scene(&make_scene(110.0)).expect("f1");
        let f2 = harness.dry_run_scene(&make_scene(120.0)).expect("f2");
        assert!(
            f2.retained_prefix_hit,
            "nested Filter sub-scene must not clobber top-level retained prefix: {f2:?}"
        );
    }

    #[test]
    fn noop_backdrop_child_roi_reduces_vello_pixels() {
        let make_backdrop_scene = |child_rect: Rect| {
            let mut scene = Scene::new();
            scene.fill_rect(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(24, 32, 48),
                None,
                Rect::new(0.0, 0.0, 1280.0, 720.0),
            );
            let mut children = Scene::new();
            children.fill_rect(Fill::NonZero, Affine::IDENTITY, Color::WHITE, None, child_rect);
            scene.push_backdrop(pending_backdrop(Rect::new(100.0, 100.0, 220.0, 180.0)), children);
            scene
        };

        let small_scene = make_backdrop_scene(Rect::new(104.0, 104.0, 212.0, 172.0));
        let full_scene = make_backdrop_scene(Rect::new(0.0, 0.0, 1280.0, 720.0));

        let mut h_small = NoopHarness::new(1280, 720).expect("NOOP small");
        let mut h_full = NoopHarness::new(1280, 720).expect("NOOP full");

        let c_small = h_small.dry_run_scene(&small_scene).expect("small");
        let c_full = h_full.dry_run_scene(&full_scene).expect("full");

        assert!(
            c_small.vello_pixels < c_full.vello_pixels,
            "ROI-bounded backdrop child ({}) must rasterize fewer pixels than full target ({})",
            c_small.vello_pixels,
            c_full.vello_pixels
        );
        let child_pixels_small = c_small.vello_pixels - 1280 * 720;
        let child_pixels_full = c_full.vello_pixels - 1280 * 720;
        assert!(
            child_pixels_small * 16 < child_pixels_full,
            "expected >16x child scratch pixel reduction: {child_pixels_small} vs {child_pixels_full}"
        );
    }

    #[test]
    fn backdrop_child_roi_matches_full_target_reference_pixels() {
        let Some((device, queue)) =
            pollster::block_on(crate::test_support::create_headless_device("backdrop-roi-parity"))
        else {
            return;
        };
        let (width, height) = (320u32, 240u32);

        let mut clip_path = BezPath::new();
        clip_path.move_to((62.0, 48.0));
        clip_path.line_to((198.0, 48.0));
        clip_path.line_to((198.0, 146.0));
        clip_path.line_to((62.0, 146.0));
        clip_path.close_path();

        let mut children = Scene::new();
        children.push_clip_path(Fill::NonZero, Affine::IDENTITY, Arc::new(clip_path));
        children.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(240, 180, 60, 200),
            None,
            Rect::new(50.0, 40.0, 210.0, 160.0),
        );
        children.stroke_rect(
            &Stroke::new(4.0),
            Affine::IDENTITY,
            Color::from_rgba8(40, 220, 200, 255),
            None,
            Rect::new(74.0, 60.0, 184.0, 132.0),
        );
        children.pop_layer();

        let panel = Rect::new(60.0, 44.0, 200.0, 148.0);
        let bg_rect = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));

        // 1. ROI-bounded Backdrop path (normal FrameGpu execution).
        let mut roi_scene = Scene::new();
        roi_scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgb8(30, 50, 90),
            None,
            bg_rect,
        );
        roi_scene.push_backdrop(pending_backdrop(panel), children.clone());

        // 2. Full-target reference: render Backdrop with empty children, then
        //    render children into a full-target texture and composite via FrameGpu::over.
        let mut base_backdrop_scene = Scene::new();
        base_backdrop_scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgb8(30, 50, 90),
            None,
            bg_rect,
        );
        base_backdrop_scene.push_backdrop(pending_backdrop(panel), Scene::new());

        let mut frame_gpu = crate::frame_gpu::FrameGpu::new(&device, &queue);
        let roi_view = crate::frame_gpu::target(&device, width, height);
        frame_gpu
            .render_frame_into(&roi_scene, &roi_view, Affine::IDENTITY)
            .expect("ROI backdrop render");

        let ref_view = crate::frame_gpu::target(&device, width, height);
        frame_gpu
            .render_frame_into(&base_backdrop_scene, &ref_view, Affine::IDENTITY)
            .expect("ref backdrop base render");
        let full_child_view = crate::frame_gpu::target(&device, width, height);
        frame_gpu
            .render_into(&children, &full_child_view, Affine::IDENTITY)
            .expect("ref full-target child render");
        frame_gpu.over(&ref_view, &full_child_view, 1.0).expect("ref composite over");

        let readback = |view: &wgpu::TextureView| -> Vec<u8> {
            let padded = (width * 4).next_multiple_of(256);
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("backdrop roi parity readback"),
                size: u64::from(padded * height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&Default::default());
            enc.copy_texture_to_buffer(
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
            queue.submit([enc.finish()]);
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
            let mapped = slice.get_mapped_range().unwrap();
            let mut out = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height as usize {
                let row = y * padded as usize;
                out.extend_from_slice(&mapped[row..row + (width * 4) as usize]);
            }
            out
        };

        let roi_px = readback(&roi_view);
        let ref_px = readback(&ref_view);
        let max_delta = roi_px
            .iter()
            .zip(ref_px.iter())
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        assert_eq!(
            max_delta, 0,
            "ROI-bounded Backdrop child scratch must match full-target pixels identically"
        );
    }
}
