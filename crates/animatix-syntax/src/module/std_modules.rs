//! Built-in virtual standard library modules (`std/*`).
//!
//! These modules are embedded at compile time and resolved to synthetic virtual
//! paths under `/__std__/` so they work identically in disk-backed, in-memory,
//! WASM, and LSP/analyzer workspaces without touching the filesystem.

use std::path::{Component, Path, PathBuf};

const STD_VIRTUAL_DIR: &str = "__std__";
const STD_VIRTUAL_PREFIX: &str = "/__std__/";

struct StdModuleDef {
    canonical: &'static str,
    stem: &'static str,
    source: &'static str,
}

const STD_MODULES: &[StdModuleDef] = &[
    StdModuleDef {
        canonical: "std/layout",
        stem: "layout",
        source: include_str!("../std_lib/layout.amx"),
    },
    StdModuleDef {
        canonical: "std/diagram",
        stem: "diagram",
        source: include_str!("../std_lib/diagram.amx"),
    },
    StdModuleDef {
        canonical: "std/media",
        stem: "media",
        source: include_str!("../std_lib/media.amx"),
    },
    StdModuleDef {
        canonical: "std/fx",
        stem: "fx",
        source: include_str!("../std_lib/fx.amx"),
    },
    StdModuleDef {
        canonical: "std/mech",
        stem: "mech",
        source: include_str!("../std_lib/mech.amx"),
    },
];

/// Canonical import names of all built-in standard library modules.
pub const STD_MODULE_NAMES: &[&str] = &[
    "std/layout",
    "std/diagram",
    "std/media",
    "std/fx",
    "std/mech",
];

/// Normalize a raw import specifier to a canonical built-in std module name.
///
/// Accepts both bare (`"std/layout"`) and suffixed (`"std/layout.amx"`) forms,
/// stripping optional surrounding quotes. Returns `None` for non-std or unknown
/// import specifiers.
pub fn normalize_std_import(import_path: &str) -> Option<&'static str> {
    let trimmed = import_path.trim().trim_matches('"');
    let without_ext = trimmed.strip_suffix(".amx").unwrap_or(trimmed);
    STD_MODULES
        .iter()
        .find(|def| def.canonical == without_ext)
        .map(|def| def.canonical)
}

/// Return the embedded `.amx` source for a built-in std module name (with or
/// without the `.amx` suffix).
pub fn std_module_source(name: &str) -> Option<&'static str> {
    let canonical = normalize_std_import(name)?;
    STD_MODULES.iter().find(|def| def.canonical == canonical).map(|def| def.source)
}

/// Map a canonical std module name (e.g. `"std/layout"`) to its synthetic
/// virtual path (e.g. `"/__std__/layout.amx"`).
pub fn std_virtual_path(canonical_name: &str) -> PathBuf {
    let normalized = normalize_std_import(canonical_name).unwrap_or(canonical_name);
    let stem = normalized.strip_prefix("std/").unwrap_or(normalized);
    let stem = stem.strip_suffix(".amx").unwrap_or(stem);
    PathBuf::from(format!("{STD_VIRTUAL_PREFIX}{stem}.amx"))
}

/// Return `true` when `path` identifies one of the built-in std virtual modules.
pub fn is_std_virtual_path(path: &Path) -> bool {
    std_source_for_virtual_path(path).is_some()
}

/// Return the embedded `.amx` source for a synthetic std virtual path, if any.
pub fn std_source_for_virtual_path(path: &Path) -> Option<&'static str> {
    let normalized = super::source_map::normalize_path(path);
    let mut components = normalized.components();
    match (components.next(), components.next(), components.next(), components.next()) {
        (
            Some(Component::RootDir),
            Some(Component::Normal(dir)),
            Some(Component::Normal(file)),
            None,
        ) if dir == STD_VIRTUAL_DIR => {
            let stem = file.to_str()?.strip_suffix(".amx")?;
            STD_MODULES.iter().find(|def| def.stem == stem).map(|def| def.source)
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn std_module_names_matches_ssot_table() {
        let from_table: Vec<&str> = STD_MODULES.iter().map(|def| def.canonical).collect();
        assert_eq!(STD_MODULE_NAMES, from_table.as_slice());
        for def in STD_MODULES {
            assert_eq!(normalize_std_import(def.canonical), Some(def.canonical));
            assert_eq!(
                normalize_std_import(&format!("{}.amx", def.canonical)),
                Some(def.canonical)
            );
            assert_eq!(std_module_source(def.canonical), Some(def.source));
            assert_eq!(
                std_source_for_virtual_path(&std_virtual_path(def.canonical)),
                Some(def.source)
            );
        }
    }
}
