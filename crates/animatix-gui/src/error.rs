//! Structured error types for the Animatix GUI.

use std::path::PathBuf;

/// Errors that can occur in the Animatix GUI application.
#[derive(Debug, thiserror::Error)]
pub enum GuiError {
    /// Failed to read or write a file.
    #[error("I/O error for {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// Timeline build failed.
    #[error("Build failed: {message}")]
    Build { message: String },
}

impl From<std::io::Error> for GuiError {
    fn from(err: std::io::Error) -> Self {
        Self::Io {
            path: PathBuf::from("<unknown>"),
            source: err,
        }
    }
}
