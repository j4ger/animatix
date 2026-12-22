use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use animatix_syntax::module::DiskSources;
use notify::{RecursiveMode, Watcher};

use super::FileEvents;

const RETRY_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(crate) struct BuildSourceWatcher {
    events: Option<FileEvents>,
    directories: BTreeSet<PathBuf>,
    retry_at: Option<Instant>,
}

impl BuildSourceWatcher {
    pub(crate) fn retry_at(&self) -> Option<Instant> {
        self.retry_at
    }

    pub(crate) fn set_repaint(&self, ctx: egui::Context) {
        if let Some(events) = &self.events {
            events.set_repaint(ctx);
        }
    }

    /// Return whether the document should compare its build source observations with disk.
    pub(crate) fn update(
        &mut self,
        sources: &DiskSources,
        subscriptions_changed: bool,
        now: Instant,
        repaint: Option<&egui::Context>,
    ) -> bool {
        if sources.is_empty() {
            *self = Self::default();
            return false;
        }

        let mut needs_check = subscriptions_changed || self.retry_at.is_some_and(|at| at <= now);
        let mut restart = false;
        if let Some(events) = &self.events {
            for result in events.rx.try_iter() {
                needs_check = true;
                match result {
                    Ok(event) => {
                        // A rename or delete of a watched directory can retire its OS watch.
                        let is_dir_removal_or_rename = matches!(
                            event.kind,
                            notify::EventKind::Remove(_)
                                | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
                        );
                        restart |= event.need_rescan()
                            || (is_dir_removal_or_rename
                                && event.paths.iter().any(|path| self.directories.contains(path)));
                    },
                    Err(err) => {
                        tracing::warn!("Build source watcher error: {err}");
                        restart = true;
                    },
                }
            }
        }
        if restart {
            self.events = None;
            self.directories.clear();
        }
        if needs_check {
            self.sync(sources, now, repaint);
        }
        needs_check
    }

    fn sync(&mut self, sources: &DiskSources, now: Instant, repaint: Option<&egui::Context>) {
        if self.events.is_none() {
            match FileEvents::new() {
                Ok(events) => {
                    if let Some(ctx) = repaint {
                        events.set_repaint(ctx.clone());
                    }
                    self.events = Some(events);
                },
                Err(err) => {
                    if self.retry_at.is_none() {
                        tracing::warn!("Could not start build source watcher: {err}");
                    }
                },
            }
        }
        let Some(events) = self.events.as_mut() else {
            self.retry_at = Some(now + RETRY_INTERVAL);
            return;
        };

        let plan = WatchPlan::new(sources);
        events.set_paths(plan.paths.clone());
        self.directories.retain(|dir| {
            if plan.directories.contains(dir) {
                return true;
            }
            let _ = events.watcher.unwatch(dir);
            false
        });
        let retrying = self.retry_at.is_some();
        for dir in &plan.directories {
            if self.directories.contains(dir) {
                continue;
            }
            match events.watcher.watch(dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.directories.insert(dir.clone());
                },
                Err(err) if !retrying => {
                    tracing::warn!("Could not watch build sources in {dir:?}: {err}")
                },
                Err(_) => {},
            }
        }
        self.retry_at = if !plan.complete || self.directories != plan.directories {
            Some(now + RETRY_INTERVAL)
        } else {
            // A missing directory or symlink may have changed before its watch was installed.
            (WatchPlan::new(sources) != plan).then_some(now)
        };
    }
}

#[derive(PartialEq, Eq)]
struct WatchPlan {
    directories: BTreeSet<PathBuf>,
    paths: BTreeSet<PathBuf>,
    complete: bool,
}

impl WatchPlan {
    fn new(sources: &DiskSources) -> Self {
        let mut plan = Self {
            directories: BTreeSet::new(),
            paths: BTreeSet::new(),
            complete: true,
        };
        for path in sources.keys() {
            let complete = plan.add_source(path);
            plan.complete &= complete;
        }
        plan.paths.extend(plan.directories.iter().cloned());
        plan
    }

    fn add_source(&mut self, path: &Path) -> bool {
        let Ok(mut path) = std::path::absolute(path) else {
            return false;
        };
        let mut complete = true;
        let mut aliases = BTreeSet::new();
        // Include each alias and its target, even when the target is dangling.
        for _ in 0..40 {
            complete &= self.add_path(&path);
            let chain: Vec<_> = path.ancestors().collect();
            let link = chain
                .into_iter()
                .rev()
                .find_map(|part| std::fs::read_link(part).ok().map(|target| (part, target)));
            let Some((alias, target)) = link else {
                return complete;
            };
            if !aliases.insert(alias.to_owned()) {
                return complete;
            }
            complete &= self.add_path(alias);
            let mut resolved = alias.with_file_name(target);
            if let Ok(suffix) = path.strip_prefix(alias)
                && !suffix.as_os_str().is_empty()
            {
                resolved.push(suffix);
            }
            path = resolved;
        }
        false
    }

    fn add_path(&mut self, path: &Path) -> bool {
        // Watches on a directory may keep following its inode after an ancestor
        // moves. Watch the ancestor entries too so a replacement rebinds the path.
        let mut watched = false;
        for candidate in path.ancestors() {
            if let (Some(parent), Some(name)) = (candidate.parent(), candidate.file_name())
                && let Ok(dir) = parent.canonicalize()
                && dir.is_dir()
            {
                self.paths.insert(dir.join(name));
                self.directories.insert(dir);
                watched = true;
            }
        }
        watched
    }
}
