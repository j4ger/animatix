//! Symbol table extraction from the AST.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::typing;

/// Imported component bodies and their private lexical dependencies. The editor
/// snapshots these alongside import symbols, so checking a placement uses the
/// same expander as the runtime and never reads a file on a keystroke.
#[derive(Debug, Default)]
pub struct ImportedComponentScopes {
    /// True when a visible or private template contains an explicit spatial actor.
    pub has_models: bool,
    /// Components visible to the entry file.
    pub visible: HashMap<String, crate::module::ComponentEntry>,
    /// Per-definition scopes for private helpers and aliases.
    pub scopes:
        HashMap<std::path::PathBuf, std::sync::Arc<HashMap<String, crate::module::ComponentEntry>>>,
}

/// Extracted symbols from a source file.
#[derive(Debug, Default, Clone)]
pub struct SymbolTable {
    /// All labels defined in the file (actor labels, let bindings).
    pub labels: HashMap<String, LabelInfo>,
    /// Whether this table includes the process-wide static built-in vocabulary
    /// (true for document tables, false for exported namespace overlays).
    pub(crate) include_builtins: bool,
    /// User-defined and extension types layered on top of static built-ins.
    pub(crate) extra_types: HashSet<String>,
    /// Components defined in this file.
    pub components: HashMap<String, ComponentInfo>,
    /// Scenes defined in this file.
    pub scenes: HashMap<String, SceneInfo>,
    /// Extension/overlay properties per type layered on top of static built-ins.
    pub(crate) extra_properties: HashMap<String, Vec<String>>,
    /// Extension/overlay property types layered on top of static built-ins:
    /// `actor_type -> (property_name -> Type)`.
    pub(crate) extra_property_types: HashMap<String, HashMap<String, typing::Type>>,
    /// User, imported, and extension function names layered on top of static built-ins.
    pub(crate) extra_functions: HashSet<String>,
    /// True when at least one `fn` declaration was collected from this document's AST.
    pub(crate) has_local_fn_decls: bool,
    /// Public user functions that can be re-exported from this file.
    pub pub_functions: HashSet<String>,
    /// User function signatures used by editor and call binding queries.
    pub function_defs: HashMap<String, FunctionInfo>,
    /// Extension service names.
    pub services: HashSet<String>,
    /// Imports declared in this file.
    pub imports: Vec<ImportInfo>,
    /// Labels referenced in actions/assignments (for unused label detection).
    pub referenced_labels: HashSet<String>,
    /// Labels of array-indexed actors (e.g., `bars[i]: Rect`).
    /// Targets like `bars__0`, `bars__1` are considered defined.
    pub array_labels: HashSet<String>,
    /// Labels declared inside component templates, which are not scene actors.
    pub component_internal_labels: HashSet<String>,
    /// Namespaced symbols from aliased imports (e.g., "foo" → SymbolTable).
    pub namespaces: HashMap<String, SymbolTable>,
    /// Named type aliases declared in this file: name → annotation.
    pub type_aliases: HashMap<String, TypeAnnotation>,
    /// Manifest-declared effect type names layered on top of static built-in effects.
    pub(crate) extra_effect_names: HashSet<String>,
    /// Declared type of inline child labels (`pix: Pixelate` inside a
    /// container body). Container children are collected before the full
    /// `LabelInfo.ty` pipeline, so their declared type lives here.
    pub inline_child_types: HashMap<String, String>,
    pub(crate) declared_actor_paths: HashMap<String, typing::Type>,
    /// Component definitions collected in the same declaration pass as
    /// [`Self::components`]. Consumers that need the body (the analyzer's
    /// type-check registry) read it here instead of walking the AST again.
    pub component_defs: HashMap<String, crate::ast::ComponentDef>,
    /// Snapshot of resolved imported component scopes, when available.
    pub spatial_imports: Option<std::sync::Arc<ImportedComponentScopes>>,
    pub(crate) endpoint_types: typing::EndpointTypes,
    /// Memoized type environment, rebuilt lazily after the table mutates.
    ///
    /// Without the cache every `SymbolTable::infer_expr_type` call rebuilds the
    /// environment, and a declaration-heavy file makes dozens of those per
    /// keystroke rebuild. The cache lives and dies with the table, and every
    /// mutator that changes labels/components/namespaces invalidates it.
    pub(crate) type_env_cache: std::sync::OnceLock<typing::TypeEnv>,
}

/// Information about an import declaration.
#[derive(Debug, Clone)]
pub struct ImportInfo {
    /// The import path (e.g., `"lib.amx"`).
    pub path: String,
    /// Optional alias for the import.
    pub alias: Option<String>,
    /// Full source span of the import statement.
    pub span: Option<Span>,
}

/// A user function declaration indexed for tooling and type checking.
#[derive(Debug, Clone)]
pub struct FunctionInfo {
    /// Source name.
    pub name: String,
    /// Declared parameters, including names, annotations and defaults.
    pub params: Vec<ParamDef>,
    /// Optional result annotation; inference remains independent of it.
    pub return_type: Option<TypeAnnotation>,
    /// Source span of the declaration.
    pub span: Option<Span>,
    /// Whether this function is exported.
    pub is_pub: bool,
}

/// Information about a labeled entity.
#[derive(Debug, Clone)]
pub struct LabelInfo {
    /// The name of the label.
    pub name: String,
    /// The kind of label (actor, let binding, etc.).
    pub kind: LabelKind,
    /// The 1-based line number of the declaration; `0` until
    /// `Analyzer::enrich_positions` fills it from the token stream.
    pub line: usize,
    /// The 1-based UTF-16 column number of the declaration (LSP position);
    /// `0` until `Analyzer::enrich_positions` fills it from the token stream.
    pub col: usize,
    /// Full source span in character-column units for precise source
    /// write-back and GUI navigation.
    pub span: Option<Span>,
    /// The type of the actor (e.g., "Text", "Button"), if applicable.
    pub ty: Option<String>,
    /// Plot runtime-parameter names (property names matching identifiers in
    /// the actor's `func` closure), populated for plot-family actors. Lets
    /// the analyzer skip the unknown-property info for `curve.freq = ...`
    /// assignments on parameters declared on the same actor.
    pub plot_params: Vec<String>,
    /// Inferred expression type for variables and actors.
    pub inferred_type: Option<typing::Type>,
    /// Whether the declaration is exported with `pub`.
    pub is_pub: bool,
}

/// The kind of labeled entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelKind {
    /// Actor declaration: `label: Type { ... }`
    Actor,
    /// Let binding: `let name = value`
    Let,
    /// For loop variable: `for item in ...`
    For,
    /// Always block: `always { ... }`
    Always,
    /// Component definition: `component Name { ... }`
    Component,
    /// Exported state variable from an `evolve` block: `pub state name = value`
    State,
}

/// Information about a `pub` or `pub default` property export on a component.
#[derive(Debug, Clone)]
pub struct PublicPropInfo {
    /// Exported property name (alias if given, otherwise source property name).
    pub export_name: String,
    /// Relative part path inside the component (without leading `self`).
    pub target: Vec<String>,
    /// Property name on the target part.
    pub property: String,
    /// Whether declared with `pub default`.
    pub is_default: bool,
    /// Inferred expected type of the exported property, if resolvable.
    pub ty: Option<typing::Type>,
}

/// Information about a component definition.
#[derive(Debug, Clone)]
pub struct ComponentInfo {
    /// The component name.
    pub name: String,
    /// The list of parameters for this component.
    pub params: Vec<ParamInfo>,
    /// Exported public properties (`pub [default] self.<child>.<prop> [as <alias>]`).
    pub public_props: Vec<PublicPropInfo>,
    /// Explicit default exported property (`pub default ...`), if declared.
    pub default_prop: Option<PublicPropInfo>,
    /// The 1-based line number of the declaration.
    pub line: usize,
    /// The 1-based UTF-16 column number of the declaration (LSP position).
    pub col: usize,
    /// Source span for write-back and GUI navigation.
    pub span: Option<Span>,
    /// Whether the component is exported with `pub`.
    pub is_pub: bool,
}

/// Information about a component parameter.
#[derive(Debug, Clone)]
pub struct ParamInfo {
    /// The parameter name.
    pub name: String,
    /// The type annotation, if any (e.g. `Num`, `Vec2`).
    pub param_type: Option<TypeAnnotation>,
    /// The default value, if any, as a source string.
    pub default: Option<String>,
}

/// Information about a scene declaration.
#[derive(Debug, Clone)]
pub struct SceneInfo {
    /// The scene name.
    pub name: String,
    /// The 1-based line number of the declaration.
    pub line: usize,
    /// The 1-based UTF-16 column number of the declaration (LSP position).
    pub col: usize,
    /// Source span for write-back and GUI navigation.
    pub span: Option<Span>,
}

mod api;
mod collect;
mod env;
mod refs;
mod table;
#[cfg(test)]
mod tests;
mod types;

pub(crate) use env::namespace_type_from_symbols;
pub(crate) use types::{component_signature, declared_actor_members, effect_param_type};
