//! Pure-Rust WAV and PCM audio utilities (24 kHz mono 16-bit signed PCM).
//!
//! Pure Rust (`hound`) handles all WAV reading, writing, slicing, silence padding,
//! channel downmixing, and linear resampling. FFmpeg is invoked only as a fallback
//! when decoding compressed formats (MP3, Opus, M4A, FLAC, OGG, AAC) or applying
//! non-1x `atempo` speed adjustments.

use std::io::Cursor;
use std::path::Path;
use std::process::{Command, Stdio};

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use sha2::{Digest, Sha256};

use crate::error::{NarrationError, Result};

/// Standard chapter audio sample rate: 24 kHz.
pub const SAMPLE_RATE: u32 = 24_000;
/// Standard ASR alignment sample rate: 16 kHz.
pub const ASR_SAMPLE_RATE: u32 = 16_000;
/// Standard chapter audio channel count: mono.
pub const CHANNELS: u16 = 1;
/// Standard chapter audio bit depth: 16-bit signed integer PCM.
pub const BITS_PER_SAMPLE: u16 = 16;

/// Canonical `hound::WavSpec` for Animatix chapter narration audio.
pub fn chapter_wav_spec() -> WavSpec {
    WavSpec {
        channels: CHANNELS,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: BITS_PER_SAMPLE,
        sample_format: SampleFormat::Int,
    }
}

/// Read a strict 24 kHz mono 16-bit PCM WAV file into sample frames.
pub fn read_wav_pcm(path: &Path) -> Result<Vec<i16>> {
    let mut reader = WavReader::open(path)?;
    let spec = reader.spec();
    if spec.channels != CHANNELS
        || spec.sample_rate != SAMPLE_RATE
        || spec.bits_per_sample != BITS_PER_SAMPLE
        || spec.sample_format != SampleFormat::Int
    {
        return Err(NarrationError::InvalidInput(
            "audio must be mono 24 kHz, 16-bit PCM WAV".into(),
        ));
    }
    let samples: Vec<i16> = reader.samples::<i16>().collect::<std::result::Result<Vec<_>, _>>()?;
    if samples.is_empty() {
        return Err(NarrationError::InvalidInput("audio is empty or truncated".into()));
    }
    Ok(samples)
}

/// Write mono 24 kHz 16-bit PCM samples to a WAV file.
pub fn write_wav_pcm(path: &Path, samples: &[i16]) -> Result<()> {
    write_wav_clips(path, &[(samples, 0)])
}

/// Write a sequence of `(pcm_samples, trailing_silence_frames)` clips to a 24 kHz mono WAV file.
pub fn write_wav_clips(path: &Path, clips: &[(&[i16], usize)]) -> Result<()> {
    let mut writer = WavWriter::create(path, chapter_wav_spec())?;
    for (samples, pause_frames) in clips {
        for &sample in *samples {
            writer.write_sample(sample)?;
        }
        for _ in 0..*pause_frames {
            writer.write_sample(0i16)?;
        }
    }
    writer.finalize()?;
    Ok(())
}

/// Encode mono 16-bit PCM samples into an in-memory WAV buffer at the given sample rate.
pub fn encode_wav_bytes(samples: &[i16], sample_rate: u32) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::with_capacity(samples.len() * 2 + 44));
    let spec = WavSpec {
        channels: CHANNELS,
        sample_rate,
        bits_per_sample: BITS_PER_SAMPLE,
        sample_format: SampleFormat::Int,
    };
    {
        let mut writer = WavWriter::new(&mut cursor, spec)?;
        for &sample in samples {
            writer.write_sample(sample)?;
        }
        writer.finalize()?;
    }
    Ok(cursor.into_inner())
}

/// Slice a PCM buffer by frame indices `[start, end)`, clamping to buffer bounds.
pub fn slice_samples(samples: &[i16], start_frame: usize, end_frame: usize) -> &[i16] {
    let start = start_frame.min(samples.len());
    let end = end_frame.min(samples.len()).max(start);
    &samples[start..end]
}

/// Allocate `count` frames of mono silence.
pub fn silence_frames(count: usize) -> Vec<i16> {
    vec![0i16; count]
}

/// Convert frame count at 24 kHz to seconds.
pub fn duration_seconds(frame_count: usize) -> f64 {
    frame_count as f64 / f64::from(SAMPLE_RATE)
}

/// Convert `i16` samples into little-endian raw PCM bytes.
pub fn pcm_i16_to_bytes(samples: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

/// Convert little-endian raw 16-bit PCM bytes into `Vec<i16>`.
pub fn pcm_bytes_to_i16(bytes: &[u8]) -> Result<Vec<i16>> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
        return Err(NarrationError::InvalidInput(
            "PCM byte stream is empty or has an odd byte length".into(),
        ));
    }
    let mut samples = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.as_chunks::<2>().0 {
        samples.push(i16::from_le_bytes(*chunk));
    }
    Ok(samples)
}

/// Compute the SHA-256 hex digest of raw little-endian 16-bit PCM bytes.
/// Matches the legacy Python `digest(pcm)` byte-for-byte.
pub fn pcm_digest(samples: &[i16]) -> String {
    let mut hasher = Sha256::new();
    for &sample in samples {
        hasher.update(sample.to_le_bytes());
    }
    format!("{:x}", hasher.finalize())
}

/// Compute the SHA-256 hex digest of a sequence of `(pcm, pause_frames)` clips
/// without re-reading an emitted WAV file from disk.
pub fn pcm_clips_digest(clips: &[(&[i16], usize)]) -> String {
    let mut hasher = Sha256::new();
    const ZERO_CHUNK: [u8; 4096] = [0u8; 4096];
    for (samples, pause_frames) in clips {
        for &sample in *samples {
            hasher.update(sample.to_le_bytes());
        }
        let mut remaining_bytes = pause_frames.saturating_mul(2);
        while remaining_bytes > 0 {
            let chunk = remaining_bytes.min(ZERO_CHUNK.len());
            hasher.update(&ZERO_CHUNK[..chunk]);
            remaining_bytes -= chunk;
        }
    }
    format!("{:x}", hasher.finalize())
}

/// Compute the SHA-256 hex digest of arbitrary bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Parse a signed percentage rate such as `"+0%"`, `"-12%"`, `"+25%"`.
pub fn parse_signed_rate(rate: &str) -> Result<i32> {
    let trimmed = rate.trim();
    if trimmed.len() < 3 || !trimmed.ends_with('%') {
        return Err(NarrationError::InvalidInput(
            "rate must be a signed percentage such as +0% or -12%".into(),
        ));
    }
    let body = &trimmed[..trimmed.len() - 1];
    if !body.starts_with('+') && !body.starts_with('-') {
        return Err(NarrationError::InvalidInput(
            "rate must be a signed percentage such as +0% or -12%".into(),
        ));
    }
    if !body[1..].bytes().all(|b| b.is_ascii_digit()) {
        return Err(NarrationError::InvalidInput(
            "rate must be a signed percentage such as +0% or -12%".into(),
        ));
    }
    let percent: i32 = body.parse().map_err(|_| {
        NarrationError::InvalidInput("rate must be a signed percentage such as +0% or -12%".into())
    })?;
    if percent <= -100 {
        return Err(NarrationError::InvalidInput("rate must be greater than -100%".into()));
    }
    Ok(percent)
}

/// Normalize a signed percentage rate string (e.g. `"+0%"`, `"-12%"`).
pub fn format_signed_rate(rate: &str) -> Result<String> {
    let percent = parse_signed_rate(rate)?;
    Ok(format!("{percent:+}%"))
}

/// Convert a signed percentage rate into a playback speed multiplier (`1.0` for `"+0%"`).
pub fn rate_to_speed_multiplier(rate: &str) -> Result<f64> {
    let percent = parse_signed_rate(rate)?;
    Ok((100.0 + f64::from(percent)) / 100.0)
}

/// Build FFmpeg `atempo` filter chain for the given signed rate.
pub fn tempo_filters(rate: &str) -> Result<Vec<String>> {
    let mut tempo = rate_to_speed_multiplier(rate)?;
    let mut filters = Vec::new();
    while tempo < 0.5 {
        filters.push("atempo=0.5".into());
        tempo *= 2.0;
    }
    while tempo > 2.0 {
        filters.push("atempo=2".into());
        tempo /= 2.0;
    }
    if (tempo - 1.0).abs() > 1e-12 {
        filters.push(format!("atempo={tempo:.12}"));
    }
    Ok(filters)
}

/// Decode any WAV byte stream in pure Rust and convert to mono 24 kHz i16 PCM.
pub fn decode_wav_bytes_to_24k_mono(bytes: &[u8]) -> Result<Vec<i16>> {
    let reader = WavReader::new(Cursor::new(bytes))?;
    decode_wav_reader_to_24k_mono(reader)
}

/// Decode any WAV file in pure Rust and convert to mono 24 kHz i16 PCM.
pub fn decode_wav_file_to_24k_mono(path: &Path) -> Result<Vec<i16>> {
    let reader = WavReader::open(path)?;
    decode_wav_reader_to_24k_mono(reader)
}

fn decode_wav_reader_to_24k_mono<R: std::io::Read>(mut reader: WavReader<R>) -> Result<Vec<i16>> {
    let spec = reader.spec();
    if spec.channels == 0 || !(8_000..=192_000).contains(&spec.sample_rate) {
        return Err(NarrationError::InvalidInput(format!(
            "unsupported WAV channels ({}) or sample rate ({} Hz)",
            spec.channels, spec.sample_rate
        )));
    }

    // Fast path: already canonical 24 kHz mono 16-bit int PCM.
    if spec.channels == CHANNELS
        && spec.sample_rate == SAMPLE_RATE
        && spec.bits_per_sample == BITS_PER_SAMPLE
        && spec.sample_format == SampleFormat::Int
    {
        let samples: Vec<i16> =
            reader.samples::<i16>().collect::<std::result::Result<Vec<_>, _>>()?;
        if samples.is_empty() {
            return Err(NarrationError::InvalidInput("audio is empty or truncated".into()));
        }
        return Ok(samples);
    }

    // Read interleaved samples normalized to [-1.0, 1.0].
    let floats: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (SampleFormat::Float, 32) => reader
            .samples::<f32>()
            .map(|r| {
                r.map(|v| {
                    if v.is_finite() {
                        v.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    }
                })
            })
            .collect::<std::result::Result<Vec<_>, _>>()?,
        (SampleFormat::Int, bits) if bits > 0 && bits <= 32 => {
            let scale = (1u64 << (bits - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|r| r.map(|v| (v as f32 / scale).clamp(-1.0, 1.0)))
                .collect::<std::result::Result<Vec<_>, _>>()?
        },
        _ => {
            return Err(NarrationError::InvalidInput(format!(
                "unsupported WAV format: {:?} {}-bit",
                spec.sample_format, spec.bits_per_sample
            )));
        },
    };

    if floats.is_empty() {
        return Err(NarrationError::InvalidInput("audio is empty or truncated".into()));
    }

    let channels = usize::from(spec.channels);
    let mono = if channels == 1 {
        floats
    } else {
        floats
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    };

    let resampled = resample_f32(&mono, spec.sample_rate, SAMPLE_RATE)?;
    Ok(f32_to_i16(&resampled))
}

/// Normalize an audio file (WAV in pure Rust; MP3/Opus/M4A/etc. or tempo changes via FFmpeg)
/// to 24 kHz mono 16-bit PCM.
pub fn normalize_audio_file(
    path: &Path,
    ffmpeg_bin: Option<&Path>,
    tempo_rate: Option<&str>,
) -> Result<Vec<i16>> {
    let needs_tempo = match tempo_rate {
        Some(rate) => parse_signed_rate(rate)? != 0,
        None => false,
    };
    if !needs_tempo && let Ok(pcm) = decode_wav_file_to_24k_mono(path) {
        return Ok(pcm);
    }

    let ffmpeg = ffmpeg_bin.unwrap_or_else(|| Path::new("ffmpeg"));
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(path)
        .args(["-map", "0:a:0"]);
    if let Some(rate) = tempo_rate {
        let filters = tempo_filters(rate)?;
        if !filters.is_empty() {
            cmd.args(["-af", &filters.join(",")]);
        }
    }
    cmd.args([
        "-ac",
        "1",
        "-ar",
        &SAMPLE_RATE.to_string(),
        "-f",
        "s16le",
        "pipe:1",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let output = cmd.output().map_err(|err| {
        NarrationError::Ffmpeg(format!("failed to launch {}: {err}", ffmpeg.display()))
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(NarrationError::Ffmpeg(format!("FFmpeg audio conversion failed: {stderr}")));
    }
    pcm_bytes_to_i16(&output.stdout)
}

/// Normalize in-memory audio bytes (WAV, raw `pcm_24000`, or compressed MP3/Opus via FFmpeg)
/// into 24 kHz mono 16-bit PCM.
pub fn normalize_audio_bytes(
    bytes: &[u8],
    format_hint: &str,
    ffmpeg_bin: Option<&Path>,
    tempo_rate: Option<&str>,
) -> Result<Vec<i16>> {
    let needs_tempo = match tempo_rate {
        Some(rate) => parse_signed_rate(rate)? != 0,
        None => false,
    };
    let hint = format_hint.trim().trim_start_matches('.').to_ascii_lowercase();
    if !needs_tempo {
        if hint == "pcm_24000" || hint == "s16le" {
            return pcm_bytes_to_i16(bytes);
        }
        if (hint == "wav" || bytes.starts_with(b"RIFF"))
            && let Ok(pcm) = decode_wav_bytes_to_24k_mono(bytes)
        {
            return Ok(pcm);
        }
    }

    let suffix = if !hint.is_empty() && hint.bytes().all(|b| b.is_ascii_alphanumeric()) {
        hint.as_str()
    } else {
        "bin"
    };
    let dir = tempfile::tempdir()?;
    let tmp = dir.path().join(format!("input.{suffix}"));
    if hint == "pcm_24000" || hint == "s16le" {
        let samples = pcm_bytes_to_i16(bytes)?;
        write_wav_pcm(&tmp.with_extension("wav"), &samples)?;
        return normalize_audio_file(&tmp.with_extension("wav"), ffmpeg_bin, tempo_rate);
    }
    std::fs::write(&tmp, bytes)?;
    normalize_audio_file(&tmp, ffmpeg_bin, tempo_rate)
}

/// Resample 24 kHz mono `i16` PCM to 16 kHz mono `f32` (`[-1.0, 1.0]`) in pure Rust.
pub fn resample_24k_to_16k_f32(pcm_24k: &[i16]) -> Result<Vec<f32>> {
    let floats: Vec<f32> = pcm_24k.iter().map(|&s| f32::from(s) / 32768.0).collect();
    resample_f32(&floats, SAMPLE_RATE, ASR_SAMPLE_RATE)
}

/// Convert `f32` samples in `[-1.0, 1.0]` into 16-bit signed PCM.
pub fn f32_to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&v| {
            let clamped = if v.is_finite() {
                v.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            (clamped * 32767.0).round() as i16
        })
        .collect()
}

/// Pure-Rust linear resampler for mono `f32` audio.
pub fn resample_f32(input: &[f32], from_rate: u32, to_rate: u32) -> Result<Vec<f32>> {
    if from_rate == 0 || to_rate == 0 {
        return Err(NarrationError::InvalidInput(format!(
            "resample sample rates must be non-zero (got {from_rate} Hz -> {to_rate} Hz)"
        )));
    }
    if input.is_empty() {
        return Ok(Vec::new());
    }
    if from_rate == to_rate {
        return Ok(input.to_vec());
    }
    const MAX_RESAMPLED_SAMPLES: usize = 24_000 * 3_600 * 4;
    let ratio = f64::from(from_rate) / f64::from(to_rate);
    let raw_out_len = (input.len() as f64 / ratio).round();
    if !raw_out_len.is_finite() || raw_out_len > MAX_RESAMPLED_SAMPLES as f64 {
        return Err(NarrationError::InvalidInput(format!(
            "resampled audio length ({raw_out_len} samples) exceeds 4-hour safety cap ({MAX_RESAMPLED_SAMPLES})"
        )));
    }
    let out_len = (raw_out_len as usize).max(1);
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let a = input[idx.min(input.len() - 1)];
        let b = input[(idx + 1).min(input.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    Ok(out)
}

#[cfg(test)]
mod resample_tests {
    use super::*;

    #[test]
    fn resample_f32_rejects_zero_rates_and_oversized_outputs() {
        assert!(matches!(
            resample_f32(&[0.1, -0.1], 0, SAMPLE_RATE),
            Err(NarrationError::InvalidInput(_))
        ));
        assert!(matches!(
            resample_f32(&[0.1, -0.1], SAMPLE_RATE, 0),
            Err(NarrationError::InvalidInput(_))
        ));
        assert_eq!(resample_f32(&[], SAMPLE_RATE, ASR_SAMPLE_RATE).unwrap(), Vec::<f32>::new());

        // 1,000 samples upsampled by 24,000 * 400 -> exceeds MAX_RESAMPLED_SAMPLES without big alloc.
        let small = vec![0.25_f32; 1_000];
        assert!(matches!(resample_f32(&small, 1, 400_000), Err(NarrationError::InvalidInput(_))));
    }
}
