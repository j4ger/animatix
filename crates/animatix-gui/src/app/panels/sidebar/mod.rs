//! Sidebar panel: file explorer tree and layer tree.
//!
//! Focused context struct borrows only the fields the sidebar needs.

use crate::app::preview::actor_selection::{ActorSelection, ActorTarget};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use animatix::timeline::Timeline;
use animatix_syntax::to_source::ToSource;
use egui::Vec2;

use crate::app::FileTreeEntry;
use crate::app::commands::{ActionQueue, Command, ShellAction};
use crate::app::design_tokens::typography::TextRole;
use crate::app::panels::{CompactDrawer, SidebarTab};
use eparts::TextField;
use eparts::widget::context_menu::{MenuEntry, render_menu};
use eparts::widget::row;

/// Id used to persist the explorer filter string in egui's data store.
const EXPLORER_FILTER_ID: &str = "explorer_filter";

/// Id used to persist the layers filter string in egui's data store.
const LAYERS_FILTER_ID: &str = "layers_filter";

/// A temporary Outline focus, independent of the current preview scene.
pub(crate) struct OutlineReveal {
    pub target: ActorTarget,
    pub needs_scroll: bool,
}

/// Shared context for the sidebar panel (tab bar + dispatch only).
///
/// This is a wide struct because it carries everything the sidebar tabs might
/// need. Individual tabs receive focused sub-contexts (e.g. `ExplorerContext`)
/// so their signatures don't depend on the full surface.
pub(crate) struct SidebarContext<'a> {
    pub document: &'a crate::app::document::DocumentSession,
    pub source_editor: Option<(
        &'a crate::editor::EditorBuffer,
        crate::app::document::version::SourceEpoch,
    )>,
    pub workspace_root: Option<&'a Path>,
    pub expanded_dirs: &'a HashSet<PathBuf>,
    pub file_tree: &'a [FileTreeEntry],
    pub file_tree_revision: u64,
    pub file_tree_loading: bool,
    pub commands: &'a mut ActionQueue,
    pub selected_actors: &'a mut ActorSelection,
    pub collapsed_actors: &'a mut HashSet<String>,
    pub outline_reveal: &'a mut Option<OutlineReveal>,
    pub sidebar_tab: &'a mut SidebarTab,
    /// True when the window is narrow enough to render the compact icon rail
    /// instead of the tab bar + content.
    pub compact: bool,
    /// Compact-mode overlay drawer slot; a rail click opens the sidebar drawer.
    pub compact_drawer: &'a mut Option<CompactDrawer>,
}

pub(crate) struct ExplorerContext<'a> {
    pub current_file: &'a Path,
    pub workspace_root: Option<&'a Path>,
    pub expanded_dirs: &'a HashSet<PathBuf>,
    pub file_tree: &'a [FileTreeEntry],
    pub file_tree_revision: u64,
    pub commands: &'a mut ActionQueue,
}

pub(crate) struct LayersContext<'a> {
    pub reveal_label: Option<&'a str>,
    pub scene: Option<&'a str>,
    pub timeline: Option<&'a Timeline>,
    pub selected_actors: &'a mut ActorSelection,
    pub collapsed_actors: &'a mut HashSet<String>,
}

pub(crate) struct ScenesContext<'a> {
    pub composition: Option<&'a animatix::composition::Composition>,
    pub active_scene: Option<&'a str>,
    pub commands: &'a mut ActionQueue,
}

pub(crate) mod assets;
mod components;
mod explorer;
mod impls;
mod layers;
mod scenes;

use assets::assets_content_ui;
use components::components_content_ui;
use explorer::explorer_content_ui;
pub(crate) use impls::{sidebar_tab_content_ui, sidebar_ui};
use layers::layers_content_ui;
use scenes::scene_picker_ui;

#[cfg(test)]
mod tests;
