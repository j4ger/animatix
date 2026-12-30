//! Stream and chapter validation with optional `ffprobe` and `ffmpeg -i` fallback.

use std::path::{Path, PathBuf};

use animatix_render::encode::ffmpeg_sidecar::{self, FfmpegBinary};

use super::{Chapter, ChapterPlan};

const ACCEPTED_VIDEO_CODECS: &[&str] = &["h264", "libopenh264", "openh264", "mpeg4", "avc1"];

fn is_accepted_video_codec(codec: &str) -> bool {
    let lower = codec.to_ascii_lowercase();
    ACCEPTED_VIDEO_CODECS.iter().any(|&accepted| lower.contains(accepted))
}

/// Optionally locate `ffprobe` beside the resolved `ffmpeg` binary or on `PATH`.
fn find_ffprobe(ffmpeg: &FfmpegBinary) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    };
    if let Some(parent) = ffmpeg.path.parent() {
        let sibling = parent.join(name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate.canonicalize().ok().or(Some(candidate));
        }
    }
    None
}

fn probe_with_ffprobe(ffprobe: &Path, path: &Path) -> Result<serde_json::Value, String> {
    let output = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_chapters",
            "-of",
            "json",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|err| format!("cannot run ffprobe: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffprobe failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|err| format!("invalid ffprobe output: {err}"))
}

/// Fallback stream presence inspection using `ffmpeg -hide_banner -i <path>`.
/// `ffmpeg -i` with no output exits 1 by design; exit status is ignored and
/// stream lines are inspected from stderr.
fn probe_stderr_with_ffmpeg(ffmpeg: &FfmpegBinary, path: &Path) -> Result<String, String> {
    let output = ffmpeg_sidecar::command_for(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|err| format!("cannot run ffmpeg for validation: {err}"))?;
    Ok(String::from_utf8_lossy(&output.stderr).into_owned())
}

fn ensure_non_empty(path: &Path) -> Result<(), String> {
    let meta =
        std::fs::metadata(path).map_err(|err| format!("cannot stat {}: {err}", path.display()))?;
    if meta.len() == 0 {
        return Err(format!("output file {} is empty", path.display()));
    }
    Ok(())
}

pub(super) fn validate_audio(
    ffmpeg: &FfmpegBinary,
    path: &Path,
    expected_streams: usize,
) -> Result<(), String> {
    ensure_non_empty(path)?;
    if let Some(ffprobe) = find_ffprobe(ffmpeg) {
        let media = probe_with_ffprobe(&ffprobe, path)?;
        let streams = media["streams"].as_array().ok_or("ffprobe returned no stream list")?;
        let ok = streams.len() == expected_streams
            && streams.iter().all(|s| s["codec_type"] == "audio" && s["codec_name"] == "aac");
        if ok {
            return Ok(());
        }
        return Err(format!(
            "expected {expected_streams} AAC stream(s) in {}, found {}",
            path.display(),
            streams.len()
        ));
    }
    let stderr = probe_stderr_with_ffmpeg(ffmpeg, path)?;
    if stderr.contains("Audio: aac") {
        Ok(())
    } else {
        Err(format!("expected an AAC audio stream in {}", path.display()))
    }
}

pub(super) fn validate_video(
    ffmpeg: &FfmpegBinary,
    path: &Path,
    plan: &ChapterPlan<'_>,
    frames: u32,
    expected_audio: usize,
    expected_subtitles: usize,
    chapters: &[Chapter<'_>],
) -> Result<(), String> {
    ensure_non_empty(path)?;
    let Some(ffprobe) = find_ffprobe(ffmpeg) else {
        let stderr = probe_stderr_with_ffmpeg(ffmpeg, path)?;
        let has_video = stderr.lines().any(|line| {
            line.contains("Video:")
                && ACCEPTED_VIDEO_CODECS
                    .iter()
                    .any(|&codec| line.to_ascii_lowercase().contains(codec))
        });
        if !has_video {
            return Err(format!("no supported video stream found in {}", path.display()));
        }
        if expected_audio > 0 && !stderr.contains("Audio: aac") {
            return Err(format!("expected an AAC audio stream in {}", path.display()));
        }
        if expected_subtitles > 0 && !stderr.contains("Subtitle: mov_text") {
            return Err(format!("expected a mov_text subtitle stream in {}", path.display()));
        }
        return Ok(());
    };

    let media = probe_with_ffprobe(&ffprobe, path)?;
    let streams: Vec<_> = media["streams"]
        .as_array()
        .ok_or("ffprobe returned no stream list")?
        .iter()
        .filter(|stream| stream["codec_type"] != "data")
        .cloned()
        .collect();
    let expected_len = 1 + expected_audio + expected_subtitles;
    if streams.len() != expected_len {
        return Err(format!(
            "unexpected stream count in {} (expected {expected_len}, found {})",
            path.display(),
            streams.len()
        ));
    }
    let video = &streams[0];
    let video_type = video["codec_type"].as_str().unwrap_or_default();
    let video_codec = video["codec_name"].as_str().unwrap_or_default();
    if video_type != "video" || !is_accepted_video_codec(video_codec) {
        return Err(format!(
            "unexpected video stream ({video_type}/{video_codec}) in {}",
            path.display()
        ));
    }
    for audio_stream in &streams[1..1 + expected_audio] {
        if audio_stream["codec_type"] != "audio" || audio_stream["codec_name"] != "aac" {
            return Err(format!("unexpected audio stream in {}", path.display()));
        }
    }
    for sub_stream in &streams[1 + expected_audio..] {
        if sub_stream["codec_type"] != "subtitle" || sub_stream["codec_name"] != "mov_text" {
            return Err(format!("unexpected subtitle stream in {}", path.display()));
        }
    }
    if video["width"].as_u64() != Some(u64::from(plan.width))
        || video["height"].as_u64() != Some(u64::from(plan.height))
    {
        return Err(format!("unexpected dimensions in {}", path.display()));
    }
    if let Some(count) = video["nb_frames"].as_str().and_then(|value| value.parse::<u32>().ok())
        && count != frames
    {
        return Err(format!("expected {frames} frames in {}, found {count}", path.display()));
    }
    let actual_chapters = media["chapters"].as_array().cloned().unwrap_or_default();
    if actual_chapters.len() != chapters.len() {
        return Err(format!("unexpected chapter count in {}", path.display()));
    }
    if plan.fps == 0 {
        return Err("invalid chapter fps: 0".into());
    }
    for (expected, actual) in chapters.iter().zip(actual_chapters) {
        let title_ok = actual["tags"]["title"].as_str() == Some(expected.name);
        let scale = time_base(&actual)?;
        let start_ok = (actual["start"].as_f64().unwrap_or(f64::NAN) * scale
            - f64::from(expected.start_frame) / f64::from(plan.fps))
        .abs()
            <= 0.0011;
        let end_ok = (actual["end"].as_f64().unwrap_or(f64::NAN) * scale
            - f64::from(expected.end_frame) / f64::from(plan.fps))
        .abs()
            <= 0.0011;
        if !(title_ok && start_ok && end_ok) {
            return Err(format!("unexpected chapter metadata in {}", path.display()));
        }
    }
    Ok(())
}

fn time_base(chapter: &serde_json::Value) -> Result<f64, String> {
    let raw = chapter["time_base"].as_str().ok_or("chapter has no time_base")?;
    let (numerator, denominator) = raw.split_once('/').ok_or("invalid chapter time_base")?;
    let numerator = numerator.parse::<f64>().map_err(|_| "invalid chapter time_base")?;
    let denominator = denominator.parse::<f64>().map_err(|_| "invalid chapter time_base")?;
    if denominator == 0.0 {
        return Err("invalid chapter time_base".into());
    }
    let result = numerator / denominator;
    if !result.is_finite() {
        return Err("invalid chapter time_base".into());
    }
    Ok(result)
}
