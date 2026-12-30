use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use base64::Engine;

use crate::aligner::SpeechAligner;
use crate::aligner::whisper_api::parse_whisper_transcription_response;
use crate::cache::{TakeCache, TakeCacheKey, VerifiedTake};
use crate::config::{AlignerConfig, NarrationConfig, ProviderConfig, resolve_secret};
use crate::error::{NarrationError, Result};
use crate::pcm::{
    SAMPLE_RATE, decode_wav_bytes_to_24k_mono, encode_wav_bytes, format_signed_rate,
    pcm_i16_to_bytes, read_wav_pcm, resample_24k_to_16k_f32, slice_samples, tempo_filters,
    write_wav_clips, write_wav_pcm,
};
use crate::pipeline::{ChapterBaseline, NarrationPipeline, ParagraphTakeSource};
use crate::provider::edge::{
    build_ssml_message, extract_audio_payload, generate_sec_ms_gec_at, parse_text_frame,
};
use crate::provider::elevenlabs::{
    ElevenLabsAlignment, ElevenLabsResponse, group_characters_into_words, parse_elevenlabs_payload,
};
use crate::provider::{
    ProviderCapabilities, SynthesisRequest, SynthesizedTake, TtsProvider, VoiceInfo,
};
use crate::timeline::{
    ChapterTimeline, Lexicon, MarkerTarget, Region, SentenceSpec, TimedWord, authored_words,
    build_speech_segment, marker_report, match_tokens_to_words, normalized_text,
    parse_chapter_manifest, resolve_marker, validate_words,
};

struct MockNativeProvider {
    id: String,
    revision: String,
    calls: Arc<AtomicUsize>,
    extra_frames: usize,
}

impl MockNativeProvider {
    fn new(calls: Arc<AtomicUsize>) -> Self {
        Self {
            id: "mock-native".into(),
            revision: "v1".into(),
            calls,
            extra_frames: 0,
        }
    }
}

impl TtsProvider for MockNativeProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn revision(&self) -> &str {
        &self.revision
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            native_word_timestamps: true,
            supports_rate: true,
            requires_network: false,
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>> {
        Ok(vec![VoiceInfo {
            id: "mock-voice".into(),
            name: "Mock Voice".into(),
            locale: Some("en-US".into()),
            gender: None,
        }])
    }

    fn synthesize(&self, req: &SynthesisRequest, cancel: &AtomicBool) -> Result<SynthesizedTake> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        let tokens: Vec<&str> = req.text.split_whitespace().collect();
        let per_word = 4_800usize + self.extra_frames; // 0.2s per word at 24 kHz
        let total = (tokens.len() * per_word).max(2_400);
        let pcm = vec![120i16; total];
        let mut words = Vec::with_capacity(tokens.len());
        for (i, tok) in tokens.iter().enumerate() {
            let start = (i * per_word) as f64 / f64::from(SAMPLE_RATE);
            let end = ((i + 1) * per_word) as f64 / f64::from(SAMPLE_RATE);
            words.push(TimedWord {
                word: (*tok).to_owned(),
                start,
                end,
                confidence: Some(0.98),
            });
        }
        Ok(SynthesizedTake {
            pcm,
            words: Some(words),
        })
    }
}

struct MockAudioOnlyProvider {
    calls: Arc<AtomicUsize>,
}

impl TtsProvider for MockAudioOnlyProvider {
    fn id(&self) -> &str {
        "mock-audio-only"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            native_word_timestamps: false,
            supports_rate: true,
            requires_network: false,
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>> {
        Ok(Vec::new())
    }

    fn synthesize(&self, _req: &SynthesisRequest, cancel: &AtomicBool) -> Result<SynthesizedTake> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(SynthesizedTake {
            pcm: vec![80i16; 12_000], // 0.5s at 24 kHz
            words: None,
        })
    }
}

struct MockAligner {
    calls: Arc<AtomicUsize>,
}

impl SpeechAligner for MockAligner {
    fn id(&self) -> &str {
        "mock-aligner"
    }

    fn align(
        &self,
        pcm_16k: &[f32],
        script_text: &str,
        _lexicon: &Lexicon,
        cancel: &AtomicBool,
    ) -> Result<Vec<TimedWord>> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        let duration = pcm_16k.len() as f64 / 16_000.0;
        let tokens: Vec<&str> = script_text.split_whitespace().collect();
        let step = duration / tokens.len().max(1) as f64;
        Ok(tokens
            .into_iter()
            .enumerate()
            .map(|(i, w)| TimedWord {
                word: w.to_owned(),
                start: i as f64 * step,
                end: ((i + 1) as f64 * step).min(duration),
                confidence: Some(0.95),
            })
            .collect())
    }
}

#[test]
fn pcm_wav_roundtrip_slicing_and_resampling() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("clips.wav");
    let clip_a = vec![100i16; 2400];
    let clip_b = vec![-200i16; 1200];
    write_wav_clips(&wav, &[(&clip_a, 600), (&clip_b, 0)]).unwrap();

    let loaded = read_wav_pcm(&wav).unwrap();
    assert_eq!(loaded.len(), 2400 + 600 + 1200);
    assert_eq!(slice_samples(&loaded, 0, 2400), clip_a.as_slice());
    assert_eq!(slice_samples(&loaded, 2400, 3000), vec![0i16; 600].as_slice());
    assert_eq!(slice_samples(&loaded, 3000, 4200), clip_b.as_slice());

    // Pure-Rust WAV resampling: 48 kHz mono -> 24 kHz mono
    let samples_48k = vec![1000i16; 4800];
    let bytes_48k = encode_wav_bytes(&samples_48k, 48_000).unwrap();
    let resampled_24k = decode_wav_bytes_to_24k_mono(&bytes_48k).unwrap();
    assert_eq!(resampled_24k.len(), 2400);

    // 24 kHz -> 16 kHz f32
    let pcm_16k = resample_24k_to_16k_f32(&loaded).unwrap();
    assert_eq!(pcm_16k.len(), (4200.0 * 16_000.0 / 24_000.0) as usize);

    assert_eq!(format_signed_rate("+0%").unwrap(), "+0%");
    assert_eq!(format_signed_rate("-12%").unwrap(), "-12%");
    assert!(format_signed_rate("-100%").is_err());
    assert!(format_signed_rate("12%").is_err());
    assert_eq!(tempo_filters("+0%").unwrap(), Vec::<String>::new());
    assert_eq!(tempo_filters("-75%").unwrap().len(), 2); // atempo=0.5, atempo=0.5
}

#[test]
fn lexicon_grouping_and_alias_alignment() {
    let lex = Lexicon::parse(r#"{"照片": [], "它": ["他"]}"#).unwrap();
    assert_eq!(
        authored_words("左边是一张照片，它很可爱。", &lex),
        vec!["左", "边", "是", "一", "张", "照片", "它", "很", "可", "爱"]
    );
    assert_eq!(normalized_text("ＡＢＣ 123！"), "abc123");

    let tokens: Vec<String> = vec![
        "<|zh|>", "左", "边", "是", "一", "张", "照", "片", "他", "很", "可", "爱",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let timestamps = vec![0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1];
    let words =
        match_tokens_to_words("左边是一张照片，它很可爱。", &tokens, &timestamps, 1.3, &lex)
            .unwrap();
    assert_eq!(words.len(), 10);
    assert_eq!(words[5].word, "照片");
    assert!((words[5].start - 0.6).abs() < 1e-6);
    assert!((words[5].end - 0.8).abs() < 1e-6);
    assert_eq!(words[6].word, "它");
    assert!((words[6].start - 0.8).abs() < 1e-6);
}

#[test]
fn chapter_manifest_marker_resolution_and_delta_report() {
    let json = r#"{
        "voice": "en-US-AndrewMultilingualNeural",
        "rate": "+0%",
        "sentences": [
            {
                "id": "opening",
                "text": "Welcome to the demo of the engine.",
                "pause_after": 0.2,
                "markers": {
                    "welcome": "Welcome",
                    "second_the": { "word": "the", "occurrence": 2 }
                }
            }
        ]
    }"#;
    let sentences = parse_chapter_manifest(json, false).unwrap();
    assert_eq!(sentences.len(), 1);

    let words = vec![
        TimedWord {
            word: "Welcome".into(),
            start: 0.0,
            end: 0.2,
            confidence: None,
        },
        TimedWord {
            word: "to".into(),
            start: 0.2,
            end: 0.3,
            confidence: None,
        },
        TimedWord {
            word: "the".into(),
            start: 0.3,
            end: 0.4,
            confidence: None,
        },
        TimedWord {
            word: "demo".into(),
            start: 0.4,
            end: 0.6,
            confidence: None,
        },
        TimedWord {
            word: "of".into(),
            start: 0.6,
            end: 0.7,
            confidence: None,
        },
        TimedWord {
            word: "the".into(),
            start: 0.7,
            end: 0.8,
            confidence: None,
        },
        TimedWord {
            word: "engine.".into(),
            start: 0.8,
            end: 1.0,
            confidence: None,
        },
    ];
    let validated = validate_words(&words, 24_000).unwrap();
    assert_eq!(
        resolve_marker("welcome", &MarkerTarget::Word("welcome".into()), &validated).unwrap(),
        0.0
    );
    assert_eq!(
        resolve_marker(
            "second_the",
            &MarkerTarget::Occurrence {
                word: "the".into(),
                occurrence: 2
            },
            &validated
        )
        .unwrap(),
        0.7
    );

    let prev = BTreeMap::from([("a".into(), 1.0), ("b".into(), 2.0)]);
    let curr = BTreeMap::from([("a".into(), 1.25), ("c".into(), 3.0)]);
    let deltas = marker_report(&prev, &curr);
    assert_eq!(deltas.len(), 3);
    assert_eq!(deltas[0].marker, "a");
    assert_eq!(deltas[0].delta, Some(0.25));
    assert_eq!(deltas[1].marker, "b");
    assert_eq!(deltas[1].after, None);
    assert_eq!(deltas[2].marker, "c");
    assert_eq!(deltas[2].before, None);
}

#[test]
fn cache_hit_invalidation_and_corruption_detection() {
    let dir = tempfile::tempdir().unwrap();
    let cache = TakeCache::new(dir.path().join("chapter.takes"));
    cache.ensure_dir().unwrap();
    let scratch = tempfile::tempdir().unwrap();

    let key1 = TakeCacheKey {
        text: "Hello world.",
        provider_id: "edge-tts",
        voice: "en-US-AndrewMultilingualNeural",
        rate: "+0%",
        revision: "v1",
    };
    let key2 = TakeCacheKey {
        revision: "v2",
        ..key1
    };
    let id1 = key1.input_id().unwrap();
    let id2 = key2.input_id().unwrap();
    assert_ne!(id1, id2);

    let take = VerifiedTake {
        input_id: id1.clone(),
        pcm: vec![42i16; 4800],
        words: vec![TimedWord {
            word: "Hello".into(),
            start: 0.0,
            end: 0.1,
            confidence: None,
        }],
    };
    let record = cache.store_take(scratch.path(), "s1", &take, true).unwrap();
    assert!(cache.load_take(&record, &id1).is_some());
    assert!(cache.load_checkpoint("s1", &id1).is_some());
    // Different revision invalidates cache hit
    assert!(cache.load_take(&record, &id2).is_none());

    // Tampering with cached WAV invalidates cache hit
    write_wav_pcm(&cache.pcm_path(&record.pcm), &vec![99i16; 4800]).unwrap();
    assert!(cache.load_take(&record, &id1).is_none());
}

#[test]
fn pipeline_build_cache_reuse_audition_and_retake_with_marker_deltas() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = dir.path().join("media/chapter");
    let calls = Arc::new(AtomicUsize::new(0));
    let pipeline = NarrationPipeline::new(
        Box::new(MockNativeProvider::new(Arc::clone(&calls))),
        None,
        Lexicon::default(),
        None,
    );

    let sentences = vec![
        SentenceSpec {
            id: "opening".into(),
            text: "Hello world.".into(),
            voice: "v1".into(),
            rate: "+0%".into(),
            pause_after: 0.25,
            markers: BTreeMap::from([("hello".into(), MarkerTarget::Word("Hello".into()))]),
        },
        SentenceSpec {
            id: "next".into(),
            text: "Second line here.".into(),
            voice: "v1".into(),
            rate: "+0%".into(),
            pause_after: 0.0,
            markers: BTreeMap::from([("second".into(), MarkerTarget::Word("Second".into()))]),
        },
    ];

    let cancel = AtomicBool::new(false);
    let built = pipeline.build_chapter(&sentences, &prefix, &cancel, None).unwrap();
    assert_eq!(built.synthesized, 2);
    assert_eq!(built.reused, 0);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(built.wav.is_file());
    assert!(built.transcript_path.is_file());

    // Verify .speech.json is compatible with animatix_text::transcript::parse_transcript_auto
    let raw_json = std::fs::read_to_string(&built.transcript_path).unwrap();
    let parsed = animatix_text::transcript::parse_transcript_auto(&raw_json).unwrap();
    assert_eq!(parsed.segments.len(), 2);
    assert_eq!(parsed.find_marker("hello"), Some(0.0));
    assert!(parsed.find_marker("second").unwrap() > 0.5);
    assert_eq!(built.transcript.to_speech_transcript().segments.len(), 2);

    // Second build reuses both cached takes without calling provider
    let rebuilt = pipeline.build_chapter(&sentences, &prefix, &cancel, None).unwrap();
    assert_eq!(rebuilt.synthesized, 0);
    assert_eq!(rebuilt.reused, 2);
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // Audition two candidates for "opening"
    let audition_dir = dir.path().join("reads/opening");
    let audition = pipeline
        .audition(
            &sentences,
            "opening",
            &["v1@+0%".into(), "v2@-10%".into()],
            &audition_dir,
            &cancel,
            None,
        )
        .unwrap();
    assert_eq!(audition.entries.len(), 2);
    assert!(audition.comparison_wav.is_file());
    assert_eq!(calls.load(Ordering::SeqCst), 4);

    // Retake "opening" from audition candidate 2 (after updating voice/rate in manifest)
    let mut updated = sentences.clone();
    updated[0].voice = "v2".into();
    updated[0].rate = "-10%".into();
    let retake = pipeline
        .retake(&updated, "opening", &prefix, Some((&audition_dir, 2)), &cancel, None)
        .unwrap();
    assert!(retake.audition_applied);
    assert_eq!(retake.synthesized, 0);
    assert_eq!(retake.reused, 1);
    assert_eq!(calls.load(Ordering::SeqCst), 4);

    // Retake with longer audio shifts the "second" marker and reports the delta
    let longer_pipeline = NarrationPipeline::new(
        Box::new(MockNativeProvider {
            id: "mock-native".into(),
            revision: "v1".into(),
            calls: Arc::clone(&calls),
            extra_frames: 4_800, // +0.2s per word => +0.4s for 2 words
        }),
        None,
        Lexicon::default(),
        None,
    );
    let shifted = longer_pipeline
        .retake(&updated, "opening", &prefix, None, &cancel, None)
        .unwrap();
    assert_eq!(shifted.affected_markers.len(), 1);
    assert_eq!(shifted.affected_markers[0].marker, "second");
    assert!((shifted.affected_markers[0].delta.unwrap() - 0.4).abs() < 1e-6);
}

#[test]
fn pipeline_aligns_when_provider_lacks_native_timestamps() {
    let synth_calls = Arc::new(AtomicUsize::new(0));
    let align_calls = Arc::new(AtomicUsize::new(0));

    // Without aligner -> AlignmentRequired
    let no_aligner = NarrationPipeline::new(
        Box::new(MockAudioOnlyProvider {
            calls: Arc::clone(&synth_calls),
        }),
        None,
        Lexicon::default(),
        None,
    );
    let sentence = SentenceSpec {
        id: "s1".into(),
        text: "Hello world".into(),
        voice: "alloy".into(),
        rate: "+0%".into(),
        pause_after: 0.0,
        markers: BTreeMap::new(),
    };
    let cancel = AtomicBool::new(false);
    let err = no_aligner.synthesize_sentence(&sentence, &cancel, None).unwrap_err();
    assert!(matches!(err, NarrationError::AlignmentRequired));

    // With mock aligner -> succeeds
    let with_aligner = NarrationPipeline::new(
        Box::new(MockAudioOnlyProvider {
            calls: Arc::clone(&synth_calls),
        }),
        Some(Box::new(MockAligner {
            calls: Arc::clone(&align_calls),
        })),
        Lexicon::default(),
        None,
    );
    let take = with_aligner.synthesize_sentence(&sentence, &cancel, None).unwrap();
    assert_eq!(align_calls.load(Ordering::SeqCst), 1);
    assert_eq!(take.words.len(), 2);
    assert_eq!(take.words[0].word, "Hello");
    assert_eq!(take.words[1].word, "world");
}

#[test]
fn prepare_and_adopt_paragraph_take_reconciles_and_rebases_markers() {
    let dir = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let pipeline = NarrationPipeline::new(
        Box::new(MockNativeProvider::new(calls)),
        None,
        Lexicon::default(),
        None,
    );
    let cancel = AtomicBool::new(false);

    let sentences = vec![
        SentenceSpec {
            id: "p_0000000000000001_1".into(),
            text: "Hello world.".into(),
            voice: "v1".into(),
            rate: "+0%".into(),
            pause_after: 0.0,
            markers: BTreeMap::new(),
        },
        SentenceSpec {
            id: "p_0000000000000002_1".into(),
            text: "Again here.".into(),
            voice: "v1".into(),
            rate: "+0%".into(),
            pause_after: 0.0,
            markers: BTreeMap::new(),
        },
    ];

    let cand1 = dir.path().join("cand1");
    pipeline
        .prepare_paragraph_take(
            &sentences[0],
            ParagraphTakeSource::Synthesize {
                voice: "v1",
                rate: "+0%",
            },
            &cand1,
            &cancel,
        )
        .unwrap();

    let out1 = dir.path().join("rev1");
    let adopted1 = pipeline
        .adopt_paragraph_take(
            &sentences,
            &sentences[0].id,
            &cand1,
            "10000000000000000000000000000000",
            ChapterBaseline::Empty,
            None,
            &out1,
            &cancel,
        )
        .unwrap();
    assert_eq!(
        adopted1.parts.get(&sentences[0].id).map(String::as_str),
        Some("10000000000000000000000000000000")
    );

    // Adopt second paragraph on top of managed baseline
    let cand2 = dir.path().join("cand2");
    pipeline
        .prepare_paragraph_take(
            &sentences[1],
            ParagraphTakeSource::Synthesize {
                voice: "v1",
                rate: "+0%",
            },
            &cand2,
            &cancel,
        )
        .unwrap();
    let out2 = dir.path().join("rev2");
    let bindings = HashMap::from([
        ("10000000000000000000000000000000".into(), sentences[0].id.clone()),
        ("20000000000000000000000000000000".into(), sentences[1].id.clone()),
    ]);
    let adopted2 = pipeline
        .adopt_paragraph_take(
            &sentences,
            &sentences[1].id,
            &cand2,
            "20000000000000000000000000000000",
            ChapterBaseline::Managed {
                audio: &adopted1.audio,
                transcript: &adopted1.transcript,
                layout_json: &adopted1.layout_json,
            },
            Some(&bindings),
            &out2,
            &cancel,
        )
        .unwrap();
    assert_eq!(adopted2.parts.len(), 2);

    let transcript_str = std::fs::read_to_string(&adopted2.transcript).unwrap();
    let parsed = animatix_text::transcript::parse_transcript_auto(&transcript_str).unwrap();
    assert_eq!(parsed.segments.len(), 2);
    assert_eq!(parsed.segments[0].text, "Hello world.");
    assert_eq!(parsed.segments[1].text, "Again here.");
    assert!(parsed.narration_takes.is_some());
}

#[test]
fn chapter_timeline_state_roundtrip_and_marker_rebasing() {
    let words_old = vec![
        TimedWord {
            word: "Alpha".into(),
            start: 0.0,
            end: 0.5,
            confidence: None,
        },
        TimedWord {
            word: "Beta".into(),
            start: 0.5,
            end: 1.0,
            confidence: None,
        },
    ];
    let seg_old = build_speech_segment("Alpha Beta", &words_old, 0, 0);
    let mut timeline = ChapterTimeline {
        order: vec!["p1".into()],
        takes: HashMap::new(),
        leading: Region::default(),
    };
    let s1 = SentenceSpec {
        id: "p1".into(),
        text: "Alpha Beta".into(),
        voice: "v1".into(),
        rate: "+0%".into(),
        pause_after: 0.0,
        markers: BTreeMap::new(),
    };
    timeline.adopt_take(
        &s1,
        Region {
            pcm: vec![1i16; 24_000],
            segments: vec![seg_old],
            markers: BTreeMap::from([("mid_beta".into(), 0.75)]),
        },
        Some("v1".into()),
        Some("+0%".into()),
        None,
    );

    let (clips, _) = timeline.assemble();
    let full_pcm: Vec<i16> = clips.into_iter().flat_map(|(c, _)| c).collect();
    let state = timeline.state();
    let restored = ChapterTimeline::from_state(&state, &full_pcm).unwrap();
    assert_eq!(restored.order, timeline.order);
    assert_eq!(restored.takes["p1"].speech.markers["mid_beta"], 0.75);

    // Adopt a faster take (half duration): inherited marker "mid_beta" should rebase to ~0.375s
    let words_new = vec![
        TimedWord {
            word: "Alpha".into(),
            start: 0.0,
            end: 0.25,
            confidence: None,
        },
        TimedWord {
            word: "Beta".into(),
            start: 0.25,
            end: 0.5,
            confidence: None,
        },
    ];
    let seg_new = build_speech_segment("Alpha Beta", &words_new, 0, 0);
    timeline.adopt_take(
        &s1,
        Region {
            pcm: vec![2i16; 12_000],
            segments: vec![seg_new],
            markers: BTreeMap::new(),
        },
        Some("v1".into()),
        Some("+100%".into()),
        None,
    );
    let rebased = timeline.takes["p1"].speech.markers["mid_beta"];
    assert!((rebased - 0.375).abs() < 1e-4, "expected ~0.375, got {rebased}");
}

#[test]
fn elevenlabs_and_whisper_and_edge_protocol_parsing() {
    // ElevenLabs character alignment -> word timestamps + pcm_24000 base64
    let alignment = ElevenLabsAlignment {
        characters: vec!["H", "i", " ", "t", "h", "e", "r", "e", "!"]
            .into_iter()
            .map(String::from)
            .collect(),
        character_start_times_seconds: vec![0.0, 0.05, 0.1, 0.12, 0.15, 0.18, 0.21, 0.24, 0.27],
        character_end_times_seconds: vec![0.05, 0.1, 0.12, 0.15, 0.18, 0.21, 0.24, 0.27, 0.32],
    };
    let words = group_characters_into_words(&alignment).unwrap();
    assert_eq!(words.len(), 2);
    assert_eq!(words[0].word, "Hi");
    assert!((words[0].start - 0.0).abs() < 1e-6);
    assert!((words[0].end - 0.1).abs() < 1e-6);
    assert_eq!(words[1].word, "there!");
    assert!((words[1].start - 0.12).abs() < 1e-6);
    assert!((words[1].end - 0.32).abs() < 1e-6);

    let pcm_bytes = pcm_i16_to_bytes(&vec![10i16; 2400]);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&pcm_bytes);
    let resp = ElevenLabsResponse {
        audio_base64: b64,
        alignment: Some(alignment),
        normalized_alignment: None,
    };
    let take = parse_elevenlabs_payload(resp, None).unwrap();
    assert_eq!(take.pcm.len(), 2400);
    assert_eq!(take.words.unwrap().len(), 2);

    // Whisper API response parsing
    let whisper_json = serde_json::json!({
        "text": "Hello world",
        "words": [
            {"word": "Hello", "start": 0.05, "end": 0.35},
            {"word": "world", "start": 0.40, "end": 0.85}
        ]
    });
    let whisper_words = parse_whisper_transcription_response(&whisper_json).unwrap();
    assert_eq!(whisper_words.len(), 2);
    assert_eq!(whisper_words[1].word, "world");

    // Edge TTS helpers: Sec-MS-GEC determinism, SSML escaping, binary framing, metadata frame
    let gec = generate_sec_ms_gec_at(1_700_000_000);
    assert_eq!(gec.len(), 64);
    assert!(gec.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()));

    let ssml = build_ssml_message("req1", "ts", "en-US-AvaNeural", "-10%", "A < B & C");
    assert!(ssml.contains("A &lt; B &amp; C"));
    assert!(ssml.contains("rate='-10%'"));

    let header = b"Path:audio\r\nContent-Type:audio/mpeg";
    let mut frame = (header.len() as u16).to_be_bytes().to_vec();
    frame.extend_from_slice(header);
    frame.extend_from_slice(&[1, 2, 3, 4]);
    assert_eq!(extract_audio_payload(&frame), Some(&[1u8, 2, 3, 4][..]));

    let meta_frame = "Path:audio.metadata\r\n\r\n{\"Metadata\":[{\"Type\":\"WordBoundary\",\"Data\":{\"Offset\":500000,\"Duration\":2500000,\"text\":{\"Text\":\"Hello\"}}}]}";
    let mut edge_words = Vec::new();
    assert_eq!(parse_text_frame(meta_frame, &mut edge_words).unwrap(), Some(false));
    assert_eq!(edge_words.len(), 1);
    assert_eq!(edge_words[0].word, "Hello");
    assert!((edge_words[0].start - 0.05).abs() < 1e-6);
    assert!((edge_words[0].end - 0.30).abs() < 1e-6);
    assert_eq!(parse_text_frame("Path:turn.end\r\n\r\n", &mut edge_words).unwrap(), Some(true));
}

#[test]
fn config_toml_roundtrip_and_secret_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("animatix.toml");
    std::fs::write(&cfg_path, "[lint]\ndisabled = [\"W001\"]\n").unwrap();
    let cfg = NarrationConfig {
        provider: ProviderConfig::OpenAiCompat {
            base_url: "http://127.0.0.1:8880/v1".into(),
            api_key: "env:MY_LOCAL_KEY".into(),
            model: "kokoro".into(),
            voice: Some("af_heart".into()),
            response_format: Some("wav".into()),
        },
        aligner: AlignerConfig::WhisperApi {
            base_url: "https://api.openai.com/v1".into(),
            api_key: "env:OPENAI_API_KEY".into(),
            model: "whisper-1".into(),
            language: Some("en".into()),
        },
        default_voice: Some("af_heart".into()),
        default_rate: "-5%".into(),
    };
    cfg.save_to(&cfg_path).unwrap();
    let loaded = NarrationConfig::load_from(&cfg_path).unwrap();
    assert_eq!(loaded, cfg);
    let saved_text = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(saved_text.contains("[lint]"));
    assert!(saved_text.contains("[narration]"));

    assert_eq!(resolve_secret("").unwrap(), None);
    assert_eq!(resolve_secret("runtime-token").unwrap(), Some("runtime-token".into()));
    assert!(resolve_secret("env:ANIMATIX_DEFINITELY_UNSET_VAR_XYZ").is_err());
}

#[cfg(unix)]
#[test]
fn command_provider_executes_stdin_json_protocol() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let script_path = dir.path().join("fake-provider.sh");
    let seed_wav = dir.path().join("seed.wav");
    write_wav_pcm(&seed_wav, &vec![50i16; 4_800]).unwrap();

    // Portable POSIX shell script that parses "audio" and "words" paths from stdin JSON.
    let script = format!(
        r#"#!/bin/sh
set -eu
input="$(cat)"
audio="$(printf '%s' "$input" | sed -n 's/.*"audio":"\([^"]*\)".*/\1/p')"
words="$(printf '%s' "$input" | sed -n 's/.*"words":"\([^"]*\)".*/\1/p')"
cp "{}" "$audio"
printf '[{{"word":"Hello","start":0.01,"end":0.15}}]\n' > "$words"
"#,
        seed_wav.display()
    );
    std::fs::write(&script_path, script).unwrap();
    let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).unwrap();

    let cfg = NarrationConfig {
        provider: ProviderConfig::Command {
            executable: script_path.to_string_lossy().into_owned(),
            args: Vec::new(),
            revision: "shell-v1".into(),
            working_dir: Some(dir.path().to_path_buf()),
        },
        aligner: AlignerConfig::None,
        default_voice: None,
        default_rate: "+0%".into(),
    };
    let pipeline = NarrationPipeline::from_config(&cfg, None).unwrap();
    let sentence = SentenceSpec {
        id: "s1".into(),
        text: "Hello".into(),
        voice: "custom".into(),
        rate: "+0%".into(),
        pause_after: 0.0,
        markers: BTreeMap::new(),
    };
    let cancel = AtomicBool::new(false);
    let take = pipeline.synthesize_sentence(&sentence, &cancel, None).unwrap();
    assert_eq!(take.pcm.len(), 4_800);
    assert_eq!(take.words.len(), 1);
    assert_eq!(take.words[0].word, "Hello");
}

#[test]
fn http_agent_uses_platform_verifier_root_certs() {
    let agent = crate::http_agent();
    assert!(
        matches!(agent.config().tls_config().root_certs(), ureq::tls::RootCerts::PlatformVerifier),
        "narration HTTP agent must use RootCerts::PlatformVerifier"
    );
}

#[test]
fn retake_from_audition_succeeds_without_manual_voice_rate_edit_and_supports_force_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = dir.path().join("media/chapter");
    let calls = Arc::new(AtomicUsize::new(0));
    let pipeline = NarrationPipeline::new(
        Box::new(MockNativeProvider::new(Arc::clone(&calls))),
        None,
        Lexicon::default(),
        None,
    );
    let cancel = AtomicBool::new(false);
    let sentences = vec![SentenceSpec {
        id: "opening".into(),
        text: "Hello world.".into(),
        voice: "v1".into(),
        rate: "+0%".into(),
        pause_after: 0.0,
        markers: BTreeMap::from([("hello".into(), MarkerTarget::Word("Hello".into()))]),
    }];

    pipeline.build_chapter(&sentences, &prefix, &cancel, None).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let audition_dir = dir.path().join("reads/opening");
    pipeline
        .audition(
            &sentences,
            "opening",
            &["v1@+0%".into(), "v2@-10%".into()],
            &audition_dir,
            &cancel,
            None,
        )
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    // Overwriting without force fails cleanly
    let dup_err = pipeline
        .audition(&sentences, "opening", &["v3@+5%".into()], &audition_dir, &cancel, None)
        .unwrap_err();
    assert!(dup_err.to_string().contains("--force"));

    // Overwriting with force succeeds and replaces the bundle
    let forced = pipeline
        .audition_with_overwrite(
            &sentences,
            "opening",
            &["v1@+0%".into(), "v2@-10%".into()],
            &audition_dir,
            true,
            &cancel,
            None,
        )
        .unwrap();
    assert_eq!(forced.entries.len(), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 5);

    // Retake candidate 2 directly WITHOUT editing sentences[0].voice or sentences[0].rate
    let retake = pipeline
        .retake(&sentences, "opening", &prefix, Some((&audition_dir, 2)), &cancel, None)
        .unwrap();
    assert!(retake.audition_applied);
    assert_eq!(retake.synthesized, 0);
    assert_eq!(calls.load(Ordering::SeqCst), 5);

    // Mismatched text still fails with a clear diagnostic
    let mut edited_text = sentences.clone();
    edited_text[0].text = "Different text.".into();
    let err = pipeline
        .retake(&edited_text, "opening", &prefix, Some((&audition_dir, 2)), &cancel, None)
        .unwrap_err();
    assert!(err.to_string().contains("audition text does not match"));
}

#[test]
fn resolve_marker_supports_cjk_subtoken_fallback_and_helpful_error() {
    let words = vec![
        TimedWord {
            word: "欢迎使用".into(),
            start: 0.0,
            end: 0.8,
            confidence: None,
        },
        TimedWord {
            word: "动画引擎。".into(),
            start: 0.8,
            end: 1.6,
            confidence: None,
        },
    ];
    // "引擎" starts at char index 2 of 4 in "动画引擎" => 0.8 + 0.8 * (2/4) = 1.2
    let t = resolve_marker("engine", &MarkerTarget::Word("引擎".into()), &words).unwrap();
    assert!((t - 1.2).abs() < 1e-6, "expected 1.2, got {t}");

    // Missing marker includes spoken words preview
    let err = resolve_marker("missing", &MarkerTarget::Word("不存在".into()), &words).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("spoken words:"));
    assert!(msg.contains("动画引擎。"));
}

#[test]
fn preflight_alignment_fails_before_invoking_audio_only_provider() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = dir.path().join("media/chapter");
    let synth_calls = Arc::new(AtomicUsize::new(0));
    let pipeline = NarrationPipeline::new(
        Box::new(MockAudioOnlyProvider {
            calls: Arc::clone(&synth_calls),
        }),
        None,
        Lexicon::default(),
        None,
    );
    let cancel = AtomicBool::new(false);
    let sentences = vec![SentenceSpec {
        id: "s1".into(),
        text: "Hello world.".into(),
        voice: "alloy".into(),
        rate: "+0%".into(),
        pause_after: 0.0,
        markers: BTreeMap::new(),
    }];

    let err = pipeline.build_chapter(&sentences, &prefix, &cancel, None).unwrap_err();
    assert!(matches!(err, NarrationError::AlignmentRequired));
    assert_eq!(synth_calls.load(Ordering::SeqCst), 0);

    let err = pipeline
        .audition(&sentences, "s1", &["alloy@+0%".into()], &dir.path().join("aud"), &cancel, None)
        .unwrap_err();
    assert!(matches!(err, NarrationError::AlignmentRequired));
    assert_eq!(synth_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn manifest_uses_config_effective_default_voice_fallback() {
    let cfg = NarrationConfig {
        provider: ProviderConfig::OpenAiCompat {
            base_url: "http://127.0.0.1:8880/v1".into(),
            api_key: String::new(),
            model: "kokoro".into(),
            voice: Some("zf_xiaoxiao".into()),
            response_format: None,
        },
        aligner: AlignerConfig::None,
        default_voice: Some("af_heart".into()),
        default_rate: "+0%".into(),
    };
    assert_eq!(cfg.effective_default_voice(), Some("zf_xiaoxiao"));

    let json = r#"{"sentences": [{"id": "s1", "text": "Hello."}]}"#;
    let sentences = crate::parse_chapter_manifest_with_default_voice(
        json,
        false,
        cfg.effective_default_voice(),
    )
    .unwrap();
    assert_eq!(sentences[0].voice, "zf_xiaoxiao");
}

#[test]
fn edge_ssml_derives_xml_lang_and_formats_real_utc_date() {
    use crate::provider::edge::{build_ssml_message, format_rfc2822_utc, ssml_lang_from_voice};

    assert_eq!(ssml_lang_from_voice("zh-CN-XiaoxiaoNeural"), "zh-CN");
    assert_eq!(ssml_lang_from_voice("sr-Latn-RS-NicholasNeural"), "sr-Latn-RS");
    assert_eq!(ssml_lang_from_voice("custom"), "en-US");

    let ssml = build_ssml_message("req1", "ts", "zh-CN-XiaoxiaoNeural", "+0%", "你好");
    assert!(ssml.contains("xml:lang='zh-CN'"));

    assert_eq!(
        format_rfc2822_utc(0),
        "Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)"
    );
    assert_eq!(
        format_rfc2822_utc(1_700_000_000),
        "Tue Nov 14 2023 22:13:20 GMT+0000 (Coordinated Universal Time)"
    );
}

#[test]
fn openai_compat_parses_remote_voice_lists() {
    use crate::provider::openai_compat::parse_openai_compat_voices;

    let body = serde_json::json!({"voices": ["af_heart", "zf_xiaoxiao"]});
    let voices = parse_openai_compat_voices(&body).unwrap();
    assert_eq!(voices.len(), 2);
    assert_eq!(voices[0].id, "af_heart");
    assert_eq!(voices[1].id, "zf_xiaoxiao");

    let objs = serde_json::json!([
        {"id": "v1", "name": "Voice One", "locale": "zh-CN", "gender": "Female"}
    ]);
    let voices = parse_openai_compat_voices(&objs).unwrap();
    assert_eq!(voices.len(), 1);
    assert_eq!(voices[0].locale.as_deref(), Some("zh-CN"));
}

#[test]
fn manifest_uses_config_default_rate_fallback_and_rejects_directory_prefix() {
    let json = r#"{"sentences": [{"id": "s1", "text": "Hello."}]}"#;
    let sentences =
        crate::parse_chapter_manifest_with_defaults(json, false, Some("zf_xiaoxiao"), Some("-12%"))
            .unwrap();
    assert_eq!(sentences[0].voice, "zf_xiaoxiao");
    assert_eq!(sentences[0].rate, "-12%");

    let dir = tempfile::tempdir().unwrap();
    let existing_dir = dir.path().join("media");
    std::fs::create_dir_all(&existing_dir).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let pipeline = NarrationPipeline::new(
        Box::new(MockNativeProvider::new(Arc::clone(&calls))),
        None,
        Lexicon::default(),
        None,
    );
    let cancel = AtomicBool::new(false);
    let err = pipeline.build_chapter(&sentences, &existing_dir, &cancel, None).unwrap_err();
    assert!(err.to_string().contains("not a directory"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let trailing = dir.path().join("out/");
    let err2 = pipeline.build_chapter(&sentences, &trailing, &cancel, None).unwrap_err();
    assert!(err2.to_string().contains("not a directory"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn workbench_import_mismatch_reports_expected_and_recognized_and_lexicon_reconciles() {
    let dir = tempfile::tempdir().unwrap();
    let wav_path = dir.path().join("clip.wav");
    write_wav_pcm(&wav_path, &vec![50i16; 12_000]).unwrap();
    let sidecar_path = dir.path().join("clip.speech.json");
    std::fs::write(
        &sidecar_path,
        serde_json::to_vec(&serde_json::json!([
            {"word": "他", "start": 0.05, "end": 0.2},
            {"word": "来了", "start": 0.2, "end": 0.45}
        ]))
        .unwrap(),
    )
    .unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let pipeline = NarrationPipeline::new(
        Box::new(MockNativeProvider::new(calls)),
        None,
        Lexicon::default(),
        None,
    );
    let sentence = SentenceSpec {
        id: "p_0000000000000001_1".into(),
        text: "它来了。".into(),
        voice: "v1".into(),
        rate: "+0%".into(),
        pause_after: 0.0,
        markers: BTreeMap::new(),
    };
    let cancel = AtomicBool::new(false);
    let err = pipeline
        .prepare_paragraph_take(
            &sentence,
            ParagraphTakeSource::Import {
                audio: &wav_path,
                sidecar: Some(&sidecar_path),
            },
            &dir.path().join("cand_err"),
            &cancel,
        )
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("expected \"它来了。\""), "unexpected error: {msg}");
    assert!(msg.contains("recognized \"他 来了\""), "unexpected error: {msg}");

    // With lexicon mapping "它": ["他"], whisper/command reconciliation maps recognized words cleanly
    let lexicon = Lexicon::parse(r#"{"它": ["他"]}"#).unwrap();
    let raw_words = vec![
        TimedWord {
            word: "他".into(),
            start: 0.05,
            end: 0.2,
            confidence: None,
        },
        TimedWord {
            word: "来了".into(),
            start: 0.2,
            end: 0.45,
            confidence: None,
        },
    ];
    let reconciled = crate::aligner::whisper_api::reconcile_words_with_lexicon(
        raw_words,
        &sentence.text,
        0.5,
        &lexicon,
    );
    let joined: String = reconciled.iter().map(|w| normalized_text(&w.word)).collect();
    assert_eq!(joined, normalized_text(&sentence.text));
}

#[test]
fn config_resolves_relative_paths_and_ignores_lint_only_file() {
    let dir = tempfile::tempdir().unwrap();
    let lint_only = dir.path().join("animatix.toml");
    std::fs::write(&lint_only, "[lint]\ndisabled = [\"W001\"]\n").unwrap();
    assert_eq!(NarrationConfig::load_from(&lint_only).unwrap(), NarrationConfig::default());

    let rel_cfg = dir.path().join("project.toml");
    std::fs::write(
        &rel_cfg,
        r#"
[narration]
default_voice = "alloy"

[narration.provider]
kind = "local-onnx"
model_dir = "models/tts"
tokens = "models/tokens.txt"
"#,
    )
    .unwrap();
    let loaded = NarrationConfig::load_from(&rel_cfg).unwrap();
    assert_eq!(loaded.default_voice.as_deref(), Some("alloy"));
    match loaded.provider {
        ProviderConfig::LocalOnnx {
            model_dir, tokens, ..
        } => {
            assert_eq!(model_dir, dir.path().join("models/tts"));
            assert_eq!(tokens, Some(dir.path().join("models/tokens.txt")));
        },
        other => panic!("expected LocalOnnx provider, got {other:?}"),
    }
}
