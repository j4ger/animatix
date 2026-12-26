//! Incremental chapter rendering and fast MP4 assembly.

mod cache;
mod verify;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use animatix::composition::{BuildTarget, Composition};
use animatix::renderer::text::transcript::SubtitleFormat;
use animatix::timeline::{AudioSegment, SubtitleTrack};
use animatix_render::encode::ffmpeg_sidecar::{self, FfmpegBinary};
use animatix_render::encode::{self, ExportSettings, VideoFrameRange};
use animatix_syntax::module::ModuleGraph;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::export_spec::resolve_video_spec;
use crate::build::{BuildOverrides, print_build_diagnostics, try_load_and_build_in};

/// Incremental chapter export request from `render video`.
pub struct IncrementalOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub scene: Option<String>,
    pub no_audio: bool,
    pub no_subtitles: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: u32,
    pub duration: Option<f64>,
    pub hold: f64,
    pub debug_bounds: bool,
    pub settings: ExportSettings,
    pub export_preset: Option<String>,
    pub overrides: BuildOverrides,
    pub cache_dir: Option<PathBuf>,
    pub dependencies: Vec<PathBuf>,
}

pub(super) struct ChapterPlan<'a> {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fps: u32,
    files: BTreeMap<PathBuf, String>,
    shared_source: String,
    scenes: BTreeMap<&'a str, SceneInput>,
    chapters: Vec<Chapter<'a>>,
    audio: Vec<AudioInput>,
}

pub(super) struct Chapter<'a> {
    pub(super) name: &'a str,
    pub(super) start_frame: u32,
    pub(super) end_frame: u32,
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
    source_offset_s: f64,
    duration_s: Option<f64>,
    volume: f32,
    looped: bool,
    playback_rate: f32,
    volume_envelope: Option<Vec<(f64, f32)>>,
    language: Option<String>,
}

impl From<AudioSegment> for AudioInput {
    fn from(segment: AudioSegment) -> Self {
        Self {
            source: segment.source,
            start_time_s: segment.start_time_s,
            source_offset_s: segment.source_offset_s,
            duration_s: segment.duration_s,
            volume: segment.volume,
            looped: segment.looped,
            playback_rate: segment.playback_rate,
            volume_envelope: segment.volume_envelope,
            language: segment.language,
        }
    }
}

/// Smart auto-incremental entrypoint: returns `Ok(false)` silently when the
/// request is ineligible (non-`.mp4`, `--scene`, stdin `-`, single-scene, fewer
/// than two scenes, or remote `http://`/`https://` asset URLs).
pub fn try_run_incremental(options: IncrementalOptions) -> Result<bool, String> {
    if options.output.extension().and_then(|ext| ext.to_str()) != Some("mp4") {
        return Ok(false);
    }
    if options.scene.is_some() || options.input == Path::new("-") {
        return Ok(false);
    }
    let (target, graph) = load(&options.input, &options.overrides)?;
    try_run_incremental_with_loaded(options, &target, &graph)
}

/// Auto-incremental entrypoint reusing an already-built `(BuildTarget, ModuleGraph)`.
pub fn try_run_incremental_with_loaded(
    options: IncrementalOptions,
    target: &BuildTarget,
    graph: &ModuleGraph,
) -> Result<bool, String> {
    if options.output.extension().and_then(|ext| ext.to_str()) != Some("mp4") {
        return Ok(false);
    }
    if options.scene.is_some() || options.input == Path::new("-") {
        return Ok(false);
    }
    let BuildTarget::MultiScene(composition) = target else {
        return Ok(false);
    };
    if composition.playback_order().len() < 2 {
        return Ok(false);
    }
    if has_remote_assets(target) {
        return Ok(false);
    }
    let ffmpeg = ffmpeg_sidecar::resolve_ffmpeg()?;
    run_with_loaded(&options, target, composition, graph, &ffmpeg)?;
    Ok(true)
}

/// Strict incremental entrypoint used by `--incremental=always` / bare `--incremental`.
pub fn run_incremental(options: IncrementalOptions) -> Result<(), String> {
    if options.output.extension().and_then(|ext| ext.to_str()) != Some("mp4") {
        return Err("render video --incremental requires an .mp4 output".into());
    }
    if options.scene.is_some() {
        return Err("render video --incremental exports every chapter; remove --scene".into());
    }
    let (target, graph) = load(&options.input, &options.overrides)?;
    run_incremental_with_loaded(options, &target, &graph)
}

/// Strict incremental entrypoint reusing an already-built `(BuildTarget, ModuleGraph)`.
pub fn run_incremental_with_loaded(
    options: IncrementalOptions,
    target: &BuildTarget,
    graph: &ModuleGraph,
) -> Result<(), String> {
    if options.output.extension().and_then(|ext| ext.to_str()) != Some("mp4") {
        return Err("render video --incremental requires an .mp4 output".into());
    }
    if options.scene.is_some() {
        return Err("render video --incremental exports every chapter; remove --scene".into());
    }
    let BuildTarget::MultiScene(composition) = target else {
        return Err("render video --incremental requires a multi-scene composition".into());
    };
    if composition.playback_order().len() < 2 {
        return Err("render video --incremental requires at least two scenes".into());
    }
    let ffmpeg = ffmpeg_sidecar::resolve_ffmpeg()?;
    run_with_loaded(&options, target, composition, graph, &ffmpeg)
}

fn has_remote_assets(target: &BuildTarget) -> bool {
    let is_remote = |s: &str| s.starts_with("http://") || s.starts_with("https://");
    let audio_remote = scheduled_audio(target).into_iter().any(|seg| is_remote(&seg.source));
    if audio_remote {
        return true;
    }
    match target {
        BuildTarget::SingleScene(timeline) => {
            timeline.asset_usage().any(|(path, _)| is_remote(path))
        },
        BuildTarget::MultiScene(comp) => comp
            .scenes
            .values()
            .any(|scene| scene.timeline.asset_usage().any(|(path, _)| is_remote(path))),
    }
}

fn active_audio_segments(target: &BuildTarget, duration_s: f64) -> Vec<AudioSegment> {
    scheduled_audio(target)
        .into_iter()
        .filter(|segment| segment.start_time_s < duration_s)
        .collect()
}

fn render_cached_audio(
    ffmpeg: &FfmpegBinary,
    cache_dir: &Path,
    inputs: &mut cache::InputDigests,
    render_settings: &serde_json::Value,
    duration_s: f64,
    audio_json: &[serde_json::Value],
    active_segments: &[AudioSegment],
) -> Result<Option<(PathBuf, usize)>, String> {
    if audio_json.is_empty() || active_segments.is_empty() {
        return Ok(None);
    }
    let expected_streams = encode::group_audio_tracks(active_segments).len();
    let key = cache::canonical_hash(&serde_json::json!({
        "render": render_settings,
        "duration": duration_s,
        "segments": audio_json,
    }));
    let entry = cache::CacheEntry::new(cache_dir.join(format!("audio-{key}.m4a")));
    let path = cache::export_cached(
        &entry,
        inputs,
        "composition audio",
        |staged| {
            encode::render_mixed_audio(active_segments, duration_s, staged, |warning| {
                tracing::warn!("{warning}");
            })
            .map_err(|err| err.to_string())
        },
        |path| verify::validate_audio(ffmpeg, path, expected_streams),
    )?;
    Ok(Some((path, expected_streams)))
}

fn run_with_loaded(
    options: &IncrementalOptions,
    target: &BuildTarget,
    composition: &Composition,
    graph: &ModuleGraph,
    ffmpeg: &FfmpegBinary,
) -> Result<(), String> {
    let (width, height, fps, settings) = resolve_video_spec(
        target,
        options.width,
        options.height,
        options.fps,
        options.settings,
        options.export_preset.as_deref(),
    )?;
    let duration_s = encode::export_duration_s(target.duration_s(), options.hold, options.duration);
    let ranges = encode::video_chapter_frame_ranges(composition, fps, duration_s)
        .map_err(|err| err.to_string())?;
    let sources = cache::SourceInputs::from_graph(graph)?;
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
    let active_audio = if options.no_audio {
        Vec::new()
    } else {
        active_audio_segments(target, duration_s)
    };
    let subtitle_tracks = if options.no_subtitles {
        Vec::new()
    } else {
        encode::window_subtitle_tracks(&target.subtitle_tracks(), 0.0..duration_s)
    };
    let plan = ChapterPlan {
        width,
        height,
        fps,
        files: sources.files,
        shared_source: format!("{:x}", sources.shared.finalize()),
        scenes,
        chapters,
        audio: active_audio.iter().cloned().map(AudioInput::from).collect(),
    };
    let raw_cache = options.cache_dir.clone().unwrap_or_else(cache::default_cache_dir);
    let cache_dir = std::path::absolute(&raw_cache)
        .map_err(|err| format!("cannot resolve the cache directory: {err}"))?;
    let output = std::path::absolute(&options.output)
        .map_err(|err| format!("cannot resolve {}: {err}", options.output.display()))?;
    cache::ensure_cache_dir(&cache_dir)?;
    cache::evict_lru(&cache_dir, cache::MAX_CACHE_BYTES);
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }

    let mut inputs = cache::InputDigests::default();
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
    let environment = cache::environment_snapshot();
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
        "defines": options.overrides.canonical_hash_value(),
    });
    let scene_keys = scene_keys(&plan, &mut inputs)?;
    let audio_json = plan
        .audio
        .iter()
        .map(|segment| {
            Ok(serde_json::json!({
                "source": segment.source,
                "start_time_s": segment.start_time_s,
                "source_offset_s": segment.source_offset_s,
                "duration_s": segment.duration_s,
                "volume": segment.volume,
                "looped": segment.looped,
                "playback_rate": segment.playback_rate,
                "volume_envelope": segment.volume_envelope,
                "language": segment.language,
                "sha256": inputs.digest_source(&segment.source)?,
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if inputs.paths().any(|path| path.as_path() == output) {
        return Err("the output path is also an input".into());
    }

    let options_for_render = encode::ExportOptions {
        settings,
        skip_audio: true,
        skip_subtitles: true,
        ..Default::default()
    };
    let debug_options = super::render::export_debug_options(options.debug_bounds);
    let mut parts = Vec::with_capacity(plan.chapters.len());
    for chapter in &plan.chapters {
        let frames = chapter.end_frame - chapter.start_frame;
        let key = chapter_key(&render_settings, &plan, chapter, &scene_keys);
        let entry = cache::CacheEntry::new(cache_dir.join(format!("chapter-{key}.mp4")));
        let path = cache::export_cached(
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
            |path| verify::validate_video(ffmpeg, path, &plan, frames, 0, 0, &[]),
        )?;
        parts.push(path);
    }

    let cached_audio = render_cached_audio(
        ffmpeg,
        &cache_dir,
        &mut inputs,
        &render_settings,
        duration_s,
        &audio_json,
        &active_audio,
    )?;
    assemble(
        ffmpeg,
        &cache_dir,
        &output,
        &plan,
        &parts,
        cached_audio.as_ref().map(|(p, c)| (p.as_path(), *c)),
        &subtitle_tracks,
        &mut inputs,
    )?;
    cache::evict_lru(&cache_dir, cache::MAX_CACHE_BYTES);
    tracing::info!("Wrote {}", output.display());
    Ok(())
}

pub fn run_audio(
    input: &Path,
    overrides: &BuildOverrides,
    duration: Option<f64>,
    output: &Path,
) -> Result<(), String> {
    let (target, _) = load(input, overrides)?;
    let duration =
        encode::export_duration_s(target.duration_s(), encode::DEFAULT_HOLD_SECONDS, duration);
    encode::render_mixed_audio(&scheduled_audio(&target), duration, output, |warning| {
        tracing::warn!("{warning}");
    })
    .map_err(|err| err.to_string())
}

fn load(input: &Path, overrides: &BuildOverrides) -> Result<(BuildTarget, ModuleGraph), String> {
    let mut graph = ModuleGraph::new();
    let (target, diagnostics) = try_load_and_build_in(&mut graph, input, overrides)?;
    print_build_diagnostics(&diagnostics);
    if diagnostics.iter().any(|diagnostic| diagnostic.is_error()) {
        return Err("The program contains build errors".into());
    }
    Ok((target, graph))
}

fn scheduled_audio(target: &BuildTarget) -> Vec<AudioSegment> {
    target.audio_segments()
}

fn scene_keys(
    plan: &ChapterPlan<'_>,
    inputs: &mut cache::InputDigests,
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
    cache::canonical_hash(&serde_json::json!({
        "render": render_settings,
        "shared_source": plan.shared_source,
        "samples": chapter.sampling,
        "frames": chapter.end_frame - chapter.start_frame,
        "scenes": scenes,
    }))
}

#[allow(clippy::too_many_arguments)]
fn assemble(
    ffmpeg: &FfmpegBinary,
    cache_dir: &Path,
    output: &Path,
    plan: &ChapterPlan<'_>,
    parts: &[PathBuf],
    audio: Option<(&Path, usize)>,
    subtitles: &[SubtitleTrack],
    inputs: &mut cache::InputDigests,
) -> Result<(), String> {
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
    let concat_file = tempfile::Builder::new()
        .prefix(".chapters-")
        .suffix(".ffconcat")
        .tempfile_in(cache_dir)
        .map_err(|err| {
            format!("cannot create concat manifest in {}: {err}", cache_dir.display())
        })?;
    std::fs::write(concat_file.path(), &text)
        .map_err(|err| format!("cannot write {}: {err}", concat_file.path().display()))?;

    let meta_dir = tempfile::tempdir()
        .map_err(|err| format!("cannot create temporary metadata dir: {err}"))?;
    let metadata = meta_dir.path().join("chapters.ffmeta");
    std::fs::write(&metadata, chapter_metadata(plan))
        .map_err(|err| format!("cannot write chapter metadata: {err}"))?;

    let mut staged_subs = Vec::with_capacity(subtitles.len());
    for (idx, track) in subtitles.iter().enumerate() {
        let sub_path = meta_dir.path().join(format!("sub_{idx}.srt"));
        std::fs::write(&sub_path, SubtitleFormat::Srt.encode(&track.cues))
            .map_err(|err| format!("cannot write {}: {err}", sub_path.display()))?;
        staged_subs.push((sub_path, track));
    }

    let parent = output.parent().unwrap_or(Path::new("."));
    let staging_dir = tempfile::Builder::new()
        .prefix(".animatix-assemble-")
        .tempdir_in(parent)
        .map_err(|err| format!("cannot create staging dir in {}: {err}", parent.display()))?;
    let staged = staging_dir.path().join("assembled.mp4");
    let expected_audio = audio.map_or(0, |(_, count)| count);
    let result = (|| {
        run_ffmpeg_with_metadata(
            ffmpeg,
            concat_file.path(),
            audio.map(|(p, _)| p),
            &staged_subs,
            &metadata,
            &staged,
        )?;
        let frames = plan.chapters.last().map_or(0, |chapter| chapter.end_frame);
        verify::validate_video(
            ffmpeg,
            &staged,
            plan,
            frames,
            expected_audio,
            staged_subs.len(),
            &plan.chapters,
        )?;
        inputs.verify()?;
        std::fs::rename(&staged, output)
            .map_err(|err| format!("cannot replace {}: {err}", output.display()))
    })();
    drop(staging_dir);
    result
}

fn run_ffmpeg_with_metadata(
    ffmpeg: &FfmpegBinary,
    concat: &Path,
    audio: Option<&Path>,
    subtitles: &[(PathBuf, &SubtitleTrack)],
    metadata: &Path,
    staged: &Path,
) -> Result<(), String> {
    let mut command = ffmpeg_sidecar::command_for(ffmpeg);
    command.args(["-hide_banner", "-loglevel", "warning", "-nostdin"]);
    command.args(["-f", "concat", "-safe", "1", "-i"]).arg(concat);
    if let Some(audio) = audio {
        command.arg("-i").arg(audio);
    }
    let sub_base_idx = 1 + usize::from(audio.is_some());
    for (sub_path, _) in subtitles {
        command.args(["-f", "srt", "-i"]).arg(sub_path);
    }
    command.arg("-f").arg("ffmetadata").arg("-i").arg(metadata);
    let meta_idx = sub_base_idx + subtitles.len();
    command.args(["-map_chapters", &meta_idx.to_string()]).args(["-map", "0:v:0"]);
    if audio.is_some() {
        command.args(["-map", "1:a"]);
    }
    for idx in 0..subtitles.len() {
        command.args(["-map", &format!("{}:s:0", sub_base_idx + idx)]);
    }
    command.args(["-c:v", "copy"]);
    if audio.is_some() {
        command.args(["-c:a", "copy"]);
    }
    if !subtitles.is_empty() {
        command.args(["-c:s", "mov_text"]);
        for (idx, (_, track)) in subtitles.iter().enumerate() {
            let iso = track
                .language
                .as_deref()
                .map(encode::normalize_iso639_2_language)
                .unwrap_or("und");
            let title = track.language.as_deref().unwrap_or(&track.label);
            command.args([&format!("-metadata:s:s:{idx}"), &format!("language={iso}")]);
            command.args([&format!("-metadata:s:s:{idx}"), &format!("title={title}")]);
            command.args([
                &format!("-metadata:s:s:{idx}"),
                &format!("handler_name={title}"),
            ]);
            let disp = if idx == 0 { "default" } else { "0" };
            command.args([&format!("-disposition:s:{idx}"), disp]);
        }
    }
    command.args(["-movflags", "+faststart"]).arg(staged);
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
    let entries: Vec<(&str, encode::VideoFrameRange)> = plan
        .chapters
        .iter()
        .map(|chapter| {
            (
                chapter.name,
                encode::VideoFrameRange::new(chapter.start_frame, chapter.end_frame),
            )
        })
        .collect();
    encode::chapter_metadata(&entries, plan.fps)
}

fn collect_scene_inputs<'a>(
    composition: &'a Composition,
    sources: &cache::SourceInputs,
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
            cache::hash_field(&mut sampling, blend.id.as_bytes());
            cache::hash_field(&mut sampling, format!("{:?}", blend.easing).as_bytes());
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
    cache::hash_field(hash, name.as_bytes());
    hash.update(((local * 1_000_000_000.0).round() as i64).to_le_bytes());
    hash.update(animatix::time::sample_tick_millis(local).to_le_bytes());
    scenes.insert(name);
    if let Some(dependencies) = carry.get(name) {
        scenes.extend(dependencies);
    }
}
