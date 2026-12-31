//! Cross-platform atomic file persistence, canonical symlink-aware self-overwrite
//! protection, and TTY `stderr` frame-progress reporting for CLI exports.

use std::fs;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::io_paths;

/// Resolve `path` to its canonical target path for self-overwrite comparison.
///
/// - If `path` already exists (including a symlink to an existing input file),
///   `fs::canonicalize` resolves all symlinks and normalizes Windows `\\?\`
///   verbatim prefixes identically to `InputDigests`.
/// - If `path` does not yet exist, canonicalizes its parent directory and
///   appends `file_name()`.
pub fn canonicalize_output_target(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let parent = abs.parent().unwrap_or_else(|| Path::new("."));
    let canon_parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    match abs.file_name() {
        Some(name) => canon_parent.join(name),
        None => canon_parent,
    }
}

/// Return an error if `output` resolves (directly or via symlinks) to any path
/// in `input_paths`.
pub fn ensure_not_self_overwrite<'a>(
    output: &Path,
    input_paths: impl IntoIterator<Item = &'a Path>,
) -> Result<(), String> {
    let abs_out = std::path::absolute(output).unwrap_or_else(|_| output.to_path_buf());
    let canon_out = canonicalize_output_target(&abs_out);
    for input in input_paths {
        let abs_in = std::path::absolute(input).unwrap_or_else(|_| input.to_path_buf());
        let canon_in = fs::canonicalize(input).unwrap_or_else(|_| abs_in.clone());
        if canon_out == canon_in || abs_out == abs_in {
            return Err(format!(
                "refusing to overwrite input file '{}' with output '{}'",
                input.display(),
                output.display()
            ));
        }
    }
    Ok(())
}

fn resolve_writable_destination(dest: &Path) -> Result<(PathBuf, PathBuf), String> {
    let resolved_dest = match fs::symlink_metadata(dest) {
        Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(dest)
            .map_err(|err| format!("cannot resolve symlink '{}': {err}", dest.display()))?,
        _ => dest.to_path_buf(),
    };
    let parent = resolved_dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    fs::create_dir_all(&parent)
        .map_err(|err| format!("failed to create directory '{}': {err}", parent.display()))?;
    Ok((resolved_dest, parent))
}

/// Atomically write `bytes` to `dest`, preserving permissions of an existing
/// destination file and following an existing destination symlink.
pub fn write_bytes_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let (resolved_dest, parent) = resolve_writable_destination(dest)?;
    let existing_perms = fs::metadata(&resolved_dest).ok().map(|m| m.permissions());
    let mut tmp = tempfile::NamedTempFile::new_in(&parent)
        .map_err(|err| format!("cannot create temp file in '{}': {err}", parent.display()))?;
    tmp.write_all(bytes)
        .map_err(|err| format!("failed writing '{}': {err}", resolved_dest.display()))?;
    tmp.flush()
        .map_err(|err| format!("failed flushing '{}': {err}", resolved_dest.display()))?;
    if let Some(perms) = existing_perms {
        let _ = tmp.as_file().set_permissions(perms);
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tmp.as_file().set_permissions(fs::Permissions::from_mode(0o644));
        }
    }
    tmp.persist(&resolved_dest)
        .map_err(|err| format!("failed persisting '{}': {err}", resolved_dest.display()))?;
    Ok(())
}

/// Create a closed-handle temporary output path beside `dest` (suitable for
/// external child processes such as FFmpeg on Windows without file-handle
/// sharing conflicts) together with the resolved destination path.
pub fn stage_temp_output_path(
    dest: &Path,
    prefix: &str,
    suffix: &str,
) -> Result<(tempfile::TempPath, PathBuf), String> {
    let (resolved_dest, parent) = resolve_writable_destination(dest)?;
    let temp_path = tempfile::Builder::new()
        .prefix(prefix)
        .suffix(suffix)
        .tempfile_in(&parent)
        .map_err(|err| format!("cannot create staged output in '{}': {err}", parent.display()))?
        .into_temp_path();
    Ok((temp_path, resolved_dest))
}

/// Interactive `stderr` frame-progress reporter driven by `ExportOptions::progress`.
///
/// Inactive when `--quiet` is active or `stderr` is not a terminal, keeping
/// both `stdout` and piped `stderr` clean.
pub struct StderrFrameProgress {
    counter: Option<Arc<AtomicU32>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StderrFrameProgress {
    pub fn start(kind: &'static str, total_frames: u32) -> Self {
        if total_frames == 0 || io_paths::is_quiet() || !std::io::stderr().is_terminal() {
            return Self {
                counter: None,
                stop: Arc::new(AtomicBool::new(true)),
                handle: None,
            };
        }
        let counter = Arc::new(AtomicU32::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let worker_counter = Arc::clone(&counter);
        let worker_stop = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            let mut last = u32::MAX;
            while !worker_stop.load(Ordering::Relaxed) {
                let done = worker_counter.load(Ordering::Relaxed).min(total_frames);
                if done != last && done > 0 {
                    last = done;
                    let _ =
                        write!(std::io::stderr(), "\rEncoding {kind} frame {done}/{total_frames}");
                    let _ = std::io::stderr().flush();
                }
                thread::sleep(Duration::from_millis(50));
            }
            let done = worker_counter.load(Ordering::Relaxed).min(total_frames);
            if done > 0 {
                let _ =
                    writeln!(std::io::stderr(), "\rEncoding {kind} frame {done}/{total_frames}");
                let _ = std::io::stderr().flush();
            }
        });
        Self {
            counter: Some(counter),
            stop,
            handle: Some(handle),
        }
    }

    pub fn counter(&self) -> Option<&AtomicU32> {
        self.counter.as_deref()
    }

    pub fn finish(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for StderrFrameProgress {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_bytes_atomic_creates_and_overwrites_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("nested/config.json");
        write_bytes_atomic(&target, b"{\"v\":1}").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "{\"v\":1}");
        write_bytes_atomic(&target, b"{\"v\":2}").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "{\"v\":2}");
    }

    #[cfg(unix)]
    #[test]
    fn ensure_not_self_overwrite_blocks_direct_and_symlink_targets() {
        let dir = tempfile::tempdir().unwrap();
        let scene = dir.path().join("scene.amx");
        fs::write(&scene, "// test").unwrap();

        assert!(ensure_not_self_overwrite(&scene, [scene.as_path()]).is_err());

        let link = dir.path().join("alias_out.mp4");
        std::os::unix::fs::symlink(&scene, &link).unwrap();
        assert!(ensure_not_self_overwrite(&link, [scene.as_path()]).is_err());

        let safe_out = dir.path().join("out.mp4");
        assert!(ensure_not_self_overwrite(&safe_out, [scene.as_path()]).is_ok());
    }
}
