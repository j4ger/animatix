//! Cross-platform directory and cascading `animatix.toml` config discovery.
//!
//! This module is the single source of truth for Animatix filesystem paths
//! across the CLI, GUI, narration engine, analyzer, and renderer. It uses only
//! `std` so lower-level crates do not pull in platform directory crates.
//!
//! Precedence for base directories:
//! 1. Explicit environment override (`ANIMATIX_CACHE_DIR`, `ANIMATIX_CONFIG_DIR`,
//!    `ANIMATIX_DATA_DIR`)
//! 2. OS convention under a single-level `animatix` directory:
//!    - macOS: `~/Library/Caches/animatix`, `~/Library/Application Support/animatix`
//!    - Windows: `%LOCALAPPDATA%\animatix\{cache,data}`, `%APPDATA%\animatix`
//!    - Other Unix: `$XDG_{CACHE,CONFIG,DATA}_HOME/animatix` (falling back to
//!      `~/.cache/animatix`, `~/.config/animatix`, `~/.local/share/animatix`)
//! 3. Final fallback under `std::env::temp_dir().join("animatix")`.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Unified configuration filename shared by lint, narration, and project settings.
pub const CONFIG_FILE_NAME: &str = "animatix.toml";

/// Subdirectory name for standalone user theme files (`themes/<name>.toml`).
pub const THEMES_DIR_NAME: &str = "themes";

/// Snapshot of environment variables used to compute base directories.
#[derive(Debug, Clone, Default)]
struct EnvSnapshot {
    cache_override: Option<OsString>,
    config_override: Option<OsString>,
    data_override: Option<OsString>,
    xdg_cache_home: Option<OsString>,
    xdg_config_home: Option<OsString>,
    xdg_data_home: Option<OsString>,
    home: Option<OsString>,
    local_app_data: Option<OsString>,
    app_data: Option<OsString>,
    user_profile: Option<OsString>,
}

impl EnvSnapshot {
    fn from_env() -> Self {
        Self {
            cache_override: env::var_os("ANIMATIX_CACHE_DIR"),
            config_override: env::var_os("ANIMATIX_CONFIG_DIR"),
            data_override: env::var_os("ANIMATIX_DATA_DIR"),
            xdg_cache_home: env::var_os("XDG_CACHE_HOME"),
            xdg_config_home: env::var_os("XDG_CONFIG_HOME"),
            xdg_data_home: env::var_os("XDG_DATA_HOME"),
            home: env::var_os("HOME"),
            local_app_data: env::var_os("LOCALAPPDATA"),
            app_data: env::var_os("APPDATA"),
            user_profile: env::var_os("USERPROFILE"),
        }
    }
}

fn non_empty_path(raw: Option<&OsString>) -> Option<PathBuf> {
    let os = raw?;
    if os.is_empty() {
        return None;
    }
    if let Some(text) = os.to_str() {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        return Some(PathBuf::from(trimmed));
    }
    Some(PathBuf::from(os))
}

fn home_dir_for(env: &EnvSnapshot) -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        non_empty_path(env.user_profile.as_ref()).or_else(|| non_empty_path(env.home.as_ref()))
    } else {
        non_empty_path(env.home.as_ref()).or_else(|| non_empty_path(env.user_profile.as_ref()))
    }
}

/// Return the user's home directory (`$HOME` on Unix/macOS, `%USERPROFILE%` on Windows),
/// or `None` when neither environment variable is set.
pub fn home_dir() -> Option<PathBuf> {
    home_dir_for(&EnvSnapshot::from_env())
}

fn cache_dir_for(env: &EnvSnapshot) -> PathBuf {
    if let Some(override_dir) = non_empty_path(env.cache_override.as_ref()) {
        return override_dir;
    }
    if cfg!(target_os = "macos") {
        if let Some(home) = non_empty_path(env.home.as_ref()) {
            return home.join("Library").join("Caches").join("animatix");
        }
    } else if cfg!(target_os = "windows") {
        if let Some(local) = non_empty_path(env.local_app_data.as_ref()) {
            return local.join("animatix").join("cache");
        }
        if let Some(profile) = non_empty_path(env.user_profile.as_ref()) {
            return profile.join("AppData").join("Local").join("animatix").join("cache");
        }
    } else {
        if let Some(xdg) = non_empty_path(env.xdg_cache_home.as_ref()) {
            return xdg.join("animatix");
        }
        if let Some(home) = non_empty_path(env.home.as_ref()) {
            return home.join(".cache").join("animatix");
        }
    }
    env::temp_dir().join("animatix").join("cache")
}

fn config_dir_for(env: &EnvSnapshot) -> PathBuf {
    if let Some(override_dir) = non_empty_path(env.config_override.as_ref()) {
        return override_dir;
    }
    if cfg!(target_os = "macos") {
        if let Some(home) = non_empty_path(env.home.as_ref()) {
            return home.join("Library").join("Application Support").join("animatix");
        }
    } else if cfg!(target_os = "windows") {
        if let Some(roaming) = non_empty_path(env.app_data.as_ref()) {
            return roaming.join("animatix");
        }
        if let Some(profile) = non_empty_path(env.user_profile.as_ref()) {
            return profile.join("AppData").join("Roaming").join("animatix");
        }
    } else {
        if let Some(xdg) = non_empty_path(env.xdg_config_home.as_ref()) {
            return xdg.join("animatix");
        }
        if let Some(home) = non_empty_path(env.home.as_ref()) {
            return home.join(".config").join("animatix");
        }
    }
    env::temp_dir().join("animatix").join("config")
}

fn data_dir_for(env: &EnvSnapshot) -> PathBuf {
    if let Some(override_dir) = non_empty_path(env.data_override.as_ref()) {
        return override_dir;
    }
    if cfg!(target_os = "macos") {
        if let Some(home) = non_empty_path(env.home.as_ref()) {
            return home.join("Library").join("Application Support").join("animatix");
        }
    } else if cfg!(target_os = "windows") {
        if let Some(local) = non_empty_path(env.local_app_data.as_ref()) {
            return local.join("animatix").join("data");
        }
        if let Some(profile) = non_empty_path(env.user_profile.as_ref()) {
            return profile.join("AppData").join("Local").join("animatix").join("data");
        }
    } else {
        if let Some(xdg) = non_empty_path(env.xdg_data_home.as_ref()) {
            return xdg.join("animatix");
        }
        if let Some(home) = non_empty_path(env.home.as_ref()) {
            return home.join(".local").join("share").join("animatix");
        }
    }
    env::temp_dir().join("animatix").join("data")
}

/// Return the per-user Animatix cache directory.
pub fn cache_dir() -> PathBuf {
    cache_dir_for(&EnvSnapshot::from_env())
}

/// Return the per-user Animatix configuration directory.
pub fn config_dir() -> PathBuf {
    config_dir_for(&EnvSnapshot::from_env())
}

/// Return the per-user Animatix persistent data directory.
pub fn data_dir() -> PathBuf {
    data_dir_for(&EnvSnapshot::from_env())
}

/// Return the global user configuration path (`<config_dir>/animatix.toml`).
pub fn global_config_path() -> PathBuf {
    config_dir().join(CONFIG_FILE_NAME)
}

/// Walk upward from `anchor` looking for the nearest `animatix.toml`,
/// stopping after checking the directory containing `.git`.
pub fn find_project_config(anchor: &Path) -> Option<PathBuf> {
    let start = if anchor.is_dir() {
        anchor
    } else {
        anchor
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    };
    let abs = std::path::absolute(start).unwrap_or_else(|_| start.to_path_buf());
    for dir in abs.ancestors() {
        let candidate = dir.join(CONFIG_FILE_NAME);
        if candidate.is_file() {
            return Some(candidate);
        }
        if dir.join(".git").exists() {
            break;
        }
    }
    None
}

/// Discover configuration files in low-to-high precedence order (`[global, project]`).
///
/// When `explicit` is `Some(path)`, returns `vec![path.to_path_buf()]` verbatim
/// without checking `is_file()` so callers report missing `--config` paths explicitly.
pub fn discover_config_chain(anchor: Option<&Path>, explicit: Option<&Path>) -> Vec<PathBuf> {
    if let Some(path) = explicit {
        return vec![path.to_path_buf()];
    }

    let mut chain = Vec::new();
    let global = global_config_path();
    let global_canon = if global.is_file() {
        let canon = global.canonicalize().ok();
        chain.push(global);
        canon
    } else {
        None
    };

    let project_anchor = anchor.unwrap_or_else(|| Path::new("."));
    if let Some(project) = find_project_config(project_anchor) {
        let same_as_global = match (&global_canon, project.canonicalize().ok()) {
            (Some(g), Some(p)) => g == &p,
            _ => false,
        };
        if !same_as_global {
            chain.push(project);
        }
    }

    chain
}

/// A discovered theme source file in low-to-high precedence order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredThemeSource {
    /// Path to the `.toml` file on disk.
    pub path: PathBuf,
    /// `true` for project-level sources, `false` for global user config sources.
    pub is_project: bool,
    /// `true` for standalone `themes/<name>.toml`, `false` for `animatix.toml`.
    pub is_dir_file: bool,
}

/// Walk upward from `anchor` to find the nearest project root directory
/// containing `animatix.toml` or `.git`.
pub fn find_project_root(anchor: &Path) -> Option<PathBuf> {
    let start = if anchor.is_dir() {
        anchor
    } else {
        anchor
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    };
    let abs = std::path::absolute(start).unwrap_or_else(|_| start.to_path_buf());
    for dir in abs.ancestors() {
        if dir.join(CONFIG_FILE_NAME).is_file() || dir.join(".git").exists() {
            return Some(dir.to_path_buf());
        }
    }
    None
}

fn collect_toml_files_sorted(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
        })
        .collect();
    files.sort();
    files
}

/// Discover all theme sources in low-to-high precedence order:
/// 1. `<config_dir>/themes/*.toml`
/// 2. `<config_dir>/animatix.toml`
/// 3. `<project_root>/themes/*.toml`
/// 4. `<project_root>/animatix.toml`
///
/// Also returns the list of config files and `themes/` directories (including
/// candidate paths that do not exist yet) that hot-reload watchers should monitor.
pub fn discover_theme_sources(anchor: Option<&Path>) -> (Vec<DiscoveredThemeSource>, Vec<PathBuf>) {
    let mut sources = Vec::new();
    let mut watched = Vec::new();

    let global_dir = config_dir();
    let global_themes_dir = global_dir.join(THEMES_DIR_NAME);
    watched.push(global_themes_dir.clone());
    if global_themes_dir.is_dir() {
        for path in collect_toml_files_sorted(&global_themes_dir) {
            watched.push(path.clone());
            sources.push(DiscoveredThemeSource {
                path,
                is_project: false,
                is_dir_file: true,
            });
        }
    }
    let global_cfg = global_dir.join(CONFIG_FILE_NAME);
    let global_dir_canon = global_dir.canonicalize().ok();
    watched.push(global_cfg.clone());
    if global_cfg.is_file() {
        sources.push(DiscoveredThemeSource {
            path: global_cfg,
            is_project: false,
            is_dir_file: false,
        });
    }

    let project_anchor = anchor.unwrap_or_else(|| Path::new("."));
    let project_root = find_project_root(project_anchor).unwrap_or_else(|| {
        let start = if project_anchor.is_dir() {
            project_anchor
        } else {
            project_anchor
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
        };
        std::path::absolute(start).unwrap_or_else(|_| start.to_path_buf())
    });

    let same_as_global = match (&global_dir_canon, project_root.canonicalize().ok()) {
        (Some(g), Some(p)) => g == &p,
        _ => false,
    };
    if !same_as_global {
        let project_themes_dir = project_root.join(THEMES_DIR_NAME);
        watched.push(project_themes_dir.clone());
        if project_themes_dir.is_dir() {
            for path in collect_toml_files_sorted(&project_themes_dir) {
                watched.push(path.clone());
                sources.push(DiscoveredThemeSource {
                    path,
                    is_project: true,
                    is_dir_file: true,
                });
            }
        }
        let project_cfg = project_root.join(CONFIG_FILE_NAME);
        watched.push(project_cfg.clone());
        if project_cfg.is_file() {
            sources.push(DiscoveredThemeSource {
                path: project_cfg,
                is_project: true,
                is_dir_file: false,
            });
        }
    }

    (sources, watched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_dir_resolves_home_or_userprofile() {
        let snap = EnvSnapshot {
            home: Some(OsString::from(" /home/alice ")),
            user_profile: Some(OsString::from("C:\\Users\\alice")),
            ..Default::default()
        };
        if cfg!(target_os = "windows") {
            assert_eq!(home_dir_for(&snap), Some(PathBuf::from("C:\\Users\\alice")));
        } else {
            assert_eq!(home_dir_for(&snap), Some(PathBuf::from("/home/alice")));
        }
        assert_eq!(home_dir_for(&EnvSnapshot::default()), None);
    }

    #[test]
    fn env_overrides_win_for_all_base_dirs() {
        let snap = EnvSnapshot {
            cache_override: Some(OsString::from("  /custom/cache  ")),
            config_override: Some(OsString::from("/custom/config")),
            data_override: Some(OsString::from("/custom/data")),
            xdg_cache_home: Some(OsString::from("/ignored/cache")),
            xdg_config_home: Some(OsString::from("/ignored/config")),
            xdg_data_home: Some(OsString::from("/ignored/data")),
            home: Some(OsString::from("/ignored/home")),
            ..Default::default()
        };
        assert_eq!(cache_dir_for(&snap), PathBuf::from("/custom/cache"));
        assert_eq!(config_dir_for(&snap), PathBuf::from("/custom/config"));
        assert_eq!(data_dir_for(&snap), PathBuf::from("/custom/data"));
    }

    #[test]
    fn empty_and_whitespace_env_overrides_are_ignored() {
        let snap = EnvSnapshot {
            cache_override: Some(OsString::from("   ")),
            config_override: Some(OsString::from("")),
            home: Some(OsString::from("/home/tester")),
            ..Default::default()
        };
        let cache = cache_dir_for(&snap);
        let config = config_dir_for(&snap);
        assert!(cache.ends_with("animatix") || cache.ends_with("animatix/cache"));
        assert!(config.ends_with("animatix"));
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    #[test]
    fn unix_xdg_and_home_fallbacks_use_single_level_animatix() {
        let xdg_snap = EnvSnapshot {
            xdg_cache_home: Some(OsString::from("/xdg/cache")),
            xdg_config_home: Some(OsString::from("/xdg/config")),
            xdg_data_home: Some(OsString::from("/xdg/data")),
            home: Some(OsString::from("/home/alice")),
            ..Default::default()
        };
        assert_eq!(cache_dir_for(&xdg_snap), PathBuf::from("/xdg/cache/animatix"));
        assert_eq!(config_dir_for(&xdg_snap), PathBuf::from("/xdg/config/animatix"));
        assert_eq!(data_dir_for(&xdg_snap), PathBuf::from("/xdg/data/animatix"));

        let home_snap = EnvSnapshot {
            home: Some(OsString::from("/home/alice")),
            ..Default::default()
        };
        assert_eq!(cache_dir_for(&home_snap), PathBuf::from("/home/alice/.cache/animatix"));
        assert_eq!(config_dir_for(&home_snap), PathBuf::from("/home/alice/.config/animatix"));
        assert_eq!(data_dir_for(&home_snap), PathBuf::from("/home/alice/.local/share/animatix"));
    }

    #[test]
    fn find_project_config_walks_up_and_stops_at_git_root() {
        let base = env::temp_dir().join(format!(
            "animatix-paths-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let outer = base.join("outer");
        let repo = outer.join("repo");
        let nested = repo.join("a").join("b");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(outer.join(CONFIG_FILE_NAME), "[lint]\n").unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();

        let scene = nested.join("scene.amx");
        std::fs::write(&scene, "").unwrap();

        // Must stop at repo/.git and NOT climb out into outer/.
        assert_eq!(find_project_config(&scene), None);

        // Once animatix.toml exists inside the repo, it is discovered.
        let repo_cfg = repo.join(CONFIG_FILE_NAME);
        std::fs::write(&repo_cfg, "[lint]\n").unwrap();
        assert_eq!(find_project_config(&scene), Some(repo_cfg.canonicalize().unwrap_or(repo_cfg)));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn discover_config_chain_preserves_explicit_missing_path() {
        let missing = Path::new("/definitely/missing/animatix.toml");
        assert_eq!(discover_config_chain(None, Some(missing)), vec![missing.to_path_buf()]);
    }

    #[test]
    fn discover_theme_sources_watches_missing_project_config_and_themes_dir() {
        let base = std::env::temp_dir().join(format!(
            "animatix-theme-watch-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let scene = base.join("scene.amx");
        std::fs::write(&scene, "#0s\nbox: Rect\n").unwrap();

        let (sources, watched) = discover_theme_sources(Some(&scene));
        assert!(!sources.iter().any(|s| s.is_project), "no project theme files exist yet");
        let abs_base = std::path::absolute(&base).unwrap_or_else(|_| base.clone());
        assert!(
            watched.contains(&abs_base.join(CONFIG_FILE_NAME)),
            "watched should include candidate animatix.toml: {watched:?}"
        );
        assert!(
            watched.contains(&abs_base.join(THEMES_DIR_NAME)),
            "watched should include candidate themes/ dir: {watched:?}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
