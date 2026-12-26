//! The Studio document session and its derived build, history and media state.

mod audio;
mod load;
pub(crate) mod narration;
mod query;
mod save;
pub(crate) mod session_rebuild;
pub(crate) mod source_timing;
mod timing;

#[cfg(test)]
mod build_source_watch_tests;
#[cfg(test)]
mod tests;

pub(crate) mod export_target;
pub(crate) mod load_worker;
pub(crate) mod rebuild;
pub(crate) mod rebuild_output;
pub(crate) mod snapshot;
pub(crate) mod timeline_diff;
pub(crate) mod version;

use std::collections::HashMap;
use std::path::PathBuf;

use std::sync::Arc;

use animatix::composition::Composition;
use animatix::timeline::{EvolveBakeCache, SceneDimensions, Timeline};
use animatix_syntax::ast::Stmt;
use animatix_syntax::diagnostics::Diagnostic;
use animatix_syntax::module::{ComponentEntry, DiskSources, FnTemplate, Namespace};
use animatix_syntax::source_index::SourceIndex;

pub(crate) use save::{
    RecoveryDraft, clear_recovery, recovery_is_newer, recovery_path, write_recovery,
};
pub(crate) use save::{create_new_scene_file, default_file_path};
pub(crate) use timing::{review_scene_at_time, timeline_keyframe_times_s};

/// The loaded `.amx` document: source text, the program built from it, and the
/// diagnostics of the last attempt.
pub struct DocumentSession {
    /// Unique in-process identity for derived media caches, including same-file reopen.
    waveform_identity: u64,
    pub file_path: PathBuf,
    pub source_text: String,
    pub raw_statements: Option<Vec<Stmt>>,
    pub expanded_statements: Option<Vec<Stmt>>,
    pub namespaces: HashMap<String, Namespace>,
    pub source_index: Option<SourceIndex>,
    pub timeline: Option<Timeline>,
    pub composition: Option<Composition>,
    pub active_scene: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub last_rebuild_error: Option<String>,
    pub is_dirty: bool,
    pub duration_s: f64,
    pub scene_dimensions: SceneDimensions,
    /// Optional workspace root used for relative asset resolution.
    pub workspace_root: Option<PathBuf>,
    pub(crate) source_timing: source_timing::SourceTiming,
    /// Component registry from the last successful program load.
    pub components: HashMap<String, ComponentEntry>,
    /// Module-scoped functions from the last successful program load.
    pub module_fns: HashMap<String, FnTemplate>,
    /// Text hash from the last successful build in this document context.
    last_source_hash: Option<u64>,
    /// Hash of `work_input_overrides` from the last successful build in this document context.
    last_work_inputs_hash: Option<u64>,
    /// Hash of the complete source graph at the last expansion attempt.
    last_expansion_hash: u64,
    /// Cached expansion result, including structured errors, for an unchanged source graph.
    cached_expanded: Option<
        Result<animatix_syntax::module::ExpandedProgram, animatix_syntax::module::ExpansionError>,
    >,
    pub(crate) build_sources: DiskSources,
    pub(crate) build_source_watches_dirty: bool,
    /// Shared content-hashed cache of baked `evolve` blocks reused across hot reloads.
    pub(crate) evolve_bake_cache: Arc<EvolveBakeCache>,
    /// Resolved custom themes discovered from `animatix.toml` / `themes/*.toml`.
    pub(crate) theme_catalog: Arc<animatix::timeline::ThemeCatalog>,
    /// Validated preview-only work-level parameter overrides (`config { inputs: { ... } }`).
    pub work_input_overrides: std::collections::BTreeMap<String, animatix::timeline::Value>,
}

/// Summary of a source text change.
#[derive(Debug, Clone)]
pub struct SourceChange {
    pub after_epoch: version::SourceEpoch,
}

/// Snapshot of UI state that should be restored on undo/redo.
#[derive(Debug, Clone, Default)]
pub struct UiSnapshot {
    pub active_scene: Option<String>,
    pub(crate) selected_actors: crate::app::preview::actor_selection::ActorSelection,
    pub selected_keyframes: Vec<timeline_diff::KeyframeId>,
    pub playhead_time_s: f64,
    pub loop_start_s: Option<f64>,
    pub loop_end_s: Option<f64>,
    pub timeline_scroll_offset: f64,
}
