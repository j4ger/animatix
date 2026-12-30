//! Starter project and native capability checks shared by the CLI and workbench.

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const SCENE: &str = "main.amx";
const MINIMAL: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/minimal.amx"))];
const EXPLAINER: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/explainer.amx"))];
const CODE: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/code.amx"))];
const ALGORITHM: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/algorithm.amx"))];
const DERIVATION: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/derivation.amx"))];
const ARCHITECTURE: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/architecture.amx"))];
const METRICS: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/metrics.amx"))];
const MECHANISM_3D: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/mechanism-3d.amx"))];
const LAUNCH: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/launch.amx"))];
const SHORTS: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/shorts.amx"))];
const SQUARE: [(&str, &[u8]); 1] = [(SCENE, include_bytes!("delivery/square.amx"))];
const NARRATED: [(&str, &[u8]); 3] = [
    (SCENE, include_bytes!("delivery/starter.amx")),
    ("narration.mp3", include_bytes!("delivery/narration.mp3")),
    ("narration.speech.json", include_bytes!("delivery/narration.speech.json")),
];
const ARTICLE_ENTRY: &str = "scenes/fig1_example.amx";
const ARTICLE: [(&str, &[u8]); 4] = [
    ("article.md", include_bytes!("delivery/article/article.md")),
    ("shared/theme.amx", include_bytes!("delivery/article/shared/theme.amx")),
    (ARTICLE_ENTRY, include_bytes!("delivery/article/scenes/fig1_example.amx")),
    ("assets/.gitkeep", b""),
];

/// Return the canonical embedded `.amx` bytes for a single-file starter template
/// (by stem or `<stem>.amx`), allowing `animatix-cli` to reuse mirrored skill
/// asset templates without duplicating bytes in the binary.
pub fn template_bytes(name: &str) -> Option<&'static [u8]> {
    let stem = name.strip_suffix(".amx").unwrap_or(name);
    match stem {
        "minimal" => Some(MINIMAL[0].1),
        "explainer" => Some(EXPLAINER[0].1),
        "code" => Some(CODE[0].1),
        "algorithm" => Some(ALGORITHM[0].1),
        "derivation" => Some(DERIVATION[0].1),
        "architecture" => Some(ARCHITECTURE[0].1),
        "metrics" => Some(METRICS[0].1),
        "mechanism-3d" => Some(MECHANISM_3D[0].1),
        "launch" => Some(LAUNCH[0].1),
        "shorts" => Some(SHORTS[0].1),
        "square" => Some(SQUARE[0].1),
        "starter" => Some(NARRATED[0].1),
        _ => None,
    }
}

/// A self-contained starter available in both native authoring tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectTemplate {
    /// A zero-import minimal scene demonstrating the core animation loop.
    #[default]
    Minimal,
    /// An article companion layout with shared theme, scenes, and assets folders.
    Article,
    /// A math and science explainer with graph, formula, and responsive split layout.
    Explainer,
    /// A synchronized code and state-diagram walkthrough.
    Code,
    /// A step-by-step data-structure and pointer algorithm walkthrough.
    Algorithm,
    /// A progressive symbolic math derivation with sub-term highlighting.
    Derivation,
    /// A multi-node system architecture pipeline with semantic connectors.
    Architecture,
    /// A responsive benchmark and metrics comparison layout with bar charts.
    Metrics,
    /// A 3D exploded mechanism view with PBR shading and callout overlay.
    Mechanism3D,
    /// A timed narrative with a bundled voice and captions.
    Narrated,
    /// A multi-scene product launch template (Hook -> Mechanism -> Metrics -> CTA).
    Launch,
    /// A 9:16 portrait short-form template with explicit platform safe-area insets.
    Shorts,
    /// A 1:1 square social/feed card template with explicit content budgets.
    Square,
}

impl ProjectTemplate {
    pub const ALL: [Self; 13] = [
        Self::Minimal,
        Self::Article,
        Self::Explainer,
        Self::Code,
        Self::Algorithm,
        Self::Derivation,
        Self::Architecture,
        Self::Metrics,
        Self::Mechanism3D,
        Self::Narrated,
        Self::Launch,
        Self::Shorts,
        Self::Square,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Article => "article",
            Self::Explainer => "explainer",
            Self::Code => "code",
            Self::Algorithm => "algorithm",
            Self::Derivation => "derivation",
            Self::Architecture => "architecture",
            Self::Metrics => "metrics",
            Self::Mechanism3D => "mechanism-3d",
            Self::Narrated => "narrated",
            Self::Launch => "launch",
            Self::Shorts => "shorts",
            Self::Square => "square",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Minimal => "Minimal Scene",
            Self::Article => "Article Companion",
            Self::Explainer => "Math & Science Explainer",
            Self::Code => "Code Walkthrough",
            Self::Algorithm => "Algorithm Trace",
            Self::Derivation => "Math Derivation",
            Self::Architecture => "System Architecture",
            Self::Metrics => "Metrics Comparison",
            Self::Mechanism3D => "3D Mechanism",
            Self::Narrated => "Narrated Video",
            Self::Launch => "Product & Project Launch",
            Self::Shorts => "Portrait Shorts",
            Self::Square => "Square Card (1:1)",
        }
    }

    /// Create this starter in a new or empty directory and return its scene path.
    pub fn create(self, directory: &Path) -> io::Result<PathBuf> {
        let (files, entry): (&[(&str, &[u8])], &str) = match self {
            Self::Minimal => (&MINIMAL, SCENE),
            Self::Article => (&ARTICLE, ARTICLE_ENTRY),
            Self::Explainer => (&EXPLAINER, SCENE),
            Self::Code => (&CODE, SCENE),
            Self::Algorithm => (&ALGORITHM, SCENE),
            Self::Derivation => (&DERIVATION, SCENE),
            Self::Architecture => (&ARCHITECTURE, SCENE),
            Self::Metrics => (&METRICS, SCENE),
            Self::Mechanism3D => (&MECHANISM_3D, SCENE),
            Self::Narrated => (&NARRATED, SCENE),
            Self::Launch => (&LAUNCH, SCENE),
            Self::Shorts => (&SHORTS, SCENE),
            Self::Square => (&SQUARE, SCENE),
        };
        write_project(directory, files, entry)
    }

    /// Create this starter in a new or empty directory, optionally patching
    /// `theme:` and/or `appearance:` in the entry `.amx` file's `config { ... }` block.
    pub fn create_with_options(
        self,
        directory: &Path,
        theme: Option<&str>,
        appearance: Option<&str>,
    ) -> io::Result<PathBuf> {
        let entry = self.create(directory)?;
        if theme.is_some() || appearance.is_some() {
            let source = fs::read_to_string(&entry)?;
            let patched = patch_config_options(&source, theme, appearance);
            fs::write(&entry, patched)?;
        }
        Ok(entry)
    }
}

impl std::str::FromStr for ProjectTemplate {
    type Err = io::Error;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        match id {
            "minimal" => Ok(Self::Minimal),
            "article" => Ok(Self::Article),
            "explainer" | "math-explainer" => Ok(Self::Explainer),
            "code" => Ok(Self::Code),
            "algorithm" | "algo" => Ok(Self::Algorithm),
            "derivation" | "math-derivation" => Ok(Self::Derivation),
            "architecture" | "arch" | "flow" | "flow-2d" => Ok(Self::Architecture),
            "metrics" | "data-chart" | "chart" => Ok(Self::Metrics),
            "mechanism-3d" | "exploded-3d" | "3d" => Ok(Self::Mechanism3D),
            "narrated" => Ok(Self::Narrated),
            "launch" => Ok(Self::Launch),
            "shorts" | "portrait-shorts" => Ok(Self::Shorts),
            "square" | "1x1" | "feed" => Ok(Self::Square),
            "metric-brief" | "atmospheric-showcase" => Ok(Self::Minimal),
            _ => {
                Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unknown template '{id}'")))
            },
        }
    }
}

/// Create a minimal starter project in a new or empty directory.
pub fn create_project(directory: &Path) -> io::Result<PathBuf> {
    ProjectTemplate::Minimal.create(directory)
}

/// Create a math & science explainer project in a new or empty directory.
pub fn create_math_explainer_project(directory: &Path) -> io::Result<PathBuf> {
    ProjectTemplate::Explainer.create(directory)
}

/// Upsert `theme` and/or `appearance` inside an `.amx` source string's `config { ... }` block.
///
/// If no `config { ... }` block exists yet, prepends one cleanly at the top of the file.
pub fn patch_config_theme_and_appearance(
    source: &str,
    theme: Option<&str>,
    appearance: Option<&str>,
) -> String {
    if find_config_block_bounds(source).is_some() {
        return patch_config_options(source, theme, appearance);
    }
    let mut fields = Vec::new();
    if let Some(theme) = theme {
        fields.push(format!("theme: {theme:?}"));
    }
    if let Some(appearance) = appearance {
        fields.push(format!("appearance: {appearance}"));
    }
    if fields.is_empty() {
        return source.to_string();
    }
    let header = format!(
        "config {{ {} }}
",
        fields.join(", ")
    );
    if source.trim().is_empty() {
        header
    } else {
        format!(
            "{header}
{source}"
        )
    }
}

/// Extract the currently configured `(theme, appearance)` values from the first `config { ... }` block, if any.
pub fn read_config_theme_and_appearance(source: &str) -> (Option<String>, Option<String>) {
    let Some((open_brace, close_brace)) = find_config_block_bounds(source) else {
        return (None, None);
    };
    let body = &source[open_brace + 1..close_brace];
    let theme = find_field_value_span(body, "theme")
        .map(|(start, end)| unquote_config_value(&body[start..end]));
    let appearance = find_field_value_span(body, "appearance")
        .map(|(start, end)| unquote_config_value(&body[start..end]));
    (theme, appearance)
}

fn unquote_config_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\'
                && let Some(escaped) = chars.next()
            {
                match escaped {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        trimmed.to_string()
    }
}

fn patch_config_options(source: &str, theme: Option<&str>, appearance: Option<&str>) -> String {
    let Some((open_brace, close_brace)) = find_config_block_bounds(source) else {
        return source.to_string();
    };
    let body_start = open_brace + 1;
    let body_end = close_brace;
    let mut body = source[body_start..body_end].to_string();

    if let Some(theme) = theme {
        body = upsert_config_field(&body, "theme", theme, true, None);
    }
    if let Some(appearance) = appearance {
        body = upsert_config_field(&body, "appearance", appearance, false, Some("theme"));
    }

    let mut out = String::with_capacity(source.len() + 32);
    out.push_str(&source[..body_start]);
    out.push_str(&body);
    out.push_str(&source[body_end..]);
    out
}

fn skip_string_literal(src: &str, start: usize) -> usize {
    let bytes = src.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn skip_trivia(src: &str, mut i: usize) -> usize {
    let bytes = src.as_bytes();
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        break;
    }
    i
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn find_config_block_bounds(source: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        i = skip_trivia(source, i);
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'"' {
            i = skip_string_literal(source, i);
            continue;
        }
        if is_ident_start(bytes[i]) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_continue(bytes[i]) {
                i += 1;
            }
            if &source[start..i] == "config" {
                let after = skip_trivia(source, i);
                if after < bytes.len() && bytes[after] == b'{' {
                    let open_brace = after;
                    let mut depth = 1usize;
                    let mut j = open_brace + 1;
                    while j < bytes.len() {
                        j = skip_trivia(source, j);
                        if j >= bytes.len() {
                            break;
                        }
                        match bytes[j] {
                            b'"' => j = skip_string_literal(source, j),
                            b'{' => {
                                depth += 1;
                                j += 1;
                            },
                            b'}' => {
                                depth -= 1;
                                if depth == 0 {
                                    return Some((open_brace, j));
                                }
                                j += 1;
                            },
                            _ => j += 1,
                        }
                    }
                    return None;
                }
            }
            continue;
        }
        i += 1;
    }
    None
}

fn find_field_value_span(body: &str, key: &str) -> Option<(usize, usize)> {
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    while i < bytes.len() {
        i = skip_trivia(body, i);
        if i >= bytes.len() {
            break;
        }
        match bytes[i] {
            b'"' => {
                i = skip_string_literal(body, i);
            },
            b'{' | b'(' | b'[' => {
                depth += 1;
                i += 1;
            },
            b'}' | b')' | b']' => {
                depth = depth.saturating_sub(1);
                i += 1;
            },
            b if depth == 0 && is_ident_start(b) => {
                let start = i;
                i += 1;
                while i < bytes.len() && is_ident_continue(bytes[i]) {
                    i += 1;
                }
                if &body[start..i] == key {
                    let colon_pos = skip_trivia(body, i);
                    if colon_pos < bytes.len() && bytes[colon_pos] == b':' {
                        let val_start = skip_trivia(body, colon_pos + 1);
                        if val_start >= bytes.len() {
                            return None;
                        }
                        if bytes[val_start] == b'"' {
                            let val_end = skip_string_literal(body, val_start);
                            if val_end > val_start + 1 && bytes[val_end - 1] == b'"' {
                                return Some((val_start, val_end));
                            }
                            return None;
                        }
                        let mut val_end = val_start;
                        while val_end < bytes.len()
                            && (bytes[val_end].is_ascii_alphanumeric()
                                || bytes[val_end] == b'_'
                                || bytes[val_end] == b'-')
                        {
                            val_end += 1;
                        }
                        if val_end > val_start {
                            return Some((val_start, val_end));
                        }
                    }
                }
            },
            _ => {
                i += 1;
            },
        }
    }
    None
}

fn upsert_config_field(
    body: &str,
    key: &str,
    value: &str,
    quoted: bool,
    insert_after_key: Option<&str>,
) -> String {
    let rendered = if quoted {
        format!("{value:?}")
    } else {
        value.to_string()
    };
    if let Some((start, end)) = find_field_value_span(body, key) {
        let mut out = String::with_capacity(body.len() + rendered.len());
        out.push_str(&body[..start]);
        out.push_str(&rendered);
        out.push_str(&body[end..]);
        return out;
    }
    if let Some(anchor) = insert_after_key
        && let Some((_, anchor_end)) = find_field_value_span(body, anchor)
    {
        let mut out = String::with_capacity(body.len() + key.len() + rendered.len() + 4);
        out.push_str(&body[..anchor_end]);
        out.push_str(&format!(", {key}: {rendered}"));
        out.push_str(&body[anchor_end..]);
        return out;
    }
    if body.trim().is_empty() {
        format!(" {key}: {rendered} ")
    } else {
        format!(" {key}: {rendered}, {}", body.trim_start())
    }
}

fn write_project(directory: &Path, files: &[(&str, &[u8])], entry: &str) -> io::Result<PathBuf> {
    let created_dir = match fs::create_dir(directory) {
        Ok(()) => true,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            if fs::read_dir(directory)?.next().transpose()?.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "choose an empty project directory",
                ));
            }
            false
        },
        Err(err) => return Err(err),
    };
    let mut created = Vec::with_capacity(files.len());
    let result = (|| {
        for (name, content) in files {
            let path = directory.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = OpenOptions::new().write(true).create_new(true).open(&path)?;
            created.push(path);
            file.write_all(content)?;
        }
        Ok(directory.join(entry))
    })();
    if result.is_err() {
        for path in created {
            let _ = fs::remove_file(path);
        }
        if created_dir {
            let _ = fs::remove_dir(directory);
        }
    }
    result
}

/// One capability probed by `doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorCheck {
    /// Stable machine-readable identifier.
    pub id: &'static str,
    /// Human-readable check name.
    pub name: &'static str,
    /// Whether the capability is available.
    pub ok: bool,
    /// Whether missing this capability is non-fatal (optional feature or tool).
    pub optional: bool,
    /// Failure explanation, or an optional success/skip note.
    pub detail: Option<String>,
}

impl DoctorCheck {
    fn from_result(
        id: &'static str,
        name: &'static str,
        optional: bool,
        result: Result<(), String>,
    ) -> Self {
        match result {
            Ok(()) => Self {
                id,
                name,
                ok: true,
                optional,
                detail: None,
            },
            Err(detail) => Self {
                id,
                name,
                ok: false,
                optional,
                detail: Some(detail),
            },
        }
    }
}

/// Runtime environment facts reported alongside the capability checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorEnvironment {
    /// Operating system name (`std::env::consts::OS`).
    pub os: &'static str,
    /// CPU architecture (`std::env::consts::ARCH`).
    pub arch: &'static str,
    /// Whether this build includes the optional video feature.
    pub video_feature: bool,
    /// Configured GPU backend request, or `auto` when no override is set.
    pub gpu_backend: String,
}

/// Result of every diagnostic probe. `ok` is true when every required check passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    pub ok: bool,
    pub environment: DoctorEnvironment,
    pub checks: Vec<DoctorCheck>,
}

fn gpu_check() -> Result<(), String> {
    crate::offscreen::OffscreenRenderer::new().map(|_| ()).map_err(|err| {
        if cfg!(target_os = "linux") {
            format!("{err}. Install a compatible graphics driver, or Mesa lavapipe for headless rendering (Debian/Ubuntu: libvulkan1 and mesa-vulkan-drivers).")
        } else {
            format!("{err}. Install or update a compatible graphics driver and run in a graphics-capable session.")
        }
    })
}

fn font_check() -> Result<(), String> {
    use animatix::renderer::text::{FontContext, compile_text_fast};

    compile_text_fast(
        "Animatix",
        "Open Sans",
        400.0,
        "normal",
        24.0,
        [1.0; 4],
        0.0,
        0.0,
        &FontContext::new(),
    )
    .map_err(|err| err.to_string())
    .and_then(|text| {
        if text.glyphs.is_empty() {
            Err("No glyphs were produced".into())
        } else {
            Ok(())
        }
    })
    .map_err(|err| format!("{err}. Reinstall the Animatix package or install Open Sans."))
}

#[cfg(not(target_arch = "wasm32"))]
fn find_tool_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path_var) {
        #[cfg(windows)]
        {
            let direct = directory.join(name);
            if direct.is_file() {
                return Some(direct);
            }
            let with_exe = directory.join(format!("{name}.exe"));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
        #[cfg(not(windows))]
        {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Probe every capability and return a stable, serialization-free report.
///
/// The CLI owns JSON formatting so this crate stays usable on wasm targets
/// without adding a `serde` dependency.
pub fn doctor_report() -> DoctorReport {
    let video_enabled = !cfg!(target_arch = "wasm32");
    let mut checks = vec![
        DoctorCheck::from_result("gpu", "GPU preview and rendering", false, gpu_check()),
        DoctorCheck::from_result("text-shaping", "Text shaping", false, font_check()),
    ];

    #[cfg(not(target_arch = "wasm32"))]
    append_native_ffmpeg_checks(&mut checks);

    #[cfg(target_arch = "wasm32")]
    append_wasm_ffmpeg_checks(&mut checks);

    let ok = checks.iter().all(|check| check.ok || check.optional);
    let gpu_backend = std::env::var("WGPU_BACKEND").unwrap_or_else(|_| "auto".to_string());
    DoctorReport {
        ok,
        environment: DoctorEnvironment {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            video_feature: video_enabled,
            gpu_backend,
        },
        checks,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn append_native_ffmpeg_checks(checks: &mut Vec<DoctorCheck>) {
    use crate::encode::ffmpeg_sidecar::{
        FfmpegBinary, FfmpegCapabilities, find_sibling_ffprobe, probe_capabilities, resolve_ffmpeg,
    };

    let check_encoder = |bin: &FfmpegBinary,
                         caps_res: &Result<FfmpegCapabilities, String>,
                         candidates: &[&str]|
     -> Result<(), String> {
        let caps = caps_res.as_ref().map_err(Clone::clone)?;
        if candidates.iter().any(|enc| caps.has_encoder(enc)) {
            Ok(())
        } else {
            let primary = candidates.first().copied().unwrap_or("unknown");
            Err(format!(
                "Resolved FFmpeg ({} [{}]) was built without `{primary}`.",
                bin.path.display(),
                bin.source
            ))
        }
    };

    match resolve_ffmpeg() {
        Ok(bin) => {
            let caps_res = probe_capabilities(&bin);
            let ver = caps_res
                .as_ref()
                .map(|c| c.version_line.clone())
                .unwrap_or_else(|e| format!("probe warning: {e}"));
            let sanitize = if bin.sanitize_appimage_env {
                ", appimage-ld-sanitized"
            } else {
                ""
            };
            checks.push(DoctorCheck {
                id: "ffmpeg-sidecar",
                name: "FFmpeg sidecar binary",
                ok: true,
                optional: true,
                detail: Some(format!(
                    "{} [{}{}] — {}",
                    bin.path.display(),
                    bin.source,
                    sanitize,
                    ver
                )),
            });
            checks.push(DoctorCheck::from_result(
                "audio-aac",
                "AAC audio encoder",
                false,
                check_encoder(&bin, &caps_res, &["aac"]),
            ));
            checks.push(DoctorCheck::from_result(
                "video-h264",
                "H.264 video encoder",
                false,
                check_encoder(&bin, &caps_res, crate::encode::ffmpeg_sidecar::MP4_SW_ENCODERS),
            ));
            checks.push(DoctorCheck::from_result(
                "video-vp9",
                "VP9 video encoder",
                true,
                check_encoder(&bin, &caps_res, crate::encode::ffmpeg_sidecar::VP9_ENCODERS),
            ));

            let ffprobe = find_sibling_ffprobe(&bin).or_else(|| find_tool_on_path("ffprobe"));
            match ffprobe {
                Some(probe_path) => checks.push(DoctorCheck {
                    id: "ffmpeg-cli",
                    name: "FFmpeg CLI tools (ffmpeg/ffprobe)",
                    ok: true,
                    optional: true,
                    detail: Some(format!("ffprobe at {}", probe_path.display())),
                }),
                None => checks.push(DoctorCheck {
                    id: "ffmpeg-cli",
                    name: "FFmpeg CLI tools (ffmpeg/ffprobe)",
                    ok: false,
                    optional: true,
                    detail: Some(
                        "ffprobe not found beside resolved ffmpeg or on PATH (optional; improves VFR video frame seeking and chapter stream verification — basic playback and export fall back to ffmpeg -i)."
                            .into(),
                    ),
                }),
            }
        },
        Err(missing_detail) => {
            let skipped = || Some("skipped (FFmpeg binary not found)".to_string());
            checks.push(DoctorCheck {
                id: "ffmpeg-sidecar",
                name: "FFmpeg sidecar binary",
                ok: false,
                optional: true,
                detail: Some(missing_detail),
            });
            checks.push(DoctorCheck {
                id: "audio-aac",
                name: "AAC audio encoder",
                ok: false,
                optional: false,
                detail: skipped(),
            });
            checks.push(DoctorCheck {
                id: "video-h264",
                name: "H.264 video encoder",
                ok: false,
                optional: false,
                detail: skipped(),
            });
            checks.push(DoctorCheck {
                id: "video-vp9",
                name: "VP9 video encoder",
                ok: false,
                optional: true,
                detail: skipped(),
            });
            let ffprobe_detail = match find_tool_on_path("ffprobe") {
                Some(probe_path) => format!(
                    "ffmpeg binary not found (ffprobe available at {})",
                    probe_path.display()
                ),
                None => "skipped (FFmpeg binary not found)".to_string(),
            };
            checks.push(DoctorCheck {
                id: "ffmpeg-cli",
                name: "FFmpeg CLI tools (ffmpeg/ffprobe)",
                ok: false,
                optional: true,
                detail: Some(ffprobe_detail),
            });
        },
    }
}

#[cfg(target_arch = "wasm32")]
fn append_wasm_ffmpeg_checks(checks: &mut Vec<DoctorCheck>) {
    let unavailable = || Err("Video export is unavailable on wasm32.".to_string());
    checks.extend([
        DoctorCheck::from_result("audio-aac", "AAC audio encoder", true, unavailable()),
        DoctorCheck::from_result("video-h264", "H.264 video encoder", true, unavailable()),
        DoctorCheck::from_result("video-vp9", "VP9 video encoder", true, unavailable()),
        DoctorCheck::from_result(
            "ffmpeg-cli",
            "FFmpeg CLI tools (ffmpeg/ffprobe)",
            true,
            unavailable(),
        ),
    ]);
}

/// Format a human-readable capability report shared by `animatix doctor` and
/// `animatix-gui --doctor`.
pub fn format_doctor_report(report: &DoctorReport) -> String {
    let mut out = String::new();
    for check in &report.checks {
        match (check.ok, check.optional, &check.detail) {
            (true, _, Some(detail)) => {
                let _ = writeln!(out, "OK      {}: {detail}", check.name);
            },
            (true, _, None) => {
                let _ = writeln!(out, "OK      {}", check.name);
            },
            (false, true, Some(detail)) => {
                let _ = writeln!(out, "SKIP    {}: {detail}", check.name);
            },
            (false, true, None) => {
                let _ = writeln!(out, "SKIP    {}", check.name);
            },
            (false, false, Some(detail)) => {
                let _ = writeln!(out, "MISSING {}: {detail}", check.name);
            },
            (false, false, None) => {
                let _ = writeln!(out, "MISSING {}", check.name);
            },
        }
    }
    let _ = writeln!(
        out,
        "Environment: {}/{} • video={} • gpu={}",
        report.environment.os,
        report.environment.arch,
        if report.environment.video_feature {
            "enabled"
        } else {
            "disabled"
        },
        report.environment.gpu_backend,
    );
    if report.checks.iter().any(|check| check.id == "ffmpeg-sidecar" && !check.ok) {
        let _ = writeln!(
            out,
            "Tip: run 'animatix doctor --install' to download a managed FFmpeg binary for MP4/WebM/MOV export (PNG/WebP/GIF work without it)."
        );
    }
    out
}

/// Print the capability check for the CLI and for workbench startup diagnosis.
/// Returns whether all required prerequisites are ready.
pub fn print_doctor() -> bool {
    let report = doctor_report();
    print!("{}", format_doctor_report(&report));
    report.ok
}

#[cfg(test)]
mod tests {
    use super::{
        DoctorCheck, DoctorEnvironment, DoctorReport, ProjectTemplate, format_doctor_report,
        template_bytes,
    };

    #[test]
    fn template_bytes_covers_all_mirrored_skill_templates() {
        for id in [
            "algorithm",
            "architecture",
            "code",
            "derivation",
            "explainer",
            "mechanism-3d",
            "metrics",
            "shorts",
            "square",
        ] {
            let plain =
                template_bytes(id).unwrap_or_else(|| panic!("missing template_bytes({id})"));
            let with_ext = template_bytes(&format!("{id}.amx")).unwrap();
            assert!(!plain.is_empty());
            assert_eq!(plain, with_ext);
        }
        assert!(template_bytes("unknown-template").is_none());
    }

    #[test]
    fn format_doctor_report_includes_ok_details_and_install_tip_when_ffmpeg_missing() {
        let report = DoctorReport {
            ok: false,
            environment: DoctorEnvironment {
                os: "linux",
                arch: "x86_64",
                video_feature: true,
                gpu_backend: "auto".into(),
            },
            checks: vec![
                DoctorCheck {
                    id: "gpu",
                    name: "GPU preview and rendering",
                    ok: true,
                    optional: false,
                    detail: Some("Vulkan adapter".into()),
                },
                DoctorCheck {
                    id: "ffmpeg-sidecar",
                    name: "FFmpeg sidecar binary",
                    ok: false,
                    optional: true,
                    detail: Some("ffmpeg binary not found".into()),
                },
                DoctorCheck {
                    id: "video-h264",
                    name: "H.264 video encoder",
                    ok: false,
                    optional: false,
                    detail: Some("skipped (FFmpeg binary not found)".into()),
                },
            ],
        };
        let formatted = format_doctor_report(&report);
        assert!(formatted.contains("OK      GPU preview and rendering: Vulkan adapter"));
        assert!(
            formatted.contains("MISSING H.264 video encoder: skipped (FFmpeg binary not found)")
        );
        assert!(formatted.contains("Environment: linux/x86_64 • video=enabled • gpu=auto"));
        assert!(formatted.contains("Tip: run 'animatix doctor --install'"));
    }

    #[test]
    fn all_templates_create_without_copied_layout_and_build_cleanly() {
        for template in ProjectTemplate::ALL {
            let dir = tempfile::tempdir().expect("tempdir");
            let entry = template.create(dir.path()).expect("create template");
            assert!(
                !dir.path().join("layout.amx").exists(),
                "{}: layout.amx should not be copied into user project",
                template.id()
            );

            if template == ProjectTemplate::Article {
                assert!(dir.path().join("article.md").is_file());
                assert!(dir.path().join("shared/theme.amx").is_file());
                assert!(dir.path().join("assets").is_dir());
                assert_eq!(entry, dir.path().join("scenes/fig1_example.amx"));
            } else {
                assert_eq!(entry, dir.path().join("main.amx"));
            }

            let mut graph = animatix_syntax::module::ModuleGraph::new();
            let (mut raw, program) = animatix::resource_paths::load(&mut graph, &entry, None, None)
                .unwrap_or_else(|err| panic!("load {}: {err}", template.id()));
            let type_diagnostics = raw.typecheck_with_callables(&[]);
            let type_errors: Vec<_> = type_diagnostics.iter().filter(|d| d.is_error()).collect();
            assert!(type_errors.is_empty(), "{} type errors: {type_errors:?}", template.id());
            let expanded = program
                .expand_components()
                .unwrap_or_else(|err| panic!("expand {}: {err:?}", template.id()));
            let report = animatix::composition::BuildTarget::build_with_options(
                &expanded.statements,
                &program.namespaces,
                Some(&entry),
                animatix::timeline::BuildOptions::default()
                    .with_function_context(&program.function_context)
                    .with_expanded(&expanded),
            );
            let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
            assert!(errors.is_empty(), "{} build errors: {errors:?}", template.id());
        }
    }

    #[test]
    fn template_from_str_accepts_canonical_ids_and_legacy_aliases() {
        assert_eq!("minimal".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Minimal);
        assert_eq!("article".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Article);
        assert_eq!("explainer".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Explainer);
        assert_eq!(
            "math-explainer".parse::<ProjectTemplate>().unwrap(),
            ProjectTemplate::Explainer
        );
        assert_eq!("code".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Code);
        assert_eq!("algorithm".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Algorithm);
        assert_eq!("algo".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Algorithm);
        assert_eq!("derivation".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Derivation);
        assert_eq!(
            "math-derivation".parse::<ProjectTemplate>().unwrap(),
            ProjectTemplate::Derivation
        );
        assert_eq!(
            "architecture".parse::<ProjectTemplate>().unwrap(),
            ProjectTemplate::Architecture
        );
        assert_eq!("flow-2d".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Architecture);
        assert_eq!("flow".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Architecture);
        assert_eq!("arch".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Architecture);
        assert_eq!("metrics".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Metrics);
        assert_eq!("data-chart".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Metrics);
        assert_eq!("chart".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Metrics);
        assert_eq!(
            "mechanism-3d".parse::<ProjectTemplate>().unwrap(),
            ProjectTemplate::Mechanism3D
        );
        assert_eq!("exploded-3d".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Mechanism3D);
        assert_eq!("3d".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Mechanism3D);
        assert_eq!("narrated".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Narrated);
        assert_eq!("launch".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Launch);
        assert_eq!("shorts".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Shorts);
        assert_eq!("portrait-shorts".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Shorts);
        assert_eq!("square".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Square);
        assert_eq!("1x1".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Square);
        assert_eq!("feed".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Square);
        assert_eq!("metric-brief".parse::<ProjectTemplate>().unwrap(), ProjectTemplate::Minimal);
        assert_eq!(
            "atmospheric-showcase".parse::<ProjectTemplate>().unwrap(),
            ProjectTemplate::Minimal
        );
        assert!("nonexistent".parse::<ProjectTemplate>().is_err());
    }

    #[test]
    fn create_with_options_patches_theme_and_appearance() {
        let dir = tempfile::tempdir().expect("tempdir");
        let entry = ProjectTemplate::Minimal
            .create_with_options(dir.path(), Some("blueprint"), Some("light"))
            .expect("create with options");
        let source = std::fs::read_to_string(&entry).expect("read entry");
        assert!(source.contains(r#"theme: "blueprint""#), "source: {source}");
        assert!(source.contains("appearance: light"), "source: {source}");
    }

    #[test]
    fn patch_and_read_config_theme_and_appearance_handles_present_and_missing_config() {
        let with_cfg = "config { theme: \"studio\", canvas: (1280, 720) }\n#0s\nbox: Rect\n";
        let updated =
            super::patch_config_theme_and_appearance(with_cfg, Some("nord"), Some("light"));
        assert_eq!(
            super::read_config_theme_and_appearance(&updated),
            (Some("nord".to_string()), Some("light".to_string()))
        );

        let without_cfg = "#0s\nbox: Rect\n";
        let prepended = super::patch_config_theme_and_appearance(without_cfg, Some("paper"), None);
        assert!(prepended.starts_with("config { theme: \"paper\" }\n\n#0s"));
        assert_eq!(
            super::read_config_theme_and_appearance(&prepended),
            (Some("paper".to_string()), None)
        );
    }

    #[test]
    fn patch_and_read_config_skips_comments_strings_and_nested_braces() {
        let source = r#"// config { theme: "commented-out" }
/* config { theme: "block-commented" } */
config {
    // theme: "line-comment-inside"
    /* theme: "block-comment-inside" */
    export_preset: "custom } theme: \"fake\"",
    runtime_inputs: { theme: "nested-brace-fake", x },
    font_files: ["fonts/a.ttf", theme: "nested-bracket-fake"],
    canvas: (1280, 720),
    theme: "studio",
    appearance: dark,
}
#0s
box: Rect
"#;
        assert_eq!(
            super::read_config_theme_and_appearance(source),
            (Some("studio".to_string()), Some("dark".to_string()))
        );
        let updated = super::patch_config_theme_and_appearance(source, Some("nord"), Some("light"));
        assert!(updated.contains(r#"// config { theme: "commented-out" }"#));
        assert!(updated.contains(r#"// theme: "line-comment-inside""#));
        assert!(updated.contains(r#"export_preset: "custom } theme: \"fake\"""#));
        assert_eq!(
            super::read_config_theme_and_appearance(&updated),
            (Some("nord".to_string()), Some("light".to_string()))
        );
    }
}
