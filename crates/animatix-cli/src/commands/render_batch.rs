//! Data-driven batch rendering for `animatix render <SCENE> --data <FILE.json|FILE.csv>`.
//!
//! Shares 100% of format export dispatch with single-scene `animatix render`,
//! reuses a single [`PreparedScene`] across rows, and keeps `batch-manifest.json`
//! + streaming SHA-256 hashing strictly opt-in (`--manifest` / `--resume`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use animatix::composition::BuildTarget;
use animatix::timeline::{Value, WorkInputSchema};
use animatix_render::encode as export;
use animatix_syntax::diagnostics::{Diagnostic, format_diagnostic};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::{error, info};

use super::batch_data::{
    PreparedBatchItem, load_batch_dataset, resolve_batch_output_path, sha256_file, sha256_hex,
};
use super::export_spec::{fps_to_u32, preset_reflow_canvas};
use super::render::{
    CliExportPreset, IncrementalMode, IncrementalRequest, RenderArgs, RenderError, RenderFormat,
    render_gif_target, render_image_target, render_video_target,
};
use crate::build::{BuildOverrides, PreparedScene};
use crate::io_paths::emit_summary;

const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Top-level `batch-manifest.json` record (written only when `--manifest` or `--resume` is set).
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
    pub format: RenderFormat,
    pub total_items: usize,
    pub succeeded: usize,
    pub skipped_resumed: usize,
    pub failed: usize,
    pub dry_run: bool,
    pub items: Vec<BatchItemRecord>,
}

/// Per-item execution record in [`BatchManifest`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchItemRecord {
    pub index: usize,
    pub id: String,
    pub status: String,
    pub duration_ms: u64,
    pub effective_inputs: serde_json::Map<String, serde_json::Value>,
    pub inputs_sha256: String,
    pub output_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Entry point invoked from `commands::render::dispatch` when `--data` is supplied.
pub(super) fn run_batch_cli(args: RenderArgs, resolved_input: &Path) -> Result<(), RenderError> {
    let manifest = run_batch(args, resolved_input)?;
    if manifest.failed > 0 {
        return Err(RenderError::runtime(format!(
            "batch completed with {} failed item(s) out of {}",
            manifest.failed, manifest.total_items
        )));
    }
    Ok(())
}

/// Execute data-driven batch rendering and return the resulting [`BatchManifest`].
pub(super) fn run_batch(
    args: RenderArgs,
    resolved_input: &Path,
) -> Result<BatchManifest, RenderError> {
    let data_path = args
        .batch
        .data
        .clone()
        .ok_or_else(|| RenderError::usage("`--data <FILE>` is required for batch rendering"))?;
    if args.poster.poster.is_some() {
        return Err(RenderError::usage(
            "`--poster <PATH>` is not supported with `--data` (a single poster path would be overwritten by every row); `--preset article-gif` still writes per-row `<stem>_poster.png` automatically",
        ));
    }

    let format = resolve_batch_format(
        args.target.format,
        args.target.output.as_deref(),
        args.target.at,
        args.target.preset,
    )
    .map_err(RenderError::usage)?;
    if args.encode.transparent
        && !matches!(
            format,
            RenderFormat::Webm
                | RenderFormat::Mov
                | RenderFormat::Png
                | RenderFormat::Webp
                | RenderFormat::Gif
        )
    {
        return Err(RenderError::usage(format!(
            "--transparent is not supported for batch format '{}'",
            format.ext()
        )));
    }
    if !args.batch.dry_run && format.is_video() {
        super::doctor::ensure_ffmpeg_for_render().map_err(RenderError::runtime)?;
    }

    let data_text = std::fs::read_to_string(&data_path).map_err(|e| {
        RenderError::usage(format!("--data '{}': failed to read file: {e}", data_path.display()))
    })?;
    let data_sha256 = sha256_hex(data_text.as_bytes());

    let mut base_build_overrides =
        args.target.set.clone().try_overrides().map_err(RenderError::usage)?;

    // Load, typecheck, expand components, and load theme catalog once for the entire batch.
    let prepared = PreparedScene::load(resolved_input).map_err(RenderError::runtime)?;
    let write_manifest = args.frames.manifest || args.frames.resume;
    let source_sha256 = if write_manifest {
        compute_source_sha256(resolved_input, &prepared)?
    } else {
        String::new()
    };

    let (schema, evaluated_define_inputs) =
        inspect_work_schema(&prepared, &base_build_overrides).map_err(RenderError::runtime)?;
    let mut base_input_values = base_build_overrides.input_values.clone();
    for (k, v) in evaluated_define_inputs {
        base_input_values.insert(k, v);
    }
    let render_config_sha256 = if write_manifest {
        compute_render_config_sha256(&args, format)
    } else {
        String::new()
    };

    let raw_items = load_batch_dataset(
        &data_path,
        &data_text,
        &schema,
        &base_input_values,
        &base_build_overrides.defines,
    )
    .map_err(RenderError::usage)?;
    base_build_overrides.input_values = base_input_values;

    let mut seen_outputs = HashSet::new();
    let mut prepared_items = Vec::with_capacity(raw_items.len());
    for (index, (id, overrides, effective_json, inputs_sha256)) in raw_items.into_iter().enumerate()
    {
        let output_path = resolve_batch_output_path(
            args.target.output.as_deref(),
            resolved_input,
            format.ext(),
            index,
            &id,
            &effective_json,
        )
        .map_err(RenderError::usage)?;
        crate::fs_atomic::ensure_not_self_overwrite(&output_path, prepared.graph.loaded_paths())
            .map_err(RenderError::usage)?;
        let normalized_key = output_path.to_string_lossy().to_string();
        if !seen_outputs.insert(normalized_key.clone()) {
            return Err(RenderError::usage(format!(
                "batch output path collision at item #{index} (id='{id}'): '{}' was already targeted by an earlier item",
                output_path.display()
            )));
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

    let manifest_path = resolve_manifest_path(args.target.output.as_deref(), &prepared_items);
    let prior_succeeded = if args.frames.resume {
        load_prior_succeeded(&manifest_path, &source_sha256, &render_config_sha256)
    } else {
        HashMap::new()
    };

    let mut manifest = BatchManifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        engine_version: env!("CARGO_PKG_VERSION").to_string(),
        source_path: resolved_input.display().to_string(),
        source_sha256,
        render_config_sha256,
        data_path: data_path.display().to_string(),
        data_sha256,
        format,
        total_items: prepared_items.len(),
        succeeded: 0,
        skipped_resumed: 0,
        failed: 0,
        dry_run: args.batch.dry_run,
        items: prepared_items
            .iter()
            .map(|item| BatchItemRecord {
                index: item.index,
                id: item.id.clone(),
                status: if args.batch.dry_run {
                    "planned".into()
                } else {
                    "pending".into()
                },
                duration_ms: 0,
                effective_inputs: item.effective_json.clone(),
                inputs_sha256: item.inputs_sha256.clone(),
                output_path: item.output_path.display().to_string(),
                output_sha256: None,
                error: None,
            })
            .collect(),
    };

    let preset_name = args.target.preset.map(CliExportPreset::as_str);
    let explicit_canvas = base_build_overrides.canvas.is_some();

    if args.batch.dry_run {
        for (idx, item) in prepared_items.iter().enumerate() {
            let started = Instant::now();
            let row_overrides =
                base_build_overrides.clone().with_input_values(item.overrides.clone());
            build_row_target(&prepared, &row_overrides, preset_name, explicit_canvas).map_err(
                |e| RenderError::runtime(format!("item #{} ('{}'): {e}", item.index, item.id)),
            )?;
            manifest.items[idx].duration_ms = started.elapsed().as_millis() as u64;
        }
        if write_manifest {
            write_manifest_atomic(&manifest_path, &manifest).map_err(RenderError::runtime)?;
        }
        emit_summary(format!(
            "Dry-run validated {} item(s) ({})",
            manifest.total_items,
            format.ext()
        ));
        return Ok(manifest);
    }

    let total = prepared_items.len();
    for (idx, item) in prepared_items.iter().enumerate() {
        let started = Instant::now();

        if args.frames.resume
            && let Some(existing_sha) = check_resumable_item(item, &prior_succeeded)
        {
            manifest.items[idx].status = "skipped_resumed".into();
            manifest.items[idx].output_sha256 = Some(existing_sha);
            manifest.items[idx].duration_ms = started.elapsed().as_millis() as u64;
            recompute_counts(&mut manifest);
            if write_manifest {
                write_manifest_atomic(&manifest_path, &manifest).map_err(RenderError::runtime)?;
            }
            info!("[{}/{}] skipped (resumed) -> {}", idx + 1, total, item.output_path.display());
            continue;
        }

        let row_overrides = base_build_overrides.clone().with_input_values(item.overrides.clone());
        match render_row(
            &prepared,
            &args,
            format,
            &row_overrides,
            preset_name,
            explicit_canvas,
            &item.output_path,
        ) {
            Ok(summary) => {
                let out_sha = if write_manifest {
                    Some(sha256_file(&item.output_path).map_err(RenderError::runtime)?)
                } else {
                    None
                };
                manifest.items[idx].status = "succeeded".into();
                manifest.items[idx].output_sha256 = out_sha;
                manifest.items[idx].error = None;
                manifest.items[idx].duration_ms = started.elapsed().as_millis() as u64;
                recompute_counts(&mut manifest);
                if write_manifest {
                    write_manifest_atomic(&manifest_path, &manifest)
                        .map_err(RenderError::runtime)?;
                }
                emit_summary(format!("[{}/{}] {summary}", idx + 1, total));
            },
            Err(err) => {
                manifest.items[idx].status = "failed".into();
                manifest.items[idx].error = Some(err.message.clone());
                manifest.items[idx].duration_ms = started.elapsed().as_millis() as u64;
                recompute_counts(&mut manifest);
                if write_manifest {
                    write_manifest_atomic(&manifest_path, &manifest)
                        .map_err(RenderError::runtime)?;
                }
                error!("[{}/{}] failed ({}): {}", idx + 1, total, item.id, err.message);
                if args.batch.fail_fast {
                    break;
                }
            },
        }
    }

    recompute_counts(&mut manifest);
    if write_manifest {
        write_manifest_atomic(&manifest_path, &manifest).map_err(RenderError::runtime)?;
    }

    emit_summary(format!(
        "Batch finished: {} succeeded, {} resumed, {} failed (total {})",
        manifest.succeeded, manifest.skipped_resumed, manifest.failed, manifest.total_items
    ));
    Ok(manifest)
}

fn resolve_batch_format(
    explicit: Option<RenderFormat>,
    output: Option<&Path>,
    at: Option<f64>,
    preset: Option<CliExportPreset>,
) -> Result<RenderFormat, String> {
    let format = if let Some(fmt) = explicit {
        fmt
    } else if let Some(out) = output {
        let s = out.to_string_lossy();
        let is_dir_like = !s.contains('{')
            && (s.ends_with('/') || s.ends_with('\\') || out.is_dir() || out.extension().is_none());
        if is_dir_like {
            default_batch_format(at, preset)
        } else if let Some(ext) = crate::output_format::normalized_ext(out) {
            if ext.contains('{') {
                default_batch_format(at, preset)
            } else {
                use crate::output_format::OutputFormat;
                match OutputFormat::from_ext(&ext) {
                    Some(OutputFormat::Mp4) => RenderFormat::Mp4,
                    Some(OutputFormat::Webm) => RenderFormat::Webm,
                    Some(OutputFormat::Mov) => RenderFormat::Mov,
                    Some(OutputFormat::Png) => RenderFormat::Png,
                    Some(OutputFormat::Webp) => RenderFormat::Webp,
                    Some(OutputFormat::Jpg) => RenderFormat::Jpg,
                    Some(OutputFormat::Gif) => RenderFormat::Gif,
                    _ => {
                        return Err(format!(
                            "unsupported batch output extension '.{ext}'; expected .mp4, .webm, .mov, .png, .webp, .jpg, .gif, or a directory"
                        ));
                    },
                }
            }
        } else {
            default_batch_format(at, preset)
        }
    } else {
        default_batch_format(at, preset)
    };

    if !matches!(
        format,
        RenderFormat::Mp4
            | RenderFormat::Webm
            | RenderFormat::Mov
            | RenderFormat::Png
            | RenderFormat::Webp
            | RenderFormat::Jpg
            | RenderFormat::Gif
    ) {
        return Err(format!(
            "format '{}' is not supported with `--data`; supported batch formats: mp4, webm, mov, png, webp, jpg, gif",
            format.ext()
        ));
    }
    Ok(format)
}

fn default_batch_format(at: Option<f64>, preset: Option<CliExportPreset>) -> RenderFormat {
    if at.is_some() {
        RenderFormat::Png
    } else if preset == Some(CliExportPreset::ArticleGif) {
        RenderFormat::Gif
    } else {
        RenderFormat::Mp4
    }
}

fn compute_source_sha256(
    resolved_input: &Path,
    prepared: &PreparedScene,
) -> Result<String, RenderError> {
    let entry_bytes = std::fs::read(resolved_input).map_err(|e| {
        RenderError::runtime(format!("failed to read '{}': {e}", resolved_input.display()))
    })?;
    let mut paths: Vec<&Path> = prepared.graph.loaded_paths().collect();
    paths.sort();
    paths.dedup();
    let mut hasher = Sha256::new();
    hasher.update(&entry_bytes);
    for dep_path in paths {
        hasher.update([0u8]);
        hasher.update(dep_path.to_string_lossy().as_bytes());
        hasher.update([0u8]);
        if let Ok(bytes) = std::fs::read(dep_path) {
            hasher.update(&bytes);
        }
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

fn inspect_work_schema(
    prepared: &PreparedScene,
    base_overrides: &BuildOverrides,
) -> Result<(WorkInputSchema, BTreeMap<String, Value>), String> {
    let (target, diagnostics) = prepared.build(base_overrides);
    // Surface config syntax errors (invalid `inputs:` declaration itself), while ignoring
    // missing required inputs because `--data` rows supply them.
    for diag in &diagnostics {
        if diag.is_error() && !diag.message.contains("has no default and was not supplied") {
            return Err(format_diagnostic(diag));
        }
    }
    let mut evaluated_defines = BTreeMap::new();
    let eff = target.effective_work_inputs();
    for (dk, _) in &base_overrides.defines {
        if let Some(val) = eff.get(dk) {
            evaluated_defines.insert(dk.clone(), val.clone());
        }
    }
    Ok((target.work_input_schema().clone(), evaluated_defines))
}

fn compute_render_config_sha256(args: &RenderArgs, format: RenderFormat) -> String {
    let fingerprint = format!(
        "engine={}|fmt={}|preset={:?}|scene={:?}|at={:?}|w={:?}|h={:?}|fps={:?}|dur={:?}|hold={:?}|transparent={}|no_audio={}|no_subtitles={}|debug_bounds={}|grayscale={}|codec={:?}|encode_speed={:?}|threads={:?}|poster_time={:?}|canvas={:?}",
        env!("CARGO_PKG_VERSION"),
        format.ext(),
        args.target.preset,
        args.target.scene,
        args.target.at.map(f64::to_bits),
        args.canvas.width,
        args.canvas.height,
        args.canvas.fps.map(|f| (f.numerator.to_bits(), f.denominator)),
        args.canvas.duration.map(f64::to_bits),
        args.canvas.hold,
        args.encode.transparent,
        args.encode.no_audio,
        args.encode.no_subtitles,
        args.encode.debug_bounds,
        args.encode.grayscale,
        args.encode.codec,
        args.encode.encode_speed,
        args.encode.threads,
        args.poster.poster_time.map(f64::to_bits),
        args.target.set.canvas(),
    );
    sha256_hex(fingerprint.as_bytes())
}

fn build_row_target(
    prepared: &PreparedScene,
    overrides: &BuildOverrides,
    export_preset: Option<&str>,
    explicit_canvas: bool,
) -> Result<(BuildTarget, BuildOverrides), String> {
    let (target, diagnostics) = prepared.build(overrides);
    if let Some(err) = first_error_diagnostic(&diagnostics) {
        return Err(err);
    }
    if let Some((pw, ph, preset_name, cw, ch)) =
        preset_reflow_canvas(&target, export_preset, explicit_canvas)
    {
        info!(
            "Reflowing logical canvas from {cw}x{ch} to {pw}x{ph} to match preset '{preset_name}'"
        );
        let effective = overrides.clone().with_canvas((pw, ph));
        let (rebuilt, rebuilt_diags) = prepared.build(&effective);
        if let Some(err) = first_error_diagnostic(&rebuilt_diags) {
            return Err(err);
        }
        return Ok((rebuilt, effective));
    }
    Ok((target, overrides.clone()))
}

fn first_error_diagnostic(diagnostics: &[Diagnostic]) -> Option<String> {
    let errors: Vec<String> =
        diagnostics.iter().filter(|d| d.is_error()).map(format_diagnostic).collect();
    (!errors.is_empty()).then(|| errors.join("\n"))
}

fn render_row(
    prepared: &PreparedScene,
    args: &RenderArgs,
    format: RenderFormat,
    row_overrides: &BuildOverrides,
    preset_name: Option<&str>,
    explicit_canvas: bool,
    output_path: &Path,
) -> Result<String, RenderError> {
    let (target, effective_overrides) =
        build_row_target(prepared, row_overrides, preset_name, explicit_canvas)
            .map_err(RenderError::runtime)?;
    if let Some(parent) = output_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| {
            RenderError::runtime(format!(
                "failed to create output directory '{}': {e}",
                parent.display()
            ))
        })?;
    }
    match format {
        RenderFormat::Png | RenderFormat::Webp | RenderFormat::Jpg => render_image_target(
            &target,
            args.canvas.width,
            args.canvas.height,
            args.target.at.unwrap_or(0.0),
            output_path,
            args.encode.debug_bounds,
            args.encode.grayscale,
            args.encode.transparent,
            preset_name,
        ),
        RenderFormat::Mp4 | RenderFormat::Webm | RenderFormat::Mov => {
            let fps = args.canvas.fps.map(fps_to_u32).unwrap_or(30);
            // Default to IncrementalMode::Never in `--data` mode to avoid chapter cache churn
            // across per-row variants unless the caller explicitly passed `--incremental=always`.
            let incremental =
                (args.encode.incremental == IncrementalMode::Always).then(|| IncrementalRequest {
                    mode: IncrementalMode::Always,
                    cache_dir: args.encode.cache_dir.clone(),
                    dependencies: args.encode.dependency.clone(),
                });
            render_video_target(
                &prepared.input,
                &target,
                &prepared.graph,
                &effective_overrides,
                args.target.scene.as_deref(),
                args.encode.no_audio,
                args.encode.no_subtitles,
                args.canvas.width,
                args.canvas.height,
                fps,
                args.canvas.duration,
                args.canvas.hold,
                output_path,
                args.encode.debug_bounds,
                export::ExportSettings {
                    max_render_threads: args.encode.threads,
                    video_codec: args.encode.codec,
                    h264_preset: args.encode.encode_speed,
                    transparent: args.encode.transparent,
                },
                preset_name,
                incremental,
            )
        },
        RenderFormat::Gif => render_gif_target(
            &target,
            args.canvas.width,
            args.canvas.height,
            args.canvas.fps.map(fps_to_u32),
            args.canvas.duration,
            args.canvas.hold,
            output_path,
            args.encode.debug_bounds,
            args.encode.threads,
            args.encode.transparent,
            preset_name,
            None,
            args.poster.poster_time,
        ),
        other => Err(RenderError::usage(format!(
            "format '{}' is not supported with `--data`",
            other.ext()
        ))),
    }
}

fn resolve_manifest_path(output_arg: Option<&Path>, items: &[PreparedBatchItem]) -> PathBuf {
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
    let actual_sha = sha256_file(&item.output_path).ok()?;
    (actual_sha == *expected_out_sha).then(|| expected_out_sha.clone())
}

fn recompute_counts(manifest: &mut BatchManifest) {
    manifest.succeeded = manifest.items.iter().filter(|i| i.status == "succeeded").count();
    manifest.skipped_resumed =
        manifest.items.iter().filter(|i| i.status == "skipped_resumed").count();
    manifest.failed = manifest.items.iter().filter(|i| i.status == "failed").count();
}

fn write_manifest_atomic(manifest_path: &Path, manifest: &BatchManifest) -> Result<(), String> {
    let mut payload = serde_json::to_vec_pretty(manifest)
        .map_err(|e| format!("failed to serialize batch manifest: {e}"))?;
    payload.push(b'\n');
    crate::fs_atomic::write_bytes_atomic(manifest_path, &payload)
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
