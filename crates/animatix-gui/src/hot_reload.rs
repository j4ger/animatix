use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};

pub struct HotReloader {
    watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
    last_event: Option<Instant>,
    debounce_duration: Duration,
    watched_path: PathBuf,
    event_path: PathBuf,
    watch_root: PathBuf,
}

#[derive(Debug, Clone)]
pub enum ReloadStatus {
    NoChange,
    ShouldReload { path: PathBuf },
}

impl HotReloader {
    pub fn new(file_path: &Path) -> Result<Self, String> {
        let (tx, rx) = channel();

        let mut watcher = RecommendedWatcher::new(
            move |res| {
                if let Err(e) = tx.send(res) {
                    tracing::warn!("Hot reload watcher send failed: {:?}", e);
                }
            },
            Config::default().with_poll_interval(Duration::from_millis(100)),
        )
        .map_err(|e| format!("Failed to create file watcher: {}", e))?;

        let (event_path, watch_root) = watch_paths(file_path)?;
        watcher
            .watch(&watch_root, RecursiveMode::NonRecursive)
            .map_err(|e| format!("Failed to watch source: {}", e))?;

        Ok(HotReloader {
            watcher,
            rx,
            last_event: None,
            debounce_duration: Duration::from_millis(300),
            watched_path: file_path.to_owned(),
            event_path,
            watch_root,
        })
    }

    pub fn update(&mut self, app_time: Instant) -> ReloadStatus {
        // Drain all pending events
        while let Ok(result) = self.rx.try_recv() {
            match result {
                Ok(event) => {
                    // Accept modify, create, and remove events because editors commonly
                    // save atomically by renaming a temporary file over the watched path.
                    if matches!(
                        event.kind,
                        notify::EventKind::Modify(_)
                            | notify::EventKind::Create(_)
                            | notify::EventKind::Remove(_)
                            | notify::EventKind::Any
                    ) && event.paths.contains(&self.event_path)
                    {
                        self.last_event = Some(app_time);
                    }
                },
                Err(e) => {
                    tracing::warn!("File watcher error: {:?}", e);
                },
            }
        }

        // Check if debounce period has passed since last event
        if let Some(last) = self.last_event
            && app_time.duration_since(last) >= self.debounce_duration
        {
            self.last_event = None;
            return ReloadStatus::ShouldReload {
                path: self.watched_path.clone(),
            };
        }

        ReloadStatus::NoChange
    }

    pub fn update_watched_file(&mut self, new_path: &Path) -> Result<(), String> {
        let (event_path, new_root) = watch_paths(new_path)?;
        if event_path != self.event_path || new_root != self.watch_root {
            if new_root != self.watch_root {
                self.watcher
                    .watch(&new_root, RecursiveMode::NonRecursive)
                    .map_err(|e| format!("Failed to watch source: {e}"))?;
                if let Err(e) = self.watcher.unwatch(&self.watch_root) {
                    tracing::warn!("Failed to unwatch {:?}: {e}", self.watch_root);
                }
            }
            self.event_path = event_path;
            self.watch_root = new_root;
            self.last_event = None;
        }
        self.watched_path = new_path.to_owned();
        Ok(())
    }
}

fn watch_paths(path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) else {
        return Err(format!("Expected a file path: {}", absolute.display()));
    };
    // Keep watching through symlinks as before. For ordinary files, watch the directory
    // so an editor replacing the file's inode does not invalidate the watch.
    if absolute.is_symlink() {
        return Ok((absolute.clone(), absolute));
    }
    let directory = parent.canonicalize().unwrap_or_else(|_| parent.to_owned());
    Ok((directory.join(name), directory))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn repeated_atomic_saves_remain_watched_and_siblings_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scene.amx");
        let temp = dir.path().join("write.tmp");
        std::fs::write(&path, "old").unwrap();
        let mut reloader = HotReloader::new(&path).unwrap();
        reloader.debounce_duration = Duration::from_millis(60);

        let await_reload = |reloader: &mut HotReloader, expected: &Path| {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let ReloadStatus::ShouldReload { path } = reloader.update(Instant::now()) {
                    assert_eq!(path, expected);
                    return;
                }
                assert!(Instant::now() < deadline, "no reload for {expected:?}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        for value in ["first save", "second save"] {
            std::fs::write(&temp, value).unwrap();
            std::fs::rename(&temp, &path).unwrap();
            await_reload(&mut reloader, &path);
        }

        let other = dir.path().join("other.amx");
        std::fs::write(&other, "sibling").unwrap();
        let until = Instant::now() + Duration::from_millis(100);
        while Instant::now() < until {
            assert!(matches!(reloader.update(Instant::now()), ReloadStatus::NoChange));
            std::thread::sleep(Duration::from_millis(10));
        }
        reloader.update_watched_file(&other).unwrap();
        std::fs::write(&temp, "edit current").unwrap();
        std::fs::rename(&temp, &other).unwrap();
        await_reload(&mut reloader, &other);
    }
}
