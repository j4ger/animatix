use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use animatix_syntax::module::{DiskSource, DiskSources};
use notify::{Config, Event, RecommendedWatcher, Watcher};

mod build_sources;
pub(crate) use build_sources::BuildSourceWatcher;

#[derive(Default)]
struct WakeFilter {
    paths: BTreeSet<PathBuf>,
    repaint: Option<egui::Context>,
}

struct FileEvents {
    watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
    filter: Arc<Mutex<WakeFilter>>,
}

impl FileEvents {
    fn new() -> notify::Result<Self> {
        let (tx, rx) = channel();
        let filter = Arc::new(Mutex::new(WakeFilter::default()));
        let callback_filter = Arc::clone(&filter);
        let watcher = RecommendedWatcher::new(
            move |result: notify::Result<Event>| {
                let repaint = {
                    let filter = callback_filter.lock().unwrap_or_else(|e| e.into_inner());
                    if let Ok(event) = &result
                        && !event.need_rescan()
                        && !(matches!(
                            event.kind,
                            notify::EventKind::Modify(_)
                                | notify::EventKind::Create(_)
                                | notify::EventKind::Remove(_)
                                | notify::EventKind::Any
                        ) && event.paths.iter().any(|path| filter.paths.contains(path)))
                    {
                        return;
                    }
                    filter.repaint.clone()
                };
                if tx.send(result).is_ok()
                    && let Some(ctx) = repaint
                {
                    ctx.request_repaint();
                }
            },
            Config::default(),
        )?;
        Ok(Self {
            watcher,
            rx,
            filter,
        })
    }

    fn set_paths(&self, paths: BTreeSet<PathBuf>) {
        self.filter.lock().unwrap_or_else(|e| e.into_inner()).paths = paths;
    }

    fn set_repaint(&self, ctx: egui::Context) {
        self.filter.lock().unwrap_or_else(|e| e.into_inner()).repaint = Some(ctx);
    }
}

pub struct HotReloader {
    watcher: BuildSourceWatcher,
    source: DiskSources,
    repaint: Option<egui::Context>,
    first_check: bool,
    last_event: Option<Instant>,
    debounce_duration: Duration,
    watched_path: PathBuf,
}

#[derive(Debug, Clone)]
pub enum ReloadStatus {
    NoChange,
    ShouldReload {
        #[cfg_attr(not(test), allow(dead_code))]
        path: PathBuf,
    },
}

impl HotReloader {
    #[cfg(test)]
    pub fn new(file_path: &Path) -> Result<Self, String> {
        Self::with_observation(file_path, None)
    }

    pub(crate) fn with_observation(
        file_path: &Path,
        observation: Option<DiskSource>,
    ) -> Result<Self, String> {
        let path = std::path::absolute(file_path).map_err(|err| err.to_string())?;
        if path.file_name().is_none() {
            return Err(format!("Expected a file path: {}", path.display()));
        }
        let observed = observation.unwrap_or_else(|| DiskSource::capture(&path));
        Ok(HotReloader {
            watcher: BuildSourceWatcher::default(),
            source: DiskSources::from([(path.clone(), observed)]),
            repaint: None,
            first_check: true,
            last_event: None,
            debounce_duration: Duration::from_millis(300),
            watched_path: path,
        })
    }

    pub(crate) fn refresh_observation(&mut self) {
        for (path, observed) in &mut self.source {
            *observed = DiskSource::capture(path);
        }
        self.last_event = None;
    }

    pub fn update(&mut self, app_time: Instant) -> ReloadStatus {
        if self.watcher.update(
            &self.source,
            std::mem::take(&mut self.first_check),
            app_time,
            self.repaint.as_ref(),
        ) && self.source.iter_mut().any(|(path, observed)| observed.refresh_if_changed(path))
        {
            self.last_event = Some(app_time);
        }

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

    pub(crate) fn set_repaint(&mut self, ctx: egui::Context) {
        self.watcher.set_repaint(ctx.clone());
        self.repaint = Some(ctx);
    }

    pub(crate) fn next_check(&self) -> Option<Instant> {
        self.last_event
            .map(|last| last + self.debounce_duration)
            .into_iter()
            .chain(self.watcher.retry_at())
            .min()
    }

    #[cfg(test)]
    pub fn update_watched_file(&mut self, new_path: &Path) -> Result<(), String> {
        if self.watched_path != new_path {
            let mut reloader = Self::new(new_path)?;
            reloader.repaint = self.repaint.clone();
            reloader.debounce_duration = self.debounce_duration;
            *self = reloader;
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn repeated_atomic_saves_remain_watched_and_siblings_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let scenes = project.join("scenes");
        std::fs::create_dir_all(&scenes).unwrap();
        let path = scenes.join("scene.amx");
        let temp = scenes.join("write.tmp");
        std::fs::write(&path, "old").unwrap();
        let mut reloader = HotReloader::new(&path).unwrap();
        reloader.debounce_duration = Duration::from_millis(60);
        assert!(matches!(reloader.update(Instant::now()), ReloadStatus::NoChange));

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

        let other = scenes.join("other.amx");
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

        let replacement = dir.path().join("replacement");
        std::fs::create_dir_all(replacement.join("scenes")).unwrap();
        std::fs::write(replacement.join("scenes/other.amx"), "moved project").unwrap();
        std::fs::rename(&project, dir.path().join("old-project")).unwrap();
        std::fs::rename(replacement, &project).unwrap();
        await_reload(&mut reloader, &other);
        std::fs::write(&other, "edit moved project").unwrap();
        await_reload(&mut reloader, &other);
    }
}
