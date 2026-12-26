//! Shared export preset, orientation reflow, and output dimension/FPS/codec resolution
//! across `render`, `batch`, and `chapters`.

use animatix::composition::BuildTarget;
use animatix_render::encode as export;
use animatix_render::frame_sequence::FpsRate;

/// Convert a rational [`FpsRate`] to an integer frame rate (`>= 1`).
#[must_use]
pub fn fps_to_u32(fps: FpsRate) -> u32 {
    (fps.numerator / f64::from(fps.denominator.max(1))).round().max(1.0) as u32
}

/// Resolve an export preset from either an explicit CLI `--preset` flag or the
/// scene's authored `config { export_preset: "..." }`.
pub fn resolve_preset(
    target: &BuildTarget,
    explicit: Option<&str>,
) -> Result<Option<export::ExportPreset>, String> {
    let configured = match target {
        BuildTarget::SingleScene(timeline) => timeline.export_preset(),
        BuildTarget::MultiScene(composition) => composition
            .scenes
            .values()
            .next()
            .and_then(|scene| scene.timeline.export_preset()),
    };
    explicit
        .or(configured)
        .map(|name| {
            export::ExportPreset::by_name(name).copied().ok_or_else(|| {
                let source = if explicit.is_some() {
                    ""
                } else {
                    " from config"
                };
                format!("Unknown export preset '{name}'{source}")
            })
        })
        .transpose()
}

/// Return `Some((preset_w, preset_h, preset_name, cw, ch))` when the active export preset
/// has a different orientation (landscape / portrait / square) than the scene's logical
/// canvas and the caller did not pass an explicit `--canvas`.
#[must_use]
pub fn preset_reflow_canvas(
    target: &BuildTarget,
    explicit_preset: Option<&str>,
    explicit_canvas: bool,
) -> Option<(u32, u32, &'static str, u32, u32)> {
    if explicit_canvas {
        return None;
    }
    let preset = resolve_preset(target, explicit_preset).ok().flatten()?;
    let (cw, ch) = target
        .configured_canvas_size()
        .unwrap_or((target.canvas_dimensions().width, target.canvas_dimensions().height));
    (preset.width.cmp(&preset.height) != cw.cmp(&ch)).then_some((
        preset.width,
        preset.height,
        preset.name,
        cw,
        ch,
    ))
}

/// Resolve output dimensions for a still image export (`png`, `webp`, `jpg`).
pub fn resolve_image_dimensions(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    explicit_preset: Option<&str>,
) -> Result<(u32, u32), String> {
    match resolve_preset(target, explicit_preset)? {
        Some(preset) => Ok(export::output_dimensions(
            target.canvas_dimensions(),
            width,
            height,
            (preset.width, preset.height),
        )),
        None => Ok(output_dimensions(target, width, height, (1280, 720))),
    }
}

/// Resolve `(width, height, fps)` for an animated GIF export.
pub fn resolve_gif_spec(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    explicit_fps: Option<u32>,
    default_fps: u32,
    explicit_preset: Option<&str>,
) -> Result<(u32, u32, u32), String> {
    match resolve_preset(target, explicit_preset)? {
        Some(preset) => {
            let (w, h) = export::output_dimensions(
                target.canvas_dimensions(),
                width,
                height,
                (preset.width, preset.height),
            );
            Ok((w, h, explicit_fps.unwrap_or(preset.fps)))
        },
        None => {
            let (w, h) = output_dimensions(target, width, height, (640, 360));
            Ok((w, h, explicit_fps.unwrap_or(default_fps)))
        },
    }
}

/// Resolve `(width, height, fps, ExportSettings)` for a video export (`mp4`, `webm`, `mov`).
pub fn resolve_video_spec(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    fps: u32,
    settings: export::ExportSettings,
    export_preset: Option<&str>,
) -> Result<(u32, u32, u32, export::ExportSettings), String> {
    if let Some(preset) = resolve_preset(target, export_preset)? {
        let (width, height) =
            video_output_dimensions(target, width, height, (preset.width, preset.height));
        let video_codec = if settings.transparent {
            settings.video_codec
        } else {
            preset.video_codec
        };
        return Ok((
            width,
            height,
            preset.fps,
            export::ExportSettings {
                video_codec,
                h264_preset: preset.h264_preset,
                ..settings
            },
        ));
    }
    let fallback = target.configured_canvas_size().unwrap_or((1280, 720));
    let (width, height) = video_output_dimensions(target, width, height, fallback);
    Ok((width, height, fps, settings))
}

#[must_use]
pub fn output_dimensions(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    fallback: (u32, u32),
) -> (u32, u32) {
    export::output_dimensions(
        target.canvas_dimensions(),
        width,
        height,
        target.configured_canvas_size().unwrap_or(fallback),
    )
}

#[must_use]
pub fn video_output_dimensions(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    fallback: (u32, u32),
) -> (u32, u32) {
    let (w, h) = export::output_dimensions(target.canvas_dimensions(), width, height, fallback);
    match (width, height) {
        (Some(_), None) => (w, h.saturating_add(h % 2)),
        (None, Some(_)) => (w.saturating_add(w % 2), h),
        _ => (w, h),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_video_and_gif_specs_apply_preset_and_even_dimension_rounding() {
        let target = BuildTarget::SingleScene(animatix::timeline::Timeline::new());
        let (w, h, fps, settings) = resolve_video_spec(
            &target,
            Some(641),
            None,
            30,
            export::ExportSettings::default(),
            Some("shorts-1080p"),
        )
        .expect("video spec");
        assert_eq!(w, 641);
        assert_eq!(h % 2, 0);
        let shorts = export::ExportPreset::by_name("shorts-1080p").expect("shorts preset");
        assert_eq!(fps, shorts.fps);
        assert_eq!(settings.h264_preset, shorts.h264_preset);

        let (gw, gh, gfps) =
            resolve_gif_spec(&target, None, None, None, 15, Some("article-gif")).expect("gif spec");
        assert_eq!(
            (gw, gh),
            (
                export::ExportPreset::ARTICLE_GIF.width,
                export::ExportPreset::ARTICLE_GIF.height
            )
        );
        assert_eq!(gfps, export::ExportPreset::ARTICLE_GIF.fps);

        let (_, _, custom_fps) =
            resolve_gif_spec(&target, None, None, Some(24), 15, Some("article-gif"))
                .expect("gif explicit fps");
        assert_eq!(custom_fps, 24);
    }
}
