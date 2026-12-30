//! Shared CLI output-format and file-extension classification helpers.

use std::path::Path;

/// Canonical file-backed output formats recognized across `render`, `batch`, and `mcp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Mp4,
    Webm,
    Mov,
    Png,
    Webp,
    Jpg,
    Gif,
    Html,
    Srt,
    Vtt,
    M4a,
}

impl OutputFormat {
    /// Parse a lowercase file extension (without leading dot) into a canonical [`OutputFormat`].
    pub fn from_ext(ext: &str) -> Option<Self> {
        match ext {
            "mp4" => Some(Self::Mp4),
            "webm" => Some(Self::Webm),
            "mov" => Some(Self::Mov),
            "png" => Some(Self::Png),
            "webp" => Some(Self::Webp),
            "jpg" | "jpeg" => Some(Self::Jpg),
            "gif" => Some(Self::Gif),
            "html" | "htm" => Some(Self::Html),
            "srt" => Some(Self::Srt),
            "vtt" => Some(Self::Vtt),
            "m4a" => Some(Self::M4a),
            _ => None,
        }
    }

    /// Return the canonical lowercase extension (without leading dot).
    pub const fn as_ext(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
            Self::Mov => "mov",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Jpg => "jpg",
            Self::Gif => "gif",
            Self::Html => "html",
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::M4a => "m4a",
        }
    }
}

/// Extract a lowercase UTF-8 file extension (without leading dot) from `path`.
pub fn normalized_ext(path: &Path) -> Option<String> {
    path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase)
}

/// Return `true` when `path` has a `.mp4` extension (case-insensitive).
pub fn is_mp4_path(path: &Path) -> bool {
    matches!(normalized_ext(path).as_deref(), Some("mp4"))
}

/// Return `true` when `path` is a cached `.mp4` or `.m4a` chapter artifact.
pub fn is_cache_artifact_path(path: &Path) -> bool {
    matches!(normalized_ext(path).as_deref(), Some("mp4" | "m4a"))
}

/// Normalize an MCP/still-image format name or extension (`"jpeg"`/`"jpg"` -> `"jpeg"`, `"png"` -> `"png"`).
pub fn normalize_image_format(format: &str) -> Option<&'static str> {
    match format.to_ascii_lowercase().as_str() {
        "jpeg" | "jpg" => Some("jpeg"),
        "png" => Some("png"),
        _ => None,
    }
}
