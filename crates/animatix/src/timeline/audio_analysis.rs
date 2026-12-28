//! Deterministic 60 Hz 3-band (`bass` / `mid` / `high`) audio spectrum analysis
//! and sampling for the `audio_band(audio_target, band)` callable.

use std::path::{Path, PathBuf};

use crate::timeline::Value;

/// Fixed analysis sample rate (frames per second) for deterministic lookup.
pub const SPECTRUM_FPS: f64 = 60.0;

const BASS_FREQS: [f64; 4] = [60.0, 90.0, 120.0, 160.0];
const MID_FREQS: [f64; 4] = [350.0, 600.0, 1000.0, 1600.0];
const HIGH_FREQS: [f64; 4] = [3000.0, 5000.0, 8000.0, 12000.0];

/// Precomputed 60 Hz 3-band normalized audio energy envelope `[bass, mid, high]`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AudioSpectrum {
    /// Analysis sample rate in frames per second.
    pub fps: f64,
    /// Per-frame normalized `[bass, mid, high]` energy triples.
    pub frames: Vec<[f32; 3]>,
}

/// Parse a band selector (`"bass"`/`"mid"`/`"high"` or `0`/`1`/`2`).
pub fn parse_band_index(band: &Value) -> Option<usize> {
    match band {
        Value::Num(n) if n.is_finite() => match n.round() as i64 {
            0 => Some(0),
            1 => Some(1),
            2 => Some(2),
            _ => None,
        },
        Value::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
            "bass" | "low" => Some(0),
            "mid" | "mids" => Some(1),
            "high" | "highs" | "treble" => Some(2),
            _ => None,
        },
        _ => None,
    }
}

/// Compute the expected sidecar JSON path (`<stem>.spectrum.json`) for an audio file.
pub fn spectrum_sidecar_path(audio_path: &Path) -> PathBuf {
    let mut out = audio_path.to_path_buf();
    out.set_extension("spectrum.json");
    out
}

fn goertzel_power(window: &[f32], sample_rate: f64, target_hz: f64) -> f64 {
    if window.is_empty() || target_hz <= 0.0 || target_hz >= sample_rate * 0.48 {
        return 0.0;
    }
    let n = window.len();
    let omega = std::f64::consts::TAU * target_hz / sample_rate;
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    let denom = (n.saturating_sub(1)).max(1) as f64;
    for (i, &sample) in window.iter().enumerate() {
        // Hann window for clean band separation.
        let hann = 0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / denom).cos());
        let s = sample as f64 * hann + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2;
    power.max(0.0).sqrt() / n as f64
}

fn band_energy(window: &[f32], sample_rate: f64, freqs: &[f64]) -> f32 {
    let mut sum = 0.0_f64;
    let mut count = 0usize;
    for &hz in freqs {
        if hz < sample_rate * 0.48 {
            sum += goertzel_power(window, sample_rate, hz);
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        (sum / count as f64) as f32
    }
}

impl AudioSpectrum {
    /// Sample normalized energy in `[0.0, 1.0]` at `time_s` using linear interpolation.
    pub fn sample(&self, time_s: f64, band: usize) -> f64 {
        if self.frames.is_empty() || band >= 3 || !time_s.is_finite() || self.fps <= 0.0 {
            return 0.0;
        }
        let pos = time_s.max(0.0) * self.fps;
        let idx = pos.floor() as usize;
        if idx >= self.frames.len() {
            return 0.0;
        }
        let a = self.frames[idx][band] as f64;
        let frac = pos - idx as f64;
        let b = if idx + 1 < self.frames.len() {
            self.frames[idx + 1][band] as f64
        } else {
            a
        };
        (a + (b - a) * frac).clamp(0.0, 1.0)
    }

    /// Analyze mono `f32` PCM samples into a deterministic 60 Hz 3-band spectrum.
    pub fn from_pcm_f32(samples: &[f32], sample_rate: u32) -> Self {
        let sr = sample_rate.max(1) as f64;
        let hop = (sr / SPECTRUM_FPS).round().max(1.0) as usize;
        let win_len = (hop * 2).max(64).min(samples.len().max(1));
        if samples.is_empty() {
            return Self {
                fps: SPECTRUM_FPS,
                frames: Vec::new(),
            };
        }

        let mut frames = Vec::with_capacity(samples.len() / hop + 1);
        let mut peaks = [0.0_f32; 3];
        let mut start = 0usize;
        while start < samples.len() {
            let end = (start + win_len).min(samples.len());
            let w = &samples[start..end];
            let bass = band_energy(w, sr, &BASS_FREQS);
            let mid = band_energy(w, sr, &MID_FREQS);
            let high = band_energy(w, sr, &HIGH_FREQS);
            peaks[0] = peaks[0].max(bass);
            peaks[1] = peaks[1].max(mid);
            peaks[2] = peaks[2].max(high);
            frames.push([bass, mid, high]);
            start += hop;
        }

        for frame in &mut frames {
            for b in 0..3 {
                if peaks[b] > 1e-6 {
                    frame[b] = (frame[b] / peaks[b]).clamp(0.0, 1.0);
                } else {
                    frame[b] = 0.0;
                }
            }
        }

        Self {
            fps: SPECTRUM_FPS,
            frames,
        }
    }

    /// Parse a precomputed `<stem>.spectrum.json` sidecar.
    pub fn from_spectrum_json(json: &str) -> Result<Self, String> {
        let root: serde_json::Value =
            serde_json::from_str(json).map_err(|e| format!("Invalid spectrum JSON: {e}"))?;
        let obj = root
            .as_object()
            .ok_or_else(|| "Invalid spectrum JSON: expected object".to_string())?;
        let fps = obj
            .get("fps")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(SPECTRUM_FPS);
        let raw_frames = obj
            .get("frames")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "Invalid spectrum JSON: missing frames array".to_string())?;
        let mut frames = Vec::with_capacity(raw_frames.len());
        for entry in raw_frames {
            let arr = entry.as_array().ok_or_else(|| {
                "Invalid spectrum JSON: expected 3-element frame array".to_string()
            })?;
            if arr.len() != 3 {
                return Err("Invalid spectrum JSON: each frame must have 3 bands".to_string());
            }
            let mut triple = [0.0f32; 3];
            for (slot, val) in triple.iter_mut().zip(arr.iter()) {
                let n = val.as_f64().unwrap_or(0.0) as f32;
                *slot = if n.is_finite() {
                    n.clamp(0.0, 1.0)
                } else {
                    0.0
                };
            }
            frames.push(triple);
        }
        Ok(Self { fps, frames })
    }

    /// Pure-Rust WAV parser (PCM 16/24/32-bit or IEEE float 32-bit) with Goertzel analysis.
    pub fn from_wav_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err("Not a valid RIFF/WAVE file".to_string());
        }
        let mut pos = 12usize;
        let mut audio_format = 0u16;
        let mut channels = 0u16;
        let mut sample_rate = 0u32;
        let mut bits_per_sample = 0u16;
        let mut data_slice: Option<&[u8]> = None;

        while pos + 8 <= bytes.len() {
            let id = &bytes[pos..pos + 4];
            let chunk_size = u32::from_le_bytes([
                bytes[pos + 4],
                bytes[pos + 5],
                bytes[pos + 6],
                bytes[pos + 7],
            ]) as usize;
            let body_start = pos + 8;
            let body_end = body_start.saturating_add(chunk_size).min(bytes.len());
            if id == b"fmt " && body_end - body_start >= 16 {
                let fmt = &bytes[body_start..body_end];
                audio_format = u16::from_le_bytes([fmt[0], fmt[1]]);
                channels = u16::from_le_bytes([fmt[2], fmt[3]]);
                sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                bits_per_sample = u16::from_le_bytes([fmt[14], fmt[15]]);
            } else if id == b"data" {
                data_slice = Some(&bytes[body_start..body_end]);
            }
            pos = body_start.saturating_add(chunk_size + (chunk_size & 1));
        }

        let data = data_slice.ok_or_else(|| "WAV file missing 'data' chunk".to_string())?;
        if channels == 0 {
            return Err("WAV file specifies invalid channel count 0".to_string());
        }
        let ch = channels as usize;
        let bytes_per_sample = (bits_per_sample / 8).max(1) as usize;
        let frame_bytes = ch * bytes_per_sample;
        let frame_count = data.len() / frame_bytes;
        let mut mono = Vec::with_capacity(frame_count);

        for i in 0..frame_count {
            let mut acc = 0.0_f32;
            for c in 0..ch {
                let off = i * frame_bytes + c * bytes_per_sample;
                let s = match (audio_format, bits_per_sample) {
                    (1, 16) => i16::from_le_bytes([data[off], data[off + 1]]) as f32 / 32768.0,
                    (1, 24) => {
                        let raw = ((data[off + 2] as i8 as i32) << 16)
                            | ((data[off + 1] as i32) << 8)
                            | (data[off] as i32);
                        raw as f32 / 8_388_608.0
                    },
                    (1, 32) => {
                        i32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
                            as f32
                            / 2_147_483_648.0
                    },
                    (3, 32) => {
                        f32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
                    },
                    _ => {
                        return Err(format!(
                            "Unsupported WAV format {audio_format} / {bits_per_sample}-bit"
                        ));
                    },
                };
                acc += s;
            }
            mono.push(acc / ch as f32);
        }

        Ok(Self::from_pcm_f32(&mono, sample_rate))
    }

    /// Native loader: check `<stem>.spectrum.json` sidecar, then pure-Rust WAV,
    /// then FFmpeg `f32le` fallback for compressed formats (MP3/OGG/M4A).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_for_path(path: &Path) -> Result<Self, String> {
        let sidecar = spectrum_sidecar_path(path);
        if sidecar.is_file() {
            let json = std::fs::read_to_string(&sidecar).map_err(|e| {
                format!("Failed to read spectrum sidecar '{}': {e}", sidecar.display())
            })?;
            return Self::from_spectrum_json(&json);
        }
        let is_wav = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
        if is_wav {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("Failed to read WAV file '{}': {e}", path.display()))?;
            return Self::from_wav_bytes(&bytes);
        }
        let output = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-ac", "1", "-ar", "22050", "-f", "f32le", "-"])
            .output()
            .map_err(|e| format!("Failed to spawn ffmpeg for audio analysis: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("ffmpeg audio analysis failed: {}", stderr.trim()));
        }
        let pcm: Vec<f32> = output
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect();
        Ok(Self::from_pcm_f32(&pcm, 22050))
    }

    /// Wasm loader stub — web builds inject precomputed `<stem>.spectrum.json` sidecars.
    #[cfg(target_arch = "wasm32")]
    pub fn load_for_path(path: &Path) -> Result<Self, String> {
        Err(format!(
            "Audio analysis on wasm requires a precomputed '{}' sidecar",
            spectrum_sidecar_path(path).display()
        ))
    }
}
