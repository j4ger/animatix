use crate::app::preview::actor_selection::ActorSelection;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui_tiles::Tree;

use super::PreviewStore;
use crate::app::commands::{ActionQueue, ShellAction};
use crate::app::document::timeline_diff::KeyframeId;
use crate::app::i18n::StatusText;
use crate::app::panels::SidebarTab;
use crate::app::preview::selection::SelectionState;
use eparts::ToastQueue;

/// Selection state for the UI.
pub struct SelectionStore {
    pub(crate) selected_actors: ActorSelection,
    pub(crate) outline_reveal: Option<crate::app::panels::sidebar::OutlineReveal>,
    pub hit_regions: animatix_render::transition::PreviewHitRegions,
    pub selection: SelectionState,
    /// Canonical keyframe multi-selection, scene-qualified.
    pub selected_keyframes: Vec<KeyframeId>,
}

impl SelectionStore {
    pub(crate) fn new() -> Self {
        Self {
            selected_actors: Default::default(),
            outline_reveal: None,
            hit_regions: Default::default(),
            selection: SelectionState::default(),
            selected_keyframes: Vec::new(),
        }
    }
}

/// Default autosave interval when the user has no persisted preference.
pub const DEFAULT_AUTOSAVE_INTERVAL_S: f64 = 20.0;
/// Lower/upper bounds applied to a persisted or user-entered interval.
pub const MIN_AUTOSAVE_INTERVAL_S: f64 = 1.0;
pub const MAX_AUTOSAVE_INTERVAL_S: f64 = 3600.0;

/// Autosave preferences and timer. Defaults match `AppState`'s serde defaults
/// so fresh profiles autosave.
#[derive(Debug)]
pub struct AutosaveState {
    pub enabled: bool,
    pub interval: Duration,
    /// Source path the timer tracks; a path change restarts it.
    pub last_source_path: Option<PathBuf>,
    pub last_write: Option<Instant>,
    pub(crate) written_recovery: Option<crate::app::document::RecoveryDraft>,
}

impl Default for AutosaveState {
    fn default() -> Self {
        Self::new()
    }
}

impl AutosaveState {
    pub fn new() -> Self {
        Self {
            enabled: true,
            interval: Duration::from_secs_f64(DEFAULT_AUTOSAVE_INTERVAL_S),
            last_source_path: None,
            last_write: None,
            written_recovery: None,
        }
    }

    /// Clamp the persisted interval; non-finite input uses the default.
    pub fn from_prefs(enabled: bool, interval_s: f64) -> Self {
        let interval_s = if interval_s.is_finite() {
            interval_s.clamp(MIN_AUTOSAVE_INTERVAL_S, MAX_AUTOSAVE_INTERVAL_S)
        } else {
            DEFAULT_AUTOSAVE_INTERVAL_S
        };
        Self {
            enabled,
            interval: Duration::from_secs_f64(interval_s),
            last_source_path: None,
            last_write: None,
            written_recovery: None,
        }
    }

    /// Preference pair for persistence.
    pub fn prefs(&self) -> crate::app::persistence::AutosavePrefs {
        crate::app::persistence::AutosavePrefs {
            enabled: self.enabled,
            interval_s: self.interval.as_secs_f64(),
        }
    }

    /// Whether a write is due. `last_write == None` means the document just became
    /// dirty (or the path changed), so the first write is immediate.
    pub fn is_due(&self, now: Instant) -> bool {
        self.last_write
            .is_none_or(|last| now.saturating_duration_since(last) >= self.interval)
    }

    /// Time until the next write is due (zero when already due).
    pub fn remaining(&self, now: Instant) -> Duration {
        self.last_write.map_or(Duration::ZERO, |last| {
            self.interval.saturating_sub(now.saturating_duration_since(last))
        })
    }

    /// Point the timer at `source_path`; a different document resets it.
    pub fn track_source(&mut self, source_path: &Path) {
        if self.last_source_path.as_deref() != Some(source_path) {
            self.last_source_path = Some(source_path.to_path_buf());
            self.last_write = None;
            self.written_recovery = None;
        }
    }

    /// Record that a recovery write was attempted at `now`.
    pub fn note_write(&mut self, now: Instant) {
        self.last_write = Some(now);
    }
}

/// Require Recover or Discard before saving can remove the only copy of the
/// previous session's edits (`GuiShell::recovery_prompt_pending`).
#[derive(Debug, Clone, Default)]
pub struct RecoveryPrompt {
    pub is_open: bool,
    /// Document the sidecar belongs to; also the next autosave target.
    pub source_path: Option<PathBuf>,
    pub recovery_path: Option<PathBuf>,
}

impl RecoveryPrompt {
    pub fn open(&mut self, source_path: PathBuf, recovery_path: PathBuf) {
        self.is_open = true;
        self.source_path = Some(source_path);
        self.recovery_path = Some(recovery_path);
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.source_path = None;
        self.recovery_path = None;
    }
}

/// View settings and panel state.
pub struct ViewStore {
    pub tree: Tree<crate::app::WorkspaceTab>,
    pub collapsed_actors: HashSet<String>,
    pub expanded_properties: HashSet<String>,
    /// Whether the read-only timeline actor/property tracks section is expanded.
    pub timeline_tracks_expanded: bool,
    pub diagnostics_panel_visible: bool,
    pub diagnostics_peek_open: bool,
    pub settings_open: bool,
    /// Pending one-shot focus clear when opening Settings so leftover editor
    /// focus does not consume the first `Escape` key press.
    pub settings_clear_focus: bool,
    /// Optional editor soft-wrap override (`None` falls back to responsive width).
    pub editor_word_wrap: Option<bool>,
    pub language: crate::app::i18n::Language,
    pub debug_bounds: bool,
    pub debug_layout: bool,
    pub debug_spacing: bool,
    pub shortcuts_open: bool,
    pub welcome_open: bool,
    pub preserve_app_state_on_exit: bool,
    pub workspace_switcher_open: bool,
    pub command_palette_open: bool,
    pub command_palette_focus_pending: bool,
    pub find_replace_open: bool,
    /// Currently active scene name (if in a multi-scene composition).
    pub active_scene: Option<String>,
    /// Timeline horizontal scroll offset (zoom/pan live in PreviewPaneState.viewport).
    pub timeline_scroll_offset: f32,
    /// IDE appearance preference (Auto follows the OS light/dark setting).
    pub app_theme: eparts::AppThemeChoice,
    /// Optional JSON theme directory loaded through eparts `theme-json`.
    pub theme_dir: Option<PathBuf>,
    /// Selected theme name inside [`Self::theme_dir`].
    pub theme_name: Option<String>,
    /// Names available in the loaded JSON theme registry.
    #[cfg(feature = "theme-json")]
    pub theme_names: Vec<String>,
    /// Last JSON theme load/watch error, if any.
    #[cfg(feature = "theme-json")]
    pub theme_error: Option<String>,
    /// True when the user prefers reduced motion (animations snap to instant).
    pub reduce_motion: bool,
    /// True when the local Live Studio MCP Bridge socket is enabled.
    pub mcp_bridge_enabled: bool,
    pub density: eparts::Density,
    pub layout_size: (f32, f32),
    pub preview_fullscreen: bool,
    pub layout_preset: crate::app::LayoutPreset,
    /// Compact icon rail and overlay drawer, derived from `layout_size`.
    pub compact: bool,
    /// Docked pane visibility captured on entering compact, restored on exit.
    pub compact_restore: Option<crate::app::persistence::CompactRestore>,
    /// Active compact overlay drawer; sidebar and detail drawers are exclusive.
    pub compact_drawer: Option<crate::app::panels::CompactDrawer>,
    pub autosave: AutosaveState,
}

impl ViewStore {
    fn new(tree: Tree<crate::app::WorkspaceTab>) -> Self {
        Self {
            tree,
            collapsed_actors: HashSet::new(),
            expanded_properties: HashSet::new(),
            timeline_tracks_expanded: false,
            diagnostics_panel_visible: false,
            diagnostics_peek_open: false,
            settings_open: false,
            settings_clear_focus: false,
            editor_word_wrap: None,
            language: crate::app::i18n::Language::default(),
            debug_bounds: false,
            debug_layout: false,
            debug_spacing: false,
            shortcuts_open: false,
            welcome_open: false,
            preserve_app_state_on_exit: false,
            workspace_switcher_open: false,
            command_palette_open: false,
            command_palette_focus_pending: false,
            find_replace_open: false,
            active_scene: None,
            timeline_scroll_offset: 0.0,
            app_theme: eparts::AppThemeChoice::default(),
            theme_dir: None,
            theme_name: None,
            #[cfg(feature = "theme-json")]
            theme_names: Vec::new(),
            #[cfg(feature = "theme-json")]
            theme_error: None,
            reduce_motion: false,
            mcp_bridge_enabled: true,
            density: eparts::Density::Default,
            layout_size: (1440.0, 960.0),
            preview_fullscreen: false,
            layout_preset: crate::app::LayoutPreset::Animate,
            compact: false,
            compact_restore: None,
            compact_drawer: None,
            autosave: AutosaveState::new(),
        }
    }
}

/// Owns all UI-specific state that does not affect the document or runtime.
pub struct UiStore {
    pub selection: SelectionStore,
    pub view: ViewStore,
    pub editor_sync_enabled: bool,
    pub cursor_time_s: Option<f64>,
    pub sidebar_tab: SidebarTab,
    pub rebuild_debounce_ms: u64,
    pub scrub_step_s: f64,
    pub snap_fps: f32,
    pub pending_actions: ActionQueue,
    pub toasts: ToastQueue,
    pub workspace_switcher_path: String,
    pub command_palette_results: eparts::ResultListState,
    pub command_palette_query: String,
    pub find_query: String,
    pub replace_query: String,
    /// Byte offset of the last Find Next match, for cursor-relative search.
    pub find_last_match: Option<usize>,
    pub find_case_sensitive: bool,
    pub find_whole_word: bool,
    pub find_regex: bool,
    pub unsaved_changes: UnsavedChangesDialog,
    pub recovery_prompt: RecoveryPrompt,
    /// Persisted shortcut overrides keyed by stable binding name.
    pub shortcut_overrides: std::collections::BTreeMap<String, crate::app::keyboard::SavedShortcut>,
    /// Binding currently waiting for the next key press in the settings dialog.
    pub recording_shortcut: Option<String>,
    /// Recently opened files, newest first (populated from app-state persistence).
    pub recent_files: Vec<PathBuf>,
}

impl UiStore {
    pub fn new(tree: Tree<crate::app::WorkspaceTab>) -> Self {
        Self {
            selection: SelectionStore::new(),
            view: ViewStore::new(tree),
            editor_sync_enabled: true,
            cursor_time_s: None,
            sidebar_tab: SidebarTab::Project,
            rebuild_debounce_ms: 150,
            scrub_step_s: 0.1,
            snap_fps: 60.0,
            pending_actions: ActionQueue::default(),
            toasts: ToastQueue::default(),
            workspace_switcher_path: String::new(),
            command_palette_results: eparts::ResultListState::default(),
            command_palette_query: String::new(),
            find_query: String::new(),
            replace_query: String::new(),
            find_last_match: None,
            find_case_sensitive: false,
            find_whole_word: false,
            find_regex: false,
            unsaved_changes: UnsavedChangesDialog::default(),
            recovery_prompt: RecoveryPrompt::default(),
            shortcut_overrides: std::collections::BTreeMap::new(),
            recording_shortcut: None,
            recent_files: Vec::new(),
        }
    }

    /// Close stale drawers at the breakpoint. `persistence::reconcile_compact`
    /// updates the dock separately.
    pub fn set_compact(&mut self, compact: bool) {
        self.view.compact = compact;
        if self.view.compact_drawer == Some(crate::app::panels::CompactDrawer::Sidebar) {
            self.view.compact_drawer = None;
        }
    }

    /// Capture UI state plus playback/timeline state for undo/redo.
    pub fn snapshot_with_preview(
        &self,
        preview: &PreviewStore,
    ) -> crate::app::document::UiSnapshot {
        use crate::app::document::UiSnapshot;
        UiSnapshot {
            active_scene: self.view.active_scene.clone(),
            selected_actors: self.selection.selected_actors.clone(),
            selected_keyframes: self.selection.selected_keyframes.clone(),
            playhead_time_s: preview.preview.playback.current_time_s(),
            loop_start_s: preview.preview.playback.loop_start_s,
            loop_end_s: preview.preview.playback.loop_end_s,
            timeline_scroll_offset: preview.preview.timeline_scroll_offset,
        }
    }

    /// Restore UI state from a snapshot.
    pub fn restore_snapshot(&mut self, snapshot: crate::app::document::UiSnapshot) {
        self.view.active_scene = snapshot.active_scene;
        self.selection.selected_actors = snapshot.selected_actors;
        self.selection.selected_keyframes = snapshot.selected_keyframes;
        self.view.timeline_scroll_offset = snapshot.timeline_scroll_offset as f32;
    }
}

/// Confirmation dialog for unsaved changes.
#[derive(Debug, Clone, Default)]
pub struct UnsavedChangesDialog {
    pub is_open: bool,
    pub(crate) message: StatusText,
    pub pending_close: bool,
    pub pending_action: Option<ShellAction>,
}

impl UnsavedChangesDialog {
    pub(crate) fn open(&mut self, message: StatusText, action: ShellAction) {
        if self.is_open {
            return;
        }
        self.is_open = true;
        self.message = message;
        self.pending_action = Some(action);
        self.pending_close = false;
    }

    pub fn open_for_close(&mut self) {
        self.is_open = true;
        self.message = StatusText::message("gui-unsaved-close", []);
        self.pending_action = None;
        self.pending_close = true;
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.message.clear();
        self.pending_action = None;
        self.pending_close = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::ui_store;

    #[test]
    fn unsaved_dialog_open_does_not_overwrite_pending_close() {
        let mut dialog = UnsavedChangesDialog::default();
        dialog.open_for_close();
        assert!(dialog.is_open);
        assert!(dialog.pending_close);
        dialog.open(
            StatusText::message("gui-unsaved-reload", []),
            crate::app::commands::Command::Reload.into(),
        );
        assert!(dialog.pending_close);
        assert!(dialog.pending_action.is_none());
    }

    #[test]
    fn ui_store_new_creates_valid_store() {
        let store = ui_store();

        assert!(store.editor_sync_enabled);
        assert_eq!(store.cursor_time_s, None);
        assert_eq!(store.sidebar_tab, SidebarTab::Project);
        assert_eq!(store.scrub_step_s, 0.1);
        assert_eq!(store.snap_fps, 60.0);
    }

    #[test]
    fn selection_store_select_actor_adds_to_selected_actors() {
        let mut store = ui_store();

        store
            .selection
            .selected_actors
            .pick(crate::app::preview::actor_selection::ActorTarget::new(None, "box"), true);
        store
            .selection
            .selected_actors
            .pick(crate::app::preview::actor_selection::ActorTarget::new(None, "circle"), true);

        assert_eq!(store.selection.selected_actors.len(), 2);
        assert!(store.selection.selected_actors.contains(None, "box"));
        assert!(store.selection.selected_actors.contains(None, "circle"));
    }

    #[test]
    fn selection_store_clear_selection_empties_selected_actors() {
        let mut store = ui_store();

        store
            .selection
            .selected_actors
            .pick(crate::app::preview::actor_selection::ActorTarget::new(None, "box"), true);
        store
            .selection
            .selected_actors
            .pick(crate::app::preview::actor_selection::ActorTarget::new(None, "circle"), true);
        assert_eq!(store.selection.selected_actors.len(), 2);

        store.selection.selected_actors.clear();

        assert!(store.selection.selected_actors.is_empty());
    }

    #[test]
    fn view_store_defaults() {
        let store = ui_store();

        assert!(store.view.collapsed_actors.is_empty());
        assert!(!store.view.diagnostics_panel_visible);
        assert!(!store.view.settings_open);
        assert!(!store.view.shortcuts_open);
        assert!(!store.view.debug_bounds);
        assert!(!store.view.debug_layout);
        assert!(!store.view.debug_spacing);
        // Compact mode starts off at the 1440x960 default window.
        assert!(!store.view.compact);
        assert!(store.view.compact_drawer.is_none());
        assert!(store.view.compact_restore.is_none());
    }

    #[test]
    fn compact_breakpoint_keeps_inspector_but_dismisses_navigator() {
        let mut store = ui_store();
        store.view.compact_drawer = Some(crate::app::panels::CompactDrawer::Detail);

        store.set_compact(true);
        assert!(store.view.compact);
        assert_eq!(store.view.compact_drawer, Some(crate::app::panels::CompactDrawer::Detail));

        store.view.compact_drawer = Some(crate::app::panels::CompactDrawer::Sidebar);
        store.set_compact(false);
        assert!(!store.view.compact);
        assert!(store.view.compact_drawer.is_none(), "leaving compact drops drawer state");
    }

    #[test]
    fn autosave_defaults_to_enabled_twenty_seconds() {
        let store = ui_store();

        assert!(store.view.autosave.enabled);
        assert_eq!(store.view.autosave.interval.as_secs_f64(), DEFAULT_AUTOSAVE_INTERVAL_S);
        assert!(store.view.autosave.is_due(Instant::now()), "first write is due immediately");
    }

    #[test]
    fn autosave_from_prefs_clamps_interval() {
        let tiny = AutosaveState::from_prefs(true, 0.0);
        assert_eq!(tiny.interval.as_secs_f64(), MIN_AUTOSAVE_INTERVAL_S);

        let huge = AutosaveState::from_prefs(false, 1.0e9);
        assert_eq!(huge.interval.as_secs_f64(), MAX_AUTOSAVE_INTERVAL_S);
        assert!(!huge.enabled);
    }

    #[test]
    fn autosave_due_respects_interval_and_write_time() {
        let mut state = AutosaveState::from_prefs(true, 5.0);
        let start = Instant::now();
        state.track_source(Path::new("/tmp/scene.amx"));
        assert!(state.is_due(start), "newly tracked source is due");

        state.note_write(start);
        assert!(!state.is_due(start));
        assert!(!state.is_due(start + Duration::from_secs(4)));
        assert_eq!(state.remaining(start + Duration::from_secs(4)), Duration::from_secs(1));
        assert!(state.is_due(start + Duration::from_secs(5)));
        assert_eq!(state.remaining(start + Duration::from_secs(9)), Duration::ZERO);
    }

    #[test]
    fn autosave_restarts_when_the_source_document_changes() {
        let mut state = AutosaveState::from_prefs(true, 30.0);
        let start = Instant::now();
        state.track_source(Path::new("/tmp/a.amx"));
        state.note_write(start);
        assert!(!state.is_due(start + Duration::from_secs(1)));

        // Re-tracking the same path keeps the timer...
        state.track_source(Path::new("/tmp/a.amx"));
        assert!(!state.is_due(start + Duration::from_secs(1)));

        // ...but a different document resets it so it can be saved promptly.
        state.track_source(Path::new("/tmp/b.amx"));
        assert!(state.is_due(start + Duration::from_secs(1)));
    }

    #[test]
    fn recovery_prompt_open_and_close_roundtrip() {
        let mut prompt = RecoveryPrompt::default();
        prompt.open(PathBuf::from("/tmp/scene.amx"), PathBuf::from("/tmp/scene.amx.autosave"));

        assert!(prompt.is_open);
        assert_eq!(prompt.source_path.as_deref(), Some(Path::new("/tmp/scene.amx")));
        assert_eq!(prompt.recovery_path.as_deref(), Some(Path::new("/tmp/scene.amx.autosave")));

        prompt.close();
        assert!(!prompt.is_open);
        assert!(prompt.source_path.is_none());
        assert!(prompt.recovery_path.is_none());
    }
}
