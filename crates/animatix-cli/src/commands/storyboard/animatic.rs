//! Lightweight self-contained HTML animatic exporter (1 frame per semantic beat + optional audio).

use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix::timeline::DebugRenderOptions;
use animatix_render::encode as export;
use animatix_render::offscreen::OffscreenRenderer;
use base64::Engine as _;
use serde::Serialize;

use super::beats::{SemanticBeat, extract_semantic_beats, write_beats_json};
use crate::build::{BuildOverrides, load_and_build_for_export};
use crate::commands::render::export_debug_options;

const TEMPLATE_HTML: &str = include_str!("animatic.html");

#[derive(Serialize)]
struct AnimaticBeatPayload<'a> {
    #[serde(flatten)]
    beat: &'a SemanticBeat,
    image_data_uri: String,
}

#[derive(Serialize)]
struct AnimaticPayload<'a> {
    title: String,
    duration_s: f64,
    audio_data_uri: Option<String>,
    beats: Vec<AnimaticBeatPayload<'a>>,
}

/// Export `<stem>_animatic.html` (or explicit `output`) with 1 PNG per semantic beat.
pub fn export_animatic(
    input: &Path,
    set: &BuildOverrides,
    max_beats: Option<usize>,
    debug_bounds: bool,
    beats_json: Option<&Path>,
    output: Option<PathBuf>,
) -> Result<(PathBuf, usize), String> {
    let target = load_and_build_for_export(input, set);
    let beats = extract_semantic_beats(&target, max_beats);
    if beats.is_empty() {
        return Err("no semantic beats found for animatic".to_string());
    }
    if let Some(json_path) = beats_json {
        write_beats_json(&beats, json_path)?;
    }

    let output_path =
        output.unwrap_or_else(|| crate::io_paths::derive_sibling_output(input, "_animatic.html"));
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }

    let canvas = target.canvas_dimensions();
    let max_dim = 960_u32;
    let scale = (max_dim as f64 / canvas.width.max(canvas.height).max(1) as f64).min(1.0);
    let out_w = ((canvas.width as f64 * scale).round() as u32).max(1);
    let out_h = ((canvas.height as f64 * scale).round() as u32).max(1);

    let mut renderer =
        OffscreenRenderer::new().map_err(|e| format!("renderer init failed: {e}"))?;
    let debug = export_debug_options(debug_bounds);

    let mut entries = Vec::with_capacity(beats.len());
    for beat in &beats {
        let frame = render_beat_frame(&mut renderer, &target, canvas, beat.global_time_s, debug)?;
        let png_bytes = encode_png_resized(&frame, out_w, out_h)?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
        entries.push(AnimaticBeatPayload {
            beat,
            image_data_uri: format!("data:image/png;base64,{b64}"),
        });
    }

    let audio_data_uri = try_encode_audio_data_uri(&target);
    let title = input.file_name().and_then(|s| s.to_str()).unwrap_or("scene.amx").to_string();
    let payload = AnimaticPayload {
        title: title.clone(),
        duration_s: target.duration_s(),
        audio_data_uri,
        beats: entries,
    };
    let data_json = serde_json::to_string(&payload)
        .map_err(|e| format!("failed to serialize animatic payload: {e}"))?
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let escaped_title = escape_html(&title);
    let mut html =
        String::with_capacity(TEMPLATE_HTML.len() + data_json.len() + escaped_title.len());
    let mut rest = TEMPLATE_HTML;
    while !rest.is_empty() {
        let next_title = rest.find("{{TITLE}}");
        let next_data = rest.find("{{DATA_JSON}}");
        match (next_title, next_data) {
            (Some(ti), Some(di)) if ti < di => {
                html.push_str(&rest[..ti]);
                html.push_str(&escaped_title);
                rest = &rest[ti + "{{TITLE}}".len()..];
            },
            (Some(_), Some(di)) | (None, Some(di)) => {
                html.push_str(&rest[..di]);
                html.push_str(&data_json);
                rest = &rest[di + "{{DATA_JSON}}".len()..];
            },
            (Some(ti), None) => {
                html.push_str(&rest[..ti]);
                html.push_str(&escaped_title);
                rest = &rest[ti + "{{TITLE}}".len()..];
            },
            (None, None) => {
                html.push_str(rest);
                break;
            },
        }
    }
    std::fs::write(&output_path, html)
        .map_err(|e| format!("cannot write {}: {e}", output_path.display()))?;
    Ok((output_path, beats.len()))
}

fn render_beat_frame(
    renderer: &mut OffscreenRenderer,
    target: &BuildTarget,
    dims: animatix::timeline::SceneDimensions,
    time_s: f64,
    debug: DebugRenderOptions,
) -> Result<animatix_render::offscreen::RenderedFrame, String> {
    match target {
        BuildTarget::SingleScene(timeline) => renderer
            .render_canvas(timeline, time_s, dims, debug)
            .map_err(|e| format!("frame render failed at {time_s:.2}s: {e}")),
        BuildTarget::MultiScene(comp) => {
            let (scene_name, local_s, blend) = comp.evaluate(time_s);
            if let Some(blend) = blend {
                let from = comp
                    .scenes
                    .get(&blend.from_scene)
                    .ok_or_else(|| format!("missing scene '{}'", blend.from_scene))?;
                let to = comp
                    .scenes
                    .get(&blend.to_scene)
                    .ok_or_else(|| format!("missing scene '{}'", blend.to_scene))?;
                renderer
                    .render_canvas_transition(
                        &from.timeline,
                        blend.from_local,
                        &to.timeline,
                        blend.to_local,
                        blend.progress as f32,
                        blend.id,
                        blend.easing,
                        dims,
                        debug,
                    )
                    .map_err(|e| format!("transition render failed at {time_s:.2}s: {e}"))
            } else {
                let scene = comp
                    .scenes
                    .get(&scene_name)
                    .ok_or_else(|| format!("missing scene '{scene_name}'"))?;
                renderer
                    .render_canvas(&scene.timeline, local_s, dims, debug)
                    .map_err(|e| format!("frame render failed at {time_s:.2}s: {e}"))
            }
        },
    }
}

fn encode_png_resized(
    frame: &animatix_render::offscreen::RenderedFrame,
    out_w: u32,
    out_h: u32,
) -> Result<Vec<u8>, String> {
    let img = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.to_vec())
        .ok_or_else(|| "invalid RGBA buffer for animatic frame".to_string())?;
    let resized = if frame.width != out_w || frame.height != out_h {
        image::imageops::resize(&img, out_w, out_h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let mut bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut bytes);
    image::DynamicImage::ImageRgba8(resized)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(bytes)
}

fn try_encode_audio_data_uri(target: &BuildTarget) -> Option<String> {
    let segments = match target {
        BuildTarget::SingleScene(timeline) => timeline.audio_segments().to_vec(),
        BuildTarget::MultiScene(comp) => comp.audio_segments(),
    };
    if segments.is_empty() {
        return None;
    }
    let temp = tempfile::NamedTempFile::new().ok()?;
    let m4a_path = temp.path().with_extension("m4a");
    let res = export::render_mixed_audio(&segments, target.duration_s(), &m4a_path, |msg| {
        tracing::warn!("animatic audio warning: {msg}");
    });
    if let Err(err) = res {
        tracing::warn!("animatic proceeding silently (audio mix unavailable): {err}");
        let _ = std::fs::remove_file(&m4a_path);
        return None;
    }
    let bytes = std::fs::read(&m4a_path).ok();
    let _ = std::fs::remove_file(&m4a_path);
    let bytes = bytes?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:audio/mp4;base64,{b64}"))
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
