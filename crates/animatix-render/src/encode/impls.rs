//! Trait implementations for the shared export configuration types.

use std::ops::Range;

use animatix::renderer::text::transcript::SubtitleCue;
use animatix::timeline::SubtitleTrack;

use super::{
    ExportOptions, ExportPreset, ExportSettings, H264Preset, MaxRenderThreads, VideoCodec,
};

pub const DEFAULT_HOLD_SECONDS: f64 = 1.0;

/// An explicit duration takes precedence over the timeline and its final hold.
pub fn export_duration_s(timeline_s: f64, hold_s: f64, explicit_s: Option<f64>) -> f64 {
    explicit_s.unwrap_or_else(|| animatix::time::add_seconds(timeline_s, hold_s.max(0.0)).max(0.5))
}

/// Map a BCP-47 or ISO language tag (e.g. `"en"`, `"en-US"`, `"zh-CN"`, `"ja"`)
/// to an ISO 639-2/B 3-letter container code understood by MP4/MOV/Matroska/WebM muxers.
pub fn normalize_iso639_2_language(tag: &str) -> &'static str {
    let primary = tag.trim().split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    match primary.as_str() {
        "en" | "eng" => "eng",
        "zh" | "zho" | "chi" | "cmn" => "zho",
        "ja" | "jpn" => "jpn",
        "ko" | "kor" => "kor",
        "fr" | "fra" | "fre" => "fra",
        "de" | "deu" | "ger" => "deu",
        "es" | "spa" => "spa",
        "pt" | "por" => "por",
        "ru" | "rus" => "rus",
        "ar" | "ara" => "ara",
        "it" | "ita" => "ita",
        "nl" | "nld" | "dut" => "nld",
        "pl" | "pol" => "pol",
        "tr" | "tur" => "tur",
        "vi" | "vie" => "vie",
        "hi" | "hin" => "hin",
        "id" | "ind" => "ind",
        "th" | "tha" => "tha",
        "sv" | "swe" => "swe",
        "uk" | "ukr" => "ukr",
        _ => "und",
    }
}

/// Clip and shift subtitle tracks onto `[window.start, window.end]`, omitting
/// tracks that have no cues overlapping the export window.
pub fn window_subtitle_tracks(tracks: &[SubtitleTrack], window: Range<f64>) -> Vec<SubtitleTrack> {
    if !window.start.is_finite() || !window.end.is_finite() || window.end <= window.start {
        return Vec::new();
    }
    tracks
        .iter()
        .filter_map(|track| {
            let cues: Vec<SubtitleCue> = track
                .cues
                .iter()
                .filter_map(|cue| {
                    let start_s = cue.start_s.max(window.start) - window.start;
                    let end_s = cue.end_s.min(window.end) - window.start;
                    (end_s - start_s > 1e-4 && !cue.text.trim().is_empty()).then(|| SubtitleCue {
                        start_s,
                        end_s,
                        text: cue.text.clone(),
                    })
                })
                .collect();
            (!cues.is_empty()).then(|| SubtitleTrack {
                label: track.label.clone(),
                language: track.language.clone(),
                cues,
            })
        })
        .collect()
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            max_render_threads: MaxRenderThreads::Auto,
            video_codec: VideoCodec::Auto,
            h264_preset: H264Preset::Medium,
            transparent: false,
        }
    }
}

impl<'a> ExportOptions<'a> {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn warn(&self, warning: super::ExportWarning) {
        if let Some(warnings) = self.warnings {
            let _ = warnings.send(warning.to_string());
        }
        if let Some(events) = self.warning_events {
            let _ = events.send(warning);
        } else if self.warnings.is_none() {
            tracing::warn!("{warning}");
        }
    }

    /// Options for a settings-only export (no progress or cancellation).
    pub fn with_settings(settings: ExportSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }
}

impl ExportPreset {
    /// All named presets available to CLI and GUI.
    pub const ALL: &'static [ExportPreset] = &[
        ExportPreset {
            name: "720p30",
            width: 1280,
            height: 720,
            fps: 30,
            video_codec: VideoCodec::Auto,
            h264_preset: H264Preset::Medium,
        },
        ExportPreset {
            name: "1080p30",
            width: 1920,
            height: 1080,
            fps: 30,
            video_codec: VideoCodec::Auto,
            h264_preset: H264Preset::Medium,
        },
        ExportPreset {
            name: "1080p60",
            width: 1920,
            height: 1080,
            fps: 60,
            video_codec: VideoCodec::Auto,
            h264_preset: H264Preset::Fast,
        },
        ExportPreset {
            name: "4k30",
            width: 3840,
            height: 2160,
            fps: 30,
            video_codec: VideoCodec::Auto,
            h264_preset: H264Preset::Slow,
        },
        ExportPreset {
            name: "shorts-1080p",
            width: 1080,
            height: 1920,
            fps: 30,
            video_codec: VideoCodec::Auto,
            h264_preset: H264Preset::Medium,
        },
        ExportPreset {
            name: "square-1080p",
            width: 1080,
            height: 1080,
            fps: 30,
            video_codec: VideoCodec::Auto,
            h264_preset: H264Preset::Medium,
        },
    ];

    /// Compact article-companion GIF preset (`960×540` @ 12 fps).
    pub const ARTICLE_GIF: ExportPreset = ExportPreset {
        name: "article-gif",
        width: 960,
        height: 540,
        fps: 12,
        video_codec: VideoCodec::Auto,
        h264_preset: H264Preset::Medium,
    };

    /// Look up a named export preset (including GIF-only presets such as `article-gif`).
    pub fn by_name(name: &str) -> Option<&'static ExportPreset> {
        if name == Self::ARTICLE_GIF.name {
            return Some(&Self::ARTICLE_GIF);
        }
        Self::ALL.iter().find(|preset| preset.name == name)
    }
}

impl std::fmt::Display for MaxRenderThreads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => write!(f, "auto"),
            Self::Fixed(n) => write!(f, "{n}"),
        }
    }
}

impl std::str::FromStr for MaxRenderThreads {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        if s.eq_ignore_ascii_case("auto") {
            Ok(Self::Auto)
        } else {
            let n = s.parse::<usize>().map_err(|e| format!("Invalid thread count: {e}"))?;
            Ok(Self::Fixed(n))
        }
    }
}

impl VideoCodec {
    /// Every encoder choice, in the order the GUI lists them.
    pub const ALL: &[VideoCodec] = &[
        Self::Auto,
        Self::Libx264,
        Self::H264Nvenc,
        Self::H264Vaapi,
        Self::Vp9,
        Self::ProRes4444,
    ];
}

impl std::fmt::Display for VideoCodec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => write!(f, "auto"),
            Self::Libx264 => write!(f, "libx264"),
            Self::H264Nvenc => write!(f, "h264_nvenc"),
            Self::H264Vaapi => write!(f, "h264_vaapi"),
            Self::Vp9 => write!(f, "libvpx-vp9"),
            Self::ProRes4444 => write!(f, "prores_4444"),
        }
    }
}

impl std::str::FromStr for VideoCodec {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "libx264" => Ok(Self::Libx264),
            "h264_nvenc" | "nvenc" => Ok(Self::H264Nvenc),
            "h264_vaapi" | "vaapi" => Ok(Self::H264Vaapi),
            "vp9" | "libvpx-vp9" => Ok(Self::Vp9),
            "prores_4444" | "prores4444" | "prores" => Ok(Self::ProRes4444),
            _ => Err(format!(
                "Unknown codec: {s}. Expected: auto, libx264, h264_nvenc, h264_vaapi, vp9, prores_4444"
            )),
        }
    }
}

impl H264Preset {
    /// Every preset, fastest first — the order the GUI and CLI list them in.
    pub const ALL: &[H264Preset] = &[
        Self::Ultrafast,
        Self::Superfast,
        Self::Veryfast,
        Self::Faster,
        Self::Fast,
        Self::Medium,
        Self::Slow,
        Self::Slower,
        Self::Veryslow,
    ];

    /// Returns the ffmpeg preset name.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ultrafast => "ultrafast",
            Self::Superfast => "superfast",
            Self::Veryfast => "veryfast",
            Self::Faster => "faster",
            Self::Fast => "fast",
            Self::Medium => "medium",
            Self::Slow => "slow",
            Self::Slower => "slower",
            Self::Veryslow => "veryslow",
        }
    }
}

impl std::fmt::Display for H264Preset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl std::str::FromStr for H264Preset {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "ultrafast" => Ok(Self::Ultrafast),
            "superfast" => Ok(Self::Superfast),
            "veryfast" => Ok(Self::Veryfast),
            "faster" => Ok(Self::Faster),
            "fast" => Ok(Self::Fast),
            "medium" => Ok(Self::Medium),
            "slow" => Ok(Self::Slow),
            "slower" => Ok(Self::Slower),
            "veryslow" => Ok(Self::Veryslow),
            _ => Err(format!(
                "Unknown preset: {s}. Expected: ultrafast, superfast, veryfast, faster, fast, medium, slow, slower, veryslow"
            )),
        }
    }
}

/// Resolve output pixels, deriving a missing axis from the logical canvas.
pub fn output_dimensions(
    canvas: animatix::timeline::SceneDimensions,
    width: Option<u32>,
    height: Option<u32>,
    fallback: (u32, u32),
) -> (u32, u32) {
    fn scale_axis(value: u32, source: u32, destination: u32) -> u32 {
        if source == 0 {
            return value.max(1);
        }
        (f64::from(value) * f64::from(destination) / f64::from(source)).round().max(1.0) as u32
    }
    match (width, height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, scale_axis(w, canvas.width, canvas.height)),
        (None, Some(h)) => (scale_axis(h, canvas.height, canvas.width), h),
        (None, None) => fallback,
    }
}

/// Resolve CPU encode/write worker count from user settings or available host
/// parallelism (no format, resolution, or duration step-function caps).
#[cfg(all(feature = "raster-encode", not(target_arch = "wasm32")))]
pub(crate) fn encode_worker_count(settings: &ExportSettings) -> usize {
    match settings.max_render_threads {
        MaxRenderThreads::Fixed(n) => n.max(1),
        MaxRenderThreads::Auto => {
            std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
        },
    }
}
