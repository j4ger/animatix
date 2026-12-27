//! Module system for the Animatix language: multi-file programs, imports,
//! component collection, and namespace resolution.

pub mod discovery;
mod disk_sources;
pub use disk_sources::{DiskSource, DiskSources};
pub(crate) mod expand;
mod indexed;
pub mod resource_markers;
mod rewrite;
pub mod source_map;
pub mod std_modules;
mod types;

/// Private receiver for a particle component, outside the authored identifier namespace.
pub const PARTICLE_TEMPLATE_ROOT: &str = "@particle";

pub use indexed::specialize_instance_property_reads;
pub use std_modules::{
    STD_MODULE_NAMES, is_std_virtual_path, normalize_std_import, std_module_source,
    std_source_for_virtual_path, std_virtual_path,
};
pub use types::{
    ComponentEntry, ComponentOriginInfo, ComponentOriginRegistry, ExpandedProgram, ExpansionError,
    FileId, FnTemplate, FunctionContext, FunctionModule, InstanceFnRegistry, LoadedProgram,
    ModuleGraph, Namespace, SceneData, SourceAccess,
};

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use discovery::{
    collect_component_defs, collect_component_functions, collect_imports,
    collect_scenes_from_stmts, strip_imports, strip_imports_preserving_keyframe_spans,
};

use crate::ast::{
    ComponentDef, Expr, InlineItem, MatchPattern, ParamDef, Property, Stmt, TargetSegment,
    TypeAnnotation,
};
use crate::parser::ParseError;

mod file_id;
mod graph;
mod helpers;
mod program;
mod scopes;
#[cfg(test)]
mod tests;

pub use helpers::ModuleError;
