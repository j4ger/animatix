use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use animatix::composition::{BuildTarget, Composition};
use animatix::timeline::AudioSegment;
use animatix_render::encode::{self, ExportSettings, VideoFrameRange};
use animatix_syntax::ast::Stmt;
use animatix_syntax::module::ModuleGraph;
use animatix_syntax::token::LineIndex;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::render::effective_video_settings;
use crate::build::{print_build_diagnostics, try_load_and_build_in};
use crate::extensions::CliExtensions;

/// Incremental chapter export request from `render video --incremental`.
pub struct IncrementalOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub scene: Option<String>,
    pub no_audio: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: u32,
    pub duration: Option<f64>,
    pub hold: f64,
    pub debug_bounds: bool,
    pub settings: ExportSettings,
    pub export_preset: Option<String>,
    pub defines: Vec<(String, String)>,
    pub cache_dir: Option<PathBuf>,
    pub dependencies: Vec<PathBuf>,
}

struct ChapterPlan<'a> {
    width: u32,
    height: u32,
    fps: u32,
    duration_s: f64,
    files: BTreeMap<PathBuf, String>,
    shared_source: String,
    scenes: BTreeMap<&'a str, SceneInput>,
    chapters: Vec<Chapter<'a>>,
    audio: Vec<AudioInput>,
}

struct Chapter<'a> {
    name: &'a str,
    start_frame: u32,
    end_frame: u32,
    sampling: String,
    scenes: Vec<&'a str>,
}

#[derive(Serialize)]
struct SceneInput {
    source: String,
    assets: BTreeSet<String>,
}

#[derive(Serialize)]
struct AudioInput {
    source: String,
    start_time_s: f64,
    duration_s: Option<f64>,
    volume: f32,
    volume_envelope: Option<Vec<(f64, f32)>>,
}

impl From<AudioSegment> for AudioInput {
    fn from(segment: AudioSegment) -> Self {
        Self {
            source: segment.source,
            start_time_s: segment.start_time_s,
            duration_s: segment.duration_s,
            volume: segment.volume,
            volume_envelope: segment.volume_envelope,
        }
    }
}

pub fn run_incremental(
    options: IncrementalOptions,
    extensions: &CliExtensions,
) -> Result<(), String> {
    if options.output.extension().and_then(|ext| ext.to_str()) != Some("mp4") {
        return Err("render video --incremental requires an .mp4 output".into());
    }
    if options.scene.is_some() {
        return Err("render video --incremental exports every chapter; remove --scene".into());
    }
    let (target, graph) = load(&options.input, extensions, &options.defines)?;
    let BuildTarget::MultiScene(composition) = &target else {
        return Err("render video --incremental requires a multi-scene composition".into());
    };
    if composition.playback_order().len() < 2 {
        return Err("render video --incremental requires at least two scenes".into());
    }
    let (width, height, fps, settings) = effective_video_settings(
        &target,
        options.width,
        options.height,
        options.fps,
        options.settings.clone(),
        options.export_preset.as_deref(),
    )?;
    let duration_s = encode::export_duration_s(target.duration_s(), options.hold, options.duration);
    let ranges = encode::video_chapter_frame_ranges(composition, fps, duration_s)
        .map_err(|err| err.to_string())?;
    let sources = SourceInputs::from_graph(&graph)?;
    let scenes = collect_scene_inputs(composition, &sources, &options.input)?;
    let carry = carry_dependencies(composition);
    let chapters = ranges
        .into_iter()
        .filter(|(_, range)| range.start_frame() < range.end_frame())
        .map(|(name, range)| chapter(composition, fps, name, range, &carry))
        .collect::<Vec<_>>();
    if chapters.is_empty() {
        return Err("chapter plan contains no frames".into());
    }
    let plan = ChapterPlan {
        width,
        height,
        fps,
        duration_s,
        files: sources.files,
        shared_source: format!("{:x}", sources.shared.finalize()),
        scenes,
        chapters,
        audio: if options.no_audio {
            Vec::new()
        } else {
            scheduled_audio(&target)
                .into_iter()
                .filter(|segment| segment.start_time_s < duration_s)
                .map(AudioInput::from)
                .collect()
        },
    };
    let cache = std::path::absolute(options.cache_dir.clone().unwrap_or_else(|| {
        options.input.parent().unwrap_or(Path::new(".")).join(".animatix-chapters")
    }))
    .map_err(|err| format!("cannot resolve the cache directory: {err}"))?;
    let output = std::path::absolute(&options.output)
        .map_err(|err| format!("cannot resolve {}: {err}", options.output.display()))?;
    std::fs::create_dir_all(&cache)
        .map_err(|err| format!("cannot create cache {}: {err}", cache.display()))?;
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }

    let mut inputs = InputDigests::default();
    inputs.digest(&options.input)?;
    let executable = std::env::current_exe()
        .map_err(|err| format!("cannot locate the animatix executable: {err}"))?;
    let executable_hash = inputs.digest(&executable)?;
    for dependency in &options.dependencies {
        inputs.digest(dependency)?;
    }
    for (path, expected) in &plan.files {
        if &inputs.digest(path)? != expected {
            return Err(format!(
                "source changed while preparing the export: {}. Run again.",
                path.display()
            ));
        }
    }
    let environment = environment_snapshot();
    let extra = options
        .dependencies
        .iter()
        .map(|path| Ok((path.display().to_string(), inputs.digest(path)?)))
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let render_settings = serde_json::json!({
        "version": 1,
        "animatix": executable_hash,
        "environment": environment,
        "extra": extra,
        "width": width,
        "height": height,
        "fps": fps,
        "codec": settings.video_codec.to_string(),
        "preset": settings.h264_preset.as_str(),
        "threads": format!("{:?}", settings.max_render_threads),
        "debug_bounds": options.debug_bounds,
    });
    let scene_keys = scene_keys(&plan, &mut inputs)?;
    let audio_segments = plan
        .audio
        .iter()
        .map(|segment| {
            Ok(serde_json::json!({
                "source": segment.source,
                "start_time_s": segment.start_time_s,
                "duration_s": segment.duration_s,
                "volume": segment.volume,
                "volume_envelope": segment.volume_envelope,
                "sha256": inputs.digest_source(&segment.source)?,
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if inputs.paths().any(|path| path.as_path() == output) {
        return Err("the output path is also an input".into());
    }

    let options_for_render = encode::ExportOptions {
        settings: settings.clone(),
        skip_audio: true,
        ..Default::default()
    };
    let debug_options = super::render::export_debug_options(options.debug_bounds);
    let mut parts = Vec::with_capacity(plan.chapters.len());
    for chapter in &plan.chapters {
        let frames = chapter.end_frame - chapter.start_frame;
        let key = chapter_key(&render_settings, &plan, chapter, &scene_keys);
        let entry = CacheEntry::new(cache.join(format!("chapter-{key}.mp4")));
        let path = export_cached(
            &entry,
            &mut inputs,
            &format!("chapter {}", chapter.name),
            |staged| {
                encode::render_video_chapter_with_options(
                    composition,
                    chapter.name,
                    width,
                    height,
                    fps,
                    duration_s,
                    staged,
                    debug_options,
                    options_for_render,
                )
                .map_err(|err| err.to_string())
            },
            |path| validate_video(path, &plan, frames, false, &[]),
        )?;
        parts.push(path);
    }

    let audio_path = if audio_segments.is_empty() {
        None
    } else {
        let key = canonical_hash(&serde_json::json!({
            "render": render_settings,
            "duration": duration_s,
            "segments": audio_segments,
        }));
        let entry = CacheEntry::new(cache.join(format!("audio-{key}.m4a")));
        let segments = scheduled_audio(&target);
        Some(export_cached(
            &entry,
            &mut inputs,
            "composition audio",
            |staged| {
                encode::render_mixed_audio(&segments, duration_s, staged, |warning| {
                    tracing::warn!("{warning}");
                })
                .map_err(|err| err.to_string())
            },
            validate_audio,
        )?)
    };
    assemble(&cache, &output, &plan, &parts, audio_path.as_deref(), &mut inputs)?;
    tracing::info!("Wrote {}", output.display());
    Ok(())
}

pub fn run_audio(
    input: &Path,
    defines: &[(String, String)],
    duration: Option<f64>,
    output: &Path,
    extensions: &CliExtensions,
) -> Result<(), String> {
    let (target, _) = load(input, extensions, defines)?;
    let duration =
        encode::export_duration_s(target.duration_s(), encode::DEFAULT_HOLD_SECONDS, duration);
    encode::render_mixed_audio(&scheduled_audio(&target), f64::from(duration), output, |warning| {
        tracing::warn!("{warning}");
    })
    .map_err(|err| err.to_string())
}

fn load(
    input: &Path,
    extensions: &CliExtensions,
    defines: &[(String, String)],
) -> Result<(BuildTarget, ModuleGraph), String> {
    let mut graph = ModuleGraph::new();
    let (target, diagnostics) = try_load_and_build_in(&mut graph, input, extensions, defines)?;
    print_build_diagnostics(&diagnostics);
    if diagnostics.iter().any(|diagnostic| diagnostic.is_error()) {
        return Err("The program contains build errors".into());
    }
    Ok((target, graph))
}

fn scheduled_audio(target: &BuildTarget) -> Vec<AudioSegment> {
    match target {
        BuildTarget::SingleScene(timeline) => timeline.audio_segments().to_vec(),
        BuildTarget::MultiScene(composition) => composition.audio_segments(),
    }
}

fn scene_keys(
    plan: &ChapterPlan<'_>,
    inputs: &mut InputDigests,
) -> Result<BTreeMap<String, serde_json::Value>, String> {
    let mut keys = BTreeMap::new();
    let names = plan
        .chapters
        .iter()
        .flat_map(|chapter| chapter.scenes.iter().copied())
        .collect::<BTreeSet<_>>();
    for name in names {
        let scene = plan
            .scenes
            .get(name)
            .ok_or_else(|| format!("chapter plan is missing scene '{name}'"))?;
        let mut assets = BTreeMap::new();
        for asset in &scene.assets {
            assets.insert(asset.clone(), inputs.digest_source(asset)?);
        }
        keys.insert(name.to_string(), serde_json::json!([scene.source, assets]));
    }
    Ok(keys)
}

fn chapter_key(
    render_settings: &serde_json::Value,
    plan: &ChapterPlan<'_>,
    chapter: &Chapter<'_>,
    scene_keys: &BTreeMap<String, serde_json::Value>,
) -> String {
    let scenes = chapter
        .scenes
        .iter()
        .map(|name| (name.to_string(), scene_keys[*name].clone()))
        .collect::<BTreeMap<_, _>>();
    canonical_hash(&serde_json::json!({
        "render": render_settings,
        "shared_source": plan.shared_source,
        "samples": chapter.sampling,
        "frames": chapter.end_frame - chapter.start_frame,
        "scenes": scenes,
    }))
}

/// Cached artifact plus its `.sha256` companion.
struct CacheEntry {
    path: PathBuf,
}

impl CacheEntry {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn checksum(&self) -> PathBuf {
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(".sha256");
        self.path.with_file_name(name)
    }

    fn valid(&self) -> bool {
        let Ok(expected) = std::fs::read_to_string(self.checksum()) else {
            return false;
        };
        let expected = expected.trim();
        match (self.path.metadata(), file_hash(&self.path)) {
            (Ok(meta), Ok(actual)) => meta.len() > 0 && actual == expected,
            _ => false,
        }
    }

    fn publish(&self, staged: &Path) -> Result<(), String> {
        let checksum = staged.with_file_name(format!(
            "{}.sha256",
            staged.file_name().unwrap_or_default().to_string_lossy()
        ));
        std::fs::write(&checksum, format!("{}\n", file_hash(staged)?))
            .map_err(|err| format!("cannot write {}: {err}", checksum.display()))?;
        std::fs::rename(staged, &self.path)
            .map_err(|err| format!("cannot publish {}: {err}", self.path.display()))?;
        std::fs::rename(&checksum, self.checksum())
            .map_err(|err| format!("cannot publish checksum: {err}"))
    }
}

fn export_cached(
    entry: &CacheEntry,
    inputs: &mut InputDigests,
    label: &str,
    render: impl FnOnce(&Path) -> Result<(), String>,
    validate: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<PathBuf, String> {
    if entry.valid() {
        println!("Reuse {label}");
        return Ok(entry.path.clone());
    }
    println!("Render {label}");
    let folder = entry
        .path
        .parent()
        .ok_or_else(|| "cache entry has no parent directory".to_string())?
        .join(format!(".render-{}", std::process::id()));
    std::fs::create_dir_all(&folder).map_err(|err| format!("cannot create staging dir: {err}"))?;
    let staged = folder.join(entry.path.file_name().unwrap_or_default());
    let result = (|| {
        inputs.verify()?;
        render(&staged)?;
        validate(&staged)?;
        inputs.verify()?;
        entry.publish(&staged)
    })();
    let _ = std::fs::remove_dir_all(&folder);
    result?;
    Ok(entry.path.clone())
}

#[derive(Default)]
struct InputDigests {
    files: BTreeMap<PathBuf, String>,
}

impl InputDigests {
    fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.files.keys()
    }

    fn digest(&mut self, path: &Path) -> Result<String, String> {
        let path = path
            .canonicalize()
            .map_err(|err| format!("cannot resolve {}: {err}", path.display()))?;
        if let Some(hash) = self.files.get(&path) {
            return Ok(hash.clone());
        }
        let hash = file_hash(&path)?;
        self.files.insert(path, hash.clone());
        Ok(hash)
    }

    fn digest_source(&mut self, source: &str) -> Result<String, String> {
        if source.starts_with("data:") {
            return Ok(canonical_hash(&serde_json::Value::String(source.to_string())));
        }
        if source.starts_with("http://") || source.starts_with("https://") {
            return Err(format!("chapter export needs a local file for {source}"));
        }
        self.digest(Path::new(source))
    }

    fn verify(&mut self) -> Result<(), String> {
        for (path, expected) in &self.files {
            if &file_hash(path)? != expected {
                return Err(format!(
                    "input changed during the export: {}. Run again.",
                    path.display()
                ));
            }
        }
        Ok(())
    }
}

fn file_hash(path: &Path) -> Result<String, String> {
    let bytes =
        std::fs::read(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

fn canonical_hash(value: &serde_json::Value) -> String {
    let encoded = serde_json::to_vec(value).unwrap_or_default();
    format!("{:x}", Sha256::digest(&encoded))
}

fn environment_snapshot() -> BTreeMap<String, String> {
    std::env::vars()
        .filter(|(name, _)| {
            name.starts_with("ANIMATIX_")
                || name.starts_with("WGPU_")
                || name.starts_with("VK_")
                || name.starts_with("FONTCONFIG_")
        })
        .collect()
}

fn assemble(
    cache: &Path,
    output: &Path,
    plan: &ChapterPlan<'_>,
    parts: &[PathBuf],
    audio: Option<&Path>,
    inputs: &mut InputDigests,
) -> Result<(), String> {
    let concat = cache.join(format!(".chapters-{}.ffconcat", std::process::id()));
    let mut text = String::from("ffconcat version 1.0\n");
    for (part, chapter) in parts.iter().zip(&plan.chapters) {
        let start = microseconds(chapter.start_frame, plan.fps);
        let end = microseconds(chapter.end_frame, plan.fps);
        let duration = end - start;
        text.push_str(&format!(
            "file {}\nduration {}.{:06}\n",
            part.file_name().unwrap_or_default().to_string_lossy(),
            duration / 1_000_000,
            duration % 1_000_000
        ));
    }
    std::fs::write(&concat, &text)
        .map_err(|err| format!("cannot write {}: {err}", concat.display()))?;

    let folder = output
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!(".assemble-{}", std::process::id()));
    std::fs::create_dir_all(&folder).map_err(|err| format!("cannot create staging dir: {err}"))?;
    let staged = folder.join("video.mp4");
    let metadata = folder.join("chapters.ffmeta");
    std::fs::write(&metadata, chapter_metadata(plan))
        .map_err(|err| format!("cannot write chapter metadata: {err}"))?;
    let result = (|| {
        run_ffmpeg_with_metadata(&concat, audio, &metadata, &staged)?;
        let frames = plan.chapters.last().map_or(0, |chapter| chapter.end_frame);
        validate_video(&staged, plan, frames, audio.is_some(), &plan.chapters)?;
        inputs.verify()?;
        std::fs::rename(&staged, output)
            .map_err(|err| format!("cannot replace {}: {err}", output.display()))
    })();
    let _ = std::fs::remove_file(&concat);
    let _ = std::fs::remove_dir_all(&folder);
    result
}

fn run_ffmpeg_with_metadata(
    concat: &Path,
    audio: Option<&Path>,
    metadata: &Path,
    staged: &Path,
) -> Result<(), String> {
    let mut command = Command::new(tool("ffmpeg")?);
    command.args(["-hide_banner", "-loglevel", "warning", "-nostdin"]);
    command.args(["-f", "concat", "-safe", "1", "-i"]).arg(concat);
    if let Some(audio) = audio {
        command.arg("-i").arg(audio);
    }
    command.arg("-f").arg("ffmetadata").arg("-i").arg(metadata);
    command
        .args(["-map_chapters", if audio.is_some() { "2" } else { "1" }])
        .args(["-map", "0:v:0"]);
    if audio.is_some() {
        command.args(["-map", "1:a:0"]);
    }
    command.args(["-c", "copy", "-movflags", "+faststart"]).arg(staged);
    let output = command.output().map_err(|err| format!("cannot run ffmpeg: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg chapter assembly failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn microseconds(frame: u32, fps: u32) -> u64 {
    (u64::from(frame) * 1_000_000 + u64::from(fps) / 2) / u64::from(fps.max(1))
}

fn chapter_metadata(plan: &ChapterPlan<'_>) -> String {
    let mut text = String::from(";FFMETADATA1\n");
    for chapter in &plan.chapters {
        let title = chapter
            .name
            .chars()
            .flat_map(|c| {
                if "\\=#;\n".contains(c) {
                    vec!['\\', c]
                } else {
                    vec![c]
                }
            })
            .collect::<String>();
        text.push_str(&format!(
            "[CHAPTER]\nTIMEBASE=1/{}\nSTART={}\nEND={}\ntitle={}\n",
            plan.fps, chapter.start_frame, chapter.end_frame, title
        ));
    }
    text
}

fn validate_audio(path: &Path) -> Result<(), String> {
    let media = probe(path)?;
    let streams = media["streams"].as_array().ok_or("ffprobe returned no stream list")?;
    let ok = streams.len() == 1
        && streams[0]["codec_type"] == "audio"
        && streams[0]["codec_name"] == "aac";
    if ok {
        Ok(())
    } else {
        Err(format!("expected a single AAC stream in {}", path.display()))
    }
}

fn validate_video(
    path: &Path,
    plan: &ChapterPlan<'_>,
    frames: u32,
    audio: bool,
    chapters: &[Chapter<'_>],
) -> Result<(), String> {
    let media = probe(path)?;
    let mut streams = media["streams"].as_array().ok_or("ffprobe returned no stream list")?.clone();
    if streams.last().is_some_and(|stream| {
        stream["codec_type"] == "data" && stream["codec_tag_string"] == "text"
    }) {
        streams.pop();
    }
    let expected = if audio {
        vec![("video", "h264"), ("audio", "aac")]
    } else {
        vec![("video", "h264")]
    };
    let actual = streams
        .iter()
        .map(|stream| {
            (
                stream["codec_type"].as_str().unwrap_or_default(),
                stream["codec_name"].as_str().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    if actual != expected {
        return Err(format!("unexpected streams in {}", path.display()));
    }
    let video = &streams[0];
    if video["width"].as_u64() != Some(u64::from(plan.width))
        || video["height"].as_u64() != Some(u64::from(plan.height))
    {
        return Err(format!("unexpected dimensions in {}", path.display()));
    }
    if let Some(count) = video["nb_frames"].as_str().and_then(|value| value.parse::<u32>().ok()) {
        if count != frames {
            return Err(format!("expected {frames} frames in {}, found {count}", path.display()));
        }
    }
    let actual_chapters = media["chapters"].as_array().cloned().unwrap_or_default();
    if actual_chapters.len() != chapters.len() {
        return Err(format!("unexpected chapter count in {}", path.display()));
    }
    for (expected, actual) in chapters.iter().zip(actual_chapters) {
        let title_ok = actual["tags"]["title"].as_str() == Some(expected.name);
        let scale = time_base(&actual)?;
        let start_ok = (actual["start"].as_f64().unwrap_or(f64::NAN) * scale
            - f64::from(expected.start_frame) / f64::from(plan.fps))
        .abs()
            <= 0.0011;
        let end_ok = (actual["end"].as_f64().unwrap_or(f64::NAN) * scale
            - f64::from(expected.end_frame) / f64::from(plan.fps))
        .abs()
            <= 0.0011;
        if !(title_ok && start_ok && end_ok) {
            return Err(format!("unexpected chapter metadata in {}", path.display()));
        }
    }
    Ok(())
}

fn time_base(chapter: &serde_json::Value) -> Result<f64, String> {
    let raw = chapter["time_base"].as_str().ok_or("chapter has no time_base")?;
    let (numerator, denominator) = raw.split_once('/').ok_or("invalid chapter time_base")?;
    let numerator = numerator.parse::<f64>().map_err(|_| "invalid chapter time_base")?;
    let denominator = denominator.parse::<f64>().map_err(|_| "invalid chapter time_base")?;
    Ok(numerator / denominator)
}

fn probe(path: &Path) -> Result<serde_json::Value, String> {
    let output = Command::new(tool("ffprobe")?)
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_chapters",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .map_err(|err| format!("cannot run ffprobe: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffprobe failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|err| format!("invalid ffprobe output: {err}"))
}

fn tool(name: &str) -> Result<PathBuf, String> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    for directory in std::env::split_paths(&path_var) {
        let candidate = directory.join(name);
        if candidate.is_file() {
            return candidate.canonicalize().map_err(|err| format!("cannot resolve {name}: {err}"));
        }
    }
    Err(format!("Executable not found: {name}"))
}

fn collect_scene_inputs<'a>(
    composition: &'a Composition,
    sources: &SourceInputs,
    entry: &Path,
) -> Result<BTreeMap<&'a str, SceneInput>, String> {
    let entry = entry.canonicalize().map_err(|err| err.to_string())?;
    composition
        .scenes
        .iter()
        .map(|(name, scene)| {
            let path = scene.source_path.as_ref().unwrap_or(&entry);
            let (line, column) =
                scene.source_span.map_or((0, 0), |span| (span.start_line, span.start_col));
            let source = sources
                .scenes
                .get(&(path.clone(), line, column))
                .ok_or_else(|| {
                    format!("Could not locate source for scene '{name}' in {}", path.display())
                })?
                .clone();
            let assets = scene.timeline.asset_usage().map(|(path, _)| path.clone()).collect();
            Ok((name.as_str(), SceneInput { source, assets }))
        })
        .collect()
}

fn carry_dependencies(composition: &Composition) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut dependencies = BTreeMap::new();
    let mut previous = BTreeSet::new();
    for name in composition.playback_order().iter().map(String::as_str) {
        previous.insert(name);
        dependencies.insert(name, previous.clone());
        if !composition.scenes[name].timeline.persistence_flags_iter().any(|(_, flag)| flag) {
            previous.clear();
        }
    }
    dependencies
}

fn chapter<'a>(
    composition: &'a Composition,
    fps: u32,
    name: &'a str,
    range: VideoFrameRange,
    carry: &BTreeMap<&'a str, BTreeSet<&'a str>>,
) -> Chapter<'a> {
    let mut sampling = Sha256::new();
    let mut scenes = BTreeSet::new();
    for frame in range.start_frame()..range.end_frame() {
        let (active, local, blend) =
            composition.evaluate(animatix::time::frame_seconds(frame, f64::from(fps)));
        if let Some(blend) = blend {
            sampling.update([1]);
            let from = composition.scenes[&blend.from_scene].name.as_str();
            let to = composition.scenes[&blend.to_scene].name.as_str();
            sample(&mut sampling, &mut scenes, carry, from, blend.from_local);
            sample(&mut sampling, &mut scenes, carry, to, blend.to_local);
            hash_field(&mut sampling, blend.id.as_bytes());
            hash_field(&mut sampling, format!("{:?}", blend.easing).as_bytes());
            sampling.update((blend.progress as f32).to_le_bytes());
        } else {
            sampling.update([0]);
            let active = composition.scenes[&active].name.as_str();
            sample(&mut sampling, &mut scenes, carry, active, local);
        }
    }
    Chapter {
        name,
        start_frame: range.start_frame(),
        end_frame: range.end_frame(),
        sampling: format!("{:x}", sampling.finalize()),
        scenes: scenes.into_iter().collect(),
    }
}

fn sample<'a>(
    hash: &mut Sha256,
    scenes: &mut BTreeSet<&'a str>,
    carry: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    name: &'a str,
    local: f64,
) {
    hash_field(hash, name.as_bytes());
    // Ignore sub-nanosecond cancellation error when an earlier chapter shifts
    // this scene by a whole frame. Fractional-frame shifts still change the hash.
    hash.update(((local * 1_000_000_000.0).round() as i64).to_le_bytes());
    // Keyframe lookup truncates to whole milliseconds. Preserve its boundary
    // choice even when two local times fall within the same rounded nanosecond.
    hash.update(animatix::time::sample_tick_millis(local).to_le_bytes());
    scenes.insert(name);
    if let Some(dependencies) = carry.get(name) {
        scenes.extend(dependencies);
    }
}

fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

struct SourceInputs {
    files: BTreeMap<PathBuf, String>,
    shared: Sha256,
    scenes: BTreeMap<(PathBuf, usize, usize), String>,
}

impl SourceInputs {
    fn from_graph(graph: &ModuleGraph) -> Result<Self, String> {
        let mut result = SourceInputs {
            files: BTreeMap::new(),
            shared: Sha256::new(),
            scenes: BTreeMap::new(),
        };
        for path in graph.loaded_paths().collect::<BTreeSet<_>>() {
            let text = std::fs::read_to_string(path)
                .map_err(|err| format!("Could not read {}: {err}", path.display()))?;
            let statements = graph
                .file_ast(path)
                .ok_or_else(|| format!("Missing AST for {}", path.display()))?;
            let path = path.to_path_buf();
            result.record_module(path, &text, statements)?;
        }
        Ok(result)
    }

    fn record_module(
        &mut self,
        path: PathBuf,
        text: &str,
        statements: &[Stmt],
    ) -> Result<(), String> {
        let lines = LineIndex::new(text);
        let mut sections = Vec::new();
        let mut has_nested_shared_definitions = false;
        for stmt in statements {
            if let Stmt::Scene {
                span: Some(span),
                body,
                ..
            } = stmt
            {
                let offset = lines.line_col_to_byte(span.start_line - 1, span.start_col - 1);
                if text.as_bytes().get(offset) != Some(&b'#') {
                    return Err(format!("Scene source changed while loading {}", path.display()));
                }
                sections.push((span.start_line, span.start_col, offset));
                animatix_syntax::walk::walk_stmts(body, &mut |item| {
                    if matches!(item, Stmt::Import { .. } | Stmt::ComponentDef(..)) {
                        has_nested_shared_definitions = true;
                    }
                });
            }
        }
        // A nested import or component can enter the module-wide definition scope.
        let shared_end = if has_nested_shared_definitions {
            text.len()
        } else {
            sections.first().map_or(text.len(), |(_, _, offset)| *offset)
        };
        hash_field(&mut self.shared, path.as_os_str().as_encoded_bytes());
        hash_field(&mut self.shared, &text.as_bytes()[..shared_end]);
        for (index, (line, column, start)) in sections.iter().copied().enumerate() {
            let end = sections.get(index + 1).map_or(text.len(), |(_, _, offset)| *offset);
            if end < start {
                return Err(format!("Scene source changed while loading {}", path.display()));
            }
            let mut hash = Sha256::new();
            hash_field(&mut hash, path.as_os_str().as_encoded_bytes());
            hash_field(&mut hash, &text.as_bytes()[start..end]);
            self.scenes
                .insert((path.clone(), line, column), format!("{:x}", hash.finalize()));
        }
        self.files.insert(path, format!("{:x}", Sha256::digest(text)));
        Ok(())
    }
}
