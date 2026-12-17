use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use animatix::timeline::assets::AssetCache;
use animatix::timeline::image::SceneImage;
use animatix::timeline::video::{VideoAsset, VideoLoader, VideoMetadata};

use crate::encode::ffmpeg_sidecar;

/// Create the cache used by a native CLI or workbench document.
pub fn native_asset_cache() -> Arc<AssetCache> {
    let mut cache = AssetCache::new();
    cache.set_video_loader(Arc::new(NativeLoader));
    Arc::new(cache)
}

#[derive(Default)]
struct NativeLoader;

impl VideoLoader for NativeLoader {
    fn open(&self, path: &Path) -> Result<Arc<dyn VideoAsset>, String> {
        let path = path
            .canonicalize()
            .map_err(|err| format!("Could not open local video '{}': {err}", path.display()))?;
        if !path.is_file()
            || !path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
                ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("mov")
            })
        {
            return Err(format!("Video expects a local MP4 or MOV file: '{}'", path.display()));
        }
        let media = probe_media(&path)?;
        Ok(Arc::new(NativeAsset { path, media }))
    }
}

struct ProbedMedia {
    metadata: VideoMetadata,
    video_start_s: f64,
}

#[derive(Debug)]
struct NativeAsset {
    path: PathBuf,
    media: ProbedMedia,
}

impl std::fmt::Debug for ProbedMedia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbedMedia")
            .field("metadata", &self.metadata)
            .field("video_start_s", &self.video_start_s)
            .finish()
    }
}

impl VideoAsset for NativeAsset {
    fn metadata(&self) -> VideoMetadata {
        self.media.metadata
    }

    fn frame_at(&self, time_s: f64) -> Result<Option<SceneImage>, String> {
        if !time_s.is_finite()
            || time_s < self.media.video_start_s
            || time_s >= self.media.metadata.duration_s
        {
            return Ok(None);
        }
        let [w, h] = self.media.metadata.display_size;
        let expected_bytes = (w as usize)
            .checked_mul(h as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "Video frame dimensions overflow".to_owned())?;

        let ffmpeg_bin = ffmpeg_sidecar::resolve_ffmpeg()?;
        let mut cmd = ffmpeg_sidecar::command_for(&ffmpeg_bin);
        cmd.args(["-hide_banner", "-loglevel", "error"])
            .args(["-ss", &format!("{time_s:.6}")])
            .arg("-i")
            .arg(&self.path)
            .args([
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let out = cmd
            .output()
            .map_err(|err| format!("Failed to invoke ffmpeg for video frame: {err}"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "Failed to decode video frame from '{}': {}",
                self.path.display(),
                stderr.trim()
            ));
        }
        if out.stdout.len() < expected_bytes {
            return Ok(None);
        }
        let mut pixels = out.stdout;
        pixels.truncate(expected_bytes);
        Ok(Some(SceneImage::from_rgba8(w, h, pixels)))
    }
}

fn resolve_ffprobe_command() -> Result<std::process::Command, String> {
    if let Ok(ffmpeg_bin) = ffmpeg_sidecar::resolve_ffmpeg() {
        let probe_name = if cfg!(windows) {
            "ffprobe.exe"
        } else {
            "ffprobe"
        };
        if let Some(dir) = ffmpeg_bin.path.parent() {
            let sibling = dir.join(probe_name);
            if sibling.is_file() {
                let mut cmd = std::process::Command::new(sibling);
                if ffmpeg_bin.sanitize_appimage_env {
                    cmd.env_remove("LD_LIBRARY_PATH");
                }
                return Ok(cmd);
            }
        }
    }
    Ok(std::process::Command::new("ffprobe"))
}

fn probe_media(path: &Path) -> Result<ProbedMedia, String> {
    let mut cmd = resolve_ffprobe_command()?;
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height,start_time,duration:format=duration",
        "-of",
        "default=noprint_wrappers=1",
    ])
    .arg(path)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let out = cmd
        .output()
        .map_err(|err| format!("Failed to invoke ffprobe for '{}': {err}", path.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Failed to probe video '{}': {}", path.display(), stderr.trim()));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut video_start_s: f64 = 0.0;
    let mut duration_s: Option<f64> = None;

    for line in stdout.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim() {
            "width" => width = v.trim().parse().ok(),
            "height" => height = v.trim().parse().ok(),
            "start_time" => {
                if let Ok(val) = v.trim().parse::<f64>()
                    && val.is_finite()
                {
                    video_start_s = val.max(0.0);
                }
            },
            "duration" => {
                if let Ok(val) = v.trim().parse::<f64>()
                    && val.is_finite()
                    && val > 0.0
                {
                    duration_s = Some(val);
                }
            },
            _ => {},
        }
    }

    let (Some(w), Some(h)) = (width, height) else {
        return Err(format!("Video '{}' does not contain a readable video stream", path.display()));
    };
    let duration_s =
        duration_s.ok_or_else(|| format!("Video '{}' has no readable duration", path.display()))?;

    let audio_start_s = probe_audio_start(path);

    Ok(ProbedMedia {
        metadata: VideoMetadata {
            display_size: [w, h],
            duration_s,
            audio_start_s,
        },
        video_start_s,
    })
}

fn probe_audio_start(path: &Path) -> Option<f64> {
    let mut cmd = resolve_ffprobe_command().ok()?;
    let out = cmd
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=start_time",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next()?.trim();
    if first.is_empty() {
        return None;
    }
    if first.eq_ignore_ascii_case("N/A") {
        return Some(0.0);
    }
    first.parse::<f64>().ok().filter(|v| v.is_finite())
}
