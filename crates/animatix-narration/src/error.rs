//! Error types for the native narration pipeline.

use thiserror::Error;

/// Unified error type returned by narration synthesis, alignment, caching, and timeline operations.
#[derive(Debug, Error)]
pub enum NarrationError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("WAV error: {0}")]
    Wav(#[from] hound::Error),

    #[error("TOML parse error: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("TOML serialize error: {0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("narration operation was cancelled")]
    Cancelled,

    #[error("{0}")]
    InvalidInput(String),

    #[error("speech alignment is required for this provider or audio recording")]
    AlignmentRequired,

    #[error("aligned words do not match the authored paragraph: {0}")]
    AlignmentMismatch(String),

    #[error("TTS provider error: {0}")]
    Provider(String),

    #[error("speech aligner error: {0}")]
    Aligner(String),

    #[error("FFmpeg error: {0}")]
    Ffmpeg(String),

    #[error("HTTP request error: {0}")]
    Http(String),

    #[error("WebSocket error: {0}")]
    WebSocket(String),
}

pub type Result<T> = std::result::Result<T, NarrationError>;
