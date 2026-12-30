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
}

/// Software MP4/H.264 encoder preference order shared by export and `doctor`.
pub const MP4_SW_ENCODERS: &[&str] = &["libx264", "libopenh264", "mpeg4"];
/// VP9 encoder preference order shared by export and `doctor`.
pub const VP9_ENCODERS: &[&str] = &["libvpx-vp9", "vp9"];

impl FfmpegCapabilities {
    /// Pick the best available H.264 software encoder for `.mp4`.
    /// Handles distros like Fedora `ffmpeg-free` or LGPL static builds where
    /// GPL `libx264` is absent but `libopenh264` or `mpeg4` is present.
    pub fn best_mp4_software_encoder(&self) -> Option<&'static str> {
        MP4_SW_ENCODERS.iter().copied().find(|&c| self.has_encoder(c))
    }

    /// Pick the best available VP9 encoder for `.webm`.
    pub fn best_vp9_encoder(&self) -> Option<&'static str> {
        VP9_ENCODERS.iter().copied().find(|&c| self.has_encoder(c))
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
    Some(animatix_core::paths::data_dir().join("bin").join(ffmpeg_exe_name()))
}

/// Resolve the FFmpeg sidecar binary using the live process environment.
pub fn resolve_ffmpeg() -> Result<FfmpegBinary, String> {
    let ctx = ResolveContext::from_env();
    let res = resolve_ffmpeg_with(&ctx, is_executable_file);
    if res.is_ok() {
        return res;
    }
    if let Some(default_cached) = managed_cache_path_default()
        && is_executable_file(&default_cached)
    {
        let appdir = ctx.appdir.as_deref().filter(|p| !p.as_os_str().is_empty());
        return Ok(FfmpegBinary {
            path: default_cached,
            source: FfmpegSource::ManagedCache,
            sanitize_appimage_env: appdir.is_some(),
        });
    }
    res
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
        "ffmpeg binary not found. Run `animatix doctor --install` to download a managed FFmpeg binary, or {hint} Or set ANIMATIX_FFMPEG=/path/to/ffmpeg."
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

/// Media metadata returned by [`probe_media_info`] using optional `ffprobe` or `ffmpeg -i`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProbedMediaInfo {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub duration_s: Option<f64>,
    pub nb_frames: Option<u32>,
    pub has_audio: bool,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub rotation_deg: Option<i32>,
}

/// Locate an optional `ffprobe` sibling next to the resolved `ffmpeg` binary.
pub fn find_sibling_ffprobe(ffmpeg: &FfmpegBinary) -> Option<PathBuf> {
    let probe_name = if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    };
    let dir = ffmpeg.path.parent()?;
    let sibling = dir.join(probe_name);
    if is_executable_file(&sibling) {
        Some(sibling)
    } else {
        None
    }
}

/// Probe media dimensions, frame rate, duration, frame count, and audio presence.
///
/// Prefers an optional sibling `ffprobe` binary beside the resolved `ffmpeg`;
/// when unavailable, falls back to `ffmpeg -hide_banner -i <path>` stderr parsing.
pub fn probe_media_info(path: &Path) -> Result<ProbedMediaInfo, String> {
    let ffmpeg_bin = resolve_ffmpeg()?;

    if let Some(ffprobe) = find_sibling_ffprobe(&ffmpeg_bin) {
        let mut cmd = Command::new(&ffprobe);
        if ffmpeg_bin.sanitize_appimage_env {
            apply_appimage_env_sanitization(&mut cmd);
        }
        cmd.args([
            "-v",
            "error",
            "-show_entries",
            "stream=index,codec_name,codec_type,width,height,r_frame_rate,nb_frames,duration:stream_disposition=attached_pic:stream_tags=rotate:stream_side_data=rotation:format=duration",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        if let Ok(out) = cmd.output()
            && out.status.success()
        {
            let stdout = String::from_utf8_lossy(&out.stdout);
            return Ok(parse_ffprobe_kv_output(&stdout));
        }
    }

    let out = command_for(&ffmpeg_bin)
        .args(["-hide_banner", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("failed to invoke ffmpeg to probe '{}': {err}", path.display()))?;

    let stderr = String::from_utf8_lossy(&out.stderr);
    let info = parse_ffmpeg_probe_stderr(&stderr);
    if info.width.is_none() && info.duration_s.is_none() && !info.has_audio {
        return Err(format!("failed to probe media '{}': {}", path.display(), stderr.trim()));
    }
    Ok(info)
}

#[derive(Default)]
struct FfprobeStreamRecord {
    has_index: bool,
    codec_name: Option<String>,
    codec_type: Option<String>,
    attached_pic: bool,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<f64>,
    nb_frames: Option<u32>,
    rotation_deg: Option<i32>,
    duration_s: Option<f64>,
}

impl FfprobeStreamRecord {
    fn is_empty(&self) -> bool {
        !self.has_index && self.codec_name.is_none() && self.codec_type.is_none()
    }

    fn commit(
        self,
        info: &mut ProbedMediaInfo,
        video_duration_s: &mut Option<f64>,
        any_duration_s: &mut Option<f64>,
    ) {
        match self.codec_type.as_deref() {
            Some("video") if !self.attached_pic => {
                if info.video_codec.is_none() {
                    info.video_codec = self.codec_name;
                }
                if info.width.is_none() {
                    info.width = self.width;
                }
                if info.height.is_none() {
                    info.height = self.height;
                }
                if info.fps.is_none() {
                    info.fps = self.fps;
                }
                if info.nb_frames.is_none() {
                    info.nb_frames = self.nb_frames;
                }
                if info.rotation_deg.is_none() {
                    info.rotation_deg = self.rotation_deg;
                }
                if video_duration_s.is_none() {
                    *video_duration_s = self.duration_s;
                }
                if any_duration_s.is_none() {
                    *any_duration_s = self.duration_s;
                }
            },
            Some("audio") => {
                info.has_audio = true;
                if info.audio_codec.is_none() {
                    info.audio_codec = self.codec_name;
                }
                if any_duration_s.is_none() {
                    *any_duration_s = self.duration_s;
                }
            },
            _ => {
                if !self.attached_pic && any_duration_s.is_none() {
                    *any_duration_s = self.duration_s;
                }
            },
        }
    }
}

/// Parse `ffprobe -of default=noprint_wrappers=1` key=value output.
pub fn parse_ffprobe_kv_output(stdout: &str) -> ProbedMediaInfo {
    let mut info = ProbedMediaInfo::default();
    let mut cur = FfprobeStreamRecord::default();
    let mut in_format_section = false;
    let mut video_duration_s: Option<f64> = None;
    let mut any_duration_s: Option<f64> = None;
    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        if matches!(trimmed, "[STREAM]" | "[/STREAM]") {
            if !cur.is_empty() {
                std::mem::take(&mut cur).commit(
                    &mut info,
                    &mut video_duration_s,
                    &mut any_duration_s,
                );
            }
            in_format_section = false;
            continue;
        }
        if trimmed == "[FORMAT]" {
            if !cur.is_empty() {
                std::mem::take(&mut cur).commit(
                    &mut info,
                    &mut video_duration_s,
                    &mut any_duration_s,
                );
            }
            in_format_section = true;
            continue;
        }
        if trimmed == "[/FORMAT]" {
            in_format_section = false;
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if in_format_section {
            if key == "duration"
                && any_duration_s.is_none()
                && let Ok(sec) = val.parse::<f64>()
                && sec.is_finite()
                && sec > 0.0
            {
                any_duration_s = Some(sec);
            }
            continue;
        }
        let starts_new_stream = (key == "index" && !cur.is_empty())
            || (key == "codec_name" && cur.codec_name.is_some())
            || (key == "codec_type" && cur.codec_type.is_some());
        if starts_new_stream {
            std::mem::take(&mut cur).commit(&mut info, &mut video_duration_s, &mut any_duration_s);
        }
        match key {
            "index" => {
                cur.has_index = true;
            },
            "codec_name" if !val.is_empty() && val != "unknown" => {
                cur.codec_name = Some(val.to_string());
            },
            "codec_type" if !val.is_empty() => {
                cur.codec_type = Some(val.to_string());
            },
            "DISPOSITION:attached_pic" | "attached_pic" => {
                cur.attached_pic = val == "1" || val.eq_ignore_ascii_case("true");
            },
            "width" if cur.width.is_none() => {
                cur.width = val.parse::<u32>().ok().filter(|&w| w > 0);
            },
            "height" if cur.height.is_none() => {
                cur.height = val.parse::<u32>().ok().filter(|&h| h > 0);
            },
            "r_frame_rate" if cur.fps.is_none() => {
                cur.fps = parse_ratio(val);
            },
            "nb_frames" if cur.nb_frames.is_none() => {
                cur.nb_frames = val.parse().ok();
            },
            "TAG:rotate" | "rotate" | "rotation" if cur.rotation_deg.is_none() => {
                if let Ok(deg) = val.parse::<f64>()
                    && deg.is_finite()
                {
                    cur.rotation_deg = Some(deg.round() as i32);
                }
            },
            "duration" => {
                if let Ok(sec) = val.parse::<f64>()
                    && sec.is_finite()
                    && sec > 0.0
                {
                    if cur.duration_s.is_none() {
                        cur.duration_s = Some(sec);
                    } else if any_duration_s.is_none() {
                        any_duration_s = Some(sec);
                    }
                }
            },
            _ => {},
        }
    }
    if !cur.is_empty() {
        cur.commit(&mut info, &mut video_duration_s, &mut any_duration_s);
    }
    info.duration_s = video_duration_s.or(any_duration_s);
    info
}

/// Parse `ffmpeg -hide_banner -i <path>` stderr for duration, resolution, fps, and audio.
pub fn parse_ffmpeg_probe_stderr(stderr: &str) -> ProbedMediaInfo {
    let mut info = ProbedMediaInfo::default();
    for line in stderr.lines() {
        let trimmed = line.trim();
        if info.duration_s.is_none()
            && let Some(rest) = trimmed.strip_prefix("Duration:")
        {
            let token = rest.split(',').next().unwrap_or("").trim();
            info.duration_s = parse_hms_duration(token);
        }
        if info.rotation_deg.is_none() {
            if let Some(rest) = trimmed.strip_prefix("rotate")
                && let Some((_, val)) = rest.split_once(':')
                && let Ok(deg) = val.trim().parse::<f64>()
                && deg.is_finite()
            {
                info.rotation_deg = Some(deg.round() as i32);
            } else if let Some((_, rest)) = trimmed.split_once("rotation of ")
                && let Some((deg_str, _)) = rest.split_once(" degrees")
                && let Ok(deg) = deg_str.trim().parse::<f64>()
                && deg.is_finite()
            {
                info.rotation_deg = Some(deg.round() as i32);
            }
        }
        if trimmed.starts_with("Stream #") && trimmed.contains("Audio:") {
            info.has_audio = true;
            if info.audio_codec.is_none()
                && let Some((_, after)) = trimmed.split_once("Audio:")
                && let Some(codec) = parse_codec_token(after)
            {
                info.audio_codec = Some(codec);
            }
        }
        if trimmed.starts_with("Stream #")
            && trimmed.contains("Video:")
            && !trimmed.contains("(attached pic)")
        {
            if info.video_codec.is_none()
                && let Some((_, after)) = trimmed.split_once("Video:")
                && let Some(codec) = parse_codec_token(after)
            {
                info.video_codec = Some(codec);
            }
            if info.width.is_none() || info.height.is_none() {
                for segment in trimmed.split(',') {
                    if let Some((w, h)) = parse_resolution_token(segment) {
                        info.width = Some(w);
                        info.height = Some(h);
                        break;
                    }
                }
            }
            if info.fps.is_none() {
                for segment in trimmed.split(',') {
                    let s = segment.trim();
                    if let Some(fps_str) = s.strip_suffix(" fps")
                        && let Ok(fps) = fps_str.trim().parse::<f64>()
                        && fps.is_finite()
                        && fps > 0.0
                    {
                        info.fps = Some(fps);
                        break;
                    }
                }
            }
            if info.fps.is_none() {
                for segment in trimmed.split(',') {
                    let s = segment.trim();
                    if let Some(tbr_str) = s.strip_suffix(" tbr")
                        && let Ok(tbr) = tbr_str.trim().parse::<f64>()
                        && tbr.is_finite()
                        && tbr > 0.0
                    {
                        info.fps = Some(tbr);
                        break;
                    }
                }
            }
        }
    }
    info
}

fn parse_codec_token(after_label: &str) -> Option<String> {
    let token = after_label
        .trim_start()
        .split(|c: char| c.is_whitespace() || c == ',' || c == '(')
        .next()?
        .trim();
    (!token.is_empty() && token != "none").then(|| token.to_string())
}

fn parse_ratio(raw: &str) -> Option<f64> {
    if let Some((n, d)) = raw.split_once('/') {
        let num: f64 = n.trim().parse().ok()?;
        let den: f64 = d.trim().parse().ok()?;
        if den > 0.0 && num.is_finite() && den.is_finite() && num > 0.0 {
            return Some(num / den);
        }
        return None;
    }
    raw.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

fn parse_hms_duration(raw: &str) -> Option<f64> {
    let mut parts = raw.split(':');
    let hours: f64 = parts.next()?.trim().parse().ok()?;
    let minutes: f64 = parts.next()?.trim().parse().ok()?;
    let seconds: f64 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some()
        || !hours.is_finite()
        || !minutes.is_finite()
        || !seconds.is_finite()
        || hours < 0.0
        || minutes < 0.0
        || seconds < 0.0
    {
        return None;
    }
    let total = hours * 3600.0 + minutes * 60.0 + seconds;
    (total.is_finite() && total > 0.0).then_some(total)
}

fn parse_resolution_token(segment: &str) -> Option<(u32, u32)> {
    let first = segment.split_whitespace().next()?;
    let (w_str, h_str) = first.split_once('x')?;
    if !w_str.bytes().all(|b| b.is_ascii_digit()) || !h_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let w: u32 = w_str.parse().ok()?;
    let h: u32 = h_str.parse().ok()?;
    (w > 0 && h > 0).then_some((w, h))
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

    #[test]
    fn parse_ffmpeg_stderr_extracts_video_duration_fps_and_audio() {
        let stderr = r#"
Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'clip.mp4':
  Duration: 00:01:02.50, start: 0.000000, bitrate: 1234 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv), 1920x1080 [SAR 1:1 DAR 16:9], 1000 kb/s, 29.97 fps, 29.97 tbr, 30k tbn
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp, 128 kb/s
At least one output file must be specified
"#;
        let info = parse_ffmpeg_probe_stderr(stderr);
        assert_eq!(info.width, Some(1920));
        assert_eq!(info.height, Some(1080));
        assert!((info.duration_s.unwrap() - 62.5).abs() < 1e-6);
        assert!((info.fps.unwrap() - 29.97).abs() < 1e-6);
        assert!(info.has_audio);
        assert_eq!(info.video_codec.as_deref(), Some("h264"));
        assert_eq!(info.audio_codec.as_deref(), Some("aac"));
    }

    #[test]
    fn parse_ffmpeg_stderr_handles_video_only_with_tbr_fallback() {
        let stderr = r#"
  Duration: 00:00:05.00, start: 0.000000, bitrate: 500 kb/s
  Stream #0:0: Video: vp9, yuv420p, 1280x720, 60 tbr, 1k tbn
"#;
        let info = parse_ffmpeg_probe_stderr(stderr);
        assert_eq!(info.width, Some(1280));
        assert_eq!(info.height, Some(720));
        assert_eq!(info.duration_s, Some(5.0));
        assert_eq!(info.fps, Some(60.0));
        assert!(!info.has_audio);
    }

    #[test]
    fn parse_ffprobe_kv_extracts_all_fields() {
        let stdout = "codec_name=h264
codec_type=video
width=1920
height=1080
r_frame_rate=30000/1001
nb_frames=150
duration=5.005
TAG:rotate=90
codec_name=aac
codec_type=audio
duration=5.005
";
        let info = parse_ffprobe_kv_output(stdout);
        assert_eq!(info.width, Some(1920));
        assert_eq!(info.height, Some(1080));
        assert_eq!(info.nb_frames, Some(150));
        assert!((info.fps.unwrap() - 30000.0 / 1001.0).abs() < 1e-6);
        assert!((info.duration_s.unwrap() - 5.005).abs() < 1e-6);
        assert!(info.has_audio);
        assert_eq!(info.video_codec.as_deref(), Some("h264"));
        assert_eq!(info.audio_codec.as_deref(), Some("aac"));
        assert_eq!(info.rotation_deg, Some(90));
    }

    #[test]
    fn parse_ffprobe_kv_prefers_video_duration_and_rejects_zero_dimensions() {
        let stdout = "codec_type=audio
duration=2.5
codec_type=video
width=0
height=0
width=1280
height=720
r_frame_rate=24/1
duration=6.0
duration=6.0
";
        let info = parse_ffprobe_kv_output(stdout);
        assert_eq!(info.width, Some(1280));
        assert_eq!(info.height, Some(720));
        assert_eq!(info.duration_s, Some(6.0));
        assert!(info.has_audio);
    }

    #[test]
    fn parse_ffmpeg_stderr_skips_attached_pic_and_rejects_malformed_durations() {
        let stderr = r#"
  Duration: 00:00:10.00, start: 0.000000, bitrate: 320 kb/s
  Stream #0:0: Audio: aac, 48000 Hz, stereo, fltp, 128 kb/s
  Stream #0:1: Video: mjpeg, yuvj420p(pc), 600x600 [SAR 1:1 DAR 1:1], 90k tbr, 90k tbn (attached pic)
"#;
        let info = parse_ffmpeg_probe_stderr(stderr);
        assert_eq!(info.width, None);
        assert_eq!(info.height, None);
        assert_eq!(info.fps, None);
        assert_eq!(info.duration_s, Some(10.0));
        assert!(info.has_audio);

        assert_eq!(parse_hms_duration("00:-1:90"), None);
        assert_eq!(parse_hms_duration("00:01:02:03"), None);
        assert_eq!(parse_hms_duration("00:00:00.00"), None);
    }

    #[test]
    fn parse_ffprobe_kv_handles_reversed_field_order_and_skips_attached_pic() {
        let stdout = "index=0
codec_type=audio
codec_name=opus
duration=12.0
index=1
codec_type=video
codec_name=mjpeg
width=600
height=600
DISPOSITION:attached_pic=1
";
        let info = parse_ffprobe_kv_output(stdout);
        assert!(info.has_audio);
        assert_eq!(info.audio_codec.as_deref(), Some("opus"));
        assert_eq!(info.video_codec, None);
        assert_eq!(info.width, None);
        assert_eq!(info.height, None);
        assert_eq!(info.duration_s, Some(12.0));
    }
}
