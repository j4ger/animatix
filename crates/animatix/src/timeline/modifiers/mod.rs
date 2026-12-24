//! Unified modifier runtime backed by the 8-byte Dual-Rail Register VM
//! with a direct-AST fallback executor for dynamic constructs.
//!
//! - `block`: validated [`ModifierBlock`], static target/reference analysis, and [`ModifierCache`].
//! - `fallback`: direct-AST modifier statement executor for dynamic constructs.
//! - `geometry`: frame-time geometry lookup types and environment variable resolution.
//! - `overrides`: typed per-frame property overrides keyed by `EntityId` and `PropertyId`.
//! - `host`: `ModifierVmHost` bridging `VmHost` reads/writes/calls to `Environment` + `FrameOverrides`.
//! - `exec`: build-time `always`-block compilation (`compile_timeline_modifiers`) and
//!   per-frame VM execution (`execute_compiled_modifier`).

pub mod block;
pub(crate) mod exec;
pub mod fallback;
pub(crate) mod geometry;
pub(crate) mod host;
pub(crate) mod overrides;

pub use block::{ModifierBlock, ModifierCache, ModifierValidateError};
pub(crate) use exec::{
    CompiledModifierPlan, CompiledModifierSegment, compile_timeline_modifiers,
    execute_compiled_modifier,
};
pub use fallback::execute_modifier_block;
pub(crate) use fallback::execute_stmts_with_geometry;
#[allow(unused_imports)]
pub(crate) use geometry::{FrameGeometry, GeometryLookup, ModifierGeometry, load_env};
#[allow(unused_imports)]
pub(crate) use host::ModifierVmHost;
#[allow(unused_imports)]
pub(crate) use overrides::{
    EntityOverrides, FrameOverridesRef, OverrideSink, hot_property_ids, is_stylize_property_id,
    property_name_by_id, record_override, resolve_property_id,
};
pub use overrides::{FrameOverrides, ModifierOverrides, NodeOverrides};
