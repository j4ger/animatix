//! Deterministic frame-sequence scheduling and safe filename patterns.

use std::fmt;
use std::str::FromStr;

use animatix_render_err::ExportError;

use crate::encode as animatix_render_err;

/// Lossless raster image format for exported frame sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrameFormat {
    /// Lossless RGBA8 PNG.
    #[default]
    Png,
    /// Lossless RGBA8 WebP.
    WebP,
}

impl FrameFormat {
    /// Canonical lowercase file extension without a leading dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::WebP => "webp",
        }
    }

    /// Corresponding `image::ImageFormat`.
    pub fn image_format(self) -> image::ImageFormat {
        match self {
            Self::Png => image::ImageFormat::Png,
            Self::WebP => image::ImageFormat::WebP,
        }
    }
}

impl fmt::Display for FrameFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.extension())
    }
}

impl FromStr for FrameFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "png" => Ok(Self::Png),
            "webp" => Ok(Self::WebP),
            other => Err(format!("unsupported frame format '{other}'; expected 'png' or 'webp'")),
        }
    }
}

/// Positive finite frame rate supporting integer, decimal, and rational (`30000/1001`) forms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FpsRate {
    /// Numerator (or float value when `denominator == 1`).
    pub numerator: f64,
    /// Denominator (always `>= 1`).
    pub denominator: u32,
}

impl FpsRate {
    /// Create an integer frame rate.
    pub fn integer(fps: u32) -> Result<Self, ExportError> {
        if fps == 0 {
            return Err(ExportError::Internal("fps must be greater than zero".into()));
        }
        Ok(Self {
            numerator: f64::from(fps),
            denominator: 1,
        })
    }

    /// Create a validated floating-point frame rate.
    pub fn from_f64(fps: f64) -> Result<Self, ExportError> {
        if !fps.is_finite() || fps <= 0.0 {
            return Err(ExportError::Internal(format!(
                "fps must be positive and finite, got {fps}"
            )));
        }
        Ok(Self {
            numerator: fps,
            denominator: 1,
        })
    }

    /// Create a validated rational frame rate (`num / den`).
    pub fn rational(num: u32, den: u32) -> Result<Self, ExportError> {
        if num == 0 || den == 0 {
            return Err(ExportError::Internal(format!(
                "rational fps numerator and denominator must be > 0, got {num}/{den}"
            )));
        }
        Ok(Self {
            numerator: f64::from(num),
            denominator: den,
        })
    }

    /// Evaluated frame rate in frames per second.
    pub fn as_f64(self) -> f64 {
        self.numerator / f64::from(self.denominator)
    }
}

impl Default for FpsRate {
    fn default() -> Self {
        Self {
            numerator: 30.0,
            denominator: 1,
        }
    }
}

impl fmt::Display for FpsRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.denominator == 1 {
            write!(f, "{}", self.numerator)
        } else {
            write!(f, "{}/{}", self.numerator, self.denominator)
        }
    }
}

impl FromStr for FpsRate {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if let Some((num_s, den_s)) = trimmed.split_once('/') {
            let num: u32 = num_s
                .trim()
                .parse()
                .map_err(|_| format!("invalid rational fps numerator in '{trimmed}'"))?;
            let den: u32 = den_s
                .trim()
                .parse()
                .map_err(|_| format!("invalid rational fps denominator in '{trimmed}'"))?;
            return Self::rational(num, den).map_err(|e| e.to_string());
        }
        let val: f64 = trimmed.parse().map_err(|_| format!("invalid fps '{trimmed}'"))?;
        Self::from_f64(val).map_err(|e| e.to_string())
    }
}

/// Endpoint inclusion policy for `[start_s, end_s]` frame schedules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EndpointPolicy {
    /// Half-open `[start_s, end_s)` video cadence (default for seamless concatenation).
    #[default]
    HalfOpen,
    /// Closed `[start_s, end_s]` interval including the final resting frame at `end_s`.
    IncludeEnd,
}

/// One scheduled frame timestamp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameScheduleEntry {
    /// Zero-based frame index within this export.
    pub index: usize,
    /// Evaluation timestamp in seconds.
    pub time_s: f64,
}

/// Validated deterministic sequence of frame timestamps.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSchedule {
    pub fps: FpsRate,
    pub start_s: f64,
    pub end_s: f64,
    pub endpoint_policy: EndpointPolicy,
    pub entries: Vec<FrameScheduleEntry>,
}

impl FrameSchedule {
    /// Compute a deterministic frame schedule over `[start_s, end_s]`.
    pub fn compute(
        fps: FpsRate,
        start_s: f64,
        end_s: f64,
        endpoint_policy: EndpointPolicy,
    ) -> Result<Self, ExportError> {
        let rate = fps.as_f64();
        if !rate.is_finite() || rate <= 0.0 {
            return Err(ExportError::Internal(format!(
                "fps must be positive and finite, got {rate}"
            )));
        }
        if !start_s.is_finite() || !end_s.is_finite() {
            return Err(ExportError::Internal("start_s and end_s must be finite".into()));
        }
        if start_s < 0.0 || end_s < start_s {
            return Err(ExportError::Internal(format!(
                "invalid export interval [{start_s}, {end_s}]: require 0 <= start <= end"
            )));
        }

        let eps = 1e-9;
        let span = (end_s - start_s).max(0.0);
        let mut entries = Vec::new();
        if span <= eps {
            entries.push(FrameScheduleEntry {
                index: 0,
                time_s: start_s,
            });
        } else {
            let mut idx: usize = 0;
            loop {
                let offset = (idx as f64) / rate;
                let time_s = animatix::time::add_seconds(start_s, offset);
                let in_bounds = match endpoint_policy {
                    EndpointPolicy::HalfOpen => time_s + eps < end_s,
                    EndpointPolicy::IncludeEnd => time_s <= end_s + eps,
                };
                if !in_bounds {
                    break;
                }
                entries.push(FrameScheduleEntry {
                    index: idx,
                    time_s: time_s.min(end_s),
                });
                idx += 1;
                if idx > 1_000_000 {
                    return Err(ExportError::Internal(
                        "frame schedule exceeds 1,000,000 frames".into(),
                    ));
                }
            }
            if endpoint_policy == EndpointPolicy::IncludeEnd
                && entries.last().is_none_or(|last| (end_s - last.time_s).abs() > 1e-6)
            {
                entries.push(FrameScheduleEntry {
                    index: entries.len(),
                    time_s: end_s,
                });
            }
        }

        if entries.is_empty() {
            return Err(ExportError::Internal("computed frame schedule is empty".into()));
        }

        Ok(Self {
            fps,
            start_s,
            end_s,
            endpoint_policy,
            entries,
        })
    }
}

/// Validated filename pattern for exported frame files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameNamingPattern {
    prefix: String,
    suffix: String,
    pad_width: usize,
    explicit_ext: bool,
}

impl Default for FrameNamingPattern {
    fn default() -> Self {
        Self {
            prefix: "frame_".into(),
            suffix: String::new(),
            pad_width: 6,
            explicit_ext: false,
        }
    }
}

impl FrameNamingPattern {
    /// Parse a user-provided naming pattern such as `frame_{index:06}.{ext}`,
    /// `shot_%04d.png`, or a bare prefix like `shot_`.
    pub fn parse(raw: &str) -> Result<Self, ExportError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ExportError::Internal("frame naming pattern cannot be empty".into()));
        }
        if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
            return Err(ExportError::Internal(format!(
                "frame naming pattern '{trimmed}' must not contain path separators or '..'"
            )));
        }
        if trimmed.starts_with('.') {
            return Err(ExportError::Internal(format!(
                "frame naming pattern '{trimmed}' must not start with '.'"
            )));
        }

        let (explicit_ext, body) = if let Some(stripped) = trimmed.strip_suffix(".{ext}") {
            (false, stripped)
        } else {
            (false, trimmed)
        };

        if let Some(open) = body.find("{index") {
            let close = body[open..].find('}').map(|rel| open + rel).ok_or_else(|| {
                ExportError::Internal(format!("unclosed '{{index' placeholder in '{trimmed}'"))
            })?;
            let placeholder = &body[open + 1..close];
            let pad_width = parse_brace_placeholder(placeholder)?;
            let prefix = body[..open].to_string();
            let suffix = body[close + 1..].to_string();
            return Ok(Self {
                prefix,
                suffix,
                pad_width,
                explicit_ext: explicit_ext || has_known_ext(&body[close + 1..]),
            });
        }

        if let Some(pct) = body.find('%') {
            let rest = &body[pct + 1..];
            let d_pos = rest.find('d').ok_or_else(|| {
                ExportError::Internal(format!(
                    "unsupported printf placeholder in '{trimmed}'; expected %d or %0Nd"
                ))
            })?;
            let width_spec = &rest[..d_pos];
            let pad_width = if width_spec.is_empty() {
                1
            } else {
                let digits = width_spec.strip_prefix('0').unwrap_or(width_spec);
                let parsed: usize = digits.parse().map_err(|_| {
                    ExportError::Internal(format!("invalid printf width in '{trimmed}'"))
                })?;
                parsed.max(1)
            };
            let prefix = body[..pct].to_string();
            let suffix = rest[d_pos + 1..].to_string();
            return Ok(Self {
                prefix,
                suffix: suffix.clone(),
                pad_width,
                explicit_ext: explicit_ext || has_known_ext(&suffix),
            });
        }

        // Bare stem prefix (e.g. "shot_" or "shot").
        let prefix = if body.ends_with('_') || body.ends_with('-') {
            body.to_string()
        } else {
            format!("{body}_")
        };
        Ok(Self {
            prefix,
            suffix: String::new(),
            pad_width: 6,
            explicit_ext: false,
        })
    }

    /// Compute the effective zero-pad width, widening automatically if `total_frames` exceeds it.
    pub fn effective_width(&self, total_frames: usize) -> usize {
        let max_index = total_frames.saturating_sub(1);
        let digits = if max_index == 0 {
            1
        } else {
            (max_index as f64).log10().floor() as usize + 1
        };
        self.pad_width.max(digits)
    }

    /// Format the filename for `index` within a `total_frames` export.
    pub fn format_filename(
        &self,
        index: usize,
        total_frames: usize,
        format: FrameFormat,
    ) -> String {
        let width = self.effective_width(total_frames);
        if self.explicit_ext {
            format!("{}{:0width$}{}", self.prefix, index, self.suffix)
        } else {
            format!("{}{:0width$}{}.{}", self.prefix, index, self.suffix, format.extension())
        }
    }

    /// FFmpeg-compatible printf pattern (`frame_%06d.png`) for NLE / FFmpeg ingestion.
    pub fn ffmpeg_pattern(&self, total_frames: usize, format: FrameFormat) -> String {
        let width = self.effective_width(total_frames);
        if self.explicit_ext {
            format!("{}%0{width}d{}", self.prefix, self.suffix)
        } else {
            format!("{}%0{width}d{}.{}", self.prefix, self.suffix, format.extension())
        }
    }
}

fn parse_brace_placeholder(placeholder: &str) -> Result<usize, ExportError> {
    if placeholder == "index" {
        return Ok(1);
    }
    let Some(spec) = placeholder.strip_prefix("index:") else {
        return Err(ExportError::Internal(format!(
            "unsupported placeholder '{{{placeholder}}}'; expected '{{index}}' or '{{index:06}}'"
        )));
    };
    let digits = spec.strip_prefix('0').unwrap_or(spec);
    let width: usize = digits
        .parse()
        .map_err(|_| ExportError::Internal(format!("invalid pad width in '{{{placeholder}}}'")))?;
    Ok(width.max(1))
}

fn has_known_ext(suffix: &str) -> bool {
    let lower = suffix.to_ascii_lowercase();
    lower.ends_with(".png") || lower.ends_with(".webp")
}
