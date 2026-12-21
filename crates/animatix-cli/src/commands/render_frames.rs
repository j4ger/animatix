//! `animatix render frames` — independent PNG/WebP frame-sequence export CLI command.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use animatix::composition::BuildTarget;
use animatix::timeline::DebugRenderOptions;
use animatix_render::encode as export;
use animatix_render::frame_sequence::{
    EndpointPolicy, FpsRate, FrameFormat, FrameNamingPattern, FrameSequenceConfig,
    FrameSequenceExporter, OverwritePolicy,
};
use clap::Args as ClapArgs;
use tracing::{error, info};

use crate::build::{SetArgs, load_and_build_for_export};

/// CLI arguments for `animatix render frames`.
#[derive(ClapArgs, Debug)]
pub struct FramesArgs {
    /// Input Animatix scene file (.amx)
    pub input: PathBuf,
    #[command(flatten)]
    pub set: SetArgs,

    /// Output directory for exported frame files (defaults to `./<stem>_frames`)
    #[arg(short, long, value_name = "DIR")]
    pub output: Option<PathBuf>,

    /// Frame rate as integer, decimal, or rational (e.g. `30`, `29.97`, `30000/1001`)
    #[arg(long, default_value = "30")]
    pub fps: FpsRate,

    /// Frame image format: `png` or `webp`
    #[arg(long, default_value = "png")]
    pub format: FrameFormat,

    /// Start timestamp in seconds (default `0.0`)
    #[arg(long, default_value_t = 0.0)]
    pub start: f64,

    /// End timestamp in seconds (defaults to `duration + hold`)
    #[arg(long)]
    pub end: Option<f64>,

    /// Include the final resting frame at `end` (closed `[start, end]` interval)
    #[arg(long)]
    pub include_end: bool,

    /// Seconds to hold after the timeline ends when `--end` is omitted
    #[arg(long, default_value_t = export::DEFAULT_HOLD_SECONDS)]
    pub hold: f64,

    /// Frame filename pattern (e.g. `frame_{index:06}.{ext}`, `shot_%04d.png`, or prefix `shot_`)
    #[arg(long, default_value = "frame_{index:06}.{ext}")]
    pub pattern: String,

    /// Overwrite existing frame files in the output directory
    #[arg(long, conflicts_with = "resume")]
    pub overwrite: bool,

    /// Skip already-present valid frames with matching dimensions and resume export
    #[arg(long, conflicts_with = "overwrite")]
    pub resume: bool,

    /// Maximum per-frame retries on transient render/I/O failures
    #[arg(long, default_value_t = 1)]
    pub retries: u32,

    /// Write `manifest.json` with frame timestamps and FFmpeg pattern beside the frames
    #[arg(long)]
    pub manifest: bool,

    /// Uniform resolution multiplier applied to canvas dimensions
    #[arg(long)]
    pub scale: Option<f64>,

    /// Output frame width (defaults to configured canvas size, else 1280)
    #[arg(long)]
    pub width: Option<u32>,

    /// Output frame height (defaults to configured canvas size, else 720)
    #[arg(long)]
    pub height: Option<u32>,

    /// Named export preset (720p30, 1080p30, 1080p60, 4k30, article-gif)
    #[arg(long)]
    pub export_preset: Option<String>,

    /// Draw per-node content bounding boxes for debugging
    #[arg(long)]
    pub debug_bounds: bool,

    /// Convert exported RGB channels to grayscale while preserving alpha
    #[arg(long)]
    pub grayscale: bool,
}

static CANCEL_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn run_frames(args: FramesArgs) {
    if let Err(msg) = run_frames_inner(args) {
        error!("{msg}");
        std::process::exit(1);
    }
}

fn run_frames_inner(args: FramesArgs) -> Result<(), String> {
    let defines = args.set.overrides();
    let target = load_and_build_for_export(&args.input, &defines);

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
    let end_s = args
        .end
        .unwrap_or_else(|| export::export_duration_s(total_duration, args.hold, None));

    let output_dir = args.output.unwrap_or_else(|| {
        let stem = args.input.file_stem().and_then(|s| s.to_str()).unwrap_or("scene");
        PathBuf::from(format!("{stem}_frames"))
    });

    let overwrite = if args.overwrite {
        OverwritePolicy::Replace
    } else if args.resume {
        OverwritePolicy::SkipExisting
    } else {
        OverwritePolicy::FailIfExists
    };

    let config = FrameSequenceConfig {
        output_dir,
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
        max_retries: args.retries,
        write_manifest: args.manifest,
        grayscale: args.grayscale,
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
