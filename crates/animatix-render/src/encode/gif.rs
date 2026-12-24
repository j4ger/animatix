//! GIF export with parallel frame rendering, identical-frame coalescing, and
//! dirty-rect delta encoding (`DisposalMethod::Keep`) via the `gif` encoder.

use std::sync::Arc;

use animatix::composition::Composition;
use animatix::timeline::{DebugRenderOptions, Timeline};
use tracing::info;

use crate::encode::impls::encode_worker_count;
use crate::encode::{ExportError, ExportOptions};
use crate::render_pipeline::{
    render_frames_streaming_composition_with_transparency,
    render_frames_streaming_with_transparency,
};

/// Maximum delay (in centiseconds) encodable in a single GIF frame header.
const MAX_GIF_DELAY_CS: u32 = u16::MAX as u32;

/// NeuQuant quantization speed (`1` = slowest, `10` = balanced default with
/// ~3–5× faster encoding and crisp flat-vector color accuracy).
const GIF_ENCODE_SPEED: i32 = 10;

/// Render a single timeline to a GIF file with default debug options and export
/// settings.
pub fn render_gif_timeline(
    timeline: Timeline,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &std::path::Path,
) -> Result<(), ExportError> {
    render_gif_timeline_with_options(
        timeline,
        width,
        height,
        fps,
        duration,
        output_file,
        DebugRenderOptions::default(),
        ExportOptions::default(),
    )
}

/// Render a single timeline to a GIF file.
pub fn render_gif_timeline_with_options(
    timeline: Timeline,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &std::path::Path,
    debug_options: DebugRenderOptions,
    options: ExportOptions<'_>,
) -> Result<(), ExportError> {
    encode_gif(
        GifSource::Timeline(&timeline),
        width,
        height,
        fps,
        duration,
        output_file,
        debug_options,
        options,
    )
}

/// Render a multi-scene composition to a GIF file with default debug options
/// and export settings.
pub fn render_gif_composition(
    composition: &Composition,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &std::path::Path,
) -> Result<(), ExportError> {
    render_gif_composition_with_options(
        composition,
        width,
        height,
        fps,
        duration,
        output_file,
        DebugRenderOptions::default(),
        ExportOptions::default(),
    )
}

/// Render a multi-scene composition to a GIF file.
pub fn render_gif_composition_with_options(
    composition: &Composition,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &std::path::Path,
    debug_options: DebugRenderOptions,
    options: ExportOptions<'_>,
) -> Result<(), ExportError> {
    encode_gif(
        GifSource::Composition(composition),
        width,
        height,
        fps,
        duration,
        output_file,
        debug_options,
        options,
    )
}

/// Render source for the shared [`encode_gif`] path.
enum GifSource<'a> {
    Timeline(&'a Timeline),
    Composition(&'a Composition),
}

/// Buffered frame awaiting emission so consecutive identical frames can be
/// merged into a single frame with summed delay.
struct PendingGifFrame {
    width: u32,
    height: u32,
    rgba: Arc<Vec<u8>>,
    delay_cs: u32,
}

/// Stateful streaming GIF optimizer that coalesces consecutive identical frames
/// and crops subsequent frames to their changed dirty bounding box with
/// transparent unchanged pixels and `DisposalMethod::Keep`.
struct DeltaGifWriter<W: std::io::Write> {
    encoder: gif::Encoder<W>,
    pending: Option<PendingGifFrame>,
    last_emitted_rgba: Option<Arc<Vec<u8>>>,
    emitted_count: usize,
    transparent: bool,
}

impl<W: std::io::Write> DeltaGifWriter<W> {
    #[cfg(test)]
    fn new(writer: W, width: u32, height: u32) -> Result<Self, ExportError> {
        Self::new_with_transparency(writer, width, height, false)
    }

    fn new_with_transparency(
        writer: W,
        width: u32,
        height: u32,
        transparent: bool,
    ) -> Result<Self, ExportError> {
        if width == 0 || height == 0 {
            return Err(ExportError::GifEncode("GIF width and height must be positive".into()));
        }
        let gif_w = u16::try_from(width)
            .map_err(|_| ExportError::GifEncode("GIF width exceeds 65535".into()))?;
        let gif_h = u16::try_from(height)
            .map_err(|_| ExportError::GifEncode("GIF height exceeds 65535".into()))?;
        let mut encoder = gif::Encoder::new(writer, gif_w, gif_h, &[])
            .map_err(|e| ExportError::GifEncode(format!("{e:?}")))?;
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(|e| ExportError::GifEncode(format!("{e:?}")))?;
        Ok(Self {
            encoder,
            pending: None,
            last_emitted_rgba: None,
            emitted_count: 0,
            transparent,
        })
    }

    fn push_frame(
        &mut self,
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
        delay_cs: u32,
    ) -> Result<(), ExportError> {
        if width == 0 || height == 0 {
            return Err(ExportError::GifEncode("GIF frame dimensions must be positive".into()));
        }
        let expected_len = usize::try_from(width)
            .ok()
            .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| ExportError::GifEncode("GIF frame byte size overflow".into()))?;
        if rgba.len() != expected_len {
            return Err(ExportError::GifEncode(format!(
                "GIF frame buffer length mismatch: expected {expected_len}, got {}",
                rgba.len()
            )));
        }
        if let Some(pending) = &mut self.pending {
            if pending.width == width
                && pending.height == height
                && (Arc::ptr_eq(&pending.rgba, &rgba) || *pending.rgba == *rgba)
                && pending.delay_cs.saturating_add(delay_cs) <= MAX_GIF_DELAY_CS
            {
                pending.delay_cs += delay_cs;
                return Ok(());
            }
            self.flush_pending()?;
        }

        self.pending = Some(PendingGifFrame {
            width,
            height,
            rgba,
            delay_cs,
        });
        Ok(())
    }

    fn flush_pending(&mut self) -> Result<(), ExportError> {
        let Some(pending) = self.pending.take() else {
            return Ok(());
        };
        let delay = pending.delay_cs.min(MAX_GIF_DELAY_CS) as u16;

        let frame = if self.transparent {
            let mut rgba_copy = (*pending.rgba).clone();
            let mut frame = gif::Frame::from_rgba_speed(
                pending.width as u16,
                pending.height as u16,
                &mut rgba_copy,
                GIF_ENCODE_SPEED,
            );
            frame.delay = delay;
            frame.dispose = gif::DisposalMethod::Background;
            frame
        } else {
            match &self.last_emitted_rgba {
                None => {
                    // `gif::Frame::from_rgba_speed` quantizes in place; copy only
                    // the initial keyframe so `pending.rgba` stays intact for delta
                    // comparison against the next frame.
                    let mut rgba_copy = (*pending.rgba).clone();
                    let mut frame = gif::Frame::from_rgba_speed(
                        pending.width as u16,
                        pending.height as u16,
                        &mut rgba_copy,
                        GIF_ENCODE_SPEED,
                    );
                    frame.delay = delay;
                    frame.dispose = gif::DisposalMethod::Keep;
                    frame
                },
                Some(prev) if prev.len() == pending.rgba.len() => {
                    build_delta_frame(&pending, prev, delay)?
                },
                Some(_) => {
                    let mut rgba_copy = (*pending.rgba).clone();
                    let mut frame = gif::Frame::from_rgba_speed(
                        pending.width as u16,
                        pending.height as u16,
                        &mut rgba_copy,
                        GIF_ENCODE_SPEED,
                    );
                    frame.delay = delay;
                    frame.dispose = gif::DisposalMethod::Keep;
                    frame
                },
            }
        };

        self.encoder
            .write_frame(&frame)
            .map_err(|e| ExportError::GifEncode(format!("{e:?}")))?;
        self.last_emitted_rgba = Some(pending.rgba);
        self.emitted_count += 1;
        Ok(())
    }

    fn finish(mut self) -> Result<usize, ExportError> {
        self.flush_pending()?;
        let emitted = self.emitted_count;
        drop(self.encoder);
        Ok(emitted)
    }
}

/// Build a cropped delta [`gif::Frame`] covering only the dirty bounding box
/// relative to `prev`, marking unchanged pixels inside the box transparent so
/// `DisposalMethod::Keep` preserves the previous canvas and LZW compresses
/// static runs.
fn build_delta_frame(
    current: &PendingGifFrame,
    prev: &[u8],
    delay: u16,
) -> Result<gif::Frame<'static>, ExportError> {
    let width = current.width as usize;
    let height = current.height as usize;

    let Some((min_x, min_y, max_x, max_y)) = dirty_bounds(&current.rgba, prev, width, height)
    else {
        let mut tiny = [0u8, 0, 0, 0];
        let mut frame = gif::Frame::from_rgba_speed(1, 1, &mut tiny, GIF_ENCODE_SPEED);
        frame.delay = delay;
        frame.dispose = gif::DisposalMethod::Keep;
        return Ok(frame);
    };

    let sub_w = max_x - min_x + 1;
    let sub_h = max_y - min_y + 1;
    let sub_len = sub_w
        .checked_mul(sub_h)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| ExportError::GifEncode("GIF delta frame byte size overflow".into()))?;
    let mut sub_rgba = vec![0u8; sub_len];

    for row in 0..sub_h {
        let src_row = (min_y + row) * width;
        let dst_row = row * sub_w;
        for col in 0..sub_w {
            let src_idx = (src_row + min_x + col) * 4;
            let dst_idx = (dst_row + col) * 4;
            let cur_px = &current.rgba[src_idx..src_idx + 4];
            let prev_px = &prev[src_idx..src_idx + 4];
            if cur_px != prev_px {
                sub_rgba[dst_idx..dst_idx + 4].copy_from_slice(cur_px);
            }
        }
    }

    let mut frame =
        gif::Frame::from_rgba_speed(sub_w as u16, sub_h as u16, &mut sub_rgba, GIF_ENCODE_SPEED);
    frame.left = min_x as u16;
    frame.top = min_y as u16;
    frame.delay = delay;
    frame.dispose = gif::DisposalMethod::Keep;
    Ok(frame)
}

/// Compute the inclusive `(min_x, min_y, max_x, max_y)` bounding box of pixels
/// that differ between `current` and `prev`.
fn dirty_bounds(
    current: &[u8],
    prev: &[u8],
    width: usize,
    height: usize,
) -> Option<(usize, usize, usize, usize)> {
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let expected_len = width.checked_mul(height).and_then(|px| px.checked_mul(4))?;
    if current.len() < expected_len || prev.len() < expected_len {
        return None;
    }
    let mut found = false;

    for y in 0..height {
        let row_start = y * width * 4;
        let row_end = row_start + width * 4;
        if current[row_start..row_end] == prev[row_start..row_end] {
            continue;
        }
        for x in 0..width {
            let idx = row_start + x * 4;
            if current[idx..idx + 4] != prev[idx..idx + 4] {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                found = true;
            }
        }
    }

    found.then_some((min_x, min_y, max_x, max_y))
}

/// Encode `source` into one GIF file.
fn encode_gif(
    source: GifSource<'_>,
    width: u32,
    height: u32,
    fps: u32,
    duration: f64,
    output_file: &std::path::Path,
    debug_options: DebugRenderOptions,
    options: ExportOptions<'_>,
) -> Result<(), ExportError> {
    let ExportOptions {
        settings,
        progress,
        cancel,
        ..
    } = options;
    let total_frames = super::video_chapters::video_frame_count(duration, fps)
        .map_err(|_| ExportError::GifEncode("Duration and FPS must be positive".into()))?;

    info!("Encoding {} frames to GIF...", total_frames);

    #[cfg(not(target_arch = "wasm32"))]
    let mut output = super::output::StagedOutput::new(output_file, ".animatix-", ".gif")?;
    #[cfg(not(target_arch = "wasm32"))]
    let file = output.file().try_clone()?;
    #[cfg(target_arch = "wasm32")]
    let file = std::fs::File::create(output_file)?;
    let mut writer =
        DeltaGifWriter::new_with_transparency(file, width, height, settings.transparent)?;

    let num_threads = encode_worker_count(&settings);
    info!("Encoding GIF on single GPU device with readback ring...");

    let encode_frame = |frame, scene_frame: crate::offscreen::RenderedFrame| {
        let delay_cs = gif_delay_centiseconds(frame as u32, fps);
        writer.push_frame(scene_frame.width, scene_frame.height, scene_frame.rgba, delay_cs)?;
        print!("\rEncoding GIF frame {}/{}", frame + 1, total_frames);
        Ok(())
    };

    match source {
        GifSource::Timeline(timeline) => render_frames_streaming_with_transparency(
            timeline,
            width,
            height,
            fps,
            total_frames,
            num_threads,
            debug_options,
            settings.transparent,
            progress,
            cancel,
            encode_frame,
        )?,
        GifSource::Composition(composition) => {
            render_frames_streaming_composition_with_transparency(
                composition,
                width,
                height,
                fps,
                total_frames,
                num_threads,
                debug_options,
                settings.transparent,
                progress,
                cancel,
                encode_frame,
            )?
        },
    }
    println!();
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }

    let emitted = writer.finish()?;
    #[cfg(not(target_arch = "wasm32"))]
    output.finish(cancel)?;
    info!("GIF render complete! ({emitted} unique frame(s) from {total_frames} rendered frame(s))");
    Ok(())
}

/// GIF stores integer centiseconds. Quantize the frame boundaries, not each
/// delay in isolation, so rounding error does not build up across the file.
fn gif_delay_centiseconds(frame: u32, fps: u32) -> u32 {
    let centiseconds =
        |frame| (animatix::time::frame_seconds(frame, f64::from(fps)) * 100.0).round() as u64;
    (centiseconds(frame + 1) - centiseconds(frame)).max(1) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::AnimationDecoder;
    use std::io::Cursor;

    fn solid_rgba(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        rgba.repeat((width * height) as usize)
    }

    #[test]
    fn coalesces_identical_consecutive_frames() {
        let mut buf = Vec::new();
        let mut writer = DeltaGifWriter::new(&mut buf, 16, 16).expect("create writer");
        let frame = Arc::new(solid_rgba(16, 16, [245, 240, 230, 255]));
        for _ in 0..5 {
            writer.push_frame(16, 16, Arc::clone(&frame), 7).expect("push");
        }
        let emitted = writer.finish().expect("finish");
        assert_eq!(emitted, 1);

        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(buf)).expect("decode");
        let frames = decoder.into_frames().collect_frames().expect("frames");
        assert_eq!(frames.len(), 1);
        let (numer, denom) = frames[0].delay().numer_denom_ms();
        assert_eq!(numer / denom, 350);
    }

    #[test]
    fn delta_frame_crops_dirty_region_and_preserves_canvas() {
        let mut buf = Vec::new();
        let mut writer = DeltaGifWriter::new(&mut buf, 32, 32).expect("create writer");

        let bg = [245, 240, 230, 255];
        let accent = [30, 90, 220, 255];
        let f0 = solid_rgba(32, 32, bg);
        let mut f1 = f0.clone();
        for y in 8..12 {
            for x in 10..14 {
                let idx = (y * 32 + x) * 4;
                f1[idx..idx + 4].copy_from_slice(&accent);
            }
        }

        writer.push_frame(32, 32, Arc::new(f0), 10).expect("push f0");
        writer.push_frame(32, 32, Arc::new(f1), 10).expect("push f1");
        let emitted = writer.finish().expect("finish");
        assert_eq!(emitted, 2);

        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(buf)).expect("decode");
        let frames = decoder.into_frames().collect_frames().expect("frames");
        assert_eq!(frames.len(), 2);

        let second = frames[1].buffer();
        let corner = second.get_pixel(0, 0).0;
        let patch = second.get_pixel(11, 9).0;
        assert!((i16::from(corner[0]) - i16::from(bg[0])).abs() <= 4);
        assert!((i16::from(patch[2]) - i16::from(accent[2])).abs() <= 4);
    }

    #[test]
    fn transparent_gif_uses_background_disposal_and_clears_ghosts() {
        let mut buf = Vec::new();
        let mut writer =
            DeltaGifWriter::new_with_transparency(&mut buf, 16, 16, true).expect("create writer");

        let clear = [0, 0, 0, 0];
        let red = [220, 40, 40, 255];

        let mut f0 = solid_rgba(16, 16, clear);
        for y in 0..4 {
            for x in 0..4 {
                let idx = (y * 16 + x) * 4;
                f0[idx..idx + 4].copy_from_slice(&red);
            }
        }
        let mut f1 = solid_rgba(16, 16, clear);
        for y in 12..16 {
            for x in 12..16 {
                let idx = (y * 16 + x) * 4;
                f1[idx..idx + 4].copy_from_slice(&red);
            }
        }

        writer.push_frame(16, 16, Arc::new(f0), 10).expect("push f0");
        writer.push_frame(16, 16, Arc::new(f1), 10).expect("push f1");
        let emitted = writer.finish().expect("finish");
        assert_eq!(emitted, 2);

        let raw_dec = gif::DecodeOptions::new();
        let mut raw_reader = raw_dec.read_info(Cursor::new(&buf)).expect("gif info");
        let mut disposals = Vec::new();
        while let Some(frame) = raw_reader.read_next_frame().expect("read frame") {
            disposals.push(frame.dispose);
            assert_eq!(frame.left, 0);
            assert_eq!(frame.top, 0);
            assert_eq!(frame.width, 16);
            assert_eq!(frame.height, 16);
        }
        assert_eq!(
            disposals,
            vec![
                gif::DisposalMethod::Background,
                gif::DisposalMethod::Background
            ]
        );
    }
}
