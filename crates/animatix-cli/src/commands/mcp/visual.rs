//! Offscreen visual inspection (`inspect_visual`) with lazy `OffscreenRenderer` reuse.

use std::io::Cursor;
use std::path::Path;

use animatix_mcp::{BackendError, CallToolResult, ContentBlock, WorkspacePathGuard};
use animatix_render::encode::{StoryboardSettings, assemble_labeled_grid};
use animatix_render::offscreen::{OffscreenRenderer, RenderedFrame};
use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage, imageops::FilterType};
use serde::Deserialize;
use serde_json::json;

use crate::frame_source::render_frame_observable;

use super::compile::compile_source;
use super::review_support::{serialize_layout_frame_facts, write_bytes_atomic_preserving_mode};

const DEFAULT_MAX_WIDTH: u32 = 768;
const MIN_MAX_WIDTH: u32 = 128;
const MAX_MAX_WIDTH: u32 = 1920;
const MAX_STORYBOARD_FRAMES: usize = 9;
const JPEG_QUALITY: u8 = 85;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InspectVisualArgs {
    #[serde(default)]
    path: Option<String>,
    #[serde(default = "default_mode")]
    mode: String,
    #[serde(default)]
    time_sec: Option<f64>,
    #[serde(default)]
    times: Option<Vec<f64>>,
    #[serde(default = "default_count")]
    count: usize,
    #[serde(default = "default_max_width")]
    max_width: u32,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    output_path: Option<String>,
    #[serde(default)]
    include_layout: bool,
}

fn default_mode() -> String {
    "frame".into()
}
fn default_count() -> usize {
    4
}
fn default_max_width() -> u32 {
    DEFAULT_MAX_WIDTH
}

/// Manages a lazily initialized offscreen GPU renderer reused across `inspect_visual` calls.
#[derive(Default)]
pub struct VisualEngine {
    renderer: Option<OffscreenRenderer>,
}

impl VisualEngine {
    pub fn inspect_with_override(
        &mut self,
        guard: &WorkspacePathGuard,
        raw_args: serde_json::Value,
        active_override: Option<(std::path::PathBuf, String)>,
    ) -> Result<CallToolResult, BackendError> {
        let args: InspectVisualArgs = serde_json::from_value(raw_args)
            .map_err(|err| BackendError::InvalidParams(format!("invalid arguments: {err}")))?;

        let (resolved, source) = match (args.path.as_deref(), active_override) {
            (Some(raw_path), override_opt) => {
                let resolved = guard
                    .resolve_existing(raw_path)
                    .map_err(|err| BackendError::ToolError(err.to_string()))?;
                require_amx_extension(&resolved, raw_path)?;
                let src = if let Some((active_path, live_src)) = override_opt
                    && same_canonical_path(&resolved, &active_path)
                {
                    live_src
                } else {
                    std::fs::read_to_string(&resolved).map_err(|err| {
                        BackendError::ToolError(format!("cannot read '{raw_path}': {err}"))
                    })?
                };
                (resolved, src)
            },
            (None, Some((active_path, live_src))) => {
                let raw = active_path.to_string_lossy().into_owned();
                let resolved = guard
                    .resolve_existing(&raw)
                    .map_err(|err| BackendError::ToolError(err.to_string()))?;
                require_amx_extension(&resolved, &raw)?;
                (resolved, live_src)
            },
            (None, None) => {
                return Err(BackendError::InvalidParams(
                    "`path` is required in headless mode (no active Studio buffer)".into(),
                ));
            },
        };

        let format_norm =
            resolve_image_format(args.format.as_deref(), args.output_path.as_deref())?;
        let validated_out = if let Some(out_rel) = args.output_path.as_deref() {
            let dest = guard
                .resolve_for_write(out_rel)
                .map_err(|err| BackendError::ToolError(err.to_string()))?;
            validate_image_output_path(&dest, out_rel, format_norm)?;
            Some(dest)
        } else {
            None
        };

        let compiled = compile_source(&resolved, &source);
        if !compiled.ok {
            return Err(BackendError::ToolErrorJson(json!({
                "ok": false,
                "path": guard.relative_display(&resolved),
                "error": "scene failed to compile before visual inspection",
                "errors": compiled.errors,
                "warnings": compiled.warnings,
            })));
        }
        let Some(target) = compiled.target.as_ref() else {
            return Err(BackendError::ToolError("compiled target unavailable".into()));
        };

        let dimensions = target.canvas_dimensions();
        let duration_sec = target.duration_s().max(0.0);
        let max_width = args.max_width.clamp(MIN_MAX_WIDTH, MAX_MAX_WIDTH);

        let render_result = self.render_target(
            target,
            dimensions,
            duration_sec,
            max_width,
            &args.mode,
            args.time_sec,
            args.times.as_deref(),
            args.count,
        );
        let (rgba, sampled_times) = match render_result {
            Ok(ok) => ok,
            Err(err) => {
                // Reset GPU renderer on render failure so device-lost errors recover cleanly.
                if matches!(err, BackendError::ToolError(_)) {
                    self.renderer = None;
                }
                return Err(err);
            },
        };

        let resized = resize_to_max_width(rgba, max_width);
        let (out_w, out_h) = resized.dimensions();
        let (encoded, mime_type) = encode_image(resized, format_norm)?;

        let saved_to = if let Some(dest) = validated_out {
            write_bytes_atomic_preserving_mode(&dest, &encoded)?;
            Some(guard.relative_display(&dest))
        } else {
            None
        };

        let b64 = base64::engine::general_purpose::STANDARD.encode(&encoded);
        let mut meta = json!({
            "ok": true,
            "path": guard.relative_display(&resolved),
            "mode": args.mode,
            "times_sec": sampled_times,
            "duration_sec": duration_sec,
            "canvas_dimensions": [dimensions.width, dimensions.height],
            "image_dimensions": [out_w, out_h],
            "mime_type": mime_type,
            "bytes": encoded.len(),
            "saved_to": saved_to,
        });
        if args.include_layout {
            let facts = crate::review::facts::collect_facts(
                target,
                dimensions,
                sampled_times.clone(),
                &compiled.build_diagnostics,
                None,
            )
            .map_err(|err| BackendError::ToolError(format!("layout inspection failed: {err}")))?;
            if let Some(obj) = meta.as_object_mut() {
                obj.insert(
                    "layout".into(),
                    json!(serialize_layout_frame_facts(&facts.frames, Some(target))),
                );
            }
        }

        Ok(CallToolResult {
            content: vec![
                ContentBlock::Image {
                    data: b64,
                    mime_type: mime_type.into(),
                },
                ContentBlock::Text {
                    text: serde_json::to_string_pretty(&meta).unwrap_or_else(|_| "{}".into()),
                },
            ],
            is_error: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_target(
        &mut self,
        target: &animatix::composition::BuildTarget,
        dimensions: animatix::timeline::SceneDimensions,
        duration_sec: f64,
        max_width: u32,
        mode: &str,
        time_sec: Option<f64>,
        times: Option<&[f64]>,
        count: usize,
    ) -> Result<(RgbaImage, Vec<f64>), BackendError> {
        let renderer = self.ensure_renderer()?;
        renderer.reset_static_frame_dedup();

        match mode {
            "frame" => {
                let raw_t = time_sec.unwrap_or(0.0);
                validate_timestamp(raw_t, "time_sec")?;
                let t = raw_t.clamp(0.0, duration_sec);
                let obs = render_frame_observable(renderer, target, dimensions, t)
                    .map_err(BackendError::ToolError)?;
                let img = frame_to_rgba(&obs.frame)?;
                Ok((img, vec![t]))
            },
            "storyboard" => {
                let (sampled, labels) =
                    resolve_storyboard_samples(target, times, count, duration_sec)?;
                let mut frames = Vec::with_capacity(sampled.len());
                for &t in &sampled {
                    let obs = render_frame_observable(renderer, target, dimensions, t)
                        .map_err(BackendError::ToolError)?;
                    frames.push(obs.frame);
                }
                let cols = match sampled.len() {
                    1 => 1,
                    2 => 2,
                    3..=4 => 2,
                    _ => 3,
                };
                let defaults = StoryboardSettings::default();
                let chrome_w =
                    2 * defaults.margin + ((cols as u32).saturating_sub(1)) * defaults.gutter;
                let avail_w = max_width.saturating_sub(chrome_w).max(cols as u32 * 32);
                let tile_w = (avail_w / cols as u32).clamp(32, 480);
                let aspect = (dimensions.height as f64 / dimensions.width.max(1) as f64).max(0.25);
                let tile_h = ((tile_w as f64) * aspect).round().max(32.0) as u32;
                let settings = StoryboardSettings {
                    cols: Some(cols),
                    tile_width: tile_w,
                    tile_height: tile_h,
                    ..defaults
                };
                let grid = assemble_labeled_grid(&settings, &labels, &frames).map_err(|err| {
                    BackendError::ToolError(format!("storyboard assembly failed: {err}"))
                })?;
                Ok((grid, sampled))
            },
            other => Err(BackendError::InvalidParams(format!(
                "unsupported mode '{other}'; expected 'frame' or 'storyboard'"
            ))),
        }
    }

    fn ensure_renderer(&mut self) -> Result<&mut OffscreenRenderer, BackendError> {
        if self.renderer.is_none() {
            let renderer = OffscreenRenderer::new().map_err(|err| {
                BackendError::ToolError(format!("failed to initialize offscreen renderer: {err}"))
            })?;
            self.renderer = Some(renderer);
        }
        Ok(self.renderer.as_mut().expect("renderer initialized"))
    }
}

fn validate_timestamp(t: f64, field: &str) -> Result<(), BackendError> {
    if !t.is_finite() || t < 0.0 {
        return Err(BackendError::InvalidParams(format!(
            "`{field}` must be a finite non-negative number"
        )));
    }
    Ok(())
}

fn require_amx_extension(resolved: &Path, raw: &str) -> Result<(), BackendError> {
    if resolved
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("amx"))
    {
        Ok(())
    } else {
        Err(BackendError::ToolError(format!("path '{raw}' must target an `.amx` file")))
    }
}

fn resolve_image_format(
    explicit: Option<&str>,
    output_path: Option<&str>,
) -> Result<&'static str, BackendError> {
    if let Some(fmt) = explicit {
        return normalize_image_format(fmt);
    }
    if let Some(raw) = output_path
        && let Some(ext) = Path::new(raw).extension().and_then(|e| e.to_str())
    {
        match ext.to_ascii_lowercase().as_str() {
            "png" => return Ok("png"),
            "jpg" | "jpeg" => return Ok("jpeg"),
            _ => {},
        }
    }
    Ok("jpeg")
}

fn normalize_image_format(format: &str) -> Result<&'static str, BackendError> {
    match format.to_ascii_lowercase().as_str() {
        "jpeg" | "jpg" => Ok("jpeg"),
        "png" => Ok("png"),
        other => Err(BackendError::InvalidParams(format!(
            "unsupported image format '{other}'; expected 'jpeg' or 'png'"
        ))),
    }
}

fn validate_image_output_path(dest: &Path, raw: &str, format: &str) -> Result<(), BackendError> {
    let ext = dest.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    let valid =
        matches!((format, ext.as_deref()), ("jpeg", Some("jpg" | "jpeg")) | ("png", Some("png")));
    if !valid {
        return Err(BackendError::InvalidParams(format!(
            "`output_path` '{raw}' must have an image extension matching format '{format}'"
        )));
    }
    Ok(())
}

fn resolve_storyboard_samples(
    target: &animatix::composition::BuildTarget,
    times: Option<&[f64]>,
    count: usize,
    duration_sec: f64,
) -> Result<(Vec<f64>, Vec<String>), BackendError> {
    if times.is_none() {
        let limit = count.clamp(1, MAX_STORYBOARD_FRAMES);
        let mut beats =
            crate::commands::storyboard::beats::extract_semantic_beats(target, Some(limit));
        beats.truncate(limit);
        if !beats.is_empty() {
            let sampled: Vec<f64> =
                beats.iter().map(|b| b.global_time_s.clamp(0.0, duration_sec)).collect();
            let labels: Vec<String> = beats
                .iter()
                .map(|b| {
                    let t = b.global_time_s.clamp(0.0, duration_sec);
                    let raw_label = if b.scene != "main" && !b.label.starts_with(&b.scene) {
                        format!("{}@{}", b.scene, b.label)
                    } else {
                        b.label.clone()
                    };
                    let short = truncate_beat_label(&raw_label, 24);
                    format!("{short} ({t:.2}s)")
                })
                .collect();
            return Ok((sampled, labels));
        }
    }
    let sampled = resolve_storyboard_times(times, count, duration_sec)?;
    let labels = sampled.iter().map(|t| format!("t = {t:.2}s")).collect();
    Ok((sampled, labels))
}

fn resolve_storyboard_times(
    explicit: Option<&[f64]>,
    count: usize,
    duration_sec: f64,
) -> Result<Vec<f64>, BackendError> {
    if let Some(list) = explicit
        && !list.is_empty()
    {
        if list.len() > MAX_STORYBOARD_FRAMES {
            return Err(BackendError::InvalidParams(format!(
                "storyboard supports at most {MAX_STORYBOARD_FRAMES} timestamps"
            )));
        }
        for &t in list {
            validate_timestamp(t, "times")?;
        }
        return Ok(list.iter().map(|&t| t.clamp(0.0, duration_sec)).collect());
    }

    let n = count.clamp(1, MAX_STORYBOARD_FRAMES);
    if n == 1 || duration_sec <= 0.0 {
        return Ok(vec![0.0]);
    }
    let step = duration_sec / (n - 1) as f64;
    Ok((0..n).map(|i| (i as f64 * step).min(duration_sec)).collect())
}

fn frame_to_rgba(frame: &RenderedFrame) -> Result<RgbaImage, BackendError> {
    RgbaImage::from_raw(frame.width, frame.height, frame.rgba.to_vec())
        .ok_or_else(|| BackendError::ToolError("invalid RGBA frame buffer dimensions".into()))
}

fn resize_to_max_width(image: RgbaImage, max_width: u32) -> RgbaImage {
    let (w, h) = image.dimensions();
    if w <= max_width || w == 0 {
        return image;
    }
    let new_h = ((h as f64) * (max_width as f64 / w as f64)).round().max(1.0) as u32;
    image::imageops::resize(&image, max_width, new_h, FilterType::Triangle)
}

fn encode_image(image: RgbaImage, format: &str) -> Result<(Vec<u8>, &'static str), BackendError> {
    let mut buf = Cursor::new(Vec::new());
    match format {
        "jpeg" => {
            let rgb = DynamicImage::ImageRgba8(image).to_rgb8();
            let mut encoder =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, JPEG_QUALITY);
            encoder
                .encode_image(&rgb)
                .map_err(|err| BackendError::ToolError(format!("JPEG encode failed: {err}")))?;
            Ok((buf.into_inner(), "image/jpeg"))
        },
        "png" => {
            DynamicImage::ImageRgba8(image)
                .write_to(&mut buf, ImageFormat::Png)
                .map_err(|err| BackendError::ToolError(format!("PNG encode failed: {err}")))?;
            Ok((buf.into_inner(), "image/png"))
        },
        other => Err(BackendError::InvalidParams(format!(
            "unsupported image format '{other}'; expected 'jpeg' or 'png'"
        ))),
    }
}

fn same_canonical_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn truncate_beat_label(label: &str, max_chars: usize) -> String {
    let mut chars = label.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_image_format_from_output_path_when_omitted() {
        assert_eq!(resolve_image_format(None, Some("out/frame.png")).unwrap(), "png");
        assert_eq!(resolve_image_format(None, Some("out/frame.jpg")).unwrap(), "jpeg");
        assert_eq!(resolve_image_format(None, None).unwrap(), "jpeg");
        assert_eq!(resolve_image_format(Some("png"), Some("out/frame.png")).unwrap(), "png");
        assert!(validate_image_output_path(Path::new("frame.png"), "frame.png", "jpeg").is_err());
    }
}
