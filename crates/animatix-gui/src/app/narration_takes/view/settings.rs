use std::path::{Path, PathBuf};

use animatix_narration::{AlignerConfig, DEFAULT_EDGE_VOICE, NarrationConfig, ProviderConfig};
use egui::{ComboBox, TextEdit, Ui};

use crate::app::i18n::{StatusText, render, text};

use super::super::worker::{ImportTiming, Operation};
use super::Advanced;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum VoiceProviderKind {
    #[default]
    Edge,
    OpenAiCompat,
    ElevenLabs,
    LocalOnnx,
    Command,
}

impl VoiceProviderKind {
    const ALL: [Self; 5] = [
        Self::Edge,
        Self::OpenAiCompat,
        Self::ElevenLabs,
        Self::LocalOnnx,
        Self::Command,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Edge => "gui-narration-provider-edge",
            Self::OpenAiCompat => "gui-narration-provider-openai",
            Self::ElevenLabs => "gui-narration-provider-elevenlabs",
            Self::LocalOnnx => "gui-narration-provider-onnx",
            Self::Command => "gui-narration-provider-local",
        }
    }

    fn default_voice(self) -> &'static str {
        match self {
            Self::Edge => DEFAULT_EDGE_VOICE,
            Self::OpenAiCompat => "alloy",
            Self::ElevenLabs => "21m00Tcm4TlvDq8ikWAM",
            Self::LocalOnnx => "0",
            Self::Command => "",
        }
    }

    fn has_native_timestamps(self) -> bool {
        matches!(self, Self::Edge | Self::ElevenLabs | Self::Command)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AlignerKind {
    #[default]
    None,
    WhisperApi,
    LocalOnnx,
    Command,
}

impl AlignerKind {
    const ALL: [Self; 4] = [Self::None, Self::WhisperApi, Self::LocalOnnx, Self::Command];

    fn label(self) -> &'static str {
        match self {
            Self::None => "gui-narration-aligner-none",
            Self::WhisperApi => "gui-narration-aligner-whisper",
            Self::LocalOnnx => "gui-narration-aligner-onnx",
            Self::Command => "gui-narration-aligner-command",
        }
    }
}

pub(in super::super) struct Inputs {
    pub(super) advanced: Option<Advanced>,
    // Voiceover quick controls
    provider: VoiceProviderKind,
    pub(super) voice: String,
    pub(super) rate: String,
    // Provider settings
    openai_base_url: String,
    openai_api_key: String,
    openai_model: String,
    elevenlabs_api_key: String,
    elevenlabs_model: String,
    elevenlabs_base_url: String,
    onnx_tts_dir: String,
    provider_program: String,
    provider_arguments: String,
    provider_revision: String,
    // Aligner settings
    aligner: AlignerKind,
    whisper_base_url: String,
    whisper_api_key: String,
    whisper_model: String,
    whisper_language: String,
    alignment_model: String,
    alignment_tokens: String,
    alignment_lexicon: String,
    aligner_program: String,
    aligner_arguments: String,
    // Import fields
    recording: String,
    timing: String,
    // Settings save indicator
    pub(super) settings_saved: bool,
    loaded_project_dir: Option<PathBuf>,
}

impl Default for Inputs {
    fn default() -> Self {
        let cwd = std::env::current_dir().ok();
        let cfg = NarrationConfig::load_cascading(cwd.as_deref(), None).unwrap_or_default();
        let mut inputs = Self::from_config(&cfg);
        inputs.loaded_project_dir = cwd;
        inputs
    }
}

impl Inputs {
    pub(in super::super) fn clear_import_paths(&mut self) {
        self.recording.clear();
        self.timing.clear();
    }

    fn from_config(cfg: &NarrationConfig) -> Self {
        let mut inputs = Self {
            advanced: None,
            provider: VoiceProviderKind::Edge,
            voice: cfg
                .default_voice
                .clone()
                .unwrap_or_else(|| cfg.provider.default_voice_hint().to_owned()),
            rate: if cfg.default_rate.trim().is_empty() {
                "+0%".into()
            } else {
                cfg.default_rate.clone()
            },
            openai_base_url: animatix_narration::DEFAULT_OPENAI_BASE_URL.into(),
            openai_api_key: "env:OPENAI_API_KEY".into(),
            openai_model: animatix_narration::DEFAULT_OPENAI_TTS_MODEL.into(),
            elevenlabs_api_key: "env:ELEVENLABS_API_KEY".into(),
            elevenlabs_model: animatix_narration::DEFAULT_ELEVENLABS_MODEL.into(),
            elevenlabs_base_url: String::new(),
            onnx_tts_dir: String::new(),
            provider_program: String::new(),
            provider_arguments: String::new(),
            provider_revision: String::new(),
            aligner: AlignerKind::None,
            whisper_base_url: animatix_narration::DEFAULT_OPENAI_BASE_URL.into(),
            whisper_api_key: "env:OPENAI_API_KEY".into(),
            whisper_model: animatix_narration::DEFAULT_WHISPER_MODEL.into(),
            whisper_language: String::new(),
            alignment_model: String::new(),
            alignment_tokens: String::new(),
            alignment_lexicon: String::new(),
            aligner_program: String::new(),
            aligner_arguments: String::new(),
            recording: String::new(),
            timing: String::new(),
            settings_saved: false,
            loaded_project_dir: None,
        };

        match &cfg.provider {
            ProviderConfig::Edge { voice } => {
                inputs.provider = VoiceProviderKind::Edge;
                if let Some(v) = voice {
                    inputs.voice = v.clone();
                }
            },
            ProviderConfig::OpenAiCompat {
                base_url,
                api_key,
                model,
                voice,
                ..
            } => {
                inputs.provider = VoiceProviderKind::OpenAiCompat;
                inputs.openai_base_url = base_url.clone();
                inputs.openai_api_key = api_key.clone();
                inputs.openai_model = model.clone();
                if let Some(v) = voice {
                    inputs.voice = v.clone();
                }
            },
            ProviderConfig::ElevenLabs {
                api_key,
                model_id,
                base_url,
                voice_id,
            } => {
                inputs.provider = VoiceProviderKind::ElevenLabs;
                inputs.elevenlabs_api_key = api_key.clone();
                inputs.elevenlabs_model = model_id.clone();
                inputs.elevenlabs_base_url = base_url.clone().unwrap_or_default();
                if let Some(v) = voice_id {
                    inputs.voice = v.clone();
                }
            },
            ProviderConfig::LocalOnnx { model_dir, .. } => {
                inputs.provider = VoiceProviderKind::LocalOnnx;
                inputs.onnx_tts_dir = model_dir.display().to_string();
            },
            ProviderConfig::Command {
                executable,
                args,
                revision,
                ..
            } => {
                inputs.provider = VoiceProviderKind::Command;
                inputs.provider_program = executable.clone();
                inputs.provider_arguments = args.join("\n");
                inputs.provider_revision = revision.clone();
            },
        }

        match &cfg.aligner {
            AlignerConfig::None => inputs.aligner = AlignerKind::None,
            AlignerConfig::WhisperApi {
                base_url,
                api_key,
                model,
                language,
            } => {
                inputs.aligner = AlignerKind::WhisperApi;
                inputs.whisper_base_url = base_url.clone();
                inputs.whisper_api_key = api_key.clone();
                inputs.whisper_model = model.clone();
                inputs.whisper_language = language.clone().unwrap_or_default();
            },
            AlignerConfig::LocalOnnx {
                model,
                tokens,
                lexicon,
                ..
            } => {
                inputs.aligner = AlignerKind::LocalOnnx;
                inputs.alignment_model = model.display().to_string();
                inputs.alignment_tokens = tokens.display().to_string();
                inputs.alignment_lexicon =
                    lexicon.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
            },
            AlignerConfig::Command {
                executable,
                args,
                lexicon,
            } => {
                inputs.aligner = AlignerKind::Command;
                inputs.aligner_program = executable.clone();
                inputs.aligner_arguments = args.join("\n");
                inputs.alignment_lexicon =
                    lexicon.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
            },
        }
        inputs
    }

    fn provider_config(&self) -> Result<ProviderConfig, StatusText> {
        Ok(match self.provider {
            VoiceProviderKind::Edge => ProviderConfig::Edge {
                voice: (!self.voice.trim().is_empty()).then(|| self.voice.trim().to_owned()),
            },
            VoiceProviderKind::OpenAiCompat => {
                let base_url = self.openai_base_url.trim();
                if base_url.is_empty() {
                    return Err(StatusText::message("gui-narration-base-url-required", []));
                }
                ProviderConfig::OpenAiCompat {
                    base_url: base_url.to_owned(),
                    api_key: self.openai_api_key.trim().to_owned(),
                    model: if self.openai_model.trim().is_empty() {
                        animatix_narration::DEFAULT_OPENAI_TTS_MODEL.into()
                    } else {
                        self.openai_model.trim().to_owned()
                    },
                    voice: (!self.voice.trim().is_empty()).then(|| self.voice.trim().to_owned()),
                    response_format: Some("wav".into()),
                }
            },
            VoiceProviderKind::ElevenLabs => ProviderConfig::ElevenLabs {
                api_key: self.elevenlabs_api_key.trim().to_owned(),
                model_id: if self.elevenlabs_model.trim().is_empty() {
                    animatix_narration::DEFAULT_ELEVENLABS_MODEL.into()
                } else {
                    self.elevenlabs_model.trim().to_owned()
                },
                base_url: (!self.elevenlabs_base_url.trim().is_empty())
                    .then(|| self.elevenlabs_base_url.trim().to_owned()),
                voice_id: (!self.voice.trim().is_empty()).then(|| self.voice.trim().to_owned()),
            },
            VoiceProviderKind::LocalOnnx => ProviderConfig::LocalOnnx {
                model_dir: path(&self.onnx_tts_dir)
                    .ok_or(StatusText::message("gui-narration-onnx-tts-required", []))?,
                tokens: None,
                speaker_id: self.voice.trim().parse::<i32>().ok(),
                threads: 4,
            },
            VoiceProviderKind::Command => {
                let program = self.provider_program.trim();
                if program.is_empty() {
                    return Err(StatusText::message("gui-narration-program-required", []));
                }
                ProviderConfig::Command {
                    executable: program.to_owned(),
                    args: self
                        .provider_arguments
                        .lines()
                        .filter(|line| !line.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    revision: self.provider_revision.trim().to_owned(),
                    working_dir: None,
                }
            },
        })
    }

    fn aligner_config(&self) -> Result<AlignerConfig, StatusText> {
        Ok(match self.aligner {
            AlignerKind::None => AlignerConfig::None,
            AlignerKind::WhisperApi => {
                let base_url = self.whisper_base_url.trim();
                if base_url.is_empty() {
                    return Err(StatusText::message("gui-narration-base-url-required", []));
                }
                AlignerConfig::WhisperApi {
                    base_url: base_url.to_owned(),
                    api_key: self.whisper_api_key.trim().to_owned(),
                    model: if self.whisper_model.trim().is_empty() {
                        animatix_narration::DEFAULT_WHISPER_MODEL.into()
                    } else {
                        self.whisper_model.trim().to_owned()
                    },
                    language: (!self.whisper_language.trim().is_empty())
                        .then(|| self.whisper_language.trim().to_owned()),
                }
            },
            AlignerKind::LocalOnnx => AlignerConfig::LocalOnnx {
                model: path(&self.alignment_model)
                    .ok_or(StatusText::message("gui-narration-model-required", []))?,
                tokens: path(&self.alignment_tokens)
                    .ok_or(StatusText::message("gui-narration-tokens-required", []))?,
                lexicon: path(&self.alignment_lexicon),
                language: "auto".into(),
                threads: 4,
            },
            AlignerKind::Command => {
                let program = self.aligner_program.trim();
                if program.is_empty() {
                    return Err(StatusText::message("gui-narration-program-required", []));
                }
                AlignerConfig::Command {
                    executable: program.to_owned(),
                    args: self
                        .aligner_arguments
                        .lines()
                        .filter(|line| !line.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    lexicon: path(&self.alignment_lexicon),
                }
            },
        })
    }

    fn to_config(&self) -> Result<NarrationConfig, StatusText> {
        let provider = self.provider_config()?;
        let aligner = self.aligner_config()?;
        Ok(NarrationConfig {
            provider,
            aligner,
            default_voice: (!self.voice.trim().is_empty()).then(|| self.voice.trim().to_owned()),
            default_rate: if self.rate.trim().is_empty() {
                "+0%".into()
            } else {
                self.rate.trim().to_owned()
            },
        })
    }

    pub(in super::super) fn reload_for_source(&mut self, source_path: &Path) {
        let project_dir = source_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok());
        if self.loaded_project_dir == project_dir {
            return;
        }
        let cfg = NarrationConfig::load_cascading(project_dir.as_deref(), None).unwrap_or_default();
        let mut reloaded = Self::from_config(&cfg);
        reloaded.advanced = self.advanced;
        reloaded.recording = std::mem::take(&mut self.recording);
        reloaded.timing = std::mem::take(&mut self.timing);
        reloaded.loaded_project_dir = project_dir;
        *self = reloaded;
    }

    fn settings_fingerprint(&self) -> impl PartialEq + use<> {
        (
            self.provider,
            self.aligner,
            [
                self.voice.clone(),
                self.rate.clone(),
                self.openai_base_url.clone(),
                self.openai_api_key.clone(),
                self.openai_model.clone(),
                self.elevenlabs_api_key.clone(),
                self.elevenlabs_model.clone(),
                self.elevenlabs_base_url.clone(),
                self.onnx_tts_dir.clone(),
                self.provider_program.clone(),
                self.provider_arguments.clone(),
                self.provider_revision.clone(),
                self.whisper_base_url.clone(),
                self.whisper_api_key.clone(),
                self.whisper_model.clone(),
                self.whisper_language.clone(),
                self.alignment_model.clone(),
                self.alignment_tokens.clone(),
                self.alignment_lexicon.clone(),
                self.aligner_program.clone(),
                self.aligner_arguments.clone(),
            ],
        )
    }

    pub fn import_timing(&self) -> ImportTiming {
        match self.aligner_config() {
            Ok(AlignerConfig::None) | Err(_) => ImportTiming::Missing,
            Ok(config) => ImportTiming::Align(config),
        }
    }
}

impl Inputs {
    pub(super) fn provider_selector_ui(&mut self, ui: &mut Ui, salt: &str) {
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::app::i18n::text(ui, "gui-narration-provider"));
            let previous = self.provider;
            ComboBox::from_id_salt(salt)
                .selected_text(text(ui, self.provider.label()))
                .show_ui(ui, |ui| {
                    for provider in VoiceProviderKind::ALL {
                        ui.selectable_value(
                            &mut self.provider,
                            provider,
                            text(ui, provider.label()),
                        );
                    }
                });
            if self.provider != previous {
                self.voice = self.provider.default_voice().into();
            }
        });
    }

    pub(super) fn synthesis_ui(&mut self, ui: &mut Ui) -> Option<Result<Operation, StatusText>> {
        self.provider_selector_ui(ui, "narration_provider_quick");
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::app::i18n::text(ui, "gui-narration-voice"));
            ui.add(TextEdit::singleline(&mut self.voice).desired_width(220.0));
            ui.label(crate::app::i18n::text(ui, "gui-narration-rate"));
            ui.add(TextEdit::singleline(&mut self.rate).desired_width(60.0).hint_text("+0%"));
        });

        // Show alignment status indicator when the provider does not return native word timestamps.
        if !self.provider.has_native_timestamps() {
            let aligner_ready = matches!(self.import_timing(), ImportTiming::Align(_));
            ui.horizontal_wrapped(|ui| {
                if aligner_ready {
                    ui.weak(render(
                        ui,
                        "gui-narration-align-status-ready",
                        &[("aligner", text(ui, self.aligner.label()))],
                    ));
                } else {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        text(ui, "gui-narration-align-status-missing"),
                    );
                    if ui.small_button(text(ui, "gui-narration-align-setup")).clicked() {
                        self.advanced = Some(Advanced::Settings);
                    }
                }
            });
        } else if self.provider == VoiceProviderKind::Edge {
            ui.weak(text(ui, "gui-narration-edge-help"));
        }

        ui.add(eparts::Button::primary(crate::app::i18n::text(ui, "gui-narration-generate")))
            .clicked()
            .then(|| self.synthesis_request())
    }

    pub(super) fn settings_ui(&mut self, ui: &mut Ui) -> Result<(), StatusText> {
        let before = self.settings_fingerprint();
        self.provider_selector_ui(ui, "narration_provider_settings");
        match self.provider {
            VoiceProviderKind::Edge => {
                ui.weak(text(ui, "gui-narration-edge-help"));
            },
            VoiceProviderKind::OpenAiCompat => {
                field_ui(
                    ui,
                    "gui-narration-base-url",
                    &mut self.openai_base_url,
                    animatix_narration::DEFAULT_OPENAI_BASE_URL,
                );
                field_ui(
                    ui,
                    "gui-narration-api-key",
                    &mut self.openai_api_key,
                    "env:OPENAI_API_KEY",
                );
                field_ui(
                    ui,
                    "gui-narration-model",
                    &mut self.openai_model,
                    animatix_narration::DEFAULT_OPENAI_TTS_MODEL,
                );
            },
            VoiceProviderKind::ElevenLabs => {
                field_ui(
                    ui,
                    "gui-narration-api-key",
                    &mut self.elevenlabs_api_key,
                    "env:ELEVENLABS_API_KEY",
                );
                field_ui(
                    ui,
                    "gui-narration-model",
                    &mut self.elevenlabs_model,
                    animatix_narration::DEFAULT_ELEVENLABS_MODEL,
                );
                field_ui(
                    ui,
                    "gui-narration-base-url",
                    &mut self.elevenlabs_base_url,
                    animatix_narration::DEFAULT_ELEVENLABS_BASE_URL,
                );
            },
            VoiceProviderKind::LocalOnnx => {
                path_ui(ui, "gui-narration-path-onnx-tts", &mut self.onnx_tts_dir, &[], true);
            },
            VoiceProviderKind::Command => {
                path_ui(ui, "gui-narration-path-provider", &mut self.provider_program, &[], false);
                ui.label(crate::app::i18n::text(ui, "gui-narration-provider-args"));
                ui.add(
                    TextEdit::multiline(&mut self.provider_arguments)
                        .desired_rows(3)
                        .desired_width(400.0),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::app::i18n::text(ui, "gui-narration-provider-revision"));
                    ui.add(TextEdit::singleline(&mut self.provider_revision).desired_width(150.0));
                });
            },
        }

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::app::i18n::text(ui, "gui-narration-aligner"));
            ComboBox::from_id_salt("narration_aligner")
                .selected_text(text(ui, self.aligner.label()))
                .show_ui(ui, |ui| {
                    for aligner in AlignerKind::ALL {
                        ui.selectable_value(&mut self.aligner, aligner, text(ui, aligner.label()));
                    }
                });
        });
        match self.aligner {
            AlignerKind::None => {},
            AlignerKind::WhisperApi => {
                field_ui(
                    ui,
                    "gui-narration-base-url",
                    &mut self.whisper_base_url,
                    animatix_narration::DEFAULT_OPENAI_BASE_URL,
                );
                field_ui(
                    ui,
                    "gui-narration-api-key",
                    &mut self.whisper_api_key,
                    "env:OPENAI_API_KEY",
                );
                field_ui(
                    ui,
                    "gui-narration-model",
                    &mut self.whisper_model,
                    animatix_narration::DEFAULT_WHISPER_MODEL,
                );
                field_ui(ui, "gui-narration-language", &mut self.whisper_language, "en");
            },
            AlignerKind::LocalOnnx => {
                path_ui(
                    ui,
                    "gui-narration-path-sensevoice",
                    &mut self.alignment_model,
                    &["onnx"],
                    false,
                );
                path_ui(
                    ui,
                    "gui-narration-path-tokens",
                    &mut self.alignment_tokens,
                    &["txt"],
                    false,
                );
                path_ui(
                    ui,
                    "gui-narration-path-lexicon",
                    &mut self.alignment_lexicon,
                    &["json"],
                    false,
                );
            },
            AlignerKind::Command => {
                path_ui(ui, "gui-narration-path-aligner", &mut self.aligner_program, &[], false);
                ui.label(crate::app::i18n::text(ui, "gui-narration-provider-args"));
                ui.add(
                    TextEdit::multiline(&mut self.aligner_arguments)
                        .desired_rows(2)
                        .desired_width(400.0),
                );
                path_ui(
                    ui,
                    "gui-narration-path-lexicon",
                    &mut self.alignment_lexicon,
                    &["json"],
                    false,
                );
            },
        }

        if self.settings_fingerprint() != before {
            self.settings_saved = false;
        }
        ui.add_space(4.0);
        let mut save_error = None;
        ui.horizontal(|ui| {
            if ui.button(text(ui, "gui-narration-save-settings")).clicked() {
                match self.to_config().and_then(|cfg| {
                    cfg.save_default().map_err(|err| {
                        StatusText::message(
                            "gui-narration-worker-detail",
                            [("detail", err.to_string())],
                        )
                    })
                }) {
                    Ok(_) => self.settings_saved = true,
                    Err(err) => {
                        self.settings_saved = false;
                        save_error = Some(err);
                    },
                }
            }
            if self.settings_saved {
                ui.weak(text(ui, "gui-narration-settings-saved"));
            }
        });
        if let Some(err) = save_error {
            return Err(err);
        }
        Ok(())
    }

    pub(super) fn synthesis_request(&self) -> Result<Operation, StatusText> {
        if self.voice.trim().is_empty() {
            return Err(StatusText::message("gui-narration-voice-required", []));
        }
        let provider = self.provider_config()?;
        let aligner = if provider.has_native_timestamps() {
            self.aligner_config().unwrap_or(AlignerConfig::None)
        } else {
            self.aligner_config()?
        };
        Ok(Operation::Synthesize {
            voice: self.voice.trim().to_owned(),
            rate: self.rate.trim().to_owned(),
            provider,
            aligner,
        })
    }

    pub(super) fn import_ui(
        &mut self,
        ui: &mut Ui,
        folder: &Path,
    ) -> Option<Result<Operation, StatusText>> {
        path_ui(
            ui,
            "gui-narration-path-audio",
            &mut self.recording,
            &["wav", "mp3", "m4a", "flac", "ogg", "opus", "aac"],
            false,
        );
        path_ui(ui, "gui-narration-path-timing", &mut self.timing, &["json"], false);
        ui.add_enabled(
            path(&self.recording).is_some(),
            eparts::Button::primary(crate::app::i18n::text(ui, "gui-action-import")),
        )
        .clicked()
        .then(|| {
            let audio = folder.join(
                path(&self.recording)
                    .ok_or(StatusText::message("gui-narration-audio-required", []))?,
            );
            if !audio.is_file() {
                return Err(StatusText::message("gui-narration-audio-exists", []));
            }
            let timing = if let Some(explicit) = path(&self.timing) {
                let sidecar = folder.join(explicit);
                if !sidecar.is_file() {
                    return Err(StatusText::message(
                        "gui-narration-worker-detail",
                        [("detail", format!("timing file not found: {}", sidecar.display()))],
                    ));
                }
                ImportTiming::Sidecar(sidecar)
            } else {
                let sidecar = audio.with_extension("speech.json");
                if sidecar.is_file() {
                    ImportTiming::Sidecar(sidecar)
                } else {
                    self.import_timing()
                }
            };
            Ok(Operation::Import {
                audio: Some(audio),
                timing,
            })
        })
    }
}

fn field_ui(ui: &mut Ui, label_id: &str, value: &mut String, hint: &str) {
    let label = text(ui, label_id);
    ui.push_id(label_id, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(&label);
            ui.add(TextEdit::singleline(value).desired_width(250.0).hint_text(hint));
        });
    });
}

fn path_ui(
    ui: &mut Ui,
    label_id: &str,
    value: &mut String,
    extensions: &[&str],
    folder: bool,
) -> bool {
    let mut picked = false;
    let label = text(ui, label_id);
    ui.push_id(label_id, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(&label);
            ui.add(TextEdit::singleline(value).desired_width(250.0));
            if ui
                .button(crate::app::i18n::text(ui, "gui-action-browse"))
                .on_hover_text(&label)
                .clicked()
            {
                let _modal_guard = crate::app::mcp_bridge::acquire_global_modal_guard();
                let mut dialog = rfd::FileDialog::new().set_title(&label);
                if let Some(directory) = path(value).as_deref().and_then(Path::parent) {
                    dialog = dialog.set_directory(directory);
                }
                if !extensions.is_empty() {
                    dialog = dialog.add_filter(&label, extensions);
                }
                if let Some(selected) = if folder {
                    dialog.pick_folder()
                } else {
                    dialog.pick_file()
                } {
                    *value = selected.display().to_string();
                    picked = true;
                }
            }
        });
    });
    picked
}

fn path(value: &str) -> Option<PathBuf> {
    let value = value.trim();
    (!value.is_empty()).then(|| PathBuf::from(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_for_source_loads_project_local_animatix_toml() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("animatix.toml"),
            r#"
[narration]
default_voice = "zh-CN-XiaoxiaoNeural"
default_rate = "+10%"

[narration.provider]
kind = "open-ai-compat"
base_url = "https://example.invalid/v1"
api_key = "env:TEST_KEY"
model = "tts-1-hd"
"#,
        )
        .unwrap();

        let mut inputs = Inputs::default();
        inputs.reload_for_source(&dir.path().join("scene.amx"));

        assert_eq!(inputs.provider, VoiceProviderKind::OpenAiCompat);
        assert_eq!(inputs.voice, "zh-CN-XiaoxiaoNeural");
        assert_eq!(inputs.rate, "+10%");
        assert_eq!(inputs.openai_base_url, "https://example.invalid/v1");
        assert_eq!(inputs.openai_model, "tts-1-hd");
    }
}
