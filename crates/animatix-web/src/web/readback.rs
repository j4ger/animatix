//! GPU pixel readback diagnostics: text summaries and raw RGBA frames.

use std::sync::{Arc, Mutex};

use animatix::timeline::SceneDimensions;
use animatix_render::transition::TransitionCompositor;
use wasm_bindgen::prelude::*;

use crate::readback_core::{
    ReadbackFlightGuard, compact_rgba, format_readback_error, summarize_pixels,
    validate_readback_geometry, validate_readback_time,
};

use super::context::try_with_engine;
use super::frame::{FrameCtx, FrameRenderer, Targets, render_document};
use super::{AmxPlayer, OffscreenTarget};

/// Buffer and geometry owned by the map callback.
struct ReadbackSetup {
    buffer: wgpu::Buffer,
    width: u32,
    height: u32,
    bytes_per_row: u32,
    /// Wgpu-core GL needs polling to process a pending map. BrowserWebGPU
    /// completes map callbacks through its native promise queue instead.
    poll_device: Option<wgpu::Device>,
}

#[derive(Clone, Copy)]
enum ReadbackKind {
    Summary,
    Rgba,
}

enum ReadbackValue {
    Summary(String),
    Rgba {
        width: u32,
        height: u32,
        bytes: Vec<u8>,
    },
}

struct ReadbackCompletion {
    callback: js_sys::Function,
    guard: ReadbackFlightGuard,
}

const GL_MAP_POLL_INTERVAL_MS: i32 = 16;
const GL_MAP_MAX_POLL_ATTEMPTS: u32 = 300;

fn lock_completion(
    slot: &Mutex<Option<ReadbackCompletion>>,
) -> std::sync::MutexGuard<'_, Option<ReadbackCompletion>> {
    slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn is_pending(slot: &Mutex<Option<ReadbackCompletion>>) -> bool {
    lock_completion(slot).is_some()
}

fn readback_impl(player: &mut AmxPlayer, time_s: f64) -> Result<ReadbackSetup, String> {
    validate_readback_time(time_s)?;
    let dims = player.dims;
    if player.target.is_none() {
        return Err("no document loaded".to_string());
    }
    if !player.has_video_samples(time_s) {
        return Err("prepare video samples before reading back this frame".to_string());
    }
    if let Some(webgl) = player.webgl.clone() {
        let mut frame_gpu = webgl
            .frame_gpu
            .try_borrow_mut()
            .map_err(|_| "WebGL2 renderer is busy".to_string())?;
        return readback_with(
            player,
            &webgl.device,
            &webgl.queue,
            Some(webgl.device.clone()),
            &mut frame_gpu,
            time_s,
            dims,
        );
    }
    try_with_engine(|ctx| {
        let ctx = ctx?;
        if player.device_generation != ctx.generation {
            return Err("WebGPU context generation changed".to_string());
        }
        let mut renderer = ctx
            .frame_gpu
            .try_borrow_mut()
            .map_err(|_| "WebGPU renderer is busy".to_string())?;
        readback_with(player, &ctx.device, &ctx.queue, None, &mut renderer, time_s, dims)
    })
}

#[wasm_bindgen]
impl AmxPlayer {
    /// Diagnostic: render the current document into an offscreen texture and
    /// read the pixels back through a GPU buffer (no compositor involved).
    /// `on_result` receives a JSON string
    /// `{ avg: [r, g, b], distinct: N, samples: N, width, height }`.
    ///
    /// A failed frame returns a JSON string containing `{ error }`.
    ///
    /// WebGPU completes mapping through its browser callback queue. The
    /// WebGL2 path polls cooperatively on timers and reports a bounded failure.
    pub fn debug_readback(&mut self, time_s: f64, on_result: js_sys::Function) {
        start_readback(self, time_s, ReadbackKind::Summary, on_result);
    }

    /// Offscreen pixels from the same probe as [`Self::debug_readback`].
    /// `on_result` receives `{ width, height, bytes }`; `bytes` is a
    /// `Uint8Array` of tightly packed RGBA rows for `ImageData`.
    pub fn debug_readback_rgba(&mut self, time_s: f64, on_result: js_sys::Function) {
        start_readback(self, time_s, ReadbackKind::Rgba, on_result);
    }
}

fn start_readback(
    player: &mut AmxPlayer,
    time_s: f64,
    kind: ReadbackKind,
    on_result: js_sys::Function,
) {
    let Some(guard) = ReadbackFlightGuard::try_acquire(&player.readback_in_flight) else {
        defer_readback_error(on_result, None, "readback already in progress".to_string());
        return;
    };

    let setup = match readback_impl(player, time_s) {
        Ok(setup) => setup,
        Err(error) => {
            defer_readback_error(on_result, Some(guard), error);
            return;
        },
    };

    let poll_device = setup.poll_device.clone();
    let buffer = setup.buffer.clone();
    let map_target = setup.buffer.clone();
    let completion = Arc::new(Mutex::new(Some(ReadbackCompletion {
        callback: on_result,
        guard,
    })));
    let map_completion = Arc::clone(&completion);
    let map_buffer = buffer.clone();

    map_target.slice(..).map_async(wgpu::MapMode::Read, move |mapped| {
        if !is_pending(&map_completion) {
            if mapped.is_ok() {
                map_buffer.unmap();
            }
            map_buffer.destroy();
            return;
        }
        let value = match mapped {
            Ok(()) => {
                let slice = map_buffer.slice(..);
                let result = match slice.get_mapped_range() {
                    Ok(data) => {
                        let parsed = match kind {
                            ReadbackKind::Summary => summarize_pixels(
                                &data,
                                setup.width,
                                setup.height,
                                setup.bytes_per_row,
                            )
                            .map(ReadbackValue::Summary),
                            ReadbackKind::Rgba => {
                                compact_rgba(&data, setup.width, setup.height, setup.bytes_per_row)
                                    .map(|bytes| ReadbackValue::Rgba {
                                        width: setup.width,
                                        height: setup.height,
                                        bytes,
                                    })
                            },
                        };
                        drop(data);
                        parsed
                    },
                    Err(error) => Err(format!("map range failed: {error}")),
                };
                map_buffer.unmap();
                result
            },
            Err(error) => Err(format!("map failed: {error}")),
        };
        map_buffer.destroy();

        let Some(taken) = lock_completion(&map_completion).take() else {
            return;
        };
        match value {
            Ok(value) => defer_readback_value(taken.callback, taken.guard, value),
            Err(error) => defer_readback_error(taken.callback, Some(taken.guard), error),
        }
    });

    if let Some(device) = poll_device {
        wasm_bindgen_futures::spawn_local(poll_gl_readback(device, buffer, completion));
    }
}

/// WebGPU dispatches map callbacks through its JS promise. The GL backend is
/// wgpu-core, so poll it asynchronously on timers until mapping completes or
/// the bounded diagnostic wait fails.
async fn poll_gl_readback(
    device: wgpu::Device,
    buffer: wgpu::Buffer,
    completion: Arc<Mutex<Option<ReadbackCompletion>>>,
) {
    for _ in 0..GL_MAP_MAX_POLL_ATTEMPTS {
        if !is_pending(&completion) {
            return;
        }
        if let Err(error) = sleep_ms(GL_MAP_POLL_INTERVAL_MS).await {
            fail_gl_readback(&completion, &buffer, error);
            return;
        }
        if !is_pending(&completion) {
            return;
        }
        if let Err(error) = device.poll(wgpu::PollType::Poll) {
            fail_gl_readback(
                &completion,
                &buffer,
                format!("WebGL2 readback polling failed: {error}"),
            );
            return;
        }
    }
    fail_gl_readback(&completion, &buffer, "WebGL2 readback mapping timed out".to_string());
}

async fn sleep_ms(ms: i32) -> Result<(), String> {
    let window = web_sys::window().ok_or_else(|| {
        "WebGL2 readback requires a Window timer to complete buffer mapping".to_string()
    })?;
    let mut schedule_error: Option<String> = None;
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Err(error) =
            window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms)
        {
            schedule_error = Some(format!("failed to schedule WebGL2 readback polling: {error:?}"));
        }
    });
    if let Some(error) = schedule_error {
        return Err(error);
    }
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map(|_| ())
        .map_err(|error| format!("WebGL2 readback timer failed: {error:?}"))
}

fn fail_gl_readback(
    completion: &Arc<Mutex<Option<ReadbackCompletion>>>,
    buffer: &wgpu::Buffer,
    message: String,
) {
    let Some(taken) = lock_completion(completion).take() else {
        return;
    };
    // Mapping did not succeed, so do not call unmap(); destroy the staging buffer.
    buffer.destroy();
    defer_readback_error(taken.callback, Some(taken.guard), message);
}

fn invoke_readback_callback(callback: &js_sys::Function, arg: &JsValue) {
    if let Err(err) = callback.call1(&JsValue::NULL, arg) {
        web_sys::console::warn_2(&JsValue::from_str("amx-player: readback callback threw:"), &err);
    }
}

fn set_js_field(target: &js_sys::Object, key: &str, value: &JsValue) {
    if let Err(err) = js_sys::Reflect::set(target, &JsValue::from_str(key), value) {
        web_sys::console::warn_2(
            &JsValue::from_str(&format!("amx-player: failed to set readback field '{key}':")),
            &err,
        );
    }
}

fn defer_readback_error(
    callback: js_sys::Function,
    guard: Option<ReadbackFlightGuard>,
    error: String,
) {
    wasm_bindgen_futures::spawn_local(async move {
        // Release the in-flight guard before invoking JS so chained readbacks work.
        drop(guard);
        let payload = format_readback_error(&error);
        invoke_readback_callback(&callback, &JsValue::from_str(&payload));
    });
}

fn defer_readback_value(
    callback: js_sys::Function,
    guard: ReadbackFlightGuard,
    value: ReadbackValue,
) {
    wasm_bindgen_futures::spawn_local(async move {
        // Release the in-flight guard before invoking JS so chained readbacks work.
        drop(guard);
        match value {
            ReadbackValue::Summary(summary) => {
                invoke_readback_callback(&callback, &JsValue::from_str(&summary));
            },
            ReadbackValue::Rgba {
                width,
                height,
                bytes,
            } => {
                let out = js_sys::Object::new();
                set_js_field(&out, "width", &width.into());
                set_js_field(&out, "height", &height.into());
                set_js_field(&out, "bytes", &js_sys::Uint8Array::from(bytes.as_slice()));
                invoke_readback_callback(&callback, &out);
            },
        }
    });
}

/// Offscreen twin of [`render_document`], including the transition blend.
fn readback_with(
    player: &mut AmxPlayer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    poll_device: Option<wgpu::Device>,
    renderer: &mut FrameRenderer,
    time_s: f64,
    dims: SceneDimensions,
) -> Result<ReadbackSetup, String> {
    let geometry = validate_readback_geometry(dims.width, dims.height)?;

    // Keep the player's presentation slots untouched.
    let mut primary: Option<OffscreenTarget> = None;
    let mut secondary: Option<OffscreenTarget> = None;
    let mut composite: Option<OffscreenTarget> = None;
    if player.compositor.is_none() {
        player.compositor = Some(TransitionCompositor::new(device)?);
    }

    let AmxPlayer {
        target,
        runtime_inputs,
        ..
    } = player;
    // Use scene resolution so baselines stay comparable at any playback scale.
    let mut diagnostics = Vec::new();
    let texture = render_document(
        &mut FrameCtx {
            renderer,
            device,
            dims,
            scale: 1.0,
            spatial_quality: 1.0,
            compositor: player.compositor.as_ref(),
            target: target.as_ref(),
            runtime_inputs: &*runtime_inputs,
            diagnostics: &mut diagnostics,
            time_s,
        },
        Targets {
            primary: &mut primary,
            secondary: &mut secondary,
            composite: &mut composite,
        },
    )?;
    if let Some(diagnostic) = diagnostics.first() {
        return Err(diagnostic.message());
    }

    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("animatix-web readback buffer"),
        size: geometry.buffer_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("animatix-web readback copy"),
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(geometry.bytes_per_row),
                rows_per_image: Some(geometry.height),
            },
        },
        wgpu::Extent3d {
            width: geometry.width,
            height: geometry.height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(encoder.finish()));

    Ok(ReadbackSetup {
        buffer,
        width: geometry.width,
        height: geometry.height,
        bytes_per_row: geometry.bytes_per_row,
        poll_device,
    })
}
