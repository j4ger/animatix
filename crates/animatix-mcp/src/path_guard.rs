//! Strict workspace path sandbox for MCP file reads and writes.
//!
//! Ensures every path resolves inside the canonical workspace root, blocking
//! `..` traversal, `.git` internal access, absolute escapes, and symlink
//! escapes (including dangling/broken symlinks at the target path).

use std::path::{Component, Path, PathBuf};

use thiserror::Error;

/// Errors returned when validating or resolving a workspace-scoped path.
#[derive(Debug, Error)]
pub enum PathGuardError {
    #[error("workspace root '{path}' cannot be canonicalized: {source}")]
    InvalidRoot {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("path cannot be empty")]
    EmptyPath,
    #[error("path '{0}' escapes workspace root")]
    EscapesWorkspace(String),
    #[error("path '{0}' contains parent-directory traversal ('..')")]
    ParentTraversal(String),
    #[error("path '{0}' targets a protected `.git` directory")]
    ProtectedPath(String),
    #[error("path '{0}' is a dangling or external symlink")]
    UnsafeSymlink(String),
    #[error("path '{path}' does not exist or cannot be canonicalized: {source}")]
    CannotCanonicalize {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Enforces that all file operations remain strictly inside a canonical workspace root.
#[derive(Debug, Clone)]
pub struct WorkspacePathGuard {
    root: PathBuf,
}

impl WorkspacePathGuard {
    /// Create a guard rooted at `root` (canonicalized immediately).
    pub fn new(root: impl AsRef<Path>) -> Result<Self, PathGuardError> {
        let raw = root.as_ref();
        let canonical = raw.canonicalize().map_err(|source| PathGuardError::InvalidRoot {
            path: raw.to_path_buf(),
            source,
        })?;
        Ok(Self { root: canonical })
    }

    /// Return the canonical workspace root path.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve an existing file or directory path inside the workspace.
    pub fn resolve_existing(&self, raw: &str) -> Result<PathBuf, PathGuardError> {
        let candidate = self.prepare_candidate(raw)?;
        let canonical =
            candidate.canonicalize().map_err(|source| PathGuardError::CannotCanonicalize {
                path: candidate,
                source,
            })?;
        if !canonical.starts_with(&self.root) {
            return Err(PathGuardError::EscapesWorkspace(raw.to_string()));
        }
        check_not_git(&canonical, raw)?;
        Ok(canonical)
    }

    /// Resolve a target path for writing (the file or some parent directories may not exist yet).
    ///
    /// Rejects dangling symlinks at the target path, canonicalizes the nearest
    /// existing ancestor to defeat symlink escapes, and rejoins remaining components.
    pub fn resolve_for_write(&self, raw: &str) -> Result<PathBuf, PathGuardError> {
        let candidate = self.prepare_candidate(raw)?;

        // Explicitly inspect `symlink_metadata` so a broken symlink (`exists() == false`)
        // cannot bypass the escape check.
        if let Ok(meta) = std::fs::symlink_metadata(&candidate) {
            if meta.file_type().is_symlink() {
                let canonical = candidate
                    .canonicalize()
                    .map_err(|_| PathGuardError::UnsafeSymlink(raw.to_string()))?;
                if !canonical.starts_with(&self.root) {
                    return Err(PathGuardError::EscapesWorkspace(raw.to_string()));
                }
                check_not_git(&canonical, raw)?;
                return Ok(canonical);
            }
            return self.resolve_existing(raw);
        }

        // Walk up to the nearest existing ancestor and collect trailing components.
        let mut cursor = candidate.as_path();
        let mut trailing: Vec<std::ffi::OsString> = Vec::new();
        while std::fs::symlink_metadata(cursor).is_err() {
            let Some(name) = cursor.file_name() else {
                return Err(PathGuardError::EscapesWorkspace(raw.to_string()));
            };
            trailing.push(name.to_os_string());
            let Some(parent) = cursor.parent() else {
                return Err(PathGuardError::EscapesWorkspace(raw.to_string()));
            };
            cursor = parent;
        }

        let canonical_ancestor =
            cursor.canonicalize().map_err(|source| PathGuardError::CannotCanonicalize {
                path: cursor.to_path_buf(),
                source,
            })?;
        if !canonical_ancestor.starts_with(&self.root) {
            return Err(PathGuardError::EscapesWorkspace(raw.to_string()));
        }

        let mut resolved = canonical_ancestor;
        for part in trailing.into_iter().rev() {
            resolved.push(part);
        }
        if !resolved.starts_with(&self.root) {
            return Err(PathGuardError::EscapesWorkspace(raw.to_string()));
        }
        check_not_git(&resolved, raw)?;
        Ok(resolved)
    }

    /// Format a resolved canonical path relative to the workspace root using `/` separators.
    pub fn relative_display(&self, canonical: &Path) -> String {
        canonical
            .strip_prefix(&self.root)
            .unwrap_or(canonical)
            .to_string_lossy()
            .replace('\\', "/")
    }

    fn prepare_candidate(&self, raw: &str) -> Result<PathBuf, PathGuardError> {
        if raw.trim().is_empty() {
            return Err(PathGuardError::EmptyPath);
        }
        let path = Path::new(raw);
        for comp in path.components() {
            match comp {
                Component::ParentDir => {
                    return Err(PathGuardError::ParentTraversal(raw.to_string()));
                },
                Component::Normal(os) if os == ".git" => {
                    return Err(PathGuardError::ProtectedPath(raw.to_string()));
                },
                _ => {},
            }
        }
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        Ok(candidate)
    }
}

fn check_not_git(path: &Path, raw: &str) -> Result<(), PathGuardError> {
    if path.components().any(|c| matches!(c, Component::Normal(os) if os == ".git")) {
        return Err(PathGuardError::ProtectedPath(raw.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn allows_relative_and_nested_new_files() {
        let dir = tempdir().unwrap();
        let guard = WorkspacePathGuard::new(dir.path()).unwrap();

        let new_file = guard.resolve_for_write("scenes/intro.amx").unwrap();
        assert!(new_file.starts_with(guard.root()));
        assert_eq!(guard.relative_display(&new_file), "scenes/intro.amx");
    }

    #[test]
    fn rejects_parent_traversal_git_and_outside_absolute_paths() {
        let dir = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let guard = WorkspacePathGuard::new(dir.path()).unwrap();

        assert!(matches!(
            guard.resolve_for_write("../escape.amx"),
            Err(PathGuardError::ParentTraversal(_))
        ));
        assert!(matches!(
            guard.resolve_for_write(".git/hooks/pre-commit"),
            Err(PathGuardError::ProtectedPath(_))
        ));
        let abs_outside = outside.path().join("evil.amx");
        assert!(matches!(
            guard.resolve_for_write(abs_outside.to_str().unwrap()),
            Err(PathGuardError::EscapesWorkspace(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_and_dangling_symlink_escapes() {
        use std::os::unix::fs::symlink;

        let dir = tempdir().unwrap();
        let outside = tempdir().unwrap();
        std::fs::write(outside.path().join("secret.amx"), "secret").unwrap();
        symlink(outside.path(), dir.path().join("link_out")).unwrap();
        symlink(outside.path().join("nonexistent.amx"), dir.path().join("dangling.amx")).unwrap();

        let guard = WorkspacePathGuard::new(dir.path()).unwrap();
        assert!(matches!(
            guard.resolve_existing("link_out/secret.amx"),
            Err(PathGuardError::EscapesWorkspace(_))
        ));
        assert!(matches!(
            guard.resolve_for_write("link_out/new_file.amx"),
            Err(PathGuardError::EscapesWorkspace(_))
        ));
        assert!(matches!(
            guard.resolve_for_write("dangling.amx"),
            Err(PathGuardError::UnsafeSymlink(_))
        ));
    }
}
