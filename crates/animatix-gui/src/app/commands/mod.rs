use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc;

/// UI effects the shell applies after the command updates state.
#[derive(Debug, Clone)]
pub enum Effect {
    /// Push a toast notification to the UI overlay.
    Toast(eparts::widget::toast::Toast),
    /// Update the status bar text.
    Status(crate::app::i18n::StatusText),
    /// Push a transient, localized notice.
    Notice(eparts::widget::toast::ToastLevel, crate::app::i18n::StatusText),
    /// Request a preview repaint on the next frame.
    Repaint,
    /// Scroll the source editor to a specific line.
    EditorScroll(usize),
    /// Highlight a line in the source editor.
    EditorHighlight(usize),
}

/// Named workspace tabs addressable from `--demo-script` and headless harnesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoTab {
    Inspector,
    Code,
    Curves,
    Storyboard,
    Timeline,
    Animate,
}

/// Document, source editor, and playback commands.
#[derive(Debug, Clone)]
pub enum Command {
    OpenFile(PathBuf),
    /// Open a source file and focus the zero-based line and character column.
    OpenFileAt(PathBuf, usize, usize),
    Save,
    Reload,
    Rebuild,

    ToggleExpandDir(PathBuf),
    SwitchWorkspace(PathBuf),

    // Playback
    TogglePlayback,
    /// Explicitly start (`true`) or pause (`false`) playback idempotently.
    SetPlaying(bool),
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

    FindReplaceOne,
    FindReplaceAll,

    // Preview-only Work Input overrides
    SetWorkInputOverride {
        name: String,
        value: Option<animatix::timeline::Value>,
    },
    ResetWorkInputOverrides,
}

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
    /// Toggle the optional read-only Storyboard review tab beside Timeline.
    ShowStoryboard,
    /// Show the bottom Timeline tab.
    ShowTimeline,
    /// Idempotently focus/reveal a named workspace tab or layout.
    FocusTab(DemoTab),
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
    OpenFindReplace,
    OpenVoiceover,
    /// Dismiss any open settings page, transient modal dialog, or compact drawer.
    CloseDialogs,
}

/// Work dispatched by the shell each frame.
#[derive(Debug, Clone)]
pub enum ShellAction {
    Command(Command),
    View(ViewAction),
}

impl From<Command> for ShellAction {
    fn from(command: Command) -> Self {
        Self::Command(command)
    }
}

impl From<ViewAction> for ShellAction {
    fn from(view: ViewAction) -> Self {
        Self::View(view)
    }
}

mod queue;
#[cfg(test)]
mod tests;

pub use queue::{ActionQueue, CommandQueue, CommandSender, UndoEntry};
