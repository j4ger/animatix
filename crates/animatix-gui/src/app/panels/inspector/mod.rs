//! Read-only inspection of the last built scene. Source is the only editor.
use crate::app::PreviewPaneState;
use crate::app::commands::ActionQueue;
use crate::app::document::DocumentSession;
use crate::app::preview::actor_selection::ActorSelection;
use crate::app::stores::PreviewStore;
use animatix::timeline::Timeline;
use animatix_syntax::ast::Stmt;
use std::path::Path;

mod property_groups;
mod property_groups_legend;
mod provenance;
mod read_only;
pub(crate) mod source;
#[cfg(test)]
mod tests;
mod video_clip;
mod work_inputs;
use property_groups::{PropertyEntry, PropertyKind};
pub(crate) use read_only::inspector_panel_ui;
pub(crate) use source::parsed_declaration;

pub(crate) struct InspectorContext<'a> {
    pub preview: &'a PreviewPaneState,
    pub timeline: Option<&'a Timeline>,
    pub composition: Option<&'a animatix::composition::Composition>,
    pub active_scene: Option<&'a str>,
    pub selected_actors: &'a mut ActorSelection,
    pub commands: &'a mut ActionQueue,
    pub scene_dimensions: animatix::timeline::SceneDimensions,
    pub raw_statements: Option<&'a [Stmt]>,
    pub source_path: &'a Path,
    pub source_text: &'a str,
    /// False while editor text is awaiting rebuild, or the last build failed.
    pub source_current: bool,
    pub session_overrides: &'a crate::app::document::session_overrides::SessionOverrides,
}

impl<'a> InspectorContext<'a> {
    pub(crate) fn new(
        document: &'a DocumentSession,
        preview: &'a PreviewStore,
        selected_actors: &'a mut ActorSelection,
        commands: &'a mut ActionQueue,
    ) -> Self {
        Self {
            preview: &preview.preview,
            timeline: document.active_timeline(),
            composition: document.composition.as_ref(),
            active_scene: document.active_scene.as_deref(),
            selected_actors,
            commands,
            scene_dimensions: document.scene_dimensions,
            raw_statements: document.raw_statements.as_deref(),
            source_path: &document.file_path,
            source_text: &document.source_text,
            source_current: preview.source_is_current(document),
            session_overrides: &document.session_overrides,
        }
    }
}
