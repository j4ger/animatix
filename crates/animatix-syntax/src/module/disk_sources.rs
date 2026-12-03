use std::collections::BTreeMap;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Lexical import names and their revisions at source acquisition.
pub type DiskSources = BTreeMap<PathBuf, DiskSource>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

fn stamp(meta: Metadata) -> FileStamp {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
        #[cfg(unix)]
        identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
    }
}

/// A disk source observation, including missing files and replacement during the read.
#[derive(Clone, Debug)]
pub struct DiskSource {
    canonical: Option<PathBuf>,
    stamp: Option<FileStamp>,
    unstable: bool,
}

impl DiskSource {
    /// Sample a local input before loading it. The supplied name stays with the caller.
    pub fn capture(path: &Path) -> Self {
        Self {
            canonical: fs::canonicalize(path).ok(),
            stamp: fs::metadata(path).ok().map(stamp),
            unstable: false,
        }
    }

    pub(super) fn read(&mut self, path: &Path) -> io::Result<String> {
        let mut file = File::open(path)?;
        let before = file.metadata().ok().map(stamp);
        let mut source = String::new();
        let result = file.read_to_string(&mut source);
        let after = file.metadata().ok().map(stamp);
        self.unstable |=
            self.stamp != before || before != after || self.canonical.as_deref() != Some(path);
        result.map(|_| source)
    }

    /// Return whether the original import name still points to the observed revision.
    pub fn changed(&self, path: &Path) -> bool {
        let current = Self::capture(path);
        self.differs(&current)
    }

    fn differs(&self, current: &Self) -> bool {
        self.unstable || self.stamp != current.stamp || self.canonical != current.canonical
    }

    /// Mark the combined input stale if two consumers saw different revisions.
    pub fn observe_also(&mut self, other: &Self) {
        self.unstable |= other.unstable || self.differs(other);
    }

    /// Advance the baseline after the consumer has scheduled a fresh build.
    pub fn refresh_if_changed(&mut self, path: &Path) -> bool {
        let current = Self::capture(path);
        if self.differs(&current) {
            *self = current;
            true
        } else {
            false
        }
    }
}

impl super::ModuleGraph {
    /// Start a fresh graph that records the revisions of attempted disk imports.
    pub fn observing_disk_sources() -> Self {
        Self {
            disk_sources: Some(DiskSources::new()),
            ..Self::new()
        }
    }

    /// Take the observations, including paths which could not be loaded.
    pub fn into_disk_sources(self) -> DiskSources {
        self.disk_sources.unwrap_or_default()
    }

    // Record the pre-canonical name before resolution can fail.
    pub(super) fn observe_disk_source(&mut self, path: &Path) {
        if let Some(sources) = &mut self.disk_sources
            && self.source_access == super::SourceAccess::DiskAndSources
            && !self.sources.contains(path)
        {
            sources.entry(path.to_owned()).or_insert_with(|| DiskSource::capture(path));
        }
    }

    pub(super) fn read_disk_source(&mut self, name: &Path, resolved: &Path) -> io::Result<String> {
        match self.disk_sources.as_mut().and_then(|sources| sources.get_mut(name)) {
            Some(observation) => observation.read(resolved),
            None => fs::read_to_string(resolved),
        }
    }
}
