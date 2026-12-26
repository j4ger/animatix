//! Shared WebGPU engine context: initialization, player creation, and GPU drains.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use animatix::timeline::{BuildQuality, SceneDimensions};
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use super::context::{CONTEXT, clear_if_generation, next_generation, with_engine};
use super::{AmxPlayer, EngineContext};

/// 8 MiB cap for `evolve` simulation caching to stay within WASM memory budgets.
const WEB_EVOLVE_CACHE_MAX_BYTES: usize = 8 * 1024 * 1024;

impl AmxPlayer {
    pub(super) fn new(
        canvas: HtmlCanvasElement,
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    ) -> Self {
        Self {
            canvas,
            surface,
            config,
            device_generation: 0,
            webgl: None,
            compositor: None,
            fonts: Vec::new(),
            font_context: None,
            modules: Vec::new(),
            vars: Vec::new(),
            input_values: std::collections::BTreeMap::new(),
            runtime_inputs: animatix::timeline::RuntimeInputs::default(),
            quality: BuildQuality::Draft,
            offscreen: None,
            offscreen_to: None,
            composite: None,
            dims: SceneDimensions::default(),
            duration_s: 0.1,
            target: None,
            videos: Default::default(),
            prepared_video_time: None,
            render_scale: 0.85,
            spatial_quality: 1.,
            dedup: animatix::timeline::frame_signature::FrameDedup::new(),
            render_generation: 0,
            presented_scene: None,
            frame_diagnostics: Vec::new(),
            frames_drawn: 0,
            frames_deduped: 0,
            readback_in_flight: Arc::new(AtomicBool::new(false)),
            evolve_bake_cache: Arc::new(animatix::timeline::EvolveBakeCache::new(
                WEB_EVOLVE_CACHE_MAX_BYTES,
            )),
        }
    }
}

/// Create the shared context if it does not exist yet. Idempotent; the JS
/// shell additionally funnels concurrent first calls through one promise.
async fn ensure_engine() -> Result<(), String> {
    let already = CONTEXT.with(|cell| cell.borrow().is_some());
    if already {
        return Ok(());
    }

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::BROWSER_WEBGPU,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })
        .await
        .map_err(|e| format!("no WebGPU adapter available: {e}"))?;

    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("animatix-web device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::default(),
            ..Default::default()
        })
        .await
        .map_err(|e| format!("failed to request WebGPU device: {e}"))?;
    let generation = next_generation();

    // Surface wgpu's internal validation errors on the JS console — the
    // default handler logs through `log`, which has no subscriber here.
    device.on_uncaptured_error(Arc::new(move |error| {
        web_sys::console::error_1(&format!("wgpu uncaptured error: {error}").into());
    }));
    device.set_device_lost_callback(move |reason, message| {
        web_sys::console::error_1(&format!("wgpu device lost: {reason:?} — {message}").into());
        let reason = format!("{reason:?}");
        clear_if_generation(generation, move || {
            dispatch_backend_lost(generation, &reason, &message);
        });
    });

    let frame_gpu = animatix_render::frame_gpu::FrameGpu::new(&device, &queue);

    CONTEXT.with(|cell| {
        *cell.borrow_mut() = Some(EngineContext {
            _instance: instance,
            _adapter: adapter,
            device,
            queue,
            generation,
            frame_gpu: RefCell::new(frame_gpu),
        });
    });
    Ok(())
}

/// Notify all page players after the shared WebGPU device is invalidated.
fn dispatch_backend_lost(generation: u64, reason: &str, message: &str) {
    use wasm_bindgen::JsCast;

    let global = js_sys::global();
    let Ok(constructor) = js_sys::Reflect::get(&global, &"CustomEvent".into())
        .and_then(|value| value.dyn_into::<js_sys::Function>())
    else {
        return;
    };
    let detail = js_sys::Object::new();
    for (key, value) in [
        ("backend", JsValue::from_str("webgpu")),
        ("generation", JsValue::from_f64(generation as f64)),
        ("reason", JsValue::from_str(reason)),
        ("message", JsValue::from_str(message)),
    ] {
        if let Err(err) = js_sys::Reflect::set(&detail, &JsValue::from_str(key), &value) {
            tracing::warn!(key, ?err, "failed to populate animatixbackendlost event detail");
        }
    }
    let init = js_sys::Object::new();
    if let Err(err) = js_sys::Reflect::set(&init, &"detail".into(), &detail) {
        tracing::warn!(?err, "failed to set animatixbackendlost event init detail");
    }
    let args = js_sys::Array::new();
    args.push(&"animatixbackendlost".into());
    args.push(&init);
    let Ok(event) = js_sys::Reflect::construct(&constructor, &args) else {
        tracing::warn!("failed to construct animatixbackendlost CustomEvent");
        return;
    };
    if let Ok(dispatch) = js_sys::Reflect::get(&global, &"dispatchEvent".into())
        .and_then(|value| value.dyn_into::<js_sys::Function>())
        && let Err(err) = dispatch.call1(&global, &event)
    {
        tracing::warn!(?err, "failed to dispatch animatixbackendlost event");
    }
}

/// Drain submitted GPU work without the readback copy.
async fn await_gpu_drain() -> Result<(), String> {
    let promise = with_engine(|ctx| -> Result<js_sys::Promise, String> {
        let ctx = ctx?;
        Ok(js_sys::Promise::new(
            &mut |resolve: js_sys::Function, _reject: js_sys::Function| {
                ctx.queue.on_submitted_work_done(move || {
                    let _ = resolve.call0(&JsValue::NULL);
                });
            },
        ))
    })?;
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map_err(|e| format!("gpu drain failed: {e:?}"))?;
    Ok(())
}

/// Wait for all submitted GPU work. [`AmxPlayer::debug_bench_frames`] times
/// CPU submission; this drain includes GPU completion without the pixel
/// copy of [`AmxPlayer::debug_readback`].
#[wasm_bindgen]
pub async fn debug_gpu_drain() -> Result<(), JsError> {
    await_gpu_drain().await.map_err(|e| JsError::new(&e))
}

/// Initialize the shared WebGPU adapter, device, and Vello renderer.
///
/// Idempotent; `create_player` also initializes on demand. Pages can await
/// this once before creating multiple embeds.
#[wasm_bindgen]
pub async fn init_engine() -> Result<(), JsError> {
    console_error_panic_hook::set_once();
    ensure_engine().await.map_err(|e| JsError::new(&e))
}

/// Create a player bound to `canvas`, sharing the process-wide engine
/// context. Rejects with a readable message when WebGPU is unavailable — the
/// shell is expected to have feature-detected `navigator.gpu` first.
#[wasm_bindgen]
pub async fn create_player(canvas: HtmlCanvasElement) -> Result<AmxPlayer, JsError> {
    console_error_panic_hook::set_once();
    ensure_engine().await.map_err(|e| JsError::new(&e))?;

    with_engine(|ctx| {
        let ctx = ctx.map_err(|e| JsError::new(&e))?;

        let surface = ctx
            ._instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
            .map_err(|e| JsError::new(&format!("failed to create canvas surface: {e}")))?;

        let capabilities = surface.get_capabilities(&ctx._adapter);
        // Prefer Rgba8Unorm to share the default blit pipeline with offscreen
        // targets. Other supported formats compile their variant on first present.
        let format = capabilities
            .formats
            .iter()
            .find(|f| **f == wgpu::TextureFormat::Rgba8Unorm)
            .or_else(|| capabilities.formats.first())
            .copied()
            .ok_or_else(|| JsError::new("surface reports no supported formats"))?;
        let alpha_mode = capabilities
            .alpha_modes
            .iter()
            .copied()
            .find(|m| *m == wgpu::CompositeAlphaMode::Auto)
            .unwrap_or_else(|| {
                capabilities
                    .alpha_modes
                    .first()
                    .copied()
                    .unwrap_or(wgpu::CompositeAlphaMode::Auto)
            });

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: canvas.width().max(1),
            height: canvas.height().max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&ctx.device, &config);

        let mut player = AmxPlayer::new(canvas, surface, config);
        player.device_generation = ctx.generation;
        Ok(player)
    })
}

/// Create a player using the requested canvas backend. The existing
/// `create_player(canvas)` export remains the WebGPU compatibility entry point.
#[wasm_bindgen]
pub async fn create_player_for_backend(
    canvas: HtmlCanvasElement,
    backend: &str,
) -> Result<AmxPlayer, JsError> {
    match backend {
        "webgpu" => create_player(canvas).await,
        "webgl2" => super::webgl::create_webgl_player(canvas).await,
        _ => Err(JsError::new("backend must be 'webgpu' or 'webgl2'")),
    }
}
