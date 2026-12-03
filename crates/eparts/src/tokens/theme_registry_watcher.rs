//! Live theme-directory watching (`theme-json` feature).
//!
//! This watcher watches every theme in a directory and reloads the full
//! [`ThemeRegistry`]. That keeps inherited themes fresh when a base file
//! changes.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};

use super::theme_registry::{ThemeRegistry, ThemeRegistryError};

const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(300);

/// Status returned by [`ThemeRegistryWatcher::update`].
#[derive(Debug, Clone)]
pub enum ThemeRegistryWatcherEvent {
    /// No reloadable change since the previous update.
    NoChange,
    /// The theme directory was reloaded successfully.
    Reloaded(ThemeRegistry),
    /// The watcher noticed a change but the registry could not be loaded.
    Error(String),
}

/// Watches a theme directory and reloads the full registry after a debounce.
pub struct ThemeRegistryWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
    last_event: Option<Instant>,
    debounce_duration: Duration,
    directory: PathBuf,
}

impl ThemeRegistryWatcher {
    /// Create a watcher for `directory` with the default 300ms debounce.
    pub fn new(directory: impl Into<PathBuf>) -> Result<Self, String> {
        Self::with_debounce(directory, DEFAULT_DEBOUNCE)
    }

    /// Create a watcher with an explicit debounce duration.
    pub fn with_debounce(
        directory: impl Into<PathBuf>,
        debounce_duration: Duration,
    ) -> Result<Self, String> {
        Self::watch(directory, debounce_duration, || {})
    }

    /// Wake the host after queuing a change so it can call `update` while idle.
    pub fn with_change_callback(
        directory: impl Into<PathBuf>,
        on_change: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        Self::watch(directory, DEFAULT_DEBOUNCE, on_change)
    }

    fn watch(
        directory: impl Into<PathBuf>,
        debounce_duration: Duration,
        on_change: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let directory = directory.into();
        let (tx, rx) = channel();
        let mut watcher = RecommendedWatcher::new(
            move |result: notify::Result<Event>| {
                if let Ok(event) = &result
                    && !event.need_rescan()
                    && !matches!(
                        event.kind,
                        notify::EventKind::Modify(_)
                            | notify::EventKind::Create(_)
                            | notify::EventKind::Remove(_)
                            | notify::EventKind::Any
                    )
                {
                    return;
                }
                if tx.send(result).is_ok() {
                    on_change();
                }
            },
            Config::default().with_poll_interval(Duration::from_millis(100)),
        )
        .map_err(|e| format!("Failed to create theme registry watcher: {e}"))?;
        watcher
            .watch(&directory, RecursiveMode::NonRecursive)
            .map_err(|e| format!("Failed to watch theme directory: {e}"))?;
        Ok(Self {
            _watcher: watcher,
            rx,
            last_event: None,
            debounce_duration,
            directory,
        })
    }

    /// Drain pending events and reload once the debounce has elapsed.
    pub fn update(&mut self, now: Instant) -> ThemeRegistryWatcherEvent {
        while let Ok(result) = self.rx.try_recv() {
            match result {
                Ok(_) => self.last_event = Some(now),
                Err(e) => {
                    tracing::warn!("Theme registry watcher error: {:?}", e);
                },
            }
        }

        if self.next_check().is_some_and(|deadline| deadline <= now) {
            self.last_event = None;
            return match ThemeRegistry::from_directory(&self.directory) {
                Ok(registry) => ThemeRegistryWatcherEvent::Reloaded(registry),
                Err(ThemeRegistryError::Io(e)) => {
                    ThemeRegistryWatcherEvent::Error(format!("failed to read theme directory: {e}"))
                },
                Err(ThemeRegistryError::Theme(e)) => {
                    ThemeRegistryWatcherEvent::Error(format!("failed to load theme file: {e}"))
                },
                Err(e) => ThemeRegistryWatcherEvent::Error(e.to_string()),
            };
        }
        ThemeRegistryWatcherEvent::NoChange
    }

    /// Deadline for the next `update` after the host drains a change.
    pub fn next_check(&self) -> Option<Instant> {
        self.last_event.map(|last| last + self.debounce_duration)
    }

    /// The directory currently being watched.
    pub fn directory(&self) -> &PathBuf {
        &self.directory
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn write_theme(dir: &Path, name: &str, base: &str) {
        let json =
            format!(r##"{{ "name": "{name}", "dark": {{ "surface": {{ "base": "{base}" }} }} }}"##);
        std::fs::write(dir.join(format!("{name}.json")), json).unwrap();
    }

    #[test]
    fn registry_watcher_reloads_after_directory_change() {
        let dir = tempfile::Builder::new()
            .prefix("eparts-theme-registry-watch-")
            .tempdir()
            .expect("create temp dir");
        write_theme(dir.path(), "base", "#101418");
        std::fs::write(dir.path().join("child.json"), r##"{ "name":"child", "extends":"base" }"##)
            .unwrap();

        let (wake, woke) = channel();
        let debounce = Duration::from_millis(50);
        let mut watcher = ThemeRegistryWatcher::watch(dir.path(), debounce, move || {
            let _ = wake.send(());
        })
        .expect("create watcher");
        std::thread::sleep(Duration::from_millis(100));

        // Change the base file so the child's inherited value changes.
        std::fs::write(
            dir.path().join("base.json"),
            r##"{ "name":"base", "dark": { "surface": { "base": "#abcdef" } } }"##,
        )
        .unwrap();

        woke.recv_timeout(Duration::from_secs(3))
            .expect("theme change must wake the host");
        let now = Instant::now();
        assert!(matches!(watcher.update(now), ThemeRegistryWatcherEvent::NoChange));
        assert_eq!(watcher.next_check(), Some(now + debounce));

        let mut saw_reload = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let ThemeRegistryWatcherEvent::Reloaded(registry) = watcher.update(Instant::now()) {
                let child = registry.resolved("child").expect("child resolved");
                assert_eq!(
                    child.dark_theme().palette.surface.base,
                    egui::Color32::from_rgb(0xab, 0xcd, 0xef)
                );
                saw_reload = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(saw_reload, "expected registry reload after base change");
        assert!(watcher.next_check().is_none());
    }
}
