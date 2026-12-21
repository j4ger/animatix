//! Saving, disk reloads, atomic writes, and crash-recovery sidecars.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use super::DocumentSession;
use crate::error::GuiError;

impl DocumentSession {
    /// Test-only: the GUI edits through `EditorBuffer`, not the session.
    #[cfg(test)]
    pub fn set_source_text(&mut self, source_text: String) {
        self.source_text = source_text;
        self.is_dirty = true;
        self.cached_expanded = None;
    }

    pub fn save_to_disk(&mut self) -> Result<(), GuiError> {
        let path = self.file_path.clone();
        atomic_write(&path, &self.source_text)?;
        self.is_dirty = false;
        Ok(())
    }
}

pub fn default_file_path() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("untitled.amx")
}

/// Create the first available `untitled.amx` / `untitled-N.amx` file in `dir`.
pub(crate) fn create_new_scene_file(dir: &Path) -> std::io::Result<PathBuf> {
    for index in 1u32..=10_000 {
        let name = if index == 1 {
            "untitled.amx".to_string()
        } else {
            format!("untitled-{index}.amx")
        };
        let path = dir.join(name);
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(b"#0s\n")?;
                return Ok(path);
            },
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "too many untitled scene files in directory",
    ))
}

pub(super) fn atomic_write(path: &Path, contents: &str) -> Result<fs::File, GuiError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    (|| -> std::io::Result<fs::File> {
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(contents.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|err| err.error)
    })()
    .map_err(|err| GuiError::Io {
        path: path.to_path_buf(),
        source: err,
    })
}

/// Sidecar path used for crash-recovery autosaves of `source_path`.
///
/// The recovery file is a sibling of the document so a whole-project copy or
/// delete moves it along with the source, and appending `.autosave` keeps it
/// from ever being confused with a normal `.amx` save.
pub(crate) fn recovery_path(source_path: &Path) -> PathBuf {
    let file_name = source_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "animatix.amx".to_string());
    source_path.with_file_name(format!("{file_name}.autosave"))
}

/// Identity of the exact file this session installed, retained until cleanup.
#[derive(Debug)]
pub(crate) struct RecoveryDraft {
    file: same_file::Handle,
    text: String,
}

impl RecoveryDraft {
    pub(crate) fn is_current(&self, path: &Path) -> bool {
        if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
            return false;
        }
        let Ok(current) = fs::File::open(path).and_then(same_file::Handle::from_file) else {
            return false;
        };
        if current != self.file {
            return false;
        }
        let mut text = String::new();
        current.as_file().read_to_string(&mut text).is_ok() && text == self.text
    }
}

/// Atomically write the sidecar and keep its identity for safe cleanup.
pub(crate) fn write_recovery(
    source_path: &Path,
    text: &str,
) -> Result<Option<RecoveryDraft>, GuiError> {
    let file = atomic_write(&recovery_path(source_path), text)?;
    // If identity is unavailable, still keep the draft; only skip automatic deletion.
    Ok(same_file::Handle::from_file(file).ok().map(|file| RecoveryDraft {
        file,
        text: text.to_owned(),
    }))
}

/// Remove the recovery sidecar for `source_path`, if present.
///
/// Returns `true` when a file was removed. A missing sidecar is not an error:
/// the common case is a document that was saved normally and needed no
/// recovery, or a discard that already cleaned up.
pub(crate) fn clear_recovery(source_path: &Path) -> bool {
    let path = recovery_path(source_path);
    match fs::remove_file(&path) {
        Ok(()) => {
            tracing::debug!("Removed recovery file {}", path.display());
            true
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => {
            tracing::warn!("Failed to remove recovery file {}: {}", path.display(), err);
            false
        },
    }
}

/// Whether a recovery sidecar for `source_path` exists and is strictly newer
/// than the source file itself.
///
/// A sidecar that is older than (or identical in age to) the source cannot hold
/// anything the source does not already have, so it is never offered.
pub(crate) fn recovery_is_newer(source_path: &Path) -> bool {
    let recovery = recovery_path(source_path);
    let (Ok(recovery_meta), Ok(source_meta)) = (fs::metadata(&recovery), fs::metadata(source_path))
    else {
        return false;
    };
    match (recovery_meta.modified(), source_meta.modified()) {
        (Ok(recovery_mtime), Ok(source_mtime)) => {
            recovery_is_newer_than(recovery_mtime, source_mtime)
        },
        _ => false,
    }
}

/// Pure mtime comparison behind [`recovery_is_newer`], split out for tests.
pub(crate) fn recovery_is_newer_than(
    recovery_mtime: std::time::SystemTime,
    source_mtime: std::time::SystemTime,
) -> bool {
    recovery_mtime > source_mtime
}

#[cfg(test)]
mod new_scene_tests {
    use super::*;

    #[test]
    fn create_new_scene_file_picks_next_available_untitled_name() {
        let dir = tempfile::tempdir().unwrap();
        let first = create_new_scene_file(dir.path()).unwrap();
        let second = create_new_scene_file(dir.path()).unwrap();
        let third = create_new_scene_file(dir.path()).unwrap();
        assert_eq!(first, dir.path().join("untitled.amx"));
        assert_eq!(second, dir.path().join("untitled-2.amx"));
        assert_eq!(third, dir.path().join("untitled-3.amx"));
        assert_eq!(fs::read_to_string(&first).unwrap(), "#0s\n");
        assert_eq!(fs::read_to_string(&second).unwrap(), "#0s\n");
    }
}
