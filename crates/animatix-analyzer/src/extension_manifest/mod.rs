//! Extension manifests for analyzer-only language intelligence.
//!
//! These manifests describe external primitives and properties in memory using
//! the shared schema descriptor shapes. Their property `id` is intentionally
//! `None`: runtime ids are allocated by `ExtensionRegistry`, never guessed by
//! a manifest.

mod from_runtime;
mod manifest;
#[cfg(test)]
mod tests;

pub use manifest::{
    ExtensionManifest, ManifestEffect, ManifestEffectParam, ManifestPrimitive, ManifestProperty,
};
