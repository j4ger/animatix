use std::path::{Path, PathBuf};

use animatix_narration::{AlignerConfig, DEFAULT_EDGE_VOICE, NarrationConfig, ProviderConfig};
use egui::{CollapsingHeader, ComboBox, Context, RichText, ScrollArea, TextEdit, Ui};

use crate::app::i18n::{StatusText, current_language, render, text, text_for};

use super::NarrationTakes;
use super::history::TakeSummary;
use super::worker::{ImportTiming, Operation};

pub(super) enum Action {
    Record,
    StopRecording,
    Select(String),
    Listen(String),
    StopListening,
    Start(Box<Operation>, Option<String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Advanced {
    Import,
    Synthesize,
    Settings,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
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

pub(super) struct Inputs {
    advanced: Option<Advanced>,
    // Voiceover quick controls
    provider: VoiceProviderKind,
    voice: String,
    rate: String,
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
    settings_saved: bool,
}

impl Default for Inputs {
    fn default() -> Self {
        let cfg = NarrationConfig::load_default().unwrap_or_default();
        let mut inputs = Self::from_config(&cfg);
        // Honor legacy env vars when no aligner was saved in narration.toml.
        if inputs.aligner == AlignerKind::None {
            let env_model = env("ANIMATIX_NARRATION_ASR_MODEL");
            let env_tokens = env("ANIMATIX_NARRATION_ASR_TOKENS");
            if !env_model.is_empty() && !env_tokens.is_empty() {
                inputs.aligner = AlignerKind::LocalOnnx;
                inputs.alignment_model = env_model;
                inputs.alignment_tokens = env_tokens;
                inputs.alignment_lexicon = env("ANIMATIX_NARRATION_ASR_LEXICON");
            }
        }
        inputs
    }
}

impl Inputs {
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
            openai_base_url: "https://api.openai.com/v1".into(),
            openai_api_key: "env:OPENAI_API_KEY".into(),
            openai_model: "gpt-4o-mini-tts".into(),
            elevenlabs_api_key: "env:ELEVENLABS_API_KEY".into(),
            elevenlabs_model: "eleven_multilingual_v2".into(),
            elevenlabs_base_url: String::new(),
            onnx_tts_dir: String::new(),
            provider_program: String::new(),
            provider_arguments: String::new(),
            provider_revision: String::new(),
            aligner: AlignerKind::None,
            whisper_base_url: "https://api.openai.com/v1".into(),
            whisper_api_key: "env:OPENAI_API_KEY".into(),
            whisper_model: "whisper-1".into(),
            whisper_language: String::new(),
            alignment_model: String::new(),
            alignment_tokens: String::new(),
            alignment_lexicon: String::new(),
            aligner_program: String::new(),
            aligner_arguments: String::new(),
            recording: String::new(),
            timing: String::new(),
            settings_saved: false,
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
                        "gpt-4o-mini-tts".into()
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
                    "eleven_multilingual_v2".into()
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
                        "whisper-1".into()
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

    fn to_config_best_effort(&self) -> NarrationConfig {
        let provider = self.provider_config().unwrap_or_default();
        let aligner = self.aligner_config().unwrap_or_default();
        NarrationConfig {
            provider,
            aligner,
            default_voice: (!self.voice.trim().is_empty()).then(|| self.voice.trim().to_owned()),
            default_rate: if self.rate.trim().is_empty() {
                "+0%".into()
            } else {
                self.rate.trim().to_owned()
            },
        }
    }

    pub fn import_timing(&self) -> ImportTiming {
        match self.aligner_config() {
            Ok(AlignerConfig::None) | Err(_) => ImportTiming::Missing,
            Ok(config) => ImportTiming::Align(config),
        }
    }
}

impl NarrationTakes {
    pub(super) fn show(&mut self, ctx: &Context) -> Option<Action> {
        if !self.open {
            return None;
        }
        let mut open = self.open;
        let mut action = None;
        egui::Window::new(text_for(current_language(ctx), "gui-narration-voiceover-title"))
            .id(egui::Id::unique("narration_takes"))
            .open(&mut open)
            .auto_sized()
            .default_width(430.0)
            .default_pos(ctx.content_rect().left_top() + egui::vec2(185.0, 54.0))
            .collapsible(false)
            .show(ctx, |ui| {
                ui.set_width(430.0);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                self.controls(ui, &mut action);
                self.history_ui(ui, &mut action);
                let detail =
                    self.history_error.as_deref().map(std::borrow::Cow::Borrowed).or_else(|| {
                        self.feedback
                            .as_ref()
                            .map(|message| message.display(current_language(ui.ctx())))
                    });
                if let Some(detail) = detail {
                    let summary = text(ui, "gui-narration-needs-attention");
                    ui.colored_label(ui.visuals().error_fg_color, summary).on_hover_text(detail);
                }
            });
        if !open {
            self.close();
        }
        action
    }

    fn controls(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let Some(target) = self.target.as_ref() else {
            if self.feedback.is_none() && self.history_error.is_none() {
                ui.weak(text(ui, "gui-narration-write-paragraph"));
            }
            return;
        };
        ComboBox::from_id_salt("voiceover_paragraph")
            .width(414.0)
            .selected_text(
                target
                    .paragraphs
                    .iter()
                    .find(|paragraph| self.selected.as_deref() == Some(paragraph.id().as_str()))
                    .map_or_else(
                        || text(ui, "gui-narration-choose-paragraph"),
                        |paragraph| paragraph.text.clone(),
                    ),
            )
            .show_ui(ui, |ui| {
                for paragraph in &target.paragraphs {
                    let id = paragraph.id();
                    if ui
                        .selectable_label(self.selected.as_ref() == Some(&id), &paragraph.text)
                        .clicked()
                    {
                        *action = Some(Action::Select(id));
                    }
                }
            });
        let busy = self.capture.is_some() || self.job.is_some();
        let enabled = self.selected.is_some() && self.history_error.is_none();
        ui.horizontal(|ui| {
            if let Some((capture, _, _)) = &self.capture {
                let label = capture.elapsed().map_or_else(
                    || text(ui, "gui-narration-stop-recording"),
                    |elapsed| {
                        render(
                            ui,
                            "gui-narration-stop-timed",
                            &[("duration", format!("{:.1}", elapsed.as_secs_f32()))],
                        )
                    },
                );
                if ui.add_enabled(!capture.stopping, eparts::Button::primary(label)).clicked() {
                    *action = Some(Action::StopRecording);
                }
            } else if let Some((job, _)) = &self.job {
                ui.spinner();
                ui.label(text(ui, job.status));
            } else if ui
                .add_enabled(
                    enabled,
                    eparts::Button::primary(crate::app::i18n::text(ui, "gui-narration-record")),
                )
                .clicked()
            {
                *action = Some(Action::Record);
            }
            ui.menu_button(crate::app::i18n::text(ui, "gui-narration-more"), |ui| {
                for (item, label) in [
                    (Advanced::Import, "gui-narration-audio-import-menu"),
                    (Advanced::Synthesize, "gui-narration-generate-menu"),
                    (Advanced::Settings, "gui-narration-align-menu"),
                ] {
                    if ui.add_enabled(!busy, egui::Button::new(text(ui, label))).clicked() {
                        self.inputs.advanced = Some(item);
                        self.inputs.settings_saved = false;
                        ui.close();
                    }
                }
            });
        });
        if !busy && let Some(advanced) = self.inputs.advanced {
            ui.horizontal(|ui| {
                ui.strong(match advanced {
                    Advanced::Import => text(ui, "gui-narration-audio-import"),
                    Advanced::Synthesize => text(ui, "gui-narration-generate"),
                    Advanced::Settings => text(ui, "gui-narration-align-settings"),
                });
                if ui.small_button(text(ui, "gui-narration-close-controls")).clicked() {
                    self.inputs.advanced = None;
                }
            });
            let operation = match advanced {
                Advanced::Import => self.inputs.import_ui(ui, &target.folder),
                Advanced::Synthesize => self.inputs.synthesis_ui(ui),
                Advanced::Settings => {
                    if let Err(error) = self.inputs.settings_ui(ui) {
                        self.feedback = Some(error);
                    }
                    None
                },
            };
            match operation {
                Some(Ok(operation)) => {
                    self.inputs.advanced = None;
                    *action = Some(Action::Start(Box::new(operation), None));
                },
                Some(Err(error)) => self.feedback = Some(error),
                None => {},
            }
        }
    }

    fn history_ui(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let binding = self
            .selected
            .as_deref()
            .and_then(|selector| session.binding(self.scene.as_deref(), selector));
        let takes: Vec<_> = self
            .takes
            .iter()
            .filter(|take| binding.is_some_and(|binding| take.paragraph == binding.id))
            .collect();
        let unmatched: Vec<_> = self
            .takes
            .iter()
            .filter(|take| !session.bindings.iter().any(|binding| binding.id == take.paragraph))
            .collect();
        if takes.is_empty() && unmatched.is_empty() {
            return;
        }
        let busy = self.capture.is_some() || self.job.is_some();
        let recoverable = |take: &TakeSummary| {
            binding.is_some_and(|binding| binding.text == take.text && binding.scene == take.scene)
                && !take.aligned
                && take.status != "interrupted"
        };
        let pending = takes.iter().copied().find(|take| recoverable(take));
        let timing = self.inputs.import_timing();
        if let Some(take) = pending {
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::app::i18n::text(ui, "gui-narration-awaiting-alignment"));
                if !busy {
                    if matches!(timing, ImportTiming::Missing) {
                        if ui.small_button(text(ui, "gui-narration-align-setup")).clicked() {
                            self.inputs.advanced = Some(Advanced::Settings);
                        }
                    } else if ui.small_button(text(ui, "gui-narration-align-retry")).clicked() {
                        *action = Some(Action::Start(
                            Box::new(Operation::Import {
                                audio: None,
                                timing: self.inputs.import_timing(),
                            }),
                            Some(take.id.clone()),
                        ));
                    }
                }
            });
        }
        CollapsingHeader::new(render(
            ui,
            "gui-narration-history",
            &[("count", (takes.len() + unmatched.len()).to_string())],
        ))
        .id_salt("voiceover_history")
        .show(ui, |ui| {
            ScrollArea::vertical().max_height(270.0).show(ui, |ui| {
                if self.audition.is_some()
                    && ui.small_button(text(ui, "gui-narration-stop-playback")).clicked()
                {
                    *action = Some(Action::StopListening);
                }
                for (index, take) in takes.iter().enumerate() {
                    let matches = binding.is_some_and(|binding| binding.text == take.text);
                    let current = self.active.contains(&take.id);
                    take_row(ui, take, takes.len() - index, current, action);
                    if !busy && matches && !current {
                        if take.aligned
                            && ui.small_button(text(ui, "gui-narration-use-take")).clicked()
                        {
                            *action = Some(Action::Start(Box::new(Operation::Use), Some(take.id.clone())));
                        }
                        if recoverable(take)
                            && pending.is_some_and(|pending| pending.id != take.id)
                            && !matches!(timing, ImportTiming::Missing)
                            && ui.small_button(text(ui, "gui-narration-align-retry")).clicked()
                        {
                            *action = Some(Action::Start(
                                Box::new(Operation::Import {
                                    audio: None,
                                    timing: self.inputs.import_timing(),
                                }),
                                Some(take.id.clone()),
                            ));
                        }
                    }
                }
                if !unmatched.is_empty() {
                    CollapsingHeader::new(text(ui, "gui-narration-unmatched"))
                        .id_salt("voiceover_unmatched")
                        .show(ui, |ui| {
                            for (index, take) in unmatched.iter().enumerate() {
                                if let Some(scene) = &take.scene {
                                    ui.weak(scene);
                                }
                                take_row(
                                    ui,
                                    take,
                                    unmatched.len() - index,
                                    self.active.contains(&take.id),
                                    action,
                                );
                            }
                        });
                }
            });
        });
    }
}

fn take_row(
    ui: &mut Ui,
    take: &TakeSummary,
    number: usize,
    current: bool,
    action: &mut Option<Action>,
) {
    ui.push_id(&take.id, |ui| {
        ui.horizontal_wrapped(|ui| {
            let label = match take.kind.as_str() {
                "imported" => text(ui, "gui-narration-take-imported"),
                "synthesized" => text(ui, "gui-narration-take-generated"),
                _ => text(ui, "gui-narration-take"),
            };
            ui.label(render(
                ui,
                "gui-narration-take-duration",
                &[
                    ("kind", label),
                    ("number", number.to_string()),
                    ("duration", format!("{:.1}", take.seconds)),
                ],
            ));
            if current {
                ui.strong(text(ui, "gui-narration-in-use"));
            }
            if take.status == "interrupted" {
                ui.label(crate::app::i18n::text(ui, "gui-narration-interrupted"));
            }
            if ui.small_button(text(ui, "gui-narration-play-take")).clicked() {
                *action = Some(Action::Listen(take.id.clone()));
            }
        });
        ui.label(RichText::new(&take.text).weak());
        if let Some(issue) = &take.issue {
            let message = if take.status == "interrupted" {
                text(ui, "gui-narration-capture-saved")
            } else if take.aligned {
                text(ui, "gui-narration-take-scene-stale")
            } else {
                text(ui, "gui-narration-take-align-pending")
            };
            ui.label(RichText::new(message).weak()).on_hover_text(issue);
        }
    });
}

impl Inputs {
    fn provider_selector_ui(&mut self, ui: &mut Ui, salt: &str) {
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

    fn synthesis_ui(&mut self, ui: &mut Ui) -> Option<Result<Operation, StatusText>> {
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

    fn settings_ui(&mut self, ui: &mut Ui) -> Result<(), StatusText> {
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
                    "https://api.openai.com/v1",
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
                    "gpt-4o-mini-tts",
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
                    "eleven_multilingual_v2",
                );
                field_ui(
                    ui,
                    "gui-narration-base-url",
                    &mut self.elevenlabs_base_url,
                    "https://api.elevenlabs.io/v1",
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
                        ui.selectable_value(
                            &mut self.aligner,
                            aligner,
                            text(ui, aligner.label()),
                        );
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
                    "https://api.openai.com/v1",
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
                    "whisper-1",
                );
                field_ui(ui, "gui-narration-language", &mut self.whisper_language, "en");
            },
            AlignerKind::LocalOnnx => {
                path_ui(ui, "gui-narration-path-sensevoice", &mut self.alignment_model, &["onnx"], false);
                path_ui(ui, "gui-narration-path-tokens", &mut self.alignment_tokens, &["txt"], false);
                path_ui(ui, "gui-narration-path-lexicon", &mut self.alignment_lexicon, &["json"], false);
            },
            AlignerKind::Command => {
                path_ui(ui, "gui-narration-path-aligner", &mut self.aligner_program, &[], false);
                ui.label(crate::app::i18n::text(ui, "gui-narration-provider-args"));
                ui.add(
                    TextEdit::multiline(&mut self.aligner_arguments)
                        .desired_rows(2)
                        .desired_width(400.0),
                );
                path_ui(ui, "gui-narration-path-lexicon", &mut self.alignment_lexicon, &["json"], false);
            },
        }

        ui.add_space(4.0);
        let mut save_error = None;
        ui.horizontal(|ui| {
            if ui.button(text(ui, "gui-narration-save-settings")).clicked() {
                let cfg = self.to_config_best_effort();
                match cfg.save_default() {
                    Ok(_) => self.settings_saved = true,
                    Err(err) => {
                        save_error = Some(StatusText::message(
                            "gui-narration-worker-detail",
                            [("detail", err.to_string())],
                        ));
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

    fn synthesis_request(&self) -> Result<Operation, StatusText> {
        if self.voice.trim().is_empty() {
            return Err(StatusText::message("gui-narration-voice-required", []));
        }
        let provider = self.provider_config()?;
        let aligner = if provider.has_native_timestamps() {
            AlignerConfig::None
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

    fn import_ui(&mut self, ui: &mut Ui, folder: &Path) -> Option<Result<Operation, StatusText>> {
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
            let timing = path(&self.timing)
                .map(|path| folder.join(path))
                .or_else(|| {
                    let sidecar = audio.with_extension("speech.json");
                    sidecar.is_file().then_some(sidecar)
                })
                .map_or_else(|| self.import_timing(), ImportTiming::Sidecar);
            self.recording.clear();
            self.timing.clear();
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

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}
