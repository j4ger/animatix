//! Starter project and native capability checks shared by the CLI and workbench.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const SCENE: &str = "main.amx";
const LAYOUT: (&str, &[u8]) =
    ("layout.amx", include_bytes!("../../../web/content/templates/layout.amx"));
const NARRATED: [(&str, &[u8]); 4] = [
    (SCENE, include_bytes!("delivery/starter.amx")),
    LAYOUT,
    ("narration.mp3", include_bytes!("delivery/narration.mp3")),
    ("narration.speech.json", include_bytes!("delivery/narration.speech.json")),
];
const MATH_EXPLAINER: [(&str, &[u8]); 2] = [
    (SCENE, include_bytes!("delivery/math-explainer.amx")),
    LAYOUT,
];
const STAGE: (&str, &[u8]) =
    ("stage.amx", include_bytes!("../../../web/content/templates/stage.amx"));
const UI: (&str, &[u8]) = ("ui.amx", include_bytes!("../../../web/content/templates/ui.amx"));
const METRIC_BRIEF: [(&str, &[u8]); 2] =
    [(SCENE, include_bytes!("delivery/metric-brief.amx")), LAYOUT];
const ATMOSPHERIC_SHOWCASE: [(&str, &[u8]); 4] = [
    (SCENE, include_bytes!("delivery/atmospheric-showcase.amx")),
    LAYOUT,
    STAGE,
    UI,
];
const ARTICLE_ENTRY: &str = "scenes/fig1_example.amx";
const ARTICLE: [(&str, &[u8]); 4] = [
    ("article.md", include_bytes!("delivery/article/article.md")),
    ("shared/theme.amx", include_bytes!("delivery/article/shared/theme.amx")),
    (ARTICLE_ENTRY, include_bytes!("delivery/article/scenes/fig1_example.amx")),
    ("assets/.gitkeep", b""),
];

/// A self-contained starter available in both native authoring tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectTemplate {
    /// A timed narrative with a bundled voice and captions.
    #[default]
    Narrated,
    /// A graph, math note, and takeaway.
    MathExplainer,
    /// A status summary with reusable metric cards.
    MetricBrief,
    /// An atmospheric glass UI showcase using `Atmosphere` and `Shimmer`.
    AtmosphericShowcase,
    /// An article companion layout with shared theme, scenes, and assets folders.
    Article,
}

impl ProjectTemplate {
    pub const ALL: [Self; 5] = [
        Self::Narrated,
        Self::MathExplainer,
        Self::MetricBrief,
        Self::AtmosphericShowcase,
        Self::Article,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Narrated => "narrated",
            Self::MathExplainer => "math-explainer",
            Self::MetricBrief => "metric-brief",
            Self::AtmosphericShowcase => "atmospheric-showcase",
            Self::Article => "article",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Narrated => "Narrated Explainer",
            Self::MathExplainer => "Math Explainer",
            Self::MetricBrief => "Metric Brief",
            Self::AtmosphericShowcase => "Atmospheric Showcase",
            Self::Article => "Article Companion",
        }
    }

    /// Create this starter in a new or empty directory and return its scene path.
    pub fn create(self, directory: &Path) -> io::Result<PathBuf> {
        let (files, entry): (&[(&str, &[u8])], &str) = match self {
            Self::Narrated => (&NARRATED, SCENE),
            Self::MathExplainer => (&MATH_EXPLAINER, SCENE),
            Self::MetricBrief => (&METRIC_BRIEF, SCENE),
            Self::AtmosphericShowcase => (&ATMOSPHERIC_SHOWCASE, SCENE),
            Self::Article => (&ARTICLE, ARTICLE_ENTRY),
        };
        write_project(directory, files, entry)
    }
}

impl std::str::FromStr for ProjectTemplate {
    type Err = io::Error;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::ALL.into_iter().find(|template| template.id() == id).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("unknown template '{id}'"))
        })
    }
}

/// Create a self-contained narrated project in a new or empty directory.
pub fn create_project(directory: &Path) -> io::Result<PathBuf> {
    ProjectTemplate::Narrated.create(directory)
}

/// Create a math explainer with a sample graph and a reusable layout component.
pub fn create_math_explainer_project(directory: &Path) -> io::Result<PathBuf> {
    ProjectTemplate::MathExplainer.create(directory)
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

fn vp9_check() -> Result<(), String> {
    let primary = ffmpeg_encoder(c"libvpx-vp9");
    match primary {
        Ok(()) => Ok(()),
        Err(primary_error) => match ffmpeg_encoder(c"vp9") {
            Ok(()) => Ok(()),
            Err(_) => Err(primary_error),
        },
    }
}

fn cli_tool_on_path(name: &str) -> bool {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path_var).any(|directory| {
        #[cfg(windows)]
        {
            directory.join(name).is_file() || directory.join(format!("{name}.exe")).is_file()
        }
        #[cfg(not(windows))]
        {
            directory.join(name).is_file()
        }
    })
}

fn ffmpeg_cli_check() -> Result<(), String> {
    let missing: Vec<&str> = ["ffmpeg", "ffprobe"]
        .into_iter()
        .filter(|tool| !cli_tool_on_path(tool))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} not found on PATH (only needed for incremental chapter export).",
            missing.join(" and ")
        ))
    }
}

/// Probe every capability and return a stable, serialization-free report.
///
/// The CLI owns JSON formatting so this crate stays usable on wasm targets
/// without adding a `serde` dependency.
pub fn doctor_report() -> DoctorReport {
    let video_enabled = cfg!(feature = "video");
    let mut checks = vec![
        DoctorCheck::from_result("gpu", "GPU preview and rendering", false, gpu_check()),
        DoctorCheck::from_result("text-shaping", "Text shaping", false, font_check()),
    ];
    #[cfg(all(not(feature = "video"), not(target_arch = "wasm32")))]
    checks.push(sidecar_check());
    checks.extend([
        DoctorCheck::from_result(
            "audio-aac",
            "AAC audio encoder",
            !video_enabled,
            ffmpeg_encoder(c"aac"),
        ),
        DoctorCheck::from_result("video-h264", "H.264 video encoder", !video_enabled, h264_check()),
        DoctorCheck::from_result("video-vp9", "VP9 video encoder", !video_enabled, vp9_check()),
        DoctorCheck::from_result(
            "ffmpeg-cli",
            "FFmpeg CLI tools (ffmpeg/ffprobe)",
            true,
            ffmpeg_cli_check(),
        ),
    ]);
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

#[cfg(feature = "video")]
fn ffmpeg_encoder(name: &std::ffi::CStr) -> Result<(), String> {
    if rsmpeg::avcodec::AVCodec::find_encoder_by_name(name).is_some() {
        Ok(())
    } else {
        Err(format!(
            "This FFmpeg was built without {}. Install a video-enabled Animatix package.",
            name.to_string_lossy()
        ))
    }
}

fn h264_check() -> Result<(), String> {
    match ffmpeg_encoder(c"libx264") {
        Ok(()) => Ok(()),
        Err(primary_err) => match ffmpeg_encoder(c"libopenh264") {
            Ok(()) => Ok(()),
            Err(_) => Err(primary_err),
        },
    }
}

#[cfg(all(not(feature = "video"), not(target_arch = "wasm32")))]
fn sidecar_check() -> DoctorCheck {
    match crate::encode::ffmpeg_sidecar::resolve_ffmpeg() {
        Ok(bin) => {
            let ver = crate::encode::ffmpeg_sidecar::probe_capabilities(&bin)
                .map(|c| c.version_line)
                .unwrap_or_else(|e| format!("probe warning: {e}"));
            let sanitize = if bin.sanitize_appimage_env {
                ", appimage-ld-sanitized"
            } else {
                ""
            };
            DoctorCheck {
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
            }
        },
        Err(detail) => DoctorCheck {
            id: "ffmpeg-sidecar",
            name: "FFmpeg sidecar binary",
            ok: false,
            optional: true,
            detail: Some(detail),
        },
    }
}

#[cfg(all(not(feature = "video"), not(target_arch = "wasm32")))]
fn ffmpeg_encoder(name: &std::ffi::CStr) -> Result<(), String> {
    let bin = crate::encode::ffmpeg_sidecar::resolve_ffmpeg()?;
    let caps = crate::encode::ffmpeg_sidecar::probe_capabilities(&bin)?;
    let enc = name.to_string_lossy();
    if caps.has_encoder(&enc) {
        Ok(())
    } else {
        Err(format!(
            "Resolved FFmpeg ({} [{}]) was built without `{enc}`.",
            bin.path.display(),
            bin.source
        ))
    }
}

#[cfg(all(not(feature = "video"), target_arch = "wasm32"))]
fn ffmpeg_encoder(_: &std::ffi::CStr) -> Result<(), String> {
    Err("Video export is unavailable on wasm32.".into())
}

/// Print the capability check for the CLI and for workbench startup diagnosis.
/// Returns whether all required prerequisites are ready.
pub fn print_doctor() -> bool {
    let report = doctor_report();
    for check in &report.checks {
        match (check.ok, check.optional, &check.detail) {
            (true, _, _) => println!("OK      {}", check.name),
            (false, true, Some(detail)) => println!("SKIP    {}: {detail}", check.name),
            (false, true, None) => println!("SKIP    {}", check.name),
            (false, false, Some(detail)) => println!("MISSING {}: {detail}", check.name),
            (false, false, None) => println!("MISSING {}", check.name),
        }
    }
    report.ok
}

#[cfg(test)]
mod tests {
    use super::ProjectTemplate;

    #[test]
    fn atmospheric_showcase_template_creates_and_builds_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let entry = ProjectTemplate::AtmosphericShowcase
            .create(dir.path())
            .expect("create atmospheric showcase");
        let mut graph = animatix_syntax::module::ModuleGraph::new();
        let (mut raw, program) = animatix::resource_paths::load(&mut graph, &entry, None, None)
            .expect("load atmospheric showcase");
        let type_diagnostics = raw.typecheck_with_callables(&[]);
        let type_errors: Vec<_> = type_diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(type_errors.is_empty(), "type errors: {type_errors:?}");
        let expanded = program.expand_components().expect("expand atmospheric showcase components");
        let report = animatix::composition::BuildTarget::build_with_options(
            &expanded.statements,
            &program.namespaces,
            Some(&entry),
            animatix::timeline::BuildOptions::default()
                .with_function_context(&program.function_context)
                .with_expanded(&expanded),
        );
        let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(errors.is_empty(), "atmospheric showcase build errors: {errors:?}");
    }

    #[test]
    fn article_template_creates_layout_and_builds_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let entry = ProjectTemplate::Article.create(dir.path()).expect("create article project");
        assert!(dir.path().join("article.md").is_file());
        assert!(dir.path().join("shared/theme.amx").is_file());
        assert!(dir.path().join("assets").is_dir());
        assert_eq!(entry, dir.path().join("scenes/fig1_example.amx"));

        let mut graph = animatix_syntax::module::ModuleGraph::new();
        let (mut raw, program) = animatix::resource_paths::load(&mut graph, &entry, None, None)
            .expect("load article starter");
        let type_diagnostics = raw.typecheck_with_callables(&[]);
        let type_errors: Vec<_> = type_diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(type_errors.is_empty(), "type errors: {type_errors:?}");
        let expanded = program.expand_components().expect("expand article components");
        let report = animatix::composition::BuildTarget::build_with_options(
            &expanded.statements,
            &program.namespaces,
            Some(&entry),
            animatix::timeline::BuildOptions::default()
                .with_function_context(&program.function_context)
                .with_expanded(&expanded),
        );
        let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(errors.is_empty(), "article build errors: {errors:?}");
    }
}
