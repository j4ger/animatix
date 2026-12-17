//! Cross-distribution FFmpeg sidecar discovery, environment sanitization, and
//! encoder capability probing.
//!
//! Designed to work consistently across:
//! - Standard Linux distros (`apt`, `dnf`, `pacman`, `zypper`) & macOS/Windows
//! - Linux AppImages (avoids `LD_LIBRARY_PATH` poisoning when spawning host
//!   `ffmpeg`, and prefers host `ffmpeg` over an optional `$APPDIR` fallback)
//! - Nix (`nix build` / `nix run` / NixOS via `--suffix PATH` or
//!   `ANIMATIX_NIX_FFMPEG`)
//! - Managed user-cache sidecar (`$XDG_DATA_HOME/animatix/bin/ffmpeg`)

use std::collections::HashSet;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

/// Where the resolved `ffmpeg` executable was discovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfmpegSource {
    /// Explicit `ANIMATIX_FFMPEG` environment override.
    EnvOverride,
    /// Host system `PATH` (excluding `$APPDIR` entries when running inside an AppImage).
    SystemPath,
    /// Nix store binary (`ANIMATIX_NIX_FFMPEG` or `/nix/store/...` on `PATH`).
    NixStore,
    /// Optional bundled fallback inside an AppImage (`$APPDIR/usr/bin/ffmpeg`).
    AppImageBundled,
    /// Executable placed alongside the `animatix` binary.
    SiblingBinary,
    /// Managed per-user cache (`$XDG_DATA_HOME/animatix/bin/ffmpeg` or OS equivalent).
    ManagedCache,
}

impl FfmpegSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EnvOverride => "env-override",
            Self::SystemPath => "system-path",
            Self::NixStore => "nix-store",
            Self::AppImageBundled => "appimage-bundled",
            Self::SiblingBinary => "sibling-binary",
            Self::ManagedCache => "managed-cache",
        }
    }
}

impl fmt::Display for FfmpegSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Resolved FFmpeg executable and runtime spawn policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegBinary {
    pub path: PathBuf,
    pub source: FfmpegSource,
    /// True when running inside an AppImage (`APPDIR` set) and spawning a
    /// binary *outside* `$APPDIR`, so AppImage `LD_LIBRARY_PATH` entries must
    /// be stripped to avoid glibc/libstdc++ mismatches.
    pub sanitize_appimage_env: bool,
}

/// Cached capability probe result for a resolved `ffmpeg` binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegCapabilities {
    pub version_line: String,
    pub encoders: HashSet<String>,
}

impl FfmpegCapabilities {
    pub fn has_encoder(&self, name: &str) -> bool {
        self.encoders.contains(name)
    }

    /// Pick the best available H.264 software encoder for `.mp4`.
    /// Handles distros like Fedora `ffmpeg-free` or LGPL static builds where
    /// GPL `libx264` is absent but `libopenh264` or `mpeg4` is present.
    pub fn best_mp4_software_encoder(&self) -> Option<&'static str> {
        ["libx264", "libopenh264", "mpeg4"].into_iter().find(|&c| self.has_encoder(c))
    }

    /// Pick the best available VP9 encoder for `.webm`.
    pub fn best_vp9_encoder(&self) -> Option<&'static str> {
        ["libvpx-vp9", "vp9"].into_iter().find(|&c| self.has_encoder(c))
    }
}

/// Snapshot of environment inputs used for resolution (pure & unit-testable).
#[derive(Debug, Clone, Default)]
pub struct ResolveContext {
    pub env_override: Option<OsString>,
    pub nix_wrapper: Option<OsString>,
    pub path_var: Option<OsString>,
    pub appdir: Option<PathBuf>,
    pub current_exe: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub home_dir: Option<PathBuf>,
}

impl ResolveContext {
    pub fn from_env() -> Self {
        Self {
            env_override: env::var_os("ANIMATIX_FFMPEG"),
            nix_wrapper: env::var_os("ANIMATIX_NIX_FFMPEG"),
            path_var: env::var_os("PATH"),
            appdir: env::var_os("APPDIR").map(PathBuf::from),
            current_exe: env::current_exe().ok(),
            xdg_data_home: env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            home_dir: env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from),
        }
    }
}

/// Return the platform-appropriate managed sidecar path
/// (e.g. `~/.local/share/animatix/bin/ffmpeg` on Linux).
pub fn managed_cache_path(ctx: &ResolveContext) -> Option<PathBuf> {
    let bin_name = ffmpeg_exe_name();
    if let Some(xdg) = &ctx.xdg_data_home
        && !xdg.as_os_str().is_empty()
    {
        return Some(xdg.join("animatix").join("bin").join(bin_name));
    }
    let home = ctx.home_dir.as_ref()?;
    #[cfg(target_os = "macos")]
    {
        Some(home.join("Library/Application Support/animatix/bin").join(bin_name))
    }
    #[cfg(target_os = "windows")]
    {
        Some(home.join("AppData/Local/animatix/bin").join(bin_name))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Some(home.join(".local/share/animatix/bin").join(bin_name))
    }
}

/// Return the default managed FFmpeg cache path for the live process environment.
pub fn managed_cache_path_default() -> Option<PathBuf> {
    managed_cache_path(&ResolveContext::from_env())
}

/// Resolve the FFmpeg sidecar binary using the live process environment.
pub fn resolve_ffmpeg() -> Result<FfmpegBinary, String> {
    resolve_ffmpeg_with(&ResolveContext::from_env(), is_executable_file)
}

/// Pure, testable FFmpeg resolution across all supported distribution tiers.
///
/// Priority order:
/// 1. `ANIMATIX_FFMPEG` explicit override (fails fast if invalid)
/// 2. Host `$PATH` (skipping `$APPDIR` entries so system package manager +
///    host VAAPI/NVENC wins inside an AppImage)
/// 3. `ANIMATIX_NIX_FFMPEG` (explicit Nix wrapper fallback)
/// 4. `$APPDIR/usr/bin/ffmpeg` (AppImage bundled static fallback)
/// 5. Sibling binary beside `animatix` executable
/// 6. Managed user cache (`~/.local/share/animatix/bin/ffmpeg`)
pub fn resolve_ffmpeg_with<F>(ctx: &ResolveContext, mut is_exec: F) -> Result<FfmpegBinary, String>
where
    F: FnMut(&Path) -> bool,
{
    let bin_name = ffmpeg_exe_name();
    let appdir = ctx.appdir.as_deref().filter(|p| !p.as_os_str().is_empty());

    // 1. Explicit override: fail fast rather than silently falling back.
    if let Some(raw) = &ctx.env_override
        && !raw.is_empty()
    {
        let path = PathBuf::from(raw);
        if is_exec(&path) {
            let sanitize = appdir.is_some_and(|dir| !path.starts_with(dir));
            return Ok(FfmpegBinary {
                path,
                source: FfmpegSource::EnvOverride,
                sanitize_appimage_env: sanitize,
            });
        }
        return Err(format!(
            "ANIMATIX_FFMPEG is set to '{}', but it is not an executable file",
            path.display()
        ));
    }

    // 2. System PATH (skipping entries inside $APPDIR on first pass so host
    //    system ffmpeg always takes precedence over an AppImage fallback).
    if let Some(path_var) = &ctx.path_var {
        for dir in env::split_paths(path_var) {
            if appdir.is_some_and(|ad| dir.starts_with(ad)) {
                continue;
            }
            let candidate = dir.join(bin_name);
            if is_exec(&candidate) {
                let source = if is_nix_store_path(&candidate) {
                    FfmpegSource::NixStore
                } else {
                    FfmpegSource::SystemPath
                };
                return Ok(FfmpegBinary {
                    path: candidate,
                    source,
                    sanitize_appimage_env: appdir.is_some(),
                });
            }
        }
    }

    // 3. Explicit Nix wrapper fallback (when flake.nix exposes ANIMATIX_NIX_FFMPEG).
    if let Some(raw) = &ctx.nix_wrapper
        && !raw.is_empty()
    {
        let path = PathBuf::from(raw);
        if is_exec(&path) {
            return Ok(FfmpegBinary {
                path,
                source: FfmpegSource::NixStore,
                sanitize_appimage_env: appdir.is_some(),
            });
        }
    }

    // 4. AppImage bundled fallback ($APPDIR/usr/bin/ffmpeg).
    if let Some(ad) = appdir {
        let bundled = ad.join("usr").join("bin").join(bin_name);
        if is_exec(&bundled) {
            return Ok(FfmpegBinary {
                path: bundled,
                source: FfmpegSource::AppImageBundled,
                sanitize_appimage_env: false,
            });
        }
    }

    // 5. Sibling binary beside the running `animatix` executable (including
    //    `../bin/ffmpeg` for relocatable Linux bundles where binaries live in `libexec/`).
    if let Some(exe) = &ctx.current_exe
        && let Some(parent) = exe.parent()
    {
        let sibling_candidates = [
            Some(parent.join(bin_name)),
            parent.parent().map(|root| root.join("bin").join(bin_name)),
        ];
        for sibling in sibling_candidates.into_iter().flatten() {
            if is_exec(&sibling) {
                let sanitize = appdir.is_some_and(|dir| !sibling.starts_with(dir));
                return Ok(FfmpegBinary {
                    path: sibling,
                    source: FfmpegSource::SiblingBinary,
                    sanitize_appimage_env: sanitize,
                });
            }
        }
    }

    // 6. Managed per-user cache sidecar.
    if let Some(cached) = managed_cache_path(ctx)
        && is_exec(&cached)
    {
        return Ok(FfmpegBinary {
            path: cached,
            source: FfmpegSource::ManagedCache,
            sanitize_appimage_env: appdir.is_some(),
        });
    }

    Err(missing_ffmpeg_message())
}

/// Build a `Command` for the resolved `FfmpegBinary`, automatically stripping
/// AppImage `LD_LIBRARY_PATH` / `LD_PRELOAD` pollution when invoking a host
/// binary from inside an AppImage.
pub fn command_for(bin: &FfmpegBinary) -> Command {
    let mut cmd = Command::new(&bin.path);
    if bin.sanitize_appimage_env {
        apply_appimage_env_sanitization(&mut cmd);
    }
    cmd
}

/// Strip `$APPDIR`-prefixed entries from `LD_LIBRARY_PATH` (or restore
/// `APPIMAGE_ORIG_LD_LIBRARY_PATH` if saved by `AppRun`) so host binaries like
/// `/usr/bin/ffmpeg` do not accidentally load bundled AppImage shared libs.
fn apply_appimage_env_sanitization(cmd: &mut Command) {
    let appdir = env::var_os("APPDIR").map(PathBuf::from);
    if let Some(orig) = env::var_os("APPIMAGE_ORIG_LD_LIBRARY_PATH") {
        if orig.is_empty() {
            cmd.env_remove("LD_LIBRARY_PATH");
        } else {
            cmd.env("LD_LIBRARY_PATH", orig);
        }
    } else if let (Some(ld_path), Some(ad)) = (env::var_os("LD_LIBRARY_PATH"), appdir.as_deref()) {
        match strip_appdir_from_path_list(&ld_path, ad) {
            Some(cleaned) => {
                cmd.env("LD_LIBRARY_PATH", cleaned);
            },
            None => {
                cmd.env_remove("LD_LIBRARY_PATH");
            },
        }
    }
    // Also prevent bundled preload shims from leaking into host ffmpeg.
    if let (Some(preload), Some(ad)) = (env::var_os("LD_PRELOAD"), appdir.as_deref())
        && preload.to_string_lossy().contains(&*ad.to_string_lossy())
    {
        cmd.env_remove("LD_PRELOAD");
    }
}

/// Filter out any path entries rooted inside `appdir` from a colon/semicolon-separated list.
pub fn strip_appdir_from_path_list(list: &OsStr, appdir: &Path) -> Option<OsString> {
    let kept: Vec<PathBuf> = env::split_paths(list)
        .filter(|entry| !entry.as_os_str().is_empty() && !entry.starts_with(appdir))
        .collect();
    if kept.is_empty() {
        None
    } else {
        env::join_paths(kept).ok()
    }
}

/// Probe version & available encoders for `bin` (cached per canonical path).
pub fn probe_capabilities(bin: &FfmpegBinary) -> Result<FfmpegCapabilities, String> {
    static CACHE: OnceLock<Mutex<std::collections::HashMap<PathBuf, FfmpegCapabilities>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(caps) = guard.get(&bin.path)
    {
        return Ok(caps.clone());
    }

    let ver_out = command_for(bin)
        .arg("-version")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed running '{}' -version: {e}", bin.path.display()))?;
    if !ver_out.status.success() {
        return Err(format!(
            "'{}' -version failed with status {}",
            bin.path.display(),
            ver_out.status
        ));
    }
    let version_line = String::from_utf8_lossy(&ver_out.stdout)
        .lines()
        .next()
        .unwrap_or("ffmpeg (unknown version)")
        .trim()
        .to_owned();

    let enc_out = command_for(bin)
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed running '{}' -encoders: {e}", bin.path.display()))?;
    let encoders = if enc_out.status.success() {
        parse_encoders_output(&String::from_utf8_lossy(&enc_out.stdout))
    } else {
        HashSet::new()
    };

    let caps = FfmpegCapabilities {
        version_line,
        encoders,
    };
    if let Ok(mut guard) = cache.lock() {
        guard.insert(bin.path.clone(), caps.clone());
    }
    Ok(caps)
}

/// Parse `ffmpeg -hide_banner -encoders` output into a set of encoder names.
pub fn parse_encoders_output(stdout: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    let mut past_header = false;
    for line in stdout.lines() {
        let trimmed = line.trim_start();
        if !past_header {
            if trimmed.starts_with("------") {
                past_header = true;
            }
            continue;
        }
        // Standard line format: ` V..... libx264              libx264 H.264 ...`
        let mut parts = trimmed.split_whitespace();
        let Some(flags) = parts.next() else {
            continue;
        };
        if flags.len() != 6 {
            continue;
        }
        if let Some(name) = parts.next() {
            set.insert(name.to_owned());
        }
    }
    set
}

fn ffmpeg_exe_name() -> &'static str {
    if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

fn is_nix_store_path(path: &Path) -> bool {
    path.to_string_lossy().starts_with("/nix/store/")
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Return a distro-aware installation hint when FFmpeg cannot be located.
pub fn missing_ffmpeg_message() -> String {
    let hint = distro_install_hint_from_os_release(
        std::fs::read_to_string("/etc/os-release").ok().as_deref(),
    );
    format!(
        "ffmpeg binary not found. Run `animatix setup ffmpeg` to download a managed FFmpeg binary, or {hint} Or set ANIMATIX_FFMPEG=/path/to/ffmpeg."
    )
}

/// Pure helper that turns `/etc/os-release` content into an actionable install hint.
pub fn distro_install_hint_from_os_release(os_release: Option<&str>) -> &'static str {
    if cfg!(target_os = "macos") {
        return "Install with Homebrew: `brew install ffmpeg`.";
    }
    if cfg!(target_os = "windows") {
        return "Install with Winget: `winget install Gyan.FFmpeg`.";
    }
    let text = os_release.unwrap_or("");
    let lower = text.to_ascii_lowercase();
    if lower.contains("nixos") {
        "Run via Nix (`nix shell nixpkgs#ffmpeg`) or add `pkgs.ffmpeg` to your environment."
    } else if lower.contains("debian") || lower.contains("ubuntu") || lower.contains("pop") {
        "Install with APT: `sudo apt install ffmpeg`."
    } else if lower.contains("fedora") || lower.contains("rhel") || lower.contains("centos") {
        "Install with DNF: `sudo dnf install ffmpeg` (or `ffmpeg-free`)."
    } else if lower.contains("arch") || lower.contains("manjaro") || lower.contains("cachyos") {
        "Install with Pacman: `sudo pacman -S ffmpeg`."
    } else if lower.contains("suse") {
        "Install with Zypper: `sudo zypper install ffmpeg`."
    } else {
        "Install `ffmpeg` using your system package manager."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_matching<'a>(paths: &'a [&'a str]) -> impl FnMut(&Path) -> bool + 'a {
        move |p: &Path| paths.iter().any(|allowed| Path::new(allowed) == p)
    }

    #[test]
    fn env_override_wins_and_fails_fast_when_invalid() {
        let ok_ctx = ResolveContext {
            env_override: Some(OsString::from("/opt/custom/ffmpeg")),
            path_var: Some(OsString::from("/usr/bin")),
            ..Default::default()
        };
        let resolved =
            resolve_ffmpeg_with(&ok_ctx, set_matching(&["/opt/custom/ffmpeg", "/usr/bin/ffmpeg"]))
                .expect("override should resolve");
        assert_eq!(resolved.source, FfmpegSource::EnvOverride);
        assert_eq!(resolved.path, PathBuf::from("/opt/custom/ffmpeg"));
        assert!(!resolved.sanitize_appimage_env);

        let bad_ctx = ResolveContext {
            env_override: Some(OsString::from("/nonexistent/ffmpeg")),
            path_var: Some(OsString::from("/usr/bin")),
            ..Default::default()
        };
        let err = resolve_ffmpeg_with(&bad_ctx, set_matching(&["/usr/bin/ffmpeg"]))
            .expect_err("invalid override must fail fast");
        assert!(err.contains("ANIMATIX_FFMPEG"));
    }

    #[test]
    fn appimage_prefers_host_path_over_bundled_and_enables_ld_sanitization() {
        let ctx = ResolveContext {
            appdir: Some(PathBuf::from("/tmp/.mount_Animatix123")),
            // AppRun typically prepends $APPDIR/usr/bin ahead of /usr/bin!
            path_var: Some(OsString::from("/tmp/.mount_Animatix123/usr/bin:/usr/bin")),
            ..Default::default()
        };
        let resolved = resolve_ffmpeg_with(
            &ctx,
            set_matching(&["/tmp/.mount_Animatix123/usr/bin/ffmpeg", "/usr/bin/ffmpeg"]),
        )
        .expect("should pick host ffmpeg over bundled");
        assert_eq!(resolved.source, FfmpegSource::SystemPath);
        assert_eq!(resolved.path, PathBuf::from("/usr/bin/ffmpeg"));
        assert!(resolved.sanitize_appimage_env);
    }

    #[test]
    fn appimage_falls_back_to_bundled_when_host_has_no_ffmpeg() {
        let ctx = ResolveContext {
            appdir: Some(PathBuf::from("/tmp/.mount_Animatix123")),
            path_var: Some(OsString::from("/tmp/.mount_Animatix123/usr/bin:/usr/bin")),
            ..Default::default()
        };
        let resolved =
            resolve_ffmpeg_with(&ctx, set_matching(&["/tmp/.mount_Animatix123/usr/bin/ffmpeg"]))
                .expect("should fall back to bundled ffmpeg");
        assert_eq!(resolved.source, FfmpegSource::AppImageBundled);
        assert_eq!(resolved.path, PathBuf::from("/tmp/.mount_Animatix123/usr/bin/ffmpeg"));
        // Bundled binary should keep $APPDIR libraries intact.
        assert!(!resolved.sanitize_appimage_env);
    }

    #[test]
    fn nix_store_and_managed_cache_resolution_tiers_work() {
        let nix_ctx = ResolveContext {
            path_var: Some(OsString::from("/nix/store/abc123-ffmpeg-8.0/bin:/usr/bin")),
            ..Default::default()
        };
        let nix_bin = resolve_ffmpeg_with(
            &nix_ctx,
            set_matching(&["/nix/store/abc123-ffmpeg-8.0/bin/ffmpeg"]),
        )
        .expect("should detect nix store ffmpeg");
        assert_eq!(nix_bin.source, FfmpegSource::NixStore);

        let cache_ctx = ResolveContext {
            xdg_data_home: Some(PathBuf::from("/home/alice/.local/share")),
            ..Default::default()
        };
        let cache_bin = resolve_ffmpeg_with(
            &cache_ctx,
            set_matching(&["/home/alice/.local/share/animatix/bin/ffmpeg"]),
        )
        .expect("should resolve managed cache sidecar");
        assert_eq!(cache_bin.source, FfmpegSource::ManagedCache);
    }

    #[test]
    fn strip_appdir_preserves_host_ld_library_paths() {
        let cleaned = strip_appdir_from_path_list(
            OsStr::new(
                "/tmp/.mount_App/usr/lib:/usr/local/lib:/tmp/.mount_App/lib:/opt/cuda/lib64",
            ),
            Path::new("/tmp/.mount_App"),
        )
        .expect("host paths should remain");
        assert_eq!(cleaned, OsString::from("/usr/local/lib:/opt/cuda/lib64"));

        let empty = strip_appdir_from_path_list(
            OsStr::new("/tmp/.mount_App/usr/lib"),
            Path::new("/tmp/.mount_App"),
        );
        assert!(empty.is_none());
    }

    #[test]
    fn encoder_parser_handles_fedora_ffmpeg_free_fallback() {
        let sample = "\
Encoders:
 V..... = Video
 ------
 V....D libopenh264          Cisco OpenH264 H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10
 V..... libvpx-vp9           libvpx VP9
 A....D aac                  AAC (Advanced Audio Coding)
";
        let caps = FfmpegCapabilities {
            version_line: "ffmpeg version 6.1".into(),
            encoders: parse_encoders_output(sample),
        };
        assert!(!caps.has_encoder("libx264"));
        assert_eq!(caps.best_mp4_software_encoder(), Some("libopenh264"));
        assert_eq!(caps.best_vp9_encoder(), Some("libvpx-vp9"));
        assert!(caps.has_encoder("aac"));
    }

    #[test]
    fn distro_hints_match_major_linux_distros() {
        assert!(distro_install_hint_from_os_release(Some("ID=debian")).contains("apt"));
        assert!(distro_install_hint_from_os_release(Some("ID=fedora")).contains("dnf"));
        assert!(distro_install_hint_from_os_release(Some("ID=arch")).contains("pacman"));
        assert!(distro_install_hint_from_os_release(Some("ID=nixos")).contains("nix"));
    }
}
