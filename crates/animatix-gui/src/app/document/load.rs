//! Program loading: file reads and module-graph expansion.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use animatix::timeline::SceneDimensions;
use animatix_syntax::ast::Stmt;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode};
use animatix_syntax::module::{ComponentEntry, DiskSources, FnTemplate, ModuleError, Namespace};

use super::DocumentSession;
use crate::error::GuiError;

/// Result of loading and parsing a program.
pub struct LoadedProgramResult {
    pub raw_statements: Vec<Stmt>,
    pub expanded:
        Result<animatix_syntax::module::ExpandedProgram, animatix_syntax::module::ExpansionError>,
    pub namespaces: HashMap<String, Namespace>,
    pub type_diagnostics: Vec<Diagnostic>,
    pub components: HashMap<String, ComponentEntry>,
    pub module_fns: HashMap<String, FnTemplate>,
    pub function_context: animatix_syntax::module::FunctionContext,
}

impl DocumentSession {
    pub(crate) fn record_build_sources(&mut self, sources: DiskSources, replace: bool) {
        if replace {
            self.build_sources = sources;
        } else {
            self.build_sources.extend(sources);
        }
        self.build_source_watches_dirty = true;
    }

    pub(crate) fn refresh_build_sources(&mut self) -> bool {
        let mut changed = false;
        for (path, observation) in &mut self.build_sources {
            changed |= observation.refresh_if_changed(path);
        }
        changed
    }

    /// Test-only: the GUI loads through [`RebuildWorker`](super::rebuild::RebuildWorker) instead.
    #[cfg(test)]
    pub fn load(file_path: PathBuf) -> Result<Self, GuiError> {
        let file_path = std::path::absolute(&file_path).unwrap_or(file_path);
        let source_text = fs::read_to_string(&file_path).map_err(|err| GuiError::Io {
            path: file_path.clone(),
            source: err,
        })?;

        let mut document = Self::from_parts(file_path, source_text);

        if let Err(e) = document.rebuild() {
            tracing::warn!("Initial document rebuild failed: {}", e);
        }
        Ok(document)
    }

    /// Load a document with an associated workspace root.
    pub fn load_with_workspace(
        file_path: PathBuf,
        workspace_root: Option<PathBuf>,
    ) -> Result<Self, GuiError> {
        let file_path = std::path::absolute(&file_path).unwrap_or(file_path);
        let source_text = fs::read_to_string(&file_path).map_err(|err| GuiError::Io {
            path: file_path.clone(),
            source: err,
        })?;
        let mut document = Self::from_parts(file_path, source_text);
        document.workspace_root = workspace_root;
        if let Err(e) = document.rebuild() {
            tracing::warn!("Initial document rebuild failed: {}", e);
        }
        Ok(document)
    }

    fn from_parts(file_path: PathBuf, source_text: String) -> Self {
        Self {
            waveform_identity: super::audio::fresh_waveform_identity(),
            file_path,
            source_text,
            raw_statements: None,
            expanded_statements: None,
            namespaces: HashMap::new(),
            source_index: None,
            timeline: None,
            composition: None,
            active_scene: None,
            diagnostics: Vec::new(),
            last_rebuild_error: None,
            is_dirty: false,
            duration_s: 5.0,
            scene_dimensions: SceneDimensions::default(),
            workspace_root: None,
            source_timing: Default::default(),
            components: HashMap::new(),
            module_fns: HashMap::new(),
            last_source_hash: None,
            last_overrides_hash: None,
            last_expansion_hash: 0,
            cached_expanded: None,
            build_sources: Default::default(),
            build_source_watches_dirty: true,
            evolve_bake_cache: std::sync::Arc::new(animatix::timeline::EvolveBakeCache::default()),
            theme_catalog: std::sync::Arc::new(animatix::timeline::ThemeCatalog::default()),
            session_overrides: super::session_overrides::SessionOverrides::new(),
        }
    }

    /// Create a session from in-memory source text without loading from disk.
    /// Test-only: the GUI builds through the rebuild worker instead.
    #[cfg(test)]
    pub fn from_source(file_path: PathBuf, source_text: String) -> Result<Self, GuiError> {
        Ok(Self::from_parts(file_path, source_text))
    }

    /// Create a session from in-memory source text with an associated workspace root.
    pub fn from_source_with_workspace(
        file_path: PathBuf,
        source_text: String,
        workspace_root: Option<PathBuf>,
    ) -> Result<Self, GuiError> {
        let mut session = Self::from_parts(file_path, source_text);
        session.workspace_root = workspace_root;
        Ok(session)
    }

    pub fn from_error(file_path: PathBuf) -> Self {
        Self::from_parts(file_path, String::new())
    }
}

impl DocumentSession {
    /// Load the program, returning a structured result.
    /// Raw statements are the parsed statements before component expansion.
    pub(super) fn load_program(&mut self) -> Result<LoadedProgramResult, ModuleError> {
        let mut graph = animatix_syntax::module::ModuleGraph::observing_disk_sources();
        let loaded = animatix::resource_paths::load(
            &mut graph,
            &self.file_path,
            Some(&self.source_text),
            None,
        );
        self.record_build_sources(graph.into_disk_sources(), loaded.is_ok());
        let (mut raw, mapped) = loaded?;
        let type_diagnostics = raw.typecheck();
        let (raw_statements, raw_components, raw_module_fns, program) = match mapped {
            Some(program) => (raw.statements, raw.components, raw.module_fns, program),
            None => (raw.statements.clone(), raw.components.clone(), raw.module_fns.clone(), raw),
        };

        // Hash every AST: expansion caches lexical scopes, including plan-valued lets.
        let expansion_hash = {
            let mut hasher = DefaultHasher::new();
            format!("{:?}", program.statements).hash(&mut hasher);
            let mut modules = program.function_context.modules.iter().collect::<Vec<_>>();
            modules.sort_by_key(|(path, _)| *path);
            for (path, module) in modules {
                path.hash(&mut hasher);
                format!("{:?}", module.statements).hash(&mut hasher);
            }
            hasher.finish()
        };

        let expansion = if expansion_hash == self.last_expansion_hash {
            if let Some(expanded) = self.cached_expanded.clone() {
                expanded
            } else {
                let expanded = program.expand_components();
                self.cached_expanded = Some(expanded.clone());
                self.last_expansion_hash = expansion_hash;
                expanded
            }
        } else {
            let expanded = program.expand_components();
            self.cached_expanded = Some(expanded.clone());
            self.last_expansion_hash = expansion_hash;
            expanded
        };

        let expanded = expansion;

        Ok(LoadedProgramResult {
            raw_statements,
            expanded,
            namespaces: program.namespaces,
            type_diagnostics,
            components: raw_components,
            module_fns: raw_module_fns,
            function_context: program.function_context,
        })
    }
}

/// Preserve individual parse locations; report other module errors as one
/// `SourceLoadFailure`.
pub(super) fn diagnostics_from_module_error(
    err: &ModuleError,
    file_path: &Path,
) -> Vec<Diagnostic> {
    err.to_diagnostics(None, Some(file_path), DiagnosticCode::SourceLoadFailure)
}
