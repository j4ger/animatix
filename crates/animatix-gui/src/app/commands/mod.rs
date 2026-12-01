use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc;

/// UI effects the shell applies after the command updates state.
#[derive(Debug, Clone)]
pub enum Effect {
    /// Push a toast notification to the UI overlay.
    Toast(crate::app::components::toast::Toast),
    /// Update the status bar text.
    Status(crate::app::i18n::StatusText),
    /// Push a transient, localized notice.
    Notice(crate::app::components::toast::ToastLevel, crate::app::i18n::StatusText),
    /// Request a preview repaint on the next frame.
    Repaint,
    /// Scroll the source editor to a specific line.
    EditorScroll(usize),
    /// Highlight a line in the source editor.
    EditorHighlight(usize),
}

// ── Shell commands ──────────────────────────────────────────────────────

/// Document, source editor, and playback commands.
#[derive(Debug, Clone)]
pub enum Command {
    OpenFile(PathBuf),
    /// Open a source file and focus the zero-based line and character column.
    OpenFileAt(PathBuf, usize, usize),
    Save,
    Reload,
    ReloadPlugins,
    Rebuild,

    ToggleExpandDir(PathBuf),
    SwitchWorkspace(PathBuf),

    // Playback
    TogglePlayback,
    ScrubTo(f64),
    PrevKeyframe,
    NextKeyframe,
    FrameStepForward,
    FrameStepBackward,
    StepNext,
    StepPrevious,
    TogglePresentationMode,

    SelectScene(String),
    // Source editor
    ToggleEditorSync,
    EditorChanged,
    ApplySourcePatch(crate::editor::source_patch::SourcePatch),

    Undo,
    Redo,

    // Source navigation
    ScrollToLine(usize, usize),
    OpenParagraphTakes {
        epoch: crate::app::document::version::SourceEpoch,
        scene: Option<String>,
        paragraph: String,
    },
    RevealNarration {
        epoch: crate::app::document::version::SourceEpoch,
        scene: Option<String>,
        marker: String,
    },
    ReviewNarrationCue {
        epoch: crate::app::document::version::SourceEpoch,
        scene: Option<String>,
        line: usize,
        marker: String,
    },

    ZoomToSelection,
    ZoomToAll,

    FindReplaceAll,
}

// ── View actions ────────────────────────────────────────────────────────

/// UI actions outside document history.
#[derive(Debug, Clone)]
pub enum ViewAction {
    ShowInspector,
    InspectSelection,
    RevealSelectionInOutline,
    UnpinInspector,
    TogglePreviewFullscreen,
    ShowCode,
    /// Toggle the optional Curves comparison tab beside Timeline.
    ShowCurves,
    /// Show the bottom Timeline tab.
    ShowTimeline,
    ApplyLayout(crate::app::LayoutPreset),
    ResetLayout,
    OpenFileDialog,
    NewFile,
    NewProject(animatix_render::delivery::ProjectTemplate),
    SaveAsDialog,
    OpenSettings,
    OpenShortcuts,
    OpenExportDialog,
    OpenCommandPalette,
    OpenPluginStatus,
    OpenFindReplace,
}

// ── Unified action wrapper ──────────────────────────────────────────────

/// Work dispatched by the shell each frame.
#[derive(Debug, Clone)]
pub enum ShellAction {
    Command(Command),
    View(ViewAction),
}

mod api;
mod queue;
#[cfg(test)]
mod tests;

pub use queue::{ActionQueue, CommandQueue, CommandSender, UndoEntry};
