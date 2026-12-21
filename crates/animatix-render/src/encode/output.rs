use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use tempfile::NamedTempFile;

use super::ExportError;

/// Publish only a completed export. Stage beside the actual output so the final
/// rename stays on the same filesystem, including through existing symlinks.
pub(super) struct StagedOutput {
    destination: PathBuf,
    temporary: NamedTempFile,
    #[cfg(unix)]
    prior_permissions: Option<fs::Permissions>,
}

impl StagedOutput {
    pub(super) fn new(destination: &Path, prefix: &str, suffix: &str) -> Result<Self, ExportError> {
        let destination = match fs::symlink_metadata(destination) {
            Ok(metadata) if metadata.file_type().is_symlink() => fs::canonicalize(destination)?,
            _ => destination.to_owned(),
        };
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let mut builder = tempfile::Builder::new();
        builder.prefix(prefix).suffix(suffix);
        #[cfg(unix)]
        let prior_permissions = {
            use std::os::unix::fs::PermissionsExt;

            match fs::metadata(&destination) {
                Ok(metadata) if metadata.is_file() => {
                    // Check that an existing output is writable without truncating it.
                    fs::OpenOptions::new().write(true).open(&destination)?;
                    Some(fs::Permissions::from_mode(metadata.permissions().mode() & 0o777))
                },
                Ok(_) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "export destination is not a regular file",
                    )
                    .into());
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    builder.permissions(fs::Permissions::from_mode(0o666));
                    None
                },
                Err(error) => return Err(error.into()),
            }
        };
        let temporary = builder.tempfile_in(parent)?;
        Ok(Self {
            destination,
            temporary,
            #[cfg(unix)]
            prior_permissions,
        })
    }

    pub(super) fn file(&mut self) -> &mut File {
        self.temporary.as_file_mut()
    }

    pub(super) fn path(&self) -> &Path {
        self.temporary.path()
    }

    pub(super) fn finish(self, cancel: Option<&AtomicBool>) -> Result<(), ExportError> {
        #[cfg(unix)]
        if let Some(permissions) = self.prior_permissions {
            self.temporary.as_file().set_permissions(permissions)?;
        }
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(ExportError::Cancelled);
        }
        self.temporary.persist(self.destination).map_err(|error| error.error)?;
        Ok(())
    }
}
