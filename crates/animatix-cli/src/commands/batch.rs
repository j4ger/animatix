//! `animatix batch <SCENE> --data <FILE.json|FILE.csv>` local batch render queue
//! with unified work-input validation, per-item progress, graceful cancellation,
//! `--retries`, `--resume`, `--dry-run`, and atomic `batch-manifest.json` provenance.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use animatix::composition::BuildTarget;
use animatix::timeline::DebugRenderOptions;
use animatix_render::encode as export;
use animatix_render::frame_sequence::FpsRate;
use animatix_syntax::diagnostics::{Diagnostic, format_diagnostic};
use animatix_syntax::module::ModuleGraph;
use clap::{Args as ClapArgs, ValueEnum};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::batch_data::{
    PreparedBatchItem, load_batch_dataset, resolve_batch_output_path, sha256_hex,
};
use super::render::CliExportPreset;
use crate::build::{INPUT_VALUES_JSON_DEFINE_KEY, SetArgs};
use crate::io_paths::{
    HoldSpec, emit_summary, parse_hold_spec, parse_time_literal, resolve_scene_input,
};

/// Output format supported by `animatix batch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BatchFormat {
    Mp4,
    Webm,
    Mov,
    Png,
    Webp,
    Jpg,
    Gif,
}

impl BatchFormat {
    pub const fn ext(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
            Self::Mov => "mov",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Jpg => "jpg",
            Self::Gif => "gif",
        }
    }

    pub const fn is_video(self) -> bool {
        matches!(self, Self::Mp4 | Self::Webm | Self::Mov)
    }
}

/// CLI argument bundle for `animatix batch`.
#[derive(ClapArgs, Debug, Clone)]
pub struct BatchArgs {
    /// Input Animatix scene file (.amx) or project directory
    #[arg(default_value = ".")]
    pub input: PathBuf,

    /// Path to JSON (`.json`) or RFC-4180 CSV (`.csv`) parameter table
    #[arg(long, value_name = "FILE")]
    pub data: PathBuf,

    /// Output directory or filename template (e.g. `out/`, `out/{id}.mp4`, `out/{index:04}_{quarter}.png`)
    #[arg(short, long, value_name = "DIR_OR_TEMPLATE")]
    pub output: Option<PathBuf>,

    /// Output format (`mp4`, `webm`, `mov`, `png`, `webp`, `jpg`, `gif`)
    #[arg(long, value_enum)]
    pub format: Option<BatchFormat>,

    /// Named export preset (overrides width/height/fps/codec/encode-speed)
    #[arg(long, value_enum)]
    pub preset: Option<CliExportPreset>,

    /// Timestamp for still-image batch renders (e.g. `0`, `1.5s`, `400ms`)
    #[arg(long, value_name = "TIME", value_parser = parse_time_literal)]
    pub at: Option<f64>,

    /// Output width in pixels
    #[arg(long)]
    pub width: Option<u32>,

    /// Output height in pixels
    #[arg(long)]
    pub height: Option<u32>,

    /// Output framerate (defaults to 30 for video, 15 for GIF)
    #[arg(long)]
    pub fps: Option<FpsRate>,

    /// Full export duration override (e.g. `10s`)
    #[arg(long, value_parser = parse_time_literal)]
    pub duration: Option<f64>,

    /// Final frame hold duration (`auto` or time literal)
    #[arg(long, default_value = "auto", value_parser = parse_hold_spec)]
    pub hold: HoldSpec,

    /// Omit audio tracks from video exports
    #[arg(long)]
    pub no_audio: bool,

    /// Omit soft subtitle tracks from video exports
    #[arg(long)]
    pub no_subtitles: bool,

    /// Render with transparent background (`webm`, `mov`, `png`, `webp`, `gif`)
    #[arg(long)]
    pub transparent: bool,

    /// Number of retry attempts on transient per-item failure
    #[arg(long, default_value_t = 0)]
    pub retries: u32,

    /// Skip items already marked `succeeded` with matching source/input/output SHA-256 in the manifest
    #[arg(long)]
    pub resume: bool,

    /// Validate all rows against the work's input schema and write the manifest plan without rendering
    #[arg(long)]
    pub dry_run: bool,

    /// Abort the batch queue immediately upon the first item failure (after `--retries`)
    #[arg(long)]
    pub fail_fast: bool,

    /// Explicit path for `batch-manifest.json` (defaults to `<output_dir>/batch-manifest.json`)
    #[arg(long, value_name = "PATH")]
    pub manifest: Option<PathBuf>,

    #[command(flatten)]
    pub set: SetArgs,
}

/// Top-level `batch-manifest.json` provenance record.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchManifest {
    pub schema_version: u32,
    pub engine_version: String,
    pub source_path: String,
    pub source_sha256: String,
    #[serde(default)]
    pub render_config_sha256: String,
    pub data_path: String,
    pub data_sha256: String,
    pub format: BatchFormat,
    pub total_items: usize,
    pub succeeded: usize,
    pub skipped_resumed: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub dry_run: bool,
    pub items: Vec<BatchItemRecord>,
}

/// Per-item provenance and execution status in [`BatchManifest`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchItemRecord {
    pub index: usize,
    pub id: String,
    pub status: String,
    pub attempts: u32,
    pub duration_ms: u64,
    pub effective_inputs: serde_json::Map<String, serde_json::Value>,
    pub inputs_sha256: String,
    pub output_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn run(args: BatchArgs) -> Result<(), String> {
    let cancel = install_signal_cancel_flag();
    let manifest = run_batch_with_cancel(args, cancel)?;
    if manifest.failed > 0 {
        return Err(format!(
            "batch completed with {} failed item(s) out of {} (see batch-manifest.json)",
            manifest.failed, manifest.total_items
        ));
    }
    if manifest.cancelled > 0 {
        return Err(format!(
            "batch cancelled with {} unfinished item(s) out of {} (re-run with --resume to continue)",
            manifest.cancelled, manifest.total_items
        ));
    }
    Ok(())
}

/// Execute a batch queue with an explicit cancellation flag (used by CLI signals and tests).
pub fn run_batch_with_cancel(
    args: BatchArgs,
    cancel: Arc<AtomicBool>,
) -> Result<BatchManifest, String> {
    let resolved_input = resolve_scene_input(&args.input)?;
    if resolved_input == Path::new("-") {
        return Err("`animatix batch` requires a scene file or directory, not stdin ('-')".into());
    }
    let format = resolve_batch_format(args.format, args.output.as_deref(), args.at, args.preset)?;
    if args.transparent
        && !matches!(
            format,
            BatchFormat::Webm
                | BatchFormat::Mov
                | BatchFormat::Png
                | BatchFormat::Webp
                | BatchFormat::Gif
        )
    {
        return Err(format!("--transparent is not supported for batch format '{}'", format.ext()));
    }
    if !args.dry_run && format.is_video() {
        super::doctor::ensure_ffmpeg_for_render()?;
    }

    let entry_source_bytes = std::fs::read(&resolved_input)
        .map_err(|e| format!("failed to read '{}': {e}", resolved_input.display()))?;

    let data_text = std::fs::read_to_string(&args.data)
        .map_err(|e| format!("--data '{}': failed to read file: {e}", args.data.display()))?;
    let data_sha256 = sha256_hex(data_text.as_bytes());

    let raw_defines = args.set.clone().try_overrides()?;
    let (base_defines, mut base_overrides) = extract_base_overrides(&raw_defines)?;

    // Inspect the work's declared `WorkInputSchema` and capture all transitive `.amx` disk sources.
    let (schema, source_sha256, evaluated_define_inputs) =
        inspect_work_schema(&resolved_input, &entry_source_bytes, &base_defines)?;
    for (k, v) in evaluated_define_inputs {
        base_overrides.insert(k, v);
    }
    let render_config_sha256 = compute_render_config_sha256(&args, format);

    let raw_items =
        load_batch_dataset(&args.data, &data_text, &schema, &base_overrides, &base_defines)?;

    let mut seen_outputs = HashSet::new();
    let mut prepared_items = Vec::with_capacity(raw_items.len());
    for (index, (id, overrides, effective_json, inputs_sha256)) in raw_items.into_iter().enumerate()
    {
        let output_path = resolve_batch_output_path(
            args.output.as_deref(),
            &resolved_input,
            format.ext(),
            index,
            &id,
            &effective_json,
        )?;
        if !seen_outputs.insert(output_path.clone()) {
            return Err(format!(
                "batch output collision: multiple items resolve to '{}'",
                output_path.display()
            ));
        }
        prepared_items.push(PreparedBatchItem {
            index,
            id,
            overrides,
            effective_json,
            inputs_sha256,
            output_path,
        });
    }

    let manifest_path =
        resolve_manifest_path(args.manifest.as_deref(), args.output.as_deref(), &prepared_items);
    let prior_records = if args.resume {
        load_prior_succeeded(&manifest_path, &source_sha256, &render_config_sha256)
    } else {
        HashMap::new()
    };

    let initial_status = if args.dry_run { "planned" } else { "pending" };
    let manifest = BatchManifest {
        schema_version: 1,
        engine_version: env!("CARGO_PKG_VERSION").to_string(),
        source_path: resolved_input.display().to_string(),
        source_sha256: source_sha256.clone(),
        render_config_sha256,
        data_path: args.data.display().to_string(),
        data_sha256,
        format,
        total_items: prepared_items.len(),
        succeeded: 0,
        skipped_resumed: 0,
        failed: 0,
        cancelled: 0,
        dry_run: args.dry_run,
        items: prepared_items
            .iter()
            .map(|item| BatchItemRecord {
                index: item.index,
                id: item.id.clone(),
                status: initial_status.to_string(),
                attempts: 0,
                duration_ms: 0,
                effective_inputs: item.effective_json.clone(),
                inputs_sha256: item.inputs_sha256.clone(),
                output_path: item.output_path.display().to_string(),
                output_sha256: None,
                error: None,
            })
            .collect(),
    };

    if args.dry_run {
        // Also run a zero-GPU build check on every row so expression/build errors surface in dry-run.
        for item in &prepared_items {
            build_batch_target(
                &resolved_input,
                &base_defines,
                &item.overrides,
                args.preset,
                args.set.canvas().is_some(),
            )?;
        }
        write_manifest_atomic(&manifest_path, &manifest)?;
        emit_summary(format!(
            "Validated {} batch item(s) (dry-run) -> {}",
            manifest.total_items,
            manifest_path.display()
        ));
        return Ok(manifest);
    }

    execute_batch_items(
        &args,
        &resolved_input,
        &base_defines,
        &prepared_items,
        &prior_records,
        &manifest_path,
        format,
        &cancel,
        manifest,
    )
}

#[allow(clippy::too_many_arguments)]
fn execute_batch_items(
    args: &BatchArgs,
    resolved_input: &Path,
    base_defines: &[(String, String)],
    prepared_items: &[PreparedBatchItem],
    prior_records: &HashMap<(String, String), String>,
    manifest_path: &Path,
    format: BatchFormat,
    cancel: &Arc<AtomicBool>,
    mut manifest: BatchManifest,
) -> Result<BatchManifest, String> {
    for (idx, item) in prepared_items.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            for rest in &mut manifest.items[idx..] {
                rest.status = "cancelled".to_string();
            }
            recompute_counts(&mut manifest);
            write_manifest_atomic(manifest_path, &manifest)?;
            return Ok(manifest);
        }

        if let Some(prev_out_sha) = check_resumable_item(item, prior_records) {
            info!(
                "[{}/{}] Skipping '{}' (up-to-date in manifest)",
                idx + 1,
                manifest.total_items,
                item.output_path.display()
            );
            let rec = &mut manifest.items[idx];
            rec.status = "skipped_resumed".to_string();
            rec.output_sha256 = Some(prev_out_sha);
            recompute_counts(&mut manifest);
            write_manifest_atomic(manifest_path, &manifest)?;
            continue;
        }

        let item_start = Instant::now();
        let max_attempts = args.retries.saturating_add(1);
        let mut attempts = 0u32;
        let mut last_err: Option<String> = None;
        let mut out_sha: Option<String> = None;

        while attempts < max_attempts {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            attempts += 1;
            info!(
                "[{}/{}] Rendering '{}' (attempt {}/{}) -> {}",
                idx + 1,
                manifest.total_items,
                item.id,
                attempts,
                max_attempts,
                item.output_path.display()
            );
            match render_single_batch_item(args, resolved_input, base_defines, item, format, cancel)
            {
                Ok(sha) => {
                    out_sha = Some(sha);
                    last_err = None;
                    break;
                },
                Err(err) => {
                    if cancel.load(Ordering::Relaxed) {
                        last_err = Some("cancelled".to_string());
                        break;
                    }
                    warn!(
                        "Batch item '{}' attempt {}/{} failed: {}",
                        item.id, attempts, max_attempts, err
                    );
                    last_err = Some(err);
                },
            }
        }

        let elapsed_ms = item_start.elapsed().as_millis() as u64;
        let rec = &mut manifest.items[idx];
        rec.attempts = attempts;
        rec.duration_ms = elapsed_ms;

        if let Some(sha) = out_sha {
            rec.status = "succeeded".to_string();
            rec.output_sha256 = Some(sha);
            rec.error = None;
        } else if cancel.load(Ordering::Relaxed) {
            rec.status = "cancelled".to_string();
            rec.error = last_err;
            for rest in &mut manifest.items[(idx + 1)..] {
                rest.status = "cancelled".to_string();
            }
            recompute_counts(&mut manifest);
            write_manifest_atomic(manifest_path, &manifest)?;
            return Ok(manifest);
        } else {
            rec.status = "failed".to_string();
            rec.error = last_err;
            if args.fail_fast {
                for rest in &mut manifest.items[(idx + 1)..] {
                    rest.status = "cancelled".to_string();
                }
                recompute_counts(&mut manifest);
                write_manifest_atomic(manifest_path, &manifest)?;
                return Ok(manifest);
            }
        }

        recompute_counts(&mut manifest);
        write_manifest_atomic(manifest_path, &manifest)?;
    }

    emit_summary(format!(
        "Batch finished: {}/{} succeeded ({} resumed, {} failed) -> {}",
        manifest.succeeded + manifest.skipped_resumed,
        manifest.total_items,
        manifest.skipped_resumed,
        manifest.failed,
        manifest_path.display()
    ));
    Ok(manifest)
}

fn resolve_batch_format(
    explicit: Option<BatchFormat>,
    output: Option<&Path>,
    at: Option<f64>,
    preset: Option<CliExportPreset>,
) -> Result<BatchFormat, String> {
    if let Some(fmt) = explicit {
        return Ok(fmt);
    }
    if let Some(out) = output
        && let Some(ext) = out.extension().and_then(|e| e.to_str())
        && !ext.contains('{')
    {
        return match ext.to_ascii_lowercase().as_str() {
            "mp4" => Ok(BatchFormat::Mp4),
            "webm" => Ok(BatchFormat::Webm),
            "mov" => Ok(BatchFormat::Mov),
            "png" => Ok(BatchFormat::Png),
            "webp" => Ok(BatchFormat::Webp),
            "jpg" | "jpeg" => Ok(BatchFormat::Jpg),
            "gif" => Ok(BatchFormat::Gif),
            other => Err(format!(
                "unsupported batch output extension '.{other}'; expected .mp4, .webm, .mov, .png, .webp, .jpg, or .gif"
            )),
        };
    }
    if at.is_some() {
        return Ok(BatchFormat::Png);
    }
    if preset == Some(CliExportPreset::ArticleGif) {
        return Ok(BatchFormat::Gif);
    }
    Ok(BatchFormat::Mp4)
}

type ExtractedBaseOverrides = (Vec<(String, String)>, BTreeMap<String, animatix::timeline::Value>);

fn extract_base_overrides(
    raw_defines: &[(String, String)],
) -> Result<ExtractedBaseOverrides, String> {
    let mut defines = Vec::with_capacity(raw_defines.len());
    let mut values = BTreeMap::new();
    for (k, v) in raw_defines {
        if k == INPUT_VALUES_JSON_DEFINE_KEY {
            let map: serde_json::Map<String, serde_json::Value> =
                serde_json::from_str(v).map_err(|e| format!("invalid base input JSON: {e}"))?;
            for (ik, iv) in map {
                let parsed = animatix::timeline::input_schema::json_to_untyped_value(&iv)
                    .map_err(|e| format!("base input '{ik}': {e}"))?;
                values.insert(ik, parsed);
            }
        } else {
            defines.push((k.clone(), v.clone()));
        }
    }
    Ok((defines, values))
}

type InspectedWorkSchema = (
    animatix::timeline::WorkInputSchema,
    String,
    BTreeMap<String, animatix::timeline::Value>,
);

fn inspect_work_schema(
    resolved_input: &Path,
    entry_source_bytes: &[u8],
    base_defines: &[(String, String)],
) -> Result<InspectedWorkSchema, String> {
    let mut graph = ModuleGraph::observing_disk_sources();
    let (mut raw, program) = animatix::resource_paths::load(&mut graph, resolved_input, None, None)
        .map_err(|e| format!("Error: {e}"))?;
    let mut disk_paths: Vec<PathBuf> = graph.into_disk_sources().into_keys().collect();
    disk_paths.sort();
    let mut combined_src = Vec::with_capacity(entry_source_bytes.len() + 256);
    combined_src.extend_from_slice(entry_source_bytes);
    for dep_path in disk_paths {
        combined_src.push(0);
        combined_src.extend_from_slice(dep_path.to_string_lossy().as_bytes());
        combined_src.push(0);
        if let Ok(bytes) = std::fs::read(&dep_path) {
            combined_src.extend_from_slice(&bytes);
        }
    }
    let source_sha256 = sha256_hex(&combined_src);
    let type_diags = raw.typecheck();
    if type_diags.iter().any(Diagnostic::is_error) {
        let rendered: Vec<String> = type_diags.iter().map(format_diagnostic).collect();
        return Err(rendered.join("\n"));
    }
    let expanded = program
        .expand_components()
        .map_err(|e| e.diagnostics.iter().map(format_diagnostic).collect::<Vec<_>>().join("\n"))?;
    let options = animatix::timeline::BuildOptions::default()
        .with_asset_cache(animatix_render::video_assets::native_asset_cache())
        .with_defines(base_defines)
        .with_function_context(&program.function_context)
        .with_expanded(&expanded);
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &program.namespaces,
        Some(resolved_input),
        options,
    );
    // Surface config syntax errors (invalid `inputs:` declaration itself), while ignoring
    // `required work input ... was not supplied` because batch rows supply required inputs.
    for diag in &report.diagnostics {
        if diag.is_error() && !diag.message.contains("has no default and was not supplied") {
            return Err(format_diagnostic(diag));
        }
    }
    let mut evaluated_defines = BTreeMap::new();
    let eff = report.output.effective_work_inputs();
    for (dk, _) in base_defines {
        if let Some(val) = eff.get(dk) {
            evaluated_defines.insert(dk.clone(), val.clone());
        }
    }
    Ok((report.output.work_input_schema().clone(), source_sha256, evaluated_defines))
}

fn compute_render_config_sha256(args: &BatchArgs, format: BatchFormat) -> String {
    let fingerprint = format!(
        "engine={}|fmt={}|preset={:?}|at={:?}|w={:?}|h={:?}|fps={:?}|dur={:?}|hold={:?}|transparent={}|no_audio={}|no_subtitles={}|canvas={:?}",
        env!("CARGO_PKG_VERSION"),
        format.ext(),
        args.preset,
        args.at.map(f64::to_bits),
        args.width,
        args.height,
        args.fps.map(|f| (f.numerator.to_bits(), f.denominator)),
        args.duration.map(f64::to_bits),
        args.hold,
        args.transparent,
        args.no_audio,
        args.no_subtitles,
        args.set.canvas(),
    );
    sha256_hex(fingerprint.as_bytes())
}

fn build_batch_target(
    resolved_input: &Path,
    base_defines: &[(String, String)],
    overrides: &BTreeMap<String, animatix::timeline::Value>,
    preset: Option<CliExportPreset>,
    explicit_canvas: bool,
) -> Result<BuildTarget, String> {
    // Row overrides take precedence over shared `--set` defaults, matching `finalize_row_inputs`.
    let mut defines: Vec<(String, String)> = base_defines
        .iter()
        .filter(|(k, _)| !overrides.contains_key(k))
        .cloned()
        .collect();
    if !overrides.is_empty() {
        let mut json_map = serde_json::Map::new();
        for (k, v) in overrides {
            if let Some(j) = animatix::timeline::input_schema::value_to_json(v) {
                json_map.insert(k.clone(), j);
            }
        }
        let encoded = serde_json::to_string(&json_map).map_err(|e| e.to_string())?;
        defines.push((INPUT_VALUES_JSON_DEFINE_KEY.into(), encoded));
    }

    let (target, diags) = crate::build::try_load_and_build(resolved_input, &defines)?;
    if let Some(err) = diags.iter().find(|d| d.is_error()) {
        return Err(format_diagnostic(err));
    }

    if !explicit_canvas && let Some(p) = preset.map(CliExportPreset::to_export_preset) {
        let (cw, ch) = target
            .configured_canvas_size()
            .unwrap_or((target.canvas_dimensions().width, target.canvas_dimensions().height));
        if p.width.cmp(&p.height) != cw.cmp(&ch) {
            defines.push(("__canvas".into(), format!("{}x{}", p.width, p.height)));
            let (rebuilt, rdiags) = crate::build::try_load_and_build(resolved_input, &defines)?;
            if let Some(err) = rdiags.iter().find(|d| d.is_error()) {
                return Err(format_diagnostic(err));
            }
            return Ok(rebuilt);
        }
    }
    Ok(target)
}

fn render_single_batch_item(
    args: &BatchArgs,
    resolved_input: &Path,
    base_defines: &[(String, String)],
    item: &PreparedBatchItem,
    format: BatchFormat,
    cancel: &Arc<AtomicBool>,
) -> Result<String, String> {
    let target = build_batch_target(
        resolved_input,
        base_defines,
        &item.overrides,
        args.preset,
        args.set.canvas().is_some(),
    )?;
    if let Some(parent) = item.output_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!("failed to create output directory '{}': {e}", parent.display())
        })?;
    }

    let preset = args.preset.map(CliExportPreset::to_export_preset);
    let progress = AtomicU32::new(0);
    let settings = export::ExportSettings {
        transparent: args.transparent,
        ..Default::default()
    };
    let options = export::ExportOptions {
        settings,
        progress: Some(&progress),
        cancel: Some(cancel.as_ref()),
        skip_audio: args.no_audio,
        skip_subtitles: args.no_subtitles,
        ..Default::default()
    };

    match format {
        BatchFormat::Png | BatchFormat::Webp | BatchFormat::Jpg => {
            let fallback = preset
                .map(|p| (p.width, p.height))
                .or_else(|| target.configured_canvas_size())
                .unwrap_or((1280, 720));
            let (w, h) = export::output_dimensions(
                target.canvas_dimensions(),
                args.width,
                args.height,
                fallback,
            );
            let time_s = args.at.unwrap_or(0.0);
            match &target {
                BuildTarget::SingleScene(tl) => {
                    export::render_image_timeline_with_options_and_grayscale(
                        tl.clone(),
                        w,
                        h,
                        time_s,
                        &item.output_path,
                        DebugRenderOptions::default(),
                        options,
                        false,
                    )
                },
                BuildTarget::MultiScene(comp) => {
                    export::render_image_composition_with_options_and_grayscale(
                        comp,
                        w,
                        h,
                        time_s,
                        &item.output_path,
                        options,
                        false,
                    )
                },
            }
            .map_err(|e| e.to_string())?;
        },
        BatchFormat::Gif => {
            let default_fps = args
                .fps
                .map(|f| (f.numerator / f64::from(f.denominator.max(1))).round().max(1.0) as u32)
                .or_else(|| preset.map(|p| p.fps))
                .unwrap_or(15);
            let fallback = preset
                .map(|p| (p.width, p.height))
                .or_else(|| target.configured_canvas_size())
                .unwrap_or((640, 360));
            let (w, h) = export::output_dimensions(
                target.canvas_dimensions(),
                args.width,
                args.height,
                fallback,
            );
            let hold = args.hold.resolve(&target);
            let dur = export::export_duration_s(target.duration_s(), hold, args.duration);
            match &target {
                BuildTarget::SingleScene(tl) => export::render_gif_timeline_with_options(
                    tl.clone(),
                    w,
                    h,
                    default_fps,
                    dur,
                    &item.output_path,
                    DebugRenderOptions::default(),
                    options,
                ),
                BuildTarget::MultiScene(comp) => export::render_gif_composition_with_options(
                    comp,
                    w,
                    h,
                    default_fps,
                    dur,
                    &item.output_path,
                    DebugRenderOptions::default(),
                    options,
                ),
            }
            .map_err(|e| e.to_string())?;
        },
        BatchFormat::Mp4 | BatchFormat::Webm | BatchFormat::Mov => {
            let base_fps = args
                .fps
                .map(|f| (f.numerator / f64::from(f.denominator.max(1))).round().max(1.0) as u32)
                .unwrap_or(30);
            let (w, h, fps, v_settings) = super::render::effective_video_settings(
                &target,
                args.width,
                args.height,
                base_fps,
                settings,
                args.preset.map(CliExportPreset::as_str),
            )?;
            let v_options = export::ExportOptions {
                settings: v_settings,
                ..options
            };
            let hold = args.hold.resolve(&target);
            let dur = export::export_duration_s(target.duration_s(), hold, args.duration);
            match &target {
                BuildTarget::SingleScene(tl) => export::render_video_timeline_with_options(
                    tl.clone(),
                    w,
                    h,
                    fps,
                    dur,
                    &item.output_path,
                    DebugRenderOptions::default(),
                    v_options,
                ),
                BuildTarget::MultiScene(comp) => export::render_video_composition_with_options(
                    comp,
                    w,
                    h,
                    fps,
                    dur,
                    &item.output_path,
                    DebugRenderOptions::default(),
                    v_options,
                ),
            }
            .map_err(|e| e.to_string())?;
        },
    }

    let bytes = std::fs::read(&item.output_path).map_err(|e| {
        format!("failed to read rendered output '{}': {e}", item.output_path.display())
    })?;
    Ok(sha256_hex(&bytes))
}

fn resolve_manifest_path(
    explicit: Option<&Path>,
    output_arg: Option<&Path>,
    items: &[PreparedBatchItem],
) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    if let Some(out) = output_arg {
        let s = out.to_string_lossy();
        if !s.contains('{')
            && (s.ends_with('/') || s.ends_with('\\') || out.is_dir() || out.extension().is_none())
        {
            return out.join("batch-manifest.json");
        }
    }
    items
        .first()
        .and_then(|first| first.output_path.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("batch-manifest.json")
}

fn load_prior_succeeded(
    manifest_path: &Path,
    expected_source_sha: &str,
    expected_render_config_sha: &str,
) -> HashMap<(String, String), String> {
    let Ok(content) = std::fs::read_to_string(manifest_path) else {
        return HashMap::new();
    };
    let Ok(prior) = serde_json::from_str::<BatchManifest>(&content) else {
        return HashMap::new();
    };
    if prior.source_sha256 != expected_source_sha
        || prior.render_config_sha256 != expected_render_config_sha
    {
        return HashMap::new();
    }
    let mut map = HashMap::new();
    for rec in prior.items {
        if matches!(rec.status.as_str(), "succeeded" | "skipped_resumed")
            && let Some(out_sha) = rec.output_sha256
        {
            map.insert((rec.output_path, rec.inputs_sha256), out_sha);
        }
    }
    map
}

fn check_resumable_item(
    item: &PreparedBatchItem,
    prior: &HashMap<(String, String), String>,
) -> Option<String> {
    let key = (item.output_path.display().to_string(), item.inputs_sha256.clone());
    let expected_out_sha = prior.get(&key)?;
    let bytes = std::fs::read(&item.output_path).ok()?;
    (sha256_hex(&bytes) == *expected_out_sha).then(|| expected_out_sha.clone())
}

fn recompute_counts(manifest: &mut BatchManifest) {
    manifest.succeeded = manifest.items.iter().filter(|i| i.status == "succeeded").count();
    manifest.skipped_resumed =
        manifest.items.iter().filter(|i| i.status == "skipped_resumed").count();
    manifest.failed = manifest.items.iter().filter(|i| i.status == "failed").count();
    manifest.cancelled = manifest.items.iter().filter(|i| i.status == "cancelled").count();
}

fn write_manifest_atomic(manifest_path: &Path, manifest: &BatchManifest) -> Result<(), String> {
    if let Some(parent) = manifest_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!("failed to create manifest directory '{}': {e}", parent.display())
        })?;
    }
    let payload = serde_json::to_vec_pretty(manifest)
        .map_err(|e| format!("failed to serialize batch manifest: {e}"))?;
    let tmp_path = manifest_path.with_extension("json.tmp");
    std::fs::write(&tmp_path, &payload)
        .map_err(|e| format!("failed to write '{}': {e}", tmp_path.display()))?;
    std::fs::rename(&tmp_path, manifest_path).map_err(|e| {
        format!("failed to atomically replace manifest '{}': {e}", manifest_path.display())
    })
}

#[cfg(unix)]
static SIGNAL_CANCELLED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn handle_cancel_signal(_sig: libc::c_int) {
    SIGNAL_CANCELLED.store(true, Ordering::Relaxed);
}

fn install_signal_cancel_flag() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    {
        SIGNAL_CANCELLED.store(false, Ordering::Relaxed);
        // SAFETY: `handle_cancel_signal` only performs an async-signal-safe atomic store.
        unsafe {
            libc::signal(libc::SIGINT, handle_cancel_signal as *const () as libc::sighandler_t);
            libc::signal(libc::SIGTERM, handle_cancel_signal as *const () as libc::sighandler_t);
        }
        let watcher = Arc::clone(&flag);
        std::thread::spawn(move || {
            while !SIGNAL_CANCELLED.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            watcher.store(true, Ordering::Relaxed);
        });
    }
    flag
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
