use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use animatix::timeline::assets::AssetCache;
use animatix::timeline::image::SceneImage;
use animatix::timeline::video::{VideoAsset, VideoLoader, VideoMetadata};

use crate::encode::ffmpeg_sidecar;

/// Maximum forward gap (in seconds) that the persistent streaming decoder will
/// step through sequentially before respawning `ffmpeg` with `-ss`.
const MAX_STREAMING_SKIP_S: f64 = 1.0;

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
        Ok(Arc::new(NativeAsset {
            path,
            media,
            decoder: Mutex::new(None),
        }))
    }
}

struct ProbedMedia {
    metadata: VideoMetadata,
    video_start_s: f64,
    /// Sorted presentation timestamps (seconds) of every video frame, probed
    /// once via `ffprobe`. Empty when `ffprobe` is unavailable or fails.
    pts_table: Vec<f64>,
}

/// Persistent sequential `ffmpeg` rawvideo decoder with a 2-frame `[prev, curr]`
/// bracket buffer. Eliminates per-frame process spawns during continuous
/// playback and export while preserving exact PTS frame selection.
struct StreamingDecoder {
    child: Child,
    stdout: BufReader<ChildStdout>,
    /// Index in `pts_table` of the next frame that will be read from `stdout`.
    next_idx: usize,
    /// Most recently delivered frame (`idx <= target_idx`).
    prev: Option<(usize, SceneImage)>,
    /// Lookahead frame immediately following `prev`, if already read.
    curr: Option<(usize, SceneImage)>,
    width: u32,
    height: u32,
    frame_bytes: usize,
}

impl Drop for StreamingDecoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl StreamingDecoder {
    fn spawn(
        path: &Path,
        start_idx: usize,
        start_pts_s: f64,
        width: u32,
        height: u32,
        frame_bytes: usize,
    ) -> Result<Self, String> {
        let ffmpeg_bin = ffmpeg_sidecar::resolve_ffmpeg()?;
        let mut cmd = ffmpeg_sidecar::command_for(&ffmpeg_bin);
        cmd.args(["-hide_banner", "-loglevel", "error"]);
        if start_idx > 0 && start_pts_s > 0.0 {
            cmd.args(["-ss", &format!("{start_pts_s:.6}")]);
        }
        cmd.arg("-i")
            .arg(path)
            .args([
                "-vsync", "0", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut child = cmd
            .spawn()
            .map_err(|err| format!("Failed to spawn streaming ffmpeg decoder: {err}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Streaming ffmpeg decoder missing stdout pipe".to_owned())?;
        Ok(Self {
            child,
            stdout: BufReader::with_capacity(frame_bytes.clamp(65_536, 4 * 1024 * 1024), stdout),
            next_idx: start_idx,
            prev: None,
            curr: None,
            width,
            height,
            frame_bytes,
        })
    }

    fn read_next_frame(&mut self) -> Result<Option<(usize, SceneImage)>, String> {
        let mut buf = vec![0u8; self.frame_bytes];
        match read_exact_or_eof(&mut self.stdout, &mut buf)? {
            true => {
                let idx = self.next_idx;
                self.next_idx += 1;
                Ok(Some((idx, SceneImage::from_rgba8(self.width, self.height, buf))))
            },
            false => Ok(None),
        }
    }

    fn advance_to(&mut self, target_idx: usize) -> Result<Option<SceneImage>, String> {
        if let Some((idx, ref img)) = self.prev
            && idx == target_idx
        {
            return Ok(Some(img.clone()));
        }
        if let Some((idx, ref img)) = self.curr
            && idx == target_idx
        {
            let img = img.clone();
            self.prev = self.curr.take();
            return Ok(Some(img));
        }

        while self.next_idx <= target_idx {
            let Some((idx, img)) = self.read_next_frame()? else {
                return Ok(None);
            };
            if idx == target_idx {
                self.prev = Some((idx, img.clone()));
                self.curr = None;
                return Ok(Some(img));
            }
            self.prev = Some((idx, img));
        }

        Ok(self
            .prev
            .as_ref()
            .filter(|(idx, _)| *idx == target_idx)
            .map(|(_, img)| img.clone()))
    }
}

fn read_exact_or_eof(reader: &mut impl Read, mut buf: &mut [u8]) -> Result<bool, String> {
    let mut read_any = false;
    while !buf.is_empty() {
        match reader.read(buf) {
            Ok(0) => {
                if !read_any {
                    return Ok(false);
                }
                return Ok(false);
            },
            Ok(n) => {
                read_any = true;
                buf = &mut buf[n..];
            },
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(format!("Failed reading streaming ffmpeg frame: {err}")),
        }
    }
    Ok(true)
}

struct NativeAsset {
    path: PathBuf,
    media: ProbedMedia,
    decoder: Mutex<Option<StreamingDecoder>>,
}

impl std::fmt::Debug for NativeAsset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeAsset")
            .field("path", &self.path)
            .field("media", &self.media)
            .finish()
    }
}

impl std::fmt::Debug for ProbedMedia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbedMedia")
            .field("metadata", &self.metadata)
            .field("video_start_s", &self.video_start_s)
            .field("pts_count", &self.pts_table.len())
            .finish()
    }
}

impl NativeAsset {
    fn decode_single_frame(
        &self,
        time_s: f64,
        expected_bytes: usize,
    ) -> Result<Option<SceneImage>, String> {
        let [w, h] = self.media.metadata.display_size;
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

impl VideoAsset for NativeAsset {
    fn metadata(&self) -> VideoMetadata {
        self.media.metadata.clone()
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

        if self.media.pts_table.is_empty() {
            return self.decode_single_frame(time_s, expected_bytes);
        }

        let target_idx = self
            .media
            .pts_table
            .partition_point(|&pts| pts <= time_s + 1e-6)
            .saturating_sub(1);

        let mut guard = self.decoder.lock().unwrap_or_else(|e| e.into_inner());
        let can_reuse = guard.as_ref().is_some_and(|dec| {
            if dec.prev.as_ref().is_some_and(|(idx, _)| *idx == target_idx)
                || dec.curr.as_ref().is_some_and(|(idx, _)| *idx == target_idx)
            {
                return true;
            }
            if target_idx >= dec.next_idx {
                let next_pts = self
                    .media
                    .pts_table
                    .get(dec.next_idx)
                    .copied()
                    .unwrap_or(self.media.metadata.duration_s);
                let target_pts = self.media.pts_table[target_idx];
                (target_pts - next_pts) <= MAX_STREAMING_SKIP_S
            } else {
                false
            }
        });

        if !can_reuse {
            // Drop the old StreamingDecoder first so `kill() + wait()` runs before spawning.
            *guard = None;
            let start_pts = self.media.pts_table[target_idx];
            // When starting within 1.0s of the beginning, decode from frame 0
            // without `-ss` for guaranteed exact 1:1 PTS index alignment.
            let (spawn_idx, spawn_pts) = if start_pts <= MAX_STREAMING_SKIP_S {
                (0, 0.0)
            } else {
                (target_idx, start_pts)
            };
            *guard = Some(StreamingDecoder::spawn(
                &self.path,
                spawn_idx,
                spawn_pts,
                w,
                h,
                expected_bytes,
            )?);
        }

        if let Some(dec) = guard.as_mut() {
            if let Ok(Some(img)) = dec.advance_to(target_idx) {
                return Ok(Some(img));
            }
            // Stream ended unexpectedly (e.g. VFR or container timestamp quirk);
            // drop the decoder and fall back to exact single-frame `-ss` decode.
            *guard = None;
        }
        drop(guard);

        self.decode_single_frame(time_s, expected_bytes)
    }
}

fn probe_pts_table(path: &Path) -> Vec<f64> {
    let Ok(ffmpeg_bin) = ffmpeg_sidecar::resolve_ffmpeg() else {
        return Vec::new();
    };
    let Some(ffprobe_path) = ffmpeg_sidecar::find_sibling_ffprobe(&ffmpeg_bin) else {
        return Vec::new();
    };
    let Ok(out) = Command::new(ffprobe_path)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let mut pts: Vec<f64> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim().trim_end_matches(',');
            trimmed.parse::<f64>().ok().filter(|v| v.is_finite())
        })
        .collect();
    pts.sort_by(|a, b| a.total_cmp(b));
    pts
}

fn probe_media(path: &Path) -> Result<ProbedMedia, String> {
    let info = ffmpeg_sidecar::probe_media_info(path)?;
    let (Some(w), Some(h)) = (info.width, info.height) else {
        return Err(format!("Video '{}' does not contain a readable video stream", path.display()));
    };
    let duration_s = info
        .duration_s
        .ok_or_else(|| format!("Video '{}' has no readable duration", path.display()))?;
    let pts_table = probe_pts_table(path);

    Ok(ProbedMedia {
        metadata: VideoMetadata {
            display_size: [w, h],
            duration_s,
            audio_start_s: info.has_audio.then_some(0.0),
            fps: info.fps,
            nb_frames: info.nb_frames,
            video_codec: info.video_codec.map(Arc::from),
            audio_codec: info.audio_codec.map(Arc::from),
            rotation_deg: info.rotation_deg,
        },
        video_start_s: 0.0,
        pts_table,
    })
}
