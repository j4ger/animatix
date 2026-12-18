//! Unified modifier runtime backed by the 8-byte Dual-Rail Register VM.
//!
//! - [`geometry`]: frame-time geometry lookup types and environment variable resolution.
//! - [`overrides`]: typed per-frame property overrides keyed by `EntityId` and `PropertyId`.
//! - [`host`]: [`ModifierVmHost`] bridging `VmHost` reads/writes/calls to `Environment` + `FrameOverrides`.
//! - [`exec`]: build-time `always`-block compilation (`compile_timeline_modifiers`) and
//!   per-frame VM execution (`execute_compiled_modifier`).

pub(crate) mod exec;
pub(crate) mod geometry;
pub(crate) mod host;
pub(crate) mod overrides;

pub(crate) use exec::{compile_timeline_modifiers, execute_compiled_modifier};
#[allow(unused_imports)]
pub(crate) use geometry::{FrameGeometry, GeometryLookup, ModifierGeometry, load_env};
#[allow(unused_imports)]
pub(crate) use host::ModifierVmHost;
#[allow(unused_imports)]
pub(crate) use overrides::{
    EntityOverrides, FrameOverrides, FrameOverridesRef, OverrideSink, hot_property_ids,
    property_name_by_id, record_override, resolve_property_id,
};
#[allow(unused_imports)]
pub use overrides::{ModifierOverrides, NodeOverrides};
