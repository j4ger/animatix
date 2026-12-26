use eframe::egui;
#[cfg(feature = "theme-json")]
use eparts::{ThemeRegistry, ThemeRegistryWatcher, ThemeRegistryWatcherEvent};

use super::*;
use crate::app::audio::AudioEngine;
use crate::app::commands::{Command, ShellAction, ViewAction};
use crate::app::persistence::{load_app_state, load_workspace_persistence, persistence_path};
use crate::app::shell::update::{InitialLoadSource, resolve_cli_path};

struct AnimatixApp {
    shell: GuiShell,
    preview_surface: PreviewSurface,
    preview_texture_id: Option<egui::TextureId>,
    /// Background lookahead worker for continuous playback (bypassed on random seek).
    lookahead: lookahead::PlaybackLookahead,
    /// Audio playback engine for preview audio synced with the timeline.
    audio_engine: Option<AudioEngine>,
    /// Cached OS dark/light detection for the `Auto` theme (None = unknown).
    system_is_dark: Option<bool>,
    /// Last time the OS theme was probed (periodic re-detect for Auto mode).
    last_theme_probe: Option<std::time::Instant>,
    /// The last resolved appearance, so stock egui and eparts update together.
    applied_setup: eparts::HostSetup,
    /// Loaded JSON theme registry when `theme-json` is enabled.
    #[cfg(feature = "theme-json")]
    theme_registry: Option<ThemeRegistry>,
    /// Live watcher for the configured JSON theme directory.
    #[cfg(feature = "theme-json")]
    theme_registry_watcher: Option<ThemeRegistryWatcher>,
    /// Opt-in JSONL perf telemetry sink (`--perf-log`).
    perf_log: Option<crate::app::perf_log::PerfLogSink>,
    /// Optional frame-synchronized `--demo-script` driver.
    demo_script: Option<demo_script::DemoScriptDriver>,
    /// Bounded whole-window screenshot session (`ANIMATIX_SCREENSHOT`), used for
    /// visual layout review. Only compiled with `dev-screenshots`.
    #[cfg(feature = "dev-screenshots")]
    screenshot: Option<ScreenshotSession>,
}

/// Probe the OS light/dark appearance via the `dark-light` crate.
///
/// Cross-platform: XDG Desktop Portal on Linux, native APIs on Windows/macOS.
/// Returns `None` when the OS does not report a preference.
pub(crate) fn detect_system_dark() -> Option<bool> {
    match dark_light::detect() {
        Ok(dark_light::Mode::Dark) => Some(true),
        Ok(dark_light::Mode::Light) => Some(false),
        _ => None,
    }
}

mod app_impl;
pub(crate) mod demo_script;
#[cfg(test)]
mod demo_script_tests;
mod eframe_impl;
mod helpers;
mod lookahead;
mod run;
mod screenshot;
#[cfg(any(test, feature = "dev-screenshots"))]
pub(crate) mod software_raster;

#[cfg(feature = "dev-screenshots")]
use screenshot::ScreenshotSession;

pub use run::run_gui;
