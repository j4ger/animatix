//! `animatix narration` command group: native chapter build, audition, retake,
//! voice listing, and transcript normalization.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use animatix::renderer::text::transcript::{SpeechTranscript, parse_transcript_auto};
use animatix_narration::{
    AlignerConfig, AuditionManifest, NarrationConfig, NarrationPipeline, ProgressCallback,
    ProgressEvent, ProviderConfig, read_chapter_manifest_with_defaults,
};
use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use serde::Deserialize;

mod scaffold;

pub use scaffold::scaffold_project;

/// CLI argument bundle for `animatix narration`.
#[derive(ClapArgs, Debug)]
pub struct NarrationArgs {
    #[command(subcommand)]
    pub command: NarrationCommand,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum CliProviderKind {
    /// Built-in Microsoft Edge Read Aloud WebSocket TTS (native word timestamps).
    Edge,
    /// OpenAI-compatible `/v1/audio/speech` HTTP endpoint.
    Openai,
    /// ElevenLabs `/v1/text-to-speech/{voice_id}/with-timestamps` HTTP endpoint.
    Elevenlabs,
    /// Local offline ONNX TTS (requires `local-onnx` feature).
    LocalOnnx,
    /// External executable following the stdin JSON protocol.
    Command,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum CliAlignerKind {
    /// No speech aligner.
    None,
    /// OpenAI-compatible `/v1/audio/transcriptions` (`timestamp_granularities[]=word`).
    WhisperApi,
    /// Local SenseVoice/Paraformer ONNX aligner (requires `local-onnx` feature).
    LocalOnnx,
    /// External command aligner.
    Command,
}

/// Shared provider & aligner overrides for native narration subcommands.
///
/// Detailed provider URLs, API keys, ONNX model dirs, and external command
/// executables are configured via cascading `animatix.toml` / `narration.toml`.
#[derive(ClapArgs, Debug, Default, Clone)]
pub struct ProviderCliArgs {
    /// Path to a `narration.toml` configuration file (overrides cascading discovery).
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// Override the TTS provider kind.
    #[arg(long, value_enum)]
    pub provider: Option<CliProviderKind>,
    /// Model ID override for HTTP TTS providers (`openai` or `elevenlabs`).
    #[arg(long)]
    pub model: Option<String>,
    /// Default voice override (sets `default_voice` and the active provider's voice field).
    #[arg(long)]
    pub voice: Option<String>,
    /// Override the speech aligner kind.
    #[arg(long, value_enum)]
    pub aligner: Option<CliAlignerKind>,
}

impl ProviderCliArgs {
    fn resolve_config(&self, anchor: Option<&Path>) -> Result<NarrationConfig, String> {
        let mut config = NarrationConfig::load_cascading(anchor, self.config.as_deref())
            .map_err(|error| format!("could not load narration configuration: {error}"))?;

        if let Some(kind) = self.provider {
            config.provider = match kind {
                CliProviderKind::Edge => ProviderConfig::Edge { voice: None },
                CliProviderKind::Openai => ProviderConfig::OpenAiCompat {
                    base_url: animatix_narration::DEFAULT_OPENAI_BASE_URL.into(),
                    api_key: "env:OPENAI_API_KEY".into(),
                    model: self
                        .model
                        .clone()
                        .unwrap_or_else(|| animatix_narration::DEFAULT_OPENAI_TTS_MODEL.into()),
                    voice: None,
                    response_format: None,
                },
                CliProviderKind::Elevenlabs => ProviderConfig::ElevenLabs {
                    api_key: "env:ELEVENLABS_API_KEY".into(),
                    model_id: self
                        .model
                        .clone()
                        .unwrap_or_else(|| animatix_narration::DEFAULT_ELEVENLABS_MODEL.into()),
                    base_url: None,
                    voice_id: None,
                },
                CliProviderKind::LocalOnnx => {
                    return Err(
                        "configure local-onnx provider model_dir in narration.toml".to_owned()
                    );
                },
                CliProviderKind::Command => {
                    return Err(
                        "configure command provider executable in narration.toml".to_owned()
                    );
                },
            };
        } else if let Some(model_override) = &self.model {
            match &mut config.provider {
                ProviderConfig::OpenAiCompat { model, .. } => *model = model_override.clone(),
                ProviderConfig::ElevenLabs { model_id, .. } => *model_id = model_override.clone(),
                ProviderConfig::Edge { .. }
                | ProviderConfig::LocalOnnx { .. }
                | ProviderConfig::Command { .. } => {},
            }
        }

        if let Some(voice_override) = &self.voice {
            config.default_voice = Some(voice_override.clone());
            match &mut config.provider {
                ProviderConfig::Edge { voice } | ProviderConfig::OpenAiCompat { voice, .. } => {
                    *voice = Some(voice_override.clone());
                },
                ProviderConfig::ElevenLabs { voice_id, .. } => {
                    *voice_id = Some(voice_override.clone());
                },
                ProviderConfig::LocalOnnx { .. } | ProviderConfig::Command { .. } => {},
            }
        }

        if let Some(kind) = self.aligner {
            config.aligner = match kind {
                CliAlignerKind::None => AlignerConfig::None,
                CliAlignerKind::WhisperApi => AlignerConfig::WhisperApi {
                    base_url: animatix_narration::DEFAULT_OPENAI_BASE_URL.into(),
                    api_key: "env:OPENAI_API_KEY".into(),
                    model: animatix_narration::DEFAULT_WHISPER_MODEL.into(),
                    language: None,
                },
                CliAlignerKind::LocalOnnx => {
                    return Err(
                        "configure local-onnx aligner model and tokens paths in narration.toml"
                            .to_owned(),
                    );
                },
                CliAlignerKind::Command => {
                    return Err("configure command aligner executable in narration.toml".to_owned());
                },
            };
        }

        Ok(config)
    }

    fn build_pipeline_with_config(
        &self,
        anchor: Option<&Path>,
    ) -> Result<(NarrationConfig, NarrationPipeline), String> {
        let config = self.resolve_config(anchor)?;
        let ffmpeg = resolve_ffmpeg_path();
        let pipeline =
            NarrationPipeline::from_config(&config, ffmpeg).map_err(|error| error.to_string())?;
        Ok((config, pipeline))
    }

    fn build_pipeline(&self, anchor: Option<&Path>) -> Result<NarrationPipeline, String> {
        self.build_pipeline_with_config(anchor).map(|(_, pipeline)| pipeline)
    }
}

fn resolve_ffmpeg_path() -> Option<PathBuf> {
    animatix_render::encode::ffmpeg_sidecar::resolve_ffmpeg()
        .ok()
        .map(|bin| bin.path)
}

#[derive(Subcommand, Debug)]
pub enum NarrationCommand {
    /// Build narrated chapter(s) (.wav + .speech.json) from a manifest JSON, `chapters/`, or project root.
    Build {
        /// Chapter manifest JSON file, `chapters/` directory, or project directory.
        #[arg(default_value = ".")]
        input: PathBuf,
        /// Output prefix for a single manifest (defaults to sibling `<dir>/<stem>`).
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[command(flatten)]
        provider: ProviderCliArgs,
    },
    /// Audition one sentence across multiple `VOICE` or `VOICE@RATE` candidates.
    Audition {
        /// Path to the chapter manifest JSON file.
        manifest: PathBuf,
        /// Sentence ID in the manifest to audition.
        #[arg(long)]
        sentence: String,
        /// Directory to create for candidate WAVs, `comparison.wav`, and `audition.json`.
        #[arg(short, long)]
        output: PathBuf,
        /// Overwrite an existing audition output directory after synthesis succeeds.
        #[arg(long)]
        force: bool,
        /// Candidate specifications (`VOICE` or `VOICE@RATE`, e.g. `alloy@-5%`).
        #[arg(required = true)]
        candidates: Vec<String>,
        #[command(flatten)]
        provider: ProviderCliArgs,
    },
    /// Retake one sentence in an existing chapter and report affected marker deltas.
    Retake {
        /// Path to the chapter manifest JSON file.
        manifest: PathBuf,
        /// Sentence ID in the manifest to retake.
        #[arg(long)]
        sentence: String,
        /// Existing chapter output prefix (defaults to sibling `<dir>/<stem>`).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Reuse a verified candidate from an earlier `audition` output directory.
        #[arg(long)]
        from_audition: Option<PathBuf>,
        /// 1-based candidate index inside `--from-audition` (default: 1).
        #[arg(long, default_value_t = 1)]
        candidate: usize,
        /// Update the sentence's `voice` and `rate` in the chapter manifest when applying `--from-audition`.
        #[arg(long, requires = "from_audition")]
        update_manifest: bool,
        #[command(flatten)]
        provider: ProviderCliArgs,
    },
    /// List available voices from the active TTS provider.
    Voices {
        /// Optional case-insensitive substring filter (e.g. `en-US`, `zh-CN`, `Neural`).
        #[arg(long)]
        filter: Option<String>,
        #[command(flatten)]
        provider: ProviderCliArgs,
    },
    /// Normalize transcript output from an external recognizer and apply optional corrections.
    Normalize {
        /// Whisper JSON, speech JSON, SRT, or WebVTT.
        input: PathBuf,
        /// JSON document with corrections by segment ID and word index.
        #[arg(long)]
        edits: Option<PathBuf>,
        /// Destination .speech.json file (defaults to sibling `<stem>.speech.json`).
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

pub fn run(args: NarrationArgs) -> Result<(), String> {
    match args.command {
        NarrationCommand::Build {
            input,
            output,
            provider,
        } => build(&input, output.as_deref(), &provider),
        NarrationCommand::Audition {
            manifest,
            sentence,
            output,
            force,
            candidates,
            provider,
        } => audition(&manifest, &sentence, &output, force, &candidates, &provider),
        NarrationCommand::Retake {
            manifest,
            sentence,
            output,
            from_audition,
            candidate,
            update_manifest,
            provider,
        } => {
            let resolved_output = output.unwrap_or_else(|| derive_manifest_prefix(&manifest));
            retake(
                &manifest,
                &sentence,
                &resolved_output,
                from_audition.as_deref(),
                candidate,
                update_manifest,
                &provider,
            )
        },
        NarrationCommand::Voices { filter, provider } => voices(filter.as_deref(), &provider),
        NarrationCommand::Normalize {
            input,
            edits,
            output,
        } => {
            let resolved_output = output.unwrap_or_else(|| default_normalize_output(&input));
            normalize(&input, edits.as_deref(), &resolved_output)
        },
    }
}

fn derive_manifest_prefix(manifest: &Path) -> PathBuf {
    let stem = manifest.file_stem().and_then(|s| s.to_str()).unwrap_or("chapter");
    manifest.with_file_name(stem)
}

fn default_normalize_output(input: &Path) -> PathBuf {
    let already_speech_json = input
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".speech.json"));
    if already_speech_json {
        input.to_path_buf()
    } else {
        crate::io_paths::derive_sibling_output(input, ".speech.json")
    }
}

fn is_chapter_manifest_json(path: &Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !file_name.ends_with(".json") || file_name.ends_with(".speech.json") {
        return false;
    }
    !matches!(file_name, "audition.json" | "receipt.json" | "manifest.json")
}

fn resolve_chapter_manifests(input: &Path) -> Result<Vec<PathBuf>, String> {
    if input.is_file() {
        return Ok(vec![input.to_path_buf()]);
    }
    if !input.is_dir() {
        return Err(format!("narration input '{}' does not exist", input.display()));
    }

    let search_dir = {
        let nested = input.join("chapters");
        if nested.is_dir() {
            nested
        } else {
            input.to_path_buf()
        }
    };

    let entries = std::fs::read_dir(&search_dir)
        .map_err(|error| format!("could not read {}: {error}", search_dir.display()))?;
    let mut manifests = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_chapter_manifest_json(&path) {
            manifests.push(path);
        }
    }
    manifests.sort();
    if manifests.is_empty() {
        return Err(format!("no chapter manifest JSON files found in '{}'", search_dir.display()));
    }
    Ok(manifests)
}

fn stderr_progress() -> Box<ProgressCallback> {
    Box::new(|event| match event {
        ProgressEvent::ReusingCached {
            index,
            total,
            sentence_id,
        } => {
            if !crate::io_paths::is_quiet() {
                eprintln!("[{}/{}] reusing cached take '{sentence_id}'", index + 1, total);
            }
        },
        ProgressEvent::Synthesizing {
            index,
            total,
            sentence_id,
        } => {
            if !crate::io_paths::is_quiet() {
                eprintln!("[{}/{}] synthesizing '{sentence_id}'...", index + 1, total);
            }
        },
        ProgressEvent::Aligning { sentence_id } => {
            if !crate::io_paths::is_quiet() {
                eprintln!("aligning '{sentence_id}'...");
            }
        },
        ProgressEvent::Assembling => {
            if !crate::io_paths::is_quiet() {
                eprintln!("assembling chapter audio and transcript...");
            }
        },
    })
}

fn build(input: &Path, output: Option<&Path>, provider: &ProviderCliArgs) -> Result<(), String> {
    let manifests = resolve_chapter_manifests(input)?;
    if output.is_some() && manifests.len() > 1 {
        return Err(format!(
            "--output can only be used when building a single chapter manifest (found {} in '{}')",
            manifests.len(),
            input.display()
        ));
    }

    let (config, pipeline) = provider.build_pipeline_with_config(Some(input))?;
    let cancel = AtomicBool::new(false);
    let progress = stderr_progress();

    let mut summaries = Vec::with_capacity(manifests.len());
    for manifest in &manifests {
        let prefix = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| derive_manifest_prefix(manifest));
        let sentences = read_chapter_manifest_with_defaults(
            manifest,
            false,
            config.effective_default_voice(),
            Some(config.default_rate.as_str()),
        )
        .map_err(|error| error.to_string())?;
        let result = pipeline
            .build_chapter(&sentences, &prefix, &cancel, Some(progress.as_ref()))
            .map_err(|error| error.to_string())?;
        summaries.push(serde_json::json!({
            "manifest": manifest,
            "wav": result.wav,
            "transcript": result.transcript_path,
            "duration": result.transcript.duration,
            "synthesized": result.synthesized,
            "reused": result.reused,
        }));
    }

    let payload = if summaries.len() == 1 {
        summaries.pop().expect("single summary")
    } else {
        serde_json::Value::Array(summaries)
    };
    println!("{}", serde_json::to_string_pretty(&payload).map_err(|error| error.to_string())?);
    Ok(())
}

fn audition(
    manifest: &Path,
    sentence: &str,
    output: &Path,
    force: bool,
    candidates: &[String],
    provider: &ProviderCliArgs,
) -> Result<(), String> {
    let (config, pipeline) = provider.build_pipeline_with_config(Some(manifest))?;
    let sentences = read_chapter_manifest_with_defaults(
        manifest,
        false,
        config.effective_default_voice(),
        Some(config.default_rate.as_str()),
    )
    .map_err(|error| error.to_string())?;
    let cancel = AtomicBool::new(false);
    let progress = stderr_progress();
    let result = pipeline
        .audition_with_overwrite(
            &sentences,
            sentence,
            candidates,
            output,
            force,
            &cancel,
            Some(progress.as_ref()),
        )
        .map_err(|error| error.to_string())?;
    let summary = serde_json::json!({
        "output_dir": result.output_dir,
        "comparison_wav": result.comparison_wav,
        "candidates": result.entries.len(),
    });
    println!("{}", serde_json::to_string_pretty(&summary).map_err(|error| error.to_string())?);
    Ok(())
}

fn update_manifest_sentence_voice_rate(
    manifest_path: &Path,
    sentence_id: &str,
    audition_dir: &Path,
    candidate_index: usize,
) -> Result<(), String> {
    let audition_bytes = std::fs::read(audition_dir.join("audition.json"))
        .map_err(|error| format!("failed reading audition manifest: {error}"))?;
    let audition: AuditionManifest = serde_json::from_slice(&audition_bytes)
        .map_err(|error| format!("invalid audition manifest: {error}"))?;
    let entry = candidate_index
        .checked_sub(1)
        .and_then(|idx| audition.candidates.get(idx))
        .ok_or_else(|| format!("audition candidate {candidate_index} not found"))?;

    let raw = std::fs::read_to_string(manifest_path)
        .map_err(|error| format!("failed reading chapter manifest: {error}"))?;
    let mut doc: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|error| format!("invalid chapter manifest JSON: {error}"))?;
    let sentences = doc
        .get_mut("sentences")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| "chapter manifest missing 'sentences' array".to_owned())?;
    let target = sentences
        .iter_mut()
        .find(|item| item.get("id").and_then(|v| v.as_str()) == Some(sentence_id))
        .and_then(|item| item.as_object_mut())
        .ok_or_else(|| format!("sentence '{sentence_id}' not found in chapter manifest"))?;
    target.insert("voice".into(), serde_json::Value::String(entry.voice.clone()));
    target.insert("rate".into(), serde_json::Value::String(entry.rate.clone()));

    let encoded = serde_json::to_string_pretty(&doc)
        .map_err(|error| format!("failed encoding chapter manifest: {error}"))?;
    std::fs::write(manifest_path, format!("{encoded}\n"))
        .map_err(|error| format!("failed writing chapter manifest: {error}"))?;
    Ok(())
}

fn retake(
    manifest: &Path,
    sentence: &str,
    output: &Path,
    from_audition: Option<&Path>,
    candidate: usize,
    update_manifest: bool,
    provider: &ProviderCliArgs,
) -> Result<(), String> {
    let (config, pipeline) = provider.build_pipeline_with_config(Some(manifest))?;
    let sentences = read_chapter_manifest_with_defaults(
        manifest,
        false,
        config.effective_default_voice(),
        Some(config.default_rate.as_str()),
    )
    .map_err(|error| error.to_string())?;
    let cancel = AtomicBool::new(false);
    let progress = stderr_progress();
    let audition_ref = from_audition.map(|dir| (dir, candidate));
    let result = pipeline
        .retake(&sentences, sentence, output, audition_ref, &cancel, Some(progress.as_ref()))
        .map_err(|error| error.to_string())?;
    if update_manifest && let Some(audition_dir) = from_audition {
        update_manifest_sentence_voice_rate(manifest, sentence, audition_dir, candidate)?;
    }
    let summary = serde_json::json!({
        "sentence": result.sentence_id,
        "wav": result.wav,
        "transcript": result.transcript_path,
        "synthesized": result.synthesized,
        "reused": result.reused,
        "audition_applied": result.audition_applied,
        "affected_markers": result.affected_markers,
    });
    println!("{}", serde_json::to_string_pretty(&summary).map_err(|error| error.to_string())?);
    Ok(())
}

fn voices(filter: Option<&str>, provider: &ProviderCliArgs) -> Result<(), String> {
    let pipeline = provider.build_pipeline(None)?;
    let needle = filter.map(|s| s.to_lowercase());
    let mut listed = pipeline.list_voices().map_err(|error| error.to_string())?;
    if let Some(needle) = &needle {
        listed.retain(|voice| {
            voice.id.to_lowercase().contains(needle)
                || voice.name.to_lowercase().contains(needle)
                || voice.locale.as_deref().is_some_and(|l| l.to_lowercase().contains(needle))
        });
    }
    if listed.is_empty() {
        match filter {
            Some(f) => eprintln!(
                "no voices matched filter '{f}' for provider '{}'",
                pipeline.provider().id()
            ),
            None => eprintln!("no voices listed by provider '{}'", pipeline.provider().id()),
        }
        return Ok(());
    }
    for voice in &listed {
        let locale = voice.locale.as_deref().unwrap_or("-");
        println!("{}\t{}\t{}", voice.id, locale, voice.name);
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SegmentEdit {
    id: u32,
    text: Option<String>,
    start_s: Option<f64>,
    end_s: Option<f64>,
    #[serde(default)]
    words: Vec<WordEdit>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WordEdit {
    index: usize,
    word: Option<String>,
    start_s: Option<f64>,
    end_s: Option<f64>,
}

fn normalize(input: &Path, edits: Option<&Path>, output: &Path) -> Result<(), String> {
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))
    };
    let mut transcript = parse_transcript_auto(&read(input)?).map_err(|error| error.to_string())?;
    if let Some(path) = edits {
        let edits = serde_json::from_str::<Vec<SegmentEdit>>(&read(path)?)
            .map_err(|error| format!("invalid transcript edits: {error}"))?;
        apply_edits(&mut transcript, edits)?;
    }
    let mut json = serde_json::to_string_pretty(&transcript).map_err(|error| error.to_string())?;
    json.push('\n');
    std::fs::write(output, json)
        .map_err(|error| format!("could not write {}: {error}", output.display()))
}

fn apply_edits(transcript: &mut SpeechTranscript, edits: Vec<SegmentEdit>) -> Result<(), String> {
    for edit in edits {
        let mut matching = transcript.segments.iter_mut().filter(|segment| segment.id == edit.id);
        let segment = matching.next().ok_or_else(|| format!("unknown segment ID {}", edit.id))?;
        if matching.next().is_some() {
            return Err(format!("segment ID {} is ambiguous", edit.id));
        }
        segment.start_s = edit.start_s.unwrap_or(segment.start_s);
        segment.end_s = edit.end_s.unwrap_or(segment.end_s);
        if segment.start_s < 0.0 || segment.end_s <= segment.start_s {
            return Err(format!("segment {} needs a positive interval", edit.id));
        }
        if edit.text.is_none() && edit.words.iter().any(|word| word.word.is_some()) {
            return Err(format!(
                "supply the corrected segment text when changing words in segment {}",
                edit.id
            ));
        }
        if let Some(text) = edit.text {
            segment.text = text;
        }
        for edit in edit.words {
            let index = edit.index;
            let word = segment
                .words
                .get_mut(index)
                .ok_or_else(|| format!("segment {} has no word at index {index}", segment.id))?;
            if let Some(text) = edit.word {
                word.word = text;
            }
            word.start_s = edit.start_s.unwrap_or(word.start_s);
            word.end_s = edit.end_s.unwrap_or(word.end_s);
            if word.start_s < segment.start_s
                || word.end_s > segment.end_s
                || word.end_s <= word.start_s
            {
                return Err(format!(
                    "word {index} in segment {} needs a positive interval within the segment",
                    segment.id
                ));
            }
        }
        if !segment.words.windows(2).all(|words| words[0].start_s <= words[1].start_s) {
            return Err(format!("corrected words in segment {} must be in time order", segment.id));
        }
        transcript.duration = transcript.duration.max(segment.end_s);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_cli_args_override_config() {
        let args = ProviderCliArgs {
            provider: Some(CliProviderKind::Openai),
            model: Some("kokoro".into()),
            voice: Some("nova".into()),
            aligner: Some(CliAlignerKind::WhisperApi),
            ..Default::default()
        };
        let config = args.resolve_config(None).expect("resolve config");
        assert_eq!(config.default_voice.as_deref(), Some("nova"));
        assert!(matches!(
            config.provider,
            ProviderConfig::OpenAiCompat {
                ref model,
                ref voice,
                ..
            } if model == "kokoro" && voice.as_deref() == Some("nova")
        ));
        assert!(matches!(config.aligner, AlignerConfig::WhisperApi { .. }));
    }

    #[test]
    fn provider_cli_args_require_toml_for_command_and_onnx() {
        for kind in [CliProviderKind::Command, CliProviderKind::LocalOnnx] {
            let args = ProviderCliArgs {
                provider: Some(kind),
                ..Default::default()
            };
            let err = args.resolve_config(None).unwrap_err();
            assert!(err.contains("narration.toml"), "unexpected error: {err}");
        }
    }

    #[test]
    fn chapter_manifest_filter_excludes_sidecar_json_files() {
        assert!(is_chapter_manifest_json(Path::new("intro.json")));
        assert!(is_chapter_manifest_json(Path::new("chapters/01_hook.json")));
        assert!(!is_chapter_manifest_json(Path::new("intro.speech.json")));
        assert!(!is_chapter_manifest_json(Path::new("audition.json")));
        assert!(!is_chapter_manifest_json(Path::new("receipt.json")));
        assert!(!is_chapter_manifest_json(Path::new("manifest.json")));
        assert!(!is_chapter_manifest_json(Path::new("intro.wav")));
    }

    #[test]
    fn default_normalize_output_avoids_doubling_speech_json_suffix() {
        assert_eq!(
            default_normalize_output(Path::new("chapters/01.speech.json")),
            PathBuf::from("chapters/01.speech.json")
        );
        assert_eq!(
            default_normalize_output(Path::new("chapters/01.srt")),
            PathBuf::from("chapters/01.speech.json")
        );
        assert_eq!(
            default_normalize_output(Path::new("chapters/whisper.json")),
            PathBuf::from("chapters/whisper.speech.json")
        );
    }
}
