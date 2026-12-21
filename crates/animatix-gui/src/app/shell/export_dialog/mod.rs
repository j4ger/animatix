use std::path::PathBuf;
use std::sync::Arc;

use egui::{RichText, Stroke, Vec2};
use eparts::{Button, Checkbox, NumberField, ProgressBar, TextField};

use crate::app::GuiShell;
use crate::app::design_tokens::spatial::STROKE_WIDTH;
use crate::app::design_tokens::typography::TextRole;
use crate::app::document::export_target::ExportScope;
use crate::app::i18n::{StatusText, render, text};
use crate::app::utils::text::{truncate_chars, truncate_middle};
use eparts::{TabBar, Tag};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    Image,
    Video,
    Gif,
    WebM,
    Mov,
    WebP,
}

impl ExportFormat {
    fn is_motion(self) -> bool {
        !matches!(self, Self::Image | Self::WebP)
    }

    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Image => "png",
            Self::Video => "mp4",
            Self::Gif => "gif",
            Self::WebM => "webm",
            Self::Mov => "mov",
            Self::WebP => "webp",
        }
    }

    pub(super) fn needs_ffmpeg(self) -> bool {
        matches!(self, Self::Video | Self::WebM | Self::Mov)
    }

    fn unavailable_reason(self) -> Option<&'static str> {
        let _ = self;
        None
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ExportDialogState {
    pub(crate) format: ExportFormat,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) lock_aspect: bool,
    pub(crate) follow_canvas: bool,
    pub(crate) time_s: f64,
    pub(crate) fps: u32,
    pub(crate) auto_duration: bool,
    pub(crate) duration_s: f64,
    pub(crate) hold_s: f64,
    pub(crate) output_path: String,
    pub(crate) export_scope: ExportScope,
    pub(crate) encoding: animatix_render::encode::ExportSettings,
}

#[derive(Clone, Debug)]
pub(crate) enum ExportStatus {
    ConfirmDraft(Vec<narration::AffectedParagraph>),
    ConfirmFfmpegDownload {
        spec: animatix_render::encode::ffmpeg_download::FfmpegDownloadSpec,
        dest: PathBuf,
        confirmed_narration: Option<Vec<narration::AffectedParagraph>>,
    },
    DownloadingFfmpeg {
        spec: animatix_render::encode::ffmpeg_download::FfmpegDownloadSpec,
        dest: PathBuf,
        confirmed_narration: Option<Vec<narration::AffectedParagraph>>,
    },
    Idle,
    Running,
    Cancelled,
    Complete {
        path: PathBuf,
    },
    Failed(StatusText),
}

mod actions;
pub(crate) use actions::suggest_export_filename_for;
mod ffmpeg;
mod impls;
mod narration;
mod progress;
mod settings;
#[cfg(test)]
mod tests;
