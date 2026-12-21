//! `animatix narration` command group: native chapter build, audition, retake,
//! voice listing, transcript normalization, subtitle export, and (with the
//! `video` feature) mixed audio export.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use animatix::renderer::text::transcript::{
    SpeechTranscript, SubtitleFormat, parse_transcript_auto,
};
use animatix_narration::{
    AlignerConfig, AuditionManifest, NarrationConfig, NarrationPipeline, ProgressCallback,
    ProgressEvent, ProviderConfig, read_chapter_manifest_with_defaults,
};
use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use serde::Deserialize;

mod scaffold;

use crate::build::SetArgs;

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
#[derive(ClapArgs, Debug, Default, Clone)]
pub struct ProviderCliArgs {
    /// Path to a `narration.toml` configuration file (defaults to user config dir).
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// Override the TTS provider kind.
    #[arg(long, value_enum)]
    pub provider: Option<CliProviderKind>,
    /// Base URL for `openai` or `elevenlabs` providers.
    #[arg(long)]
    pub base_url: Option<String>,
    /// API key or `env:VAR_NAME` reference for HTTP providers.
    #[arg(long)]
    pub api_key: Option<String>,
    /// Model ID for `openai` or `elevenlabs` providers.
    #[arg(long)]
    pub model: Option<String>,
    /// ONNX model directory (for `--provider local-onnx`).
    #[arg(long)]
    pub onnx_model_dir: Option<PathBuf>,
    /// External provider executable (for `--provider command`).
    #[arg(long)]
    pub provider_command: Option<String>,
    /// Additional arguments passed to `--provider-command` (repeatable).
    #[arg(long = "provider-arg")]
    pub provider_args: Vec<String>,
    /// Cache revision tag for `--provider command`.
    #[arg(long)]
    pub provider_revision: Option<String>,
    /// Override the speech aligner kind.
    #[arg(long, value_enum)]
    pub aligner: Option<CliAlignerKind>,
    /// Base URL for `--aligner whisper-api`.
    #[arg(long)]
    pub aligner_base_url: Option<String>,
    /// API key or `env:VAR_NAME` for `--aligner whisper-api`.
    #[arg(long)]
    pub aligner_api_key: Option<String>,
    /// Model ID for `--aligner whisper-api`.
    #[arg(long)]
    pub aligner_model: Option<String>,
    /// Language hint for speech aligners (e.g. `en`, `zh`, `auto`).
    #[arg(long)]
    pub aligner_language: Option<String>,
    /// External aligner executable (for `--aligner command`).
    #[arg(long)]
    pub aligner_command: Option<String>,
    /// Additional arguments passed to `--aligner-command` (repeatable).
    #[arg(long = "aligner-arg")]
    pub aligner_args: Vec<String>,
    /// Lexicon JSON file for spelling normalization during alignment.
    #[arg(long)]
    pub lexicon: Option<PathBuf>,
    /// Optional explicit path to the `ffmpeg` executable for compressed audio decoding.
    #[arg(long)]
    pub ffmpeg: Option<PathBuf>,
}

impl ProviderCliArgs {
    fn resolve_config(&self) -> Result<NarrationConfig, String> {
        let mut config = match self.config.as_deref() {
            Some(path) => NarrationConfig::load_from(path)
                .map_err(|error| format!("could not load {}: {error}", path.display()))?,
            None => NarrationConfig::load_default()
                .map_err(|error| format!("could not load default narration.toml: {error}"))?,
        };

        let effective_provider = self
            .provider
            .or_else(|| self.provider_command.is_some().then_some(CliProviderKind::Command));
        if let Some(kind) = effective_provider {
            config.provider = match kind {
                CliProviderKind::Edge => ProviderConfig::Edge { voice: None },
                CliProviderKind::Openai => ProviderConfig::OpenAiCompat {
                    base_url: self
                        .base_url
                        .clone()
                        .unwrap_or_else(|| animatix_narration::DEFAULT_OPENAI_BASE_URL.into()),
                    api_key: self.api_key.clone().unwrap_or_else(|| "env:OPENAI_API_KEY".into()),
                    model: self
                        .model
                        .clone()
                        .unwrap_or_else(|| animatix_narration::DEFAULT_OPENAI_TTS_MODEL.into()),
                    voice: None,
                    response_format: None,
                },
                CliProviderKind::Elevenlabs => ProviderConfig::ElevenLabs {
                    api_key: self
                        .api_key
                        .clone()
                        .unwrap_or_else(|| "env:ELEVENLABS_API_KEY".into()),
                    model_id: self
                        .model
                        .clone()
                        .unwrap_or_else(|| animatix_narration::DEFAULT_ELEVENLABS_MODEL.into()),
                    base_url: self.base_url.clone(),
                    voice_id: None,
                },
                CliProviderKind::LocalOnnx => ProviderConfig::LocalOnnx {
                    model_dir: self.onnx_model_dir.clone().ok_or_else(|| {
                        "--onnx-model-dir is required with --provider local-onnx".to_owned()
                    })?,
                    tokens: None,
                    speaker_id: None,
                    threads: 4,
                },
                CliProviderKind::Command => ProviderConfig::Command {
                    executable: self.provider_command.clone().ok_or_else(|| {
                        "--provider-command is required with --provider command".to_owned()
                    })?,
                    args: self.provider_args.clone(),
                    revision: self.provider_revision.clone().unwrap_or_default(),
                    working_dir: None,
                },
            };
        } else {
            // Apply field-level overrides onto whichever provider is already configured.
            match &mut config.provider {
                ProviderConfig::OpenAiCompat {
                    base_url,
                    api_key,
                    model,
                    ..
                } => {
                    if let Some(v) = &self.base_url {
                        *base_url = v.clone();
                    }
                    if let Some(v) = &self.api_key {
                        *api_key = v.clone();
                    }
                    if let Some(v) = &self.model {
                        *model = v.clone();
                    }
                },
                ProviderConfig::ElevenLabs {
                    api_key,
                    model_id,
                    base_url,
                    ..
                } => {
                    if let Some(v) = &self.base_url {
                        *base_url = Some(v.clone());
                    }
                    if let Some(v) = &self.api_key {
                        *api_key = v.clone();
                    }
                    if let Some(v) = &self.model {
                        *model_id = v.clone();
                    }
                },
                ProviderConfig::Command {
                    executable,
                    args,
                    revision,
                    ..
                } => {
                    if let Some(v) = &self.provider_command {
                        *executable = v.clone();
                    }
                    if !self.provider_args.is_empty() {
                        *args = self.provider_args.clone();
                    }
                    if let Some(v) = &self.provider_revision {
                        *revision = v.clone();
                    }
                },
                ProviderConfig::Edge { .. } | ProviderConfig::LocalOnnx { .. } => {},
            }
        }

        let effective_aligner = self
            .aligner
            .or_else(|| self.aligner_command.is_some().then_some(CliAlignerKind::Command));
        if let Some(kind) = effective_aligner {
            config.aligner = match kind {
                CliAlignerKind::None => AlignerConfig::None,
                CliAlignerKind::WhisperApi => AlignerConfig::WhisperApi {
                    base_url: self
                        .aligner_base_url
                        .clone()
                        .unwrap_or_else(|| animatix_narration::DEFAULT_OPENAI_BASE_URL.into()),
                    api_key: self
                        .aligner_api_key
                        .clone()
                        .unwrap_or_else(|| "env:OPENAI_API_KEY".into()),
                    model: self
                        .aligner_model
                        .clone()
                        .unwrap_or_else(|| animatix_narration::DEFAULT_WHISPER_MODEL.into()),
                    language: self.aligner_language.clone(),
                },
                CliAlignerKind::LocalOnnx => {
                    return Err(
                        "configure local-onnx aligner model and tokens paths in narration.toml"
                            .to_owned(),
                    );
                },
                CliAlignerKind::Command => AlignerConfig::Command {
                    executable: self.aligner_command.clone().ok_or_else(|| {
                        "--aligner-command is required with --aligner command".to_owned()
                    })?,
                    args: self.aligner_args.clone(),
                    lexicon: self.lexicon.clone(),
                },
            };
        } else if let Some(lexicon_path) = &self.lexicon {
            match &mut config.aligner {
                AlignerConfig::LocalOnnx { lexicon, .. }
                | AlignerConfig::Command { lexicon, .. } => {
                    *lexicon = Some(lexicon_path.clone());
                },
                AlignerConfig::None | AlignerConfig::WhisperApi { .. } => {},
            }
        }

        Ok(config)
    }

    fn build_pipeline_with_config(&self) -> Result<(NarrationConfig, NarrationPipeline), String> {
        let config = self.resolve_config()?;
        let pipeline = NarrationPipeline::from_config(&config, self.ffmpeg.clone())
            .map_err(|error| error.to_string())?;
        Ok((config, pipeline))
    }

    fn build_pipeline(&self) -> Result<NarrationPipeline, String> {
        self.build_pipeline_with_config().map(|(_, pipeline)| pipeline)
    }
}

#[derive(Subcommand, Debug)]
pub enum NarrationCommand {
    /// Build a narrated chapter (.wav + .speech.json) from a JSON chapter manifest.
    Build {
        /// Path to the chapter manifest JSON file.
        manifest: PathBuf,
        /// Output prefix (writes `<prefix>.wav` and `<prefix>.speech.json`).
        #[arg(short, long)]
        output: PathBuf,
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
        /// Existing chapter output prefix (`<prefix>.wav` and `<prefix>.speech.json`).
        #[arg(short, long)]
        output: PathBuf,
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
        /// Destination .speech.json file.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Export caption cues to an SRT or WebVTT file without rendering.
    Subtitles {
        input: PathBuf,
        #[command(flatten)]
        set: SetArgs,
        /// Select a Captions actor by label.
        #[arg(long)]
        track: Option<String>,
        /// Destination ending in .srt or .vtt.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Export the timeline's mixed audio to M4A without rendering video frames.
    Audio {
        /// Input Animatix scene file (.amx).
        input: PathBuf,
        #[command(flatten)]
        set: SetArgs,
        /// Audio duration in seconds; defaults to the video export duration.
        #[arg(long)]
        duration: Option<f64>,
        /// Output M4A filename.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Scaffold chapter JSON manifests and a multi-scene main.amx from a Markdown script.
    Scaffold {
        /// Markdown storyboard script with `# SceneName` headings and optional `[marker]` anchors.
        script: PathBuf,
        /// Target output directory for `chapters/*.json` and `main.amx`.
        #[arg(short, long)]
        output: PathBuf,
    },
}

pub fn run(args: NarrationArgs) -> Result<(), String> {
    match args.command {
        NarrationCommand::Build {
            manifest,
            output,
            provider,
        } => build(&manifest, &output, &provider),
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
        } => retake(
            &manifest,
            &sentence,
            &output,
            from_audition.as_deref(),
            candidate,
            update_manifest,
            &provider,
        ),
        NarrationCommand::Voices { filter, provider } => voices(filter.as_deref(), &provider),
        NarrationCommand::Normalize {
            input,
            edits,
            output,
        } => normalize(&input, edits.as_deref(), &output),
        NarrationCommand::Subtitles {
            input,
            set,
            track,
            output,
        } => subtitles(&input, &set.overrides(), track.as_deref(), &output),
        NarrationCommand::Audio {
            input,
            set,
            duration,
            output,
        } => crate::commands::chapters::run_audio(&input, &set.overrides(), duration, &output),
        NarrationCommand::Scaffold { script, output } => {
            let count = scaffold::scaffold_from_markdown(&script, &output)?;
            tracing::info!("Scaffolded {} scene(s) into {}", count, output.display());
            Ok(())
        },
    }
}

fn stderr_progress() -> Box<ProgressCallback> {
    Box::new(|event| match event {
        ProgressEvent::ReusingCached {
            index,
            total,
            sentence_id,
        } => {
            eprintln!("[{}/{}] reusing cached take '{sentence_id}'", index + 1, total);
        },
        ProgressEvent::Synthesizing {
            index,
            total,
            sentence_id,
        } => {
            eprintln!("[{}/{}] synthesizing '{sentence_id}'...", index + 1, total);
        },
        ProgressEvent::Aligning { sentence_id } => {
            eprintln!("aligning '{sentence_id}'...");
        },
        ProgressEvent::Assembling => {
            eprintln!("assembling chapter audio and transcript...");
        },
    })
}

fn build(manifest: &Path, output: &Path, provider: &ProviderCliArgs) -> Result<(), String> {
    let (config, pipeline) = provider.build_pipeline_with_config()?;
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
        .build_chapter(&sentences, output, &cancel, Some(progress.as_ref()))
        .map_err(|error| error.to_string())?;
    let summary = serde_json::json!({
        "wav": result.wav,
        "transcript": result.transcript_path,
        "duration": result.transcript.duration,
        "synthesized": result.synthesized,
        "reused": result.reused,
    });
    println!("{}", serde_json::to_string_pretty(&summary).map_err(|error| error.to_string())?);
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
    let (config, pipeline) = provider.build_pipeline_with_config()?;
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
    let entry = audition
        .candidates
        .get(candidate_index.saturating_sub(1))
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
    std::fs::write(
        manifest_path,
        format!(
            "{encoded}
"
        ),
    )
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
    let (config, pipeline) = provider.build_pipeline_with_config()?;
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
    let pipeline = provider.build_pipeline()?;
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

fn subtitles(
    input: &Path,
    defines: &[(String, String)],
    track: Option<&str>,
    output: &Path,
) -> Result<(), String> {
    let format = match output.extension().and_then(|extension| extension.to_str()) {
        Some("srt") => SubtitleFormat::Srt,
        Some("vtt") => SubtitleFormat::Vtt,
        _ => return Err("subtitle output must end in .srt or .vtt".to_owned()),
    };
    let (target, diagnostics) = crate::build::load_and_build(input, defines);
    if diagnostics.iter().any(|diagnostic| diagnostic.is_error()) {
        return Err("could not build subtitle timeline".to_owned());
    }
    let cues = target.subtitle_cues(track);
    if cues.is_empty() {
        return Err("no subtitle cues within the selected timeline and track".to_owned());
    }
    std::fs::write(output, format.encode(&cues))
        .map_err(|error| format!("could not write {}: {error}", output.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_cli_args_override_config() {
        let args = ProviderCliArgs {
            provider: Some(CliProviderKind::Openai),
            base_url: Some("http://127.0.0.1:8880/v1".into()),
            api_key: Some(String::new()),
            model: Some("kokoro".into()),
            aligner: Some(CliAlignerKind::WhisperApi),
            aligner_base_url: Some("http://127.0.0.1:8881/v1".into()),
            aligner_api_key: Some("env:LOCAL_ASR_KEY".into()),
            aligner_model: Some("whisper-large-v3".into()),
            aligner_language: Some("en".into()),
            ..Default::default()
        };
        let config = args.resolve_config().expect("resolve config");
        assert!(matches!(
            config.provider,
            ProviderConfig::OpenAiCompat {
                ref base_url,
                ref model,
                ..
            } if base_url == "http://127.0.0.1:8880/v1" && model == "kokoro"
        ));
        assert!(matches!(
            config.aligner,
            AlignerConfig::WhisperApi {
                ref base_url,
                ref model,
                ..
            } if base_url == "http://127.0.0.1:8881/v1" && model == "whisper-large-v3"
        ));
    }

    #[test]
    fn provider_cli_args_require_command_executable() {
        let args = ProviderCliArgs {
            provider: Some(CliProviderKind::Command),
            ..Default::default()
        };
        let err = args.resolve_config().unwrap_err();
        assert!(err.contains("--provider-command"));
    }

    #[test]
    fn provider_and_aligner_command_flags_auto_select_command_kind() {
        let args = ProviderCliArgs {
            provider_command: Some("/usr/local/bin/my-tts".into()),
            provider_args: vec!["--voice-dir".into(), "/models".into()],
            provider_revision: Some("v2".into()),
            aligner_command: Some("/usr/local/bin/my-aligner".into()),
            aligner_args: vec!["--lang".into(), "zh".into()],
            ..Default::default()
        };
        let config = args.resolve_config().expect("resolve config");
        assert!(matches!(
            config.provider,
            ProviderConfig::Command {
                ref executable,
                ref args,
                ref revision,
                ..
            } if executable == "/usr/local/bin/my-tts"
                && args == &["--voice-dir", "/models"]
                && revision == "v2"
        ));
        assert!(matches!(
            config.aligner,
            AlignerConfig::Command {
                ref executable,
                ref args,
                ..
            } if executable == "/usr/local/bin/my-aligner" && args == &["--lang", "zh"]
        ));
    }
}
