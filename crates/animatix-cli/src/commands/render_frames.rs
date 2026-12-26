//! Independent PNG/WebP frame-sequence export invoked by `animatix render`.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use animatix::composition::BuildTarget;
use animatix::timeline::DebugRenderOptions;
use animatix_render::encode as export;
use animatix_render::frame_sequence::{
    EndpointPolicy, FpsRate, FrameFormat, FrameNamingPattern, FrameSequenceConfig,
    FrameSequenceExporter, OverwritePolicy,
};
use tracing::{error, info};

use crate::build::BuildOverrides;
use crate::io_paths::{HoldSpec, emit_summary};

/// Resolved options for frame-sequence export.
pub struct FramesOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub overrides: BuildOverrides,
    pub fps: FpsRate,
    pub format: FrameFormat,
    pub start: f64,
    pub end: Option<f64>,
    pub include_end: bool,
    pub hold: HoldSpec,
    pub pattern: String,
    pub resume: bool,
    pub manifest: bool,
    pub scale: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub export_preset: Option<String>,
    pub explicit_canvas: bool,
    pub debug_bounds: bool,
    pub grayscale: bool,
    pub transparent: bool,
}

static CANCEL_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn run_frames(args: FramesOptions) {
    if let Err(msg) = run_frames_inner(args) {
        error!("{msg}");
        std::process::exit(1);
    }
}

fn run_frames_inner(args: FramesOptions) -> Result<(), String> {
    let (target, _) = super::render::load_and_build_with_preset_sync(
        &args.input,
        &args.overrides,
        args.export_preset.as_deref(),
        args.explicit_canvas,
    );

    let pattern = FrameNamingPattern::parse(&args.pattern).map_err(|e| e.to_string())?;
    let (base_w, base_h, fps) = resolve_dimensions_and_fps(
        &target,
        args.width,
        args.height,
        args.scale,
        args.fps,
        args.export_preset.as_deref(),
    )?;

    let total_duration = target.duration_s();
    let hold = args.hold.resolve(&target);
    let end_s = args
        .end
        .unwrap_or_else(|| export::export_duration_s(total_duration, hold, None));

    let overwrite = if args.resume {
        OverwritePolicy::SkipExisting
    } else {
        OverwritePolicy::Replace
    };

    let config = FrameSequenceConfig {
        output_dir: args.output,
        width: base_w,
        height: base_h,
        format: args.format,
        fps,
        start_s: args.start,
        end_s,
        endpoint_policy: if args.include_end {
            EndpointPolicy::IncludeEnd
        } else {
            EndpointPolicy::HalfOpen
        },
        pattern,
        overwrite,
        max_retries: 0,
        write_manifest: args.manifest,
        grayscale: args.grayscale,
        transparent: args.transparent,
        debug_options: DebugRenderOptions {
            draw_bounds: args.debug_bounds,
            ..DebugRenderOptions::default()
        },
    };

    let report = match &target {
        BuildTarget::SingleScene(tl) => {
            FrameSequenceExporter::export_timeline(tl, &config, Some(&CANCEL_REQUESTED))
        },
        BuildTarget::MultiScene(comp) => {
            FrameSequenceExporter::export_composition(comp, &config, Some(&CANCEL_REQUESTED))
        },
    }
    .map_err(|e| e.to_string())?;

    info!(
        "Exported {} frames ({} rendered, {} skipped) to {}",
        report.total_frames,
        report.rendered_frames,
        report.skipped_frames,
        report.output_dir.display()
    );
    emit_summary(format!(
        "Exported {} frames ({} rendered, {} skipped) to {}",
        report.total_frames,
        report.rendered_frames,
        report.skipped_frames,
        report.output_dir.display()
    ));
    Ok(())
}

fn resolve_dimensions_and_fps(
    target: &BuildTarget,
    width: Option<u32>,
    height: Option<u32>,
    scale: Option<f64>,
    fps: FpsRate,
    preset_name: Option<&str>,
) -> Result<(u32, u32, FpsRate), String> {
    let (preset_size, preset_fps) = if let Some(name) = preset_name {
        let preset = export::ExportPreset::by_name(name)
            .ok_or_else(|| format!("unknown export preset '{name}'"))?;
        (
            Some((preset.width, preset.height)),
            Some(FpsRate::integer(preset.fps).map_err(|e| e.to_string())?),
        )
    } else {
        (None, None)
    };

    let fallback = preset_size.or_else(|| target.configured_canvas_size()).unwrap_or((1280, 720));
    let (mut w, mut h) =
        export::output_dimensions(target.canvas_dimensions(), width, height, fallback);

    if let Some(s) = scale {
        if !s.is_finite() || s <= 0.0 {
            return Err(format!("--scale must be positive and finite, got {s}"));
        }
        w = ((f64::from(w) * s).round() as u32).max(1);
        h = ((f64::from(h) * s).round() as u32).max(1);
    }

    Ok((w, h, preset_fps.unwrap_or(fps)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_axis_override_with_export_preset_preserves_canvas_aspect() {
        let target = BuildTarget::SingleScene(animatix::timeline::Timeline::new());
        let (w, h, fps) = resolve_dimensions_and_fps(
            &target,
            Some(960),
            None,
            None,
            FpsRate::integer(24).unwrap(),
            Some("1080p30"),
        )
        .expect("dimensions");
        assert_eq!((w, h), (960, 540));
        assert_eq!(fps, FpsRate::integer(30).unwrap());

        let (w2, h2, _) = resolve_dimensions_and_fps(
            &target,
            None,
            Some(540),
            None,
            FpsRate::integer(24).unwrap(),
            Some("1080p30"),
        )
        .expect("dimensions");
        assert_eq!((w2, h2), (960, 540));
    }
}
