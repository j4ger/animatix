//! Independent PNG/WebP frame-sequence export separate from regression baselines.

pub mod schedule;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use animatix::composition::Composition;
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};

use crate::encode::ExportError;
use crate::offscreen::OffscreenRenderer;

pub use schedule::{
    EndpointPolicy, FpsRate, FrameFormat, FrameNamingPattern, FrameSchedule, FrameScheduleEntry,
};

/// Overwrite and resume policy for frame-sequence exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverwritePolicy {
    /// Refuse to run if any target frame file already exists (safe default).
    #[default]
    FailIfExists,
    /// Atomically replace existing frame files.
    Replace,
    /// Skip already-present valid frame files with matching dimensions (`--resume`).
    SkipExisting,
}

/// Configuration for [`FrameSequenceExporter`].
#[derive(Debug, Clone)]
pub struct FrameSequenceConfig {
    pub output_dir: PathBuf,
    pub width: u32,
    pub height: u32,
    pub format: FrameFormat,
    pub fps: FpsRate,
    pub start_s: f64,
    pub end_s: f64,
    pub endpoint_policy: EndpointPolicy,
    pub pattern: FrameNamingPattern,
    pub overwrite: OverwritePolicy,
    pub max_retries: u32,
    pub write_manifest: bool,
    pub grayscale: bool,
    pub debug_options: DebugRenderOptions,
}

/// One frame entry in `manifest.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct ManifestFrameEntry {
    pub index: usize,
    pub time_s: f64,
    pub file: String,
}

/// Machine-readable manifest written beside exported frame sequences when enabled.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSequenceManifest {
    pub format: FrameFormat,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub fps_label: String,
    pub start_s: f64,
    pub end_s: f64,
    pub endpoint_policy: EndpointPolicy,
    pub ffmpeg_pattern: String,
    pub frames: Vec<ManifestFrameEntry>,
}

impl FrameSequenceManifest {
    /// Render this manifest as deterministic pretty-printed JSON.
    pub fn to_json_pretty(&self) -> String {
        let policy = match self.endpoint_policy {
            EndpointPolicy::HalfOpen => "half-open",
            EndpointPolicy::IncludeEnd => "include-end",
        };
        let mut out = String::from("{\n");
        out.push_str(&format!("  \"format\": \"{}\",\n", self.format));
        out.push_str(&format!("  \"width\": {},\n", self.width));
        out.push_str(&format!("  \"height\": {},\n", self.height));
        out.push_str(&format!("  \"fps\": {},\n", self.fps));
        out.push_str(&format!("  \"fps_label\": \"{}\",\n", json_escape(&self.fps_label)));
        out.push_str(&format!("  \"start_s\": {},\n", self.start_s));
        out.push_str(&format!("  \"end_s\": {},\n", self.end_s));
        out.push_str(&format!("  \"endpoint_policy\": \"{policy}\",\n"));
        out.push_str(&format!(
            "  \"ffmpeg_pattern\": \"{}\",\n",
            json_escape(&self.ffmpeg_pattern)
        ));
        out.push_str("  \"frames\": [\n");
        for (idx, frame) in self.frames.iter().enumerate() {
            let comma = if idx + 1 == self.frames.len() {
                ""
            } else {
                ","
            };
            out.push_str(&format!(
                "    {{\"index\": {}, \"time_s\": {}, \"file\": \"{}\"}}{comma}\n",
                frame.index,
                frame.time_s,
                json_escape(&frame.file)
            ));
        }
        out.push_str("  ]\n}\n");
        out
    }
}

fn json_escape(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Summary returned after a completed frame-sequence export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSequenceReport {
    pub output_dir: PathBuf,
    pub rendered_frames: usize,
    pub skipped_frames: usize,
    pub total_frames: usize,
    pub manifest_path: Option<PathBuf>,
    pub files: Vec<PathBuf>,
}

/// RAII guard for sibling `.part` temporary files ensuring zero corrupt half-written outputs.
struct PartFileGuard {
    part_path: PathBuf,
    committed: bool,
}

impl PartFileGuard {
    fn new(dest: &Path) -> Self {
        let pid = std::process::id();
        let file_name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("frame");
        let part_path = dest.with_file_name(format!(".{file_name}.{pid}.part"));
        Self {
            part_path,
            committed: false,
        }
    }

    fn path(&self) -> &Path {
        &self.part_path
    }

    fn commit(mut self, dest: &Path, cancel: Option<&AtomicBool>) -> Result<(), ExportError> {
        check_cancelled(cancel)?;
        fs::rename(&self.part_path, dest)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for PartFileGuard {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.part_path);
        }
    }
}

/// Independent PNG/WebP frame-sequence exporter.
pub struct FrameSequenceExporter;

impl FrameSequenceExporter {
    /// Export a single-scene [`Timeline`] to a frame sequence.
    pub fn export_timeline(
        timeline: &Timeline,
        config: &FrameSequenceConfig,
        cancel: Option<&AtomicBool>,
    ) -> Result<FrameSequenceReport, ExportError> {
        check_cancelled(cancel)?;
        let mut renderer =
            OffscreenRenderer::new_strict().map_err(ExportError::RendererCreation)?;
        let dims = SceneDimensions {
            width: config.width,
            height: config.height,
        };
        let debug_options = config.debug_options;
        Self::export_with(config, cancel, |entry| {
            let frame = renderer
                .render_canvas(timeline, entry.time_s, dims, debug_options)
                .map_err(|msg| ExportError::FrameRender {
                    frame: entry.index,
                    message: format!("t={:.3}s: {msg}", entry.time_s),
                })?;
            Ok(frame.rgba.to_vec())
        })
    }

    /// Export a multi-scene [`Composition`] (including transitions) to a frame sequence.
    pub fn export_composition(
        composition: &Composition,
        config: &FrameSequenceConfig,
        cancel: Option<&AtomicBool>,
    ) -> Result<FrameSequenceReport, ExportError> {
        check_cancelled(cancel)?;
        if !composition.has_scenes() {
            return Err(ExportError::FrameRender {
                frame: 0,
                message: "Composition has no scenes to render".into(),
            });
        }
        let mut renderer =
            OffscreenRenderer::new_strict().map_err(ExportError::RendererCreation)?;
        let dims = SceneDimensions {
            width: config.width,
            height: config.height,
        };
        let debug_options = config.debug_options;
        Self::export_with(config, cancel, |entry| {
            let (scene_name, local_time_s, transition_blend) = composition.evaluate(entry.time_s);
            let frame = if let Some(blend) = transition_blend {
                let from = composition.scenes.get(&blend.from_scene).ok_or_else(|| {
                    ExportError::FrameRender {
                        frame: entry.index,
                        message: format!("From scene '{}' not found", blend.from_scene),
                    }
                })?;
                let to = composition.scenes.get(&blend.to_scene).ok_or_else(|| {
                    ExportError::FrameRender {
                        frame: entry.index,
                        message: format!("To scene '{}' not found", blend.to_scene),
                    }
                })?;
                renderer.render_canvas_transition(
                    &from.timeline,
                    blend.from_local,
                    &to.timeline,
                    blend.to_local,
                    blend.progress as f32,
                    blend.id.clone(),
                    blend.easing,
                    dims,
                    debug_options,
                )
            } else {
                let scene = composition.scenes.get(&scene_name).ok_or_else(|| {
                    ExportError::FrameRender {
                        frame: entry.index,
                        message: format!("Scene '{}' not found", scene_name),
                    }
                })?;
                renderer.render_canvas(&scene.timeline, local_time_s, dims, debug_options)
            };
            frame.map(|f| f.rgba.to_vec()).map_err(|msg| ExportError::FrameRender {
                frame: entry.index,
                message: format!("t={:.3}s: {msg}", entry.time_s),
            })
        })
    }

    /// Export a frame sequence using a custom RGBA8 frame producer.
    pub fn export_with<F>(
        config: &FrameSequenceConfig,
        cancel: Option<&AtomicBool>,
        mut render_frame: F,
    ) -> Result<FrameSequenceReport, ExportError>
    where
        F: FnMut(FrameScheduleEntry) -> Result<Vec<u8>, ExportError>,
    {
        if config.width == 0 || config.height == 0 {
            return Err(ExportError::Internal(format!(
                "output dimensions must be non-zero, got {}x{}",
                config.width, config.height
            )));
        }
        check_cancelled(cancel)?;
        let schedule = FrameSchedule::compute(
            config.fps,
            config.start_s,
            config.end_s,
            config.endpoint_policy,
        )?;
        let total = schedule.entries.len();
        fs::create_dir_all(&config.output_dir)?;

        let planned: Vec<(FrameScheduleEntry, String, PathBuf)> = schedule
            .entries
            .iter()
            .copied()
            .map(|entry| {
                let name = config.pattern.format_filename(entry.index, total, config.format);
                let path = config.output_dir.join(&name);
                (entry, name, path)
            })
            .collect();

        if config.overwrite == OverwritePolicy::FailIfExists {
            for (_, _, path) in &planned {
                if path.exists() {
                    return Err(ExportError::Internal(format!(
                        "refusing to overwrite existing frame '{}'; pass --overwrite or --resume",
                        path.display()
                    )));
                }
            }
        }

        let mut rendered_frames = 0usize;
        let mut skipped_frames = 0usize;
        let mut manifest_entries = Vec::with_capacity(total);
        let mut files = Vec::with_capacity(total);

        for (entry, file_name, dest_path) in planned {
            check_cancelled(cancel)?;
            if config.overwrite == OverwritePolicy::SkipExisting
                && is_valid_existing_frame(&dest_path, config.width, config.height, config.format)
            {
                skipped_frames += 1;
                manifest_entries.push(ManifestFrameEntry {
                    index: entry.index,
                    time_s: entry.time_s,
                    file: file_name,
                });
                files.push(dest_path);
                continue;
            }

            render_and_write_with_retries(entry, &dest_path, config, cancel, &mut render_frame)?;
            rendered_frames += 1;
            manifest_entries.push(ManifestFrameEntry {
                index: entry.index,
                time_s: entry.time_s,
                file: file_name,
            });
            files.push(dest_path);
        }

        let manifest_path = if config.write_manifest {
            check_cancelled(cancel)?;
            let manifest = FrameSequenceManifest {
                format: config.format,
                width: config.width,
                height: config.height,
                fps: config.fps.as_f64(),
                fps_label: config.fps.to_string(),
                start_s: config.start_s,
                end_s: config.end_s,
                endpoint_policy: config.endpoint_policy,
                ffmpeg_pattern: config.pattern.ffmpeg_pattern(total, config.format),
                frames: manifest_entries,
            };
            let path = config.output_dir.join("manifest.json");
            write_atomic_bytes(&path, manifest.to_json_pretty().as_bytes(), cancel)?;
            Some(path)
        } else {
            None
        };

        Ok(FrameSequenceReport {
            output_dir: config.output_dir.clone(),
            rendered_frames,
            skipped_frames,
            total_frames: total,
            manifest_path,
            files,
        })
    }
}

fn render_and_write_with_retries<F>(
    entry: FrameScheduleEntry,
    dest_path: &Path,
    config: &FrameSequenceConfig,
    cancel: Option<&AtomicBool>,
    render_frame: &mut F,
) -> Result<(), ExportError>
where
    F: FnMut(FrameScheduleEntry) -> Result<Vec<u8>, ExportError>,
{
    let attempts = config.max_retries.saturating_add(1);
    let mut last_err: Option<ExportError> = None;
    for _ in 0..attempts {
        check_cancelled(cancel)?;
        match render_frame(entry).and_then(|rgba| {
            encode_and_commit_frame(
                dest_path,
                config.width,
                config.height,
                &rgba,
                config.format,
                config.grayscale,
                cancel,
            )
        }) {
            Ok(()) => return Ok(()),
            Err(ExportError::Cancelled) => return Err(ExportError::Cancelled),
            Err(err) => last_err = Some(err),
        }
    }
    let detail = last_err.map(|e| e.to_string()).unwrap_or_else(|| "unknown error".into());
    Err(ExportError::FrameRender {
        frame: entry.index,
        message: format!("failed after {attempts} attempt(s) at t={:.3}s: {detail}", entry.time_s),
    })
}

fn encode_and_commit_frame(
    dest_path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
    format: FrameFormat,
    grayscale: bool,
    cancel: Option<&AtomicBool>,
) -> Result<(), ExportError> {
    check_cancelled(cancel)?;
    let mut img = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| ExportError::ImageEncode("RGBA buffer size mismatch".into()))?;
    if grayscale {
        for pixel in img.pixels_mut() {
            let [r, g, b, a] = pixel.0;
            let gray =
                ((u32::from(r) * 19_595 + u32::from(g) * 38_470 + u32::from(b) * 7_471 + 32_768)
                    >> 16) as u8;
            *pixel = image::Rgba([gray, gray, gray, a]);
        }
    }
    let guard = PartFileGuard::new(dest_path);
    {
        let file = fs::File::create(guard.path())?;
        let mut writer = std::io::BufWriter::new(file);
        img.write_to(&mut writer, format.image_format())
            .map_err(|e| ExportError::ImageEncode(e.to_string()))?;
        writer.flush()?;
    }
    guard.commit(dest_path, cancel)
}

fn write_atomic_bytes(
    dest_path: &Path,
    bytes: &[u8],
    cancel: Option<&AtomicBool>,
) -> Result<(), ExportError> {
    let guard = PartFileGuard::new(dest_path);
    {
        let mut file = fs::File::create(guard.path())?;
        file.write_all(bytes)?;
        file.flush()?;
    }
    guard.commit(dest_path, cancel)
}

fn is_valid_existing_frame(path: &Path, width: u32, height: u32, format: FrameFormat) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let Ok(img) = image::load_from_memory_with_format(&bytes, format.image_format()) else {
        return false;
    };
    img.width() == width && img.height() == height
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), ExportError> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(ExportError::Cancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(dir: &Path) -> FrameSequenceConfig {
        FrameSequenceConfig {
            output_dir: dir.to_path_buf(),
            width: 8,
            height: 6,
            format: FrameFormat::Png,
            fps: FpsRate::integer(4).unwrap(),
            start_s: 0.0,
            end_s: 1.0,
            endpoint_policy: EndpointPolicy::HalfOpen,
            pattern: FrameNamingPattern::default(),
            overwrite: OverwritePolicy::FailIfExists,
            max_retries: 0,
            write_manifest: true,
            grayscale: false,
            debug_options: DebugRenderOptions::default(),
        }
    }

    #[test]
    fn schedule_handles_half_open_closed_rational_and_zero_duration() {
        let half = FrameSchedule::compute(
            FpsRate::integer(4).unwrap(),
            0.0,
            1.0,
            EndpointPolicy::HalfOpen,
        )
        .unwrap();
        assert_eq!(half.entries.len(), 4);
        assert!((half.entries[3].time_s - 0.75).abs() < 1e-6);

        let closed = FrameSchedule::compute(
            FpsRate::integer(4).unwrap(),
            0.0,
            1.0,
            EndpointPolicy::IncludeEnd,
        )
        .unwrap();
        assert_eq!(closed.entries.len(), 5);
        assert!((closed.entries[4].time_s - 1.0).abs() < 1e-6);

        let zero = FrameSchedule::compute(
            FpsRate::rational(30_000, 1001).unwrap(),
            0.5,
            0.5,
            EndpointPolicy::HalfOpen,
        )
        .unwrap();
        assert_eq!(zero.entries.len(), 1);
        assert!((zero.entries[0].time_s - 0.5).abs() < 1e-9);

        assert!(
            FrameSchedule::compute(
                FpsRate::integer(10).unwrap(),
                2.0,
                1.0,
                EndpointPolicy::HalfOpen
            )
            .is_err()
        );
    }

    #[test]
    fn pattern_widens_padding_and_rejects_path_traversal() {
        let pat = FrameNamingPattern::parse("shot_{index:02}").unwrap();
        assert_eq!(pat.format_filename(5, 1000, FrameFormat::Png), "shot_005.png");
        assert_eq!(pat.ffmpeg_pattern(1000, FrameFormat::WebP), "shot_%03d.webp");

        let printf = FrameNamingPattern::parse("seq_%04d.webp").unwrap();
        assert_eq!(printf.format_filename(12, 50, FrameFormat::WebP), "seq_0012.webp");

        assert!(FrameNamingPattern::parse("../escape_{index:04}").is_err());
        assert!(FrameNamingPattern::parse("sub/frame_{index:04}").is_err());
        assert!(FrameNamingPattern::parse(".hidden_{index:04}").is_err());
    }

    #[test]
    fn overwrite_fail_replace_and_resume_skip_existing_valid_frames() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(dir.path());
        let solid = [40u8, 120, 200, 255].repeat(8 * 6);

        let first = FrameSequenceExporter::export_with(&cfg, None, |_| Ok(solid.clone())).unwrap();
        assert_eq!(first.rendered_frames, 4);
        assert_eq!(first.skipped_frames, 0);
        assert!(first.manifest_path.as_ref().unwrap().is_file());

        // Safe default refuses to overwrite.
        assert!(FrameSequenceExporter::export_with(&cfg, None, |_| Ok(solid.clone())).is_err());

        // Resume skips all 4 valid frames without invoking producer.
        cfg.overwrite = OverwritePolicy::SkipExisting;
        let mut called = 0usize;
        let resumed = FrameSequenceExporter::export_with(&cfg, None, |_| {
            called += 1;
            Ok(solid.clone())
        })
        .unwrap();
        assert_eq!(called, 0);
        assert_eq!(resumed.skipped_frames, 4);
        assert_eq!(resumed.rendered_frames, 0);

        // Corrupt frame 2 and verify resume re-renders only frame 2.
        fs::write(&first.files[2], b"corrupt").unwrap();
        let resumed_partial = FrameSequenceExporter::export_with(&cfg, None, |_| {
            called += 1;
            Ok(solid.clone())
        })
        .unwrap();
        assert_eq!(called, 1);
        assert_eq!(resumed_partial.rendered_frames, 1);
        assert_eq!(resumed_partial.skipped_frames, 3);
    }

    #[test]
    fn cancellation_leaves_zero_part_files_and_retries_recover_transient_errors() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(dir.path());
        cfg.format = FrameFormat::WebP;
        cfg.max_retries = 2;
        let solid = [200u8, 80, 40, 255].repeat(8 * 6);

        let mut fail_once = true;
        let retried = FrameSequenceExporter::export_with(&cfg, None, |entry| {
            if entry.index == 1 && fail_once {
                fail_once = false;
                return Err(ExportError::FrameRender {
                    frame: entry.index,
                    message: "transient GPU readback glitch".into(),
                });
            }
            Ok(solid.clone())
        })
        .unwrap();
        assert_eq!(retried.rendered_frames, 4);

        let cancel_dir = tempfile::tempdir().unwrap();
        let cancel_cfg = test_config(cancel_dir.path());
        let cancel = AtomicBool::new(false);
        let err = FrameSequenceExporter::export_with(&cancel_cfg, Some(&cancel), |entry| {
            if entry.index == 2 {
                cancel.store(true, Ordering::Relaxed);
            }
            Ok(solid.clone())
        })
        .unwrap_err();
        assert!(matches!(err, ExportError::Cancelled));

        let leftover_parts: Vec<_> = fs::read_dir(cancel_dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftover_parts.is_empty());
    }
}
