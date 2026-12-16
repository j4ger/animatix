//! Virtual document entry, module display paths, and supplied-module alias resolution.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};

use animatix_syntax::ast::Stmt;
use animatix_syntax::module::source_map::{normalize_path, resolve_import};
use animatix_syntax::module::std_modules::normalize_std_import;
use animatix_syntax::parser::parse_source_complete;
use animatix_syntax::walk::walk_stmts;

/// Imports are relative to this source-map key when the embed has no directory
/// context. The host must supply every imported module; scene libraries are
/// content, not implicit engine built-ins.
pub const ENTRY_PATH: &str = "main.amx";

const fn diagnostic_id(identity: &str) -> u32 {
    let bytes = identity.as_bytes();
    let mut hash = 0x811c_9dc5u32;
    let mut i = 0;
    while i < bytes.len() {
        hash = hash.wrapping_mul(0x0100_0193) ^ bytes[i] as u32;
        i += 1;
    }
    hash
}

/// A compact diagnostic value, not an integrity check. The SDK loader verifies
/// the full runtime_build_id and manifest file hashes.
pub const BUILD_ID: u32 = diagnostic_id(match option_env!("ANIMATIX_RUNTIME_BUILD_ID") {
    Some(identity) => identity,
    None => env!("CARGO_PKG_VERSION"),
});

/// Anchor hierarchical `source_url`s (e.g., `https://example.com/blog/scenes/fig1.amx`,
/// `scenes/fig1.amx`, `/blog/scenes/fig1.amx`) at their normalized path so `../`
/// imports collapse cleanly across sibling directories, while preserving
/// [`ENTRY_PATH`] for directory-less embeds (`source_url: None` or root-level files).
pub fn resolve_entry_identity(source_url: Option<&str>) -> PathBuf {
    let Some(raw) = source_url.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return PathBuf::from(ENTRY_PATH);
    };
    let raw_path = if let Ok(url) = url::Url::parse(raw) {
        url.path().to_owned()
    } else {
        raw.split(['?', '#']).next().unwrap_or("").to_owned()
    };
    if raw_path.is_empty() {
        return PathBuf::from(ENTRY_PATH);
    }
    let candidate = if raw_path.ends_with('/') {
        PathBuf::from(raw_path).join(ENTRY_PATH)
    } else {
        PathBuf::from(raw_path)
    };
    let normalized = normalize_path(&candidate);
    if has_parent_dir(&normalized) {
        normalized
    } else {
        PathBuf::from(ENTRY_PATH)
    }
}

/// Format `path` relative to `entry`'s directory for `missing_imports` and
/// `DiagnosticDto.file`. Returns `None` when `path` refers to `entry` itself.
pub fn display_module_path(entry: &Path, path: &Path) -> Option<String> {
    let entry = normalize_path(entry);
    let path = normalize_path(path);
    if path == entry {
        return None;
    }
    Some(relative_module_path(&entry, &path))
}

/// Walk reachable imports from `(entry, source)` to a fixed point so supplied
/// module keys (`../shared/theme.amx`, `shared/theme.amx`, `/blog/shared/theme.amx`)
/// bind cleanly to their canonical resolved paths in the module graph.
pub fn resolve_supplied_modules(
    entry: &Path,
    source: &str,
    modules: &[(PathBuf, String)],
) -> Vec<(PathBuf, String)> {
    if modules.is_empty() {
        return Vec::new();
    }
    let entry = normalize_path(entry);
    let supplied: Vec<SuppliedModule<'_>> = modules
        .iter()
        .map(|(raw_path, text)| {
            let norm_key = normalize_path(raw_path);
            let entry_resolved = if norm_key.is_absolute() {
                norm_key.clone()
            } else {
                resolve_import(&entry, &norm_key.to_string_lossy())
            };
            let tail = normal_tail(&norm_key);
            SuppliedModule {
                norm_key,
                entry_resolved,
                tail,
                source: text.as_str(),
            }
        })
        .collect();

    let mut bound: HashMap<PathBuf, String> = HashMap::new();
    let mut order: Vec<PathBuf> = Vec::new();
    let mut visited: HashSet<PathBuf> = HashSet::from([entry.clone()]);
    let mut queue: VecDeque<(PathBuf, String)> =
        VecDeque::from([(entry.clone(), source.to_owned())]);

    while let Some((current_path, current_source)) = queue.pop_front() {
        for import_path in extract_import_paths(&current_source) {
            if normalize_std_import(&import_path).is_some() {
                continue;
            }
            let target = resolve_import(&current_path, &import_path);
            if bound.contains_key(&target) {
                continue;
            }
            if let Some(matched) = match_supplied_module(&entry, &target, &supplied) {
                bound.insert(target.clone(), matched.to_owned());
                order.push(target.clone());
                if visited.insert(target.clone()) {
                    queue.push_back((target, matched.to_owned()));
                }
            }
        }
    }

    let mut result = Vec::with_capacity(order.len() + supplied.len());
    for path in order {
        if let Some(text) = bound.get(&path) {
            result.push((path, text.clone()));
        }
    }
    for item in supplied {
        if item.entry_resolved != entry && !bound.contains_key(&item.entry_resolved) {
            bound.insert(item.entry_resolved.clone(), item.source.to_owned());
            result.push((item.entry_resolved, item.source.to_owned()));
        }
    }
    result
}

struct SuppliedModule<'a> {
    norm_key: PathBuf,
    entry_resolved: PathBuf,
    tail: Vec<String>,
    source: &'a str,
}

fn match_supplied_module<'a>(
    entry: &Path,
    target: &Path,
    supplied: &[SuppliedModule<'a>],
) -> Option<&'a str> {
    // Tier 1: exact normalized path match.
    if let Some(found) = supplied.iter().find(|item| item.norm_key == target) {
        return Some(found.source);
    }
    // Tier 2: entry-relative key resolves to the canonical target.
    if let Some(found) = supplied.iter().find(|item| item.entry_resolved == target) {
        return Some(found.source);
    }
    // Tier 3: parent-stripped / suffix alias match (e.g. `shared/theme.amx` or
    // `/blog/shared/theme.amx` for `../shared/theme.amx`).
    let target_tail = normal_tail(target);
    let display_tail = display_module_path(entry, target)
        .map(|display| normal_tail(Path::new(&display)))
        .unwrap_or_else(|| target_tail.clone());

    if let Some(found) = unique_match(supplied.iter().filter(|item| item.tail == display_tail)) {
        return Some(found.source);
    }
    if let Some(found) = unique_match(supplied.iter().filter(|item| item.tail == target_tail)) {
        return Some(found.source);
    }

    let directoryless_entry = !has_parent_dir(entry);
    let suffix_candidates: Vec<&SuppliedModule<'a>> = supplied
        .iter()
        .filter(|item| {
            let key_ends_with_target = !target_tail.is_empty()
                && (directoryless_entry || target_tail.len() >= 2)
                && item.tail.ends_with(&target_tail);
            let target_ends_with_key =
                !item.tail.is_empty() && item.tail.len() >= 2 && target_tail.ends_with(&item.tail);
            key_ends_with_target || target_ends_with_key
        })
        .collect();
    if let Some(found) = unique_match(suffix_candidates.into_iter()) {
        return Some(found.source);
    }
    None
}

fn unique_match<'s, 'a, I>(mut iter: I) -> Option<&'s SuppliedModule<'a>>
where
    I: Iterator<Item = &'s SuppliedModule<'a>>,
{
    let first = iter.next()?;
    if iter.next().is_some() {
        return None;
    }
    Some(first)
}

fn extract_import_paths(source: &str) -> Vec<String> {
    let parsed = parse_source_complete(source);
    let Some(statements) = parsed.ast else {
        return Vec::new();
    };
    let mut imports = Vec::new();
    walk_stmts(&statements, &mut |stmt| {
        if let Stmt::Import { path, .. } = stmt {
            imports.push(path.clone());
        }
    });
    imports
}

fn has_parent_dir(path: &Path) -> bool {
    path.parent().is_some_and(|parent| {
        parent.components().any(|component| matches!(component, Component::Normal(_)))
    })
}

fn normal_tail(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(segment) => Some(segment.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

fn relative_module_path(entry: &Path, path: &Path) -> String {
    let entry_dir = entry.parent().unwrap_or_else(|| Path::new(""));
    let entry_components: Vec<Component<'_>> = entry_dir.components().collect();
    let path_components: Vec<Component<'_>> = path.components().collect();

    let entry_rooted = matches!(entry_components.first(), Some(Component::RootDir));
    let path_rooted = matches!(path_components.first(), Some(Component::RootDir));
    if entry_rooted != path_rooted {
        return posix_path(&path_components);
    }

    let common = entry_components
        .iter()
        .zip(path_components.iter())
        .take_while(|(a, b)| a == b)
        .count();

    let remaining_entry = &entry_components[common..];
    if remaining_entry
        .iter()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return posix_path(&path_components);
    }

    let mut parts = Vec::with_capacity(remaining_entry.len() + path_components.len() - common);
    for _ in remaining_entry {
        parts.push("..".to_string());
    }
    for component in &path_components[common..] {
        match component {
            Component::Normal(segment) => parts.push(segment.to_string_lossy().into_owned()),
            Component::ParentDir => parts.push("..".to_string()),
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {},
        }
    }
    if parts.is_empty() {
        posix_path(&path_components)
    } else {
        parts.join("/")
    }
}

fn posix_path(components: &[Component<'_>]) -> String {
    let mut rooted = false;
    let mut parts = Vec::with_capacity(components.len());
    for component in components {
        match component {
            Component::RootDir => rooted = true,
            Component::Normal(segment) => parts.push(segment.to_string_lossy().into_owned()),
            Component::ParentDir => parts.push("..".to_string()),
            Component::CurDir | Component::Prefix(_) => {},
        }
    }
    if rooted {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_identity_changes_with_sdk_identity() {
        assert_ne!(diagnostic_id("build-a"), diagnostic_id("build-b"));
    }
}
