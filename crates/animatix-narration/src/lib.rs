//! Native Rust narration synthesis, speech alignment, take caching, and chapter assembly.
//!
//! Shared by `animatix-cli` and `animatix-gui`, replacing all legacy embedded Python scripts.

pub mod aligner;
pub mod cache;
pub mod config;
pub mod error;
pub mod pcm;
pub mod pipeline;
pub mod provider;
pub mod timeline;

#[cfg(test)]
mod tests;

pub use aligner::{SpeechAligner, build_aligner};
pub use cache::{CACHE_VERSION, ChapterReceipt, TakeCache, TakeCacheKey, TakeRecord, VerifiedTake};
pub use config::{
    AlignerConfig, DEFAULT_EDGE_VOICE, DEFAULT_ELEVENLABS_BASE_URL, DEFAULT_ELEVENLABS_MODEL,
    DEFAULT_OPENAI_BASE_URL, DEFAULT_OPENAI_TTS_MODEL, DEFAULT_WHISPER_MODEL, NarrationConfig,
    ProviderConfig, default_config_path, resolve_secret,
};
pub use error::{NarrationError, Result};
pub use pcm::{ASR_SAMPLE_RATE, SAMPLE_RATE, format_signed_rate, parse_signed_rate};
pub use pipeline::{
    AdoptedChapter, AuditionEntry, AuditionManifest, AuditionResult, BuildChapterResult,
    CandidateReceipt, ChapterBaseline, NarrationPipeline, ParagraphTakeSource, PreparedCandidate,
    ProgressCallback, ProgressEvent, RetakeResult, RevisionStateFile, assemble_sentences,
};
pub use provider::{
    ProviderCapabilities, SynthesisRequest, SynthesizedTake, TtsProvider, VoiceInfo, build_provider,
};
pub use timeline::{
    ChapterState, ChapterTimeline, ChapterTranscript, Lexicon, MarkerDelta, MarkerTarget,
    ParagraphTake, Region, SegmentRange, SentenceSpec, TimedWord, TimelineSegment, authored_words,
    clean_word, marker_report, match_tokens_to_words, normalized_text, parse_chapter_manifest,
    parse_chapter_manifest_with_default_voice, parse_chapter_manifest_with_defaults,
    parse_sidecar_words, read_chapter_manifest, read_chapter_manifest_with_default_voice,
    read_chapter_manifest_with_defaults, rebase_markers, resolve_marker, validate_words,
};

/// Build a `ureq::Agent` configured with the OS/platform TLS certificate
/// verifier so `SSL_CERT_FILE` and native CA trust stores work consistently
/// with `tungstenite`'s `rustls-tls-native-roots`.
pub(crate) fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(15)))
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent()
}
