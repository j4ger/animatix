pub(crate) mod audio;
pub(crate) mod commands;
pub(crate) mod components;
pub mod design_tokens;
mod dialogs;
pub(crate) mod document;
mod drawers;
mod file_tree;
pub(crate) mod handlers;
pub(crate) mod i18n;
pub(crate) mod icons;
pub(crate) mod keyboard;
pub(crate) mod mcp_bridge;
mod narration_takes;
pub(crate) mod panels;
mod perf_log;
mod persistence;
mod playback;
pub(crate) use playback::format_timecode;
pub(crate) mod preview;
mod preview_pane;
mod runtime;
#[cfg(feature = "dev-screenshots")]
pub use runtime::software_raster::SoftwareRasterizer;
pub(crate) mod shell;
pub(crate) mod stores;
#[cfg(test)]
pub(crate) mod test_support;
mod utils;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use animatix::timeline::SceneDimensions;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use egui::{Color32, Vec2};
use file_tree::{expand_file_ancestors, workspace_root_for};
use persistence::{
    SettingsPersistence, WorkspacePersistence, default_tree, load_workspace_persistence,
    persistence_path,
};
#[cfg(test)]
use preview::fit_preview;
use serde::{Deserialize, Serialize};

use crate::app::commands::{ActionQueue, Command, CommandQueue, CommandSender};
use crate::app::design_tokens::spatial::SPACE_4;
use crate::app::design_tokens::typography::TextRole;
use crate::app::document::load_worker::{LoadToken, LoadWorker};
use crate::app::document::rebuild::RebuildWorker;
use crate::app::document::version::SourceEpoch;
use crate::app::document::{DocumentSession, default_file_path};
use crate::app::keyboard::ShortcutRegistry;
use crate::app::stores::*;
use crate::app::utils::*;
use crate::editor::EditorBuffer;
use crate::hot_reload::{HotReloader, ReloadStatus};
use crate::preview_surface::PreviewSurface;
use eparts::Button;
use eparts::widget::toast::Toast;
use eparts::{Alert, AlertLevel};

const INITIAL_WINDOW_SIZE: (f64, f64) = (1440.0, 960.0);
const DEFAULT_PREVIEW_SIZE: SceneDimensions = SceneDimensions {
    width: 1920,
    height: 1080,
};

pub use runtime::run_gui;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkspaceTab {
    Sidebar,
    /// The shared source editor, historically saved as `Editor`.
    #[serde(alias = "Editor")]
    Code,
    Preview,
    Inspector,
    Timeline,
    /// Interactive F-curve editor. Shares the bottom tab group with the
    /// Timeline; absent from layouts persisted before it was introduced.
    Curves,
    /// Opt-in read-only storyboard beat and dwell/CPS pacing review tab.
    Storyboard,
}

/// Named workspace layouts (design doc §9.2).
///
/// A preset adjusts visibility and proportions without restoring old dock tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutPreset {
    #[serde(alias = "Inspect", alias = "Focus")]
    Animate,
    Code,
}

impl LayoutPreset {
    pub const ALL: [Self; 2] = [Self::Code, Self::Animate];

    pub(crate) fn icon(self) -> &'static str {
        use egui_phosphor::regular as icons;
        match self {
            Self::Code => icons::CODE,
            Self::Animate => icons::FILM_STRIP,
        }
    }

    pub(crate) fn message_id(self) -> &'static str {
        match self {
            Self::Code => "gui-layout-write",
            Self::Animate => "gui-layout-review",
        }
    }

    pub(crate) fn description_id(self) -> &'static str {
        match self {
            Self::Code => "gui-layout-write.description",
            Self::Animate => "gui-layout-review.description",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FileTreeEntry {
    path: PathBuf,
    name: String,
    depth: usize,
    is_dir: bool,
}

/// Playback controller: time, duration, play/pause, speed, loop region, ping-pong.
#[derive(Debug, Clone)]
pub(crate) struct PlaybackController {
    current_time_s: f64,
    pub duration_s: f64,
    pub is_playing: bool,
    pub playback_speed: f32,
    pub loop_start_s: Option<f64>,
    pub loop_end_s: Option<f64>,
    pub ping_pong: bool,
    pub ping_pong_direction: i32,
    pub fps: f32,
    pub presentation_mode: bool,
    pub pause_points_s: Vec<f64>,
    pub paused_at_step: bool,
}

/// Viewport state: zoom and pan for the preview canvas.
#[derive(Debug, Clone)]
pub(crate) struct ViewportState {
    pub preview_zoom: f32,
    pub preview_pan: Vec2,
}

/// Guide lines drawn on the preview canvas.
#[derive(Debug, Clone)]
pub(crate) struct GuideState {
    pub horizontal_guides: Vec<f32>,
    pub vertical_guides: Vec<f32>,
}

/// Smart snap state for drag interactions.
#[derive(Debug, Clone)]
pub(crate) struct SnapState {
    pub snap_lines_h: Vec<f32>,
    pub snap_lines_v: Vec<f32>,
    pub snap_line_color: Option<Color32>,
    pub snap_hud_label: Option<String>,
}

/// Severity level for preview status messages.
#[derive(Default, Clone, Copy, PartialEq)]
pub enum StatusSeverity {
    #[default]
    Info,
    Error,
}

pub(crate) struct PreviewPaneState {
    pub playback: PlaybackController,
    pub viewport: ViewportState,
    pub guides: GuideState,
    pub snap: SnapState,
    pub status: i18n::StatusText,
    pub status_severity: StatusSeverity,
    pub error: Option<String>,
    pub dimensions: SceneDimensions,
    /// Time lens HUD state (Space-drag time scrubbing).
    pub time_lens: crate::app::preview::time_lens::TimeLens,
    /// Overlay toggle state.
    pub overlay: crate::app::preview::overlay::PreviewOverlay,
    /// Timeline horizontal zoom (1.0 = fit to width).
    pub timeline_zoom: f32,
    /// Height required by the currently visible timeline lanes, including the toolbar.
    pub timeline_content_height: Option<f32>,
    /// Last exact keyframe reached with the transport or ruler.
    pub keyframe_landing: Option<(f64, Instant)>,
    /// Timeline horizontal scroll offset in seconds (when zoomed).
    pub timeline_scroll_offset: f64,
    /// When true, the preview panel will recompute zoom to fit on next frame.
    pub fit_zoom_requested: bool,
}

struct GuiShell {
    document_store: DocumentStore,
    workspace_store: WorkspaceStore,
    preview_store: PreviewStore,
    ui_store: UiStore,
    export_store: ExportStore,
    narration_takes: narration_takes::NarrationTakes,
    mcp_bridge: mcp_bridge::StudioBridge,
    rebuild_worker: RebuildWorker,
    load_worker: LoadWorker,
    pending_open: Option<PendingOpen>,
    external_commands: CommandQueue,
    shortcut_registry: ShortcutRegistry,
    pub(crate) window_size: [f32; 2],
    pub(crate) window_maximized: bool,
}

struct PendingOpen {
    token: LoadToken,
    position: Option<(usize, usize)>,
    source_epoch: SourceEpoch,
    retries: u8,
}
#[cfg(test)]
mod tests;
