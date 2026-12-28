//! GUI preview audio: decode PCM and synchronize rodio sinks with playback.

mod decode;
mod ffmpeg;
pub(crate) mod waveform;

pub(super) use ffmpeg::packaged_executable as packaged_ffmpeg;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use animatix::timeline::AudioSegment;
use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, OutputStreamHandle, Sink};

const MAX_CACHED_AUDIO: usize = 8;
/// Single-frame timeline jump that forces an immediate sink restart.
const JUMP_RESYNC_THRESHOLD_S: f64 = 0.15;
/// Cumulative wall-clock vs timeline drift (e.g. slow clock drift or held frames)
/// that triggers a clean resync so preview audio never drifts away from captions.
const DRIFT_RESYNC_THRESHOLD_S: f64 = 0.08;
/// Minimum interval between paused scrub slices to avoid OS audio sink thrashing
/// during high-frequency mouse drags.
const SCRUB_COOLDOWN: Duration = Duration::from_millis(25);
const SCRUB_SLICE_DURATION_S: f64 = 0.045;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SegmentSlice {
    start_sample: usize,
    end_sample: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlaybackSyncAction {
    Restart,
    Continue,
}

fn segment_end_time_s(seg: &AudioSegment, audio_duration_s: f64) -> f64 {
    if let Some(dur) = seg.duration_s {
        seg.start_time_s + dur.max(0.0)
    } else {
        seg.start_time_s + (audio_duration_s - seg.source_offset_s).max(0.0)
    }
}

/// Compute the interleaved sample slice `[start_sample, end_sample)` for `seg`
/// at `time_s`, optionally capped to `max_duration_s` (for paused scrub slices).
/// Returns `None` outside `[start_time_s, seg_end)` or if no finite samples exist.
fn compute_segment_slice(
    seg: &AudioSegment,
    sample_rate: u32,
    channels: u16,
    total_samples: usize,
    audio_duration_s: f64,
    time_s: f64,
    max_duration_s: Option<f64>,
) -> Option<SegmentSlice> {
    if sample_rate == 0 || channels == 0 || !time_s.is_finite() {
        return None;
    }

    let seg_end = segment_end_time_s(seg, audio_duration_s);
    if time_s < seg.start_time_s || time_s >= seg_end {
        return None;
    }

    let offset_s = seg.source_offset_s + (time_s - seg.start_time_s);
    let mut remaining_s = (seg_end - time_s).min(audio_duration_s - offset_s);
    if let Some(cap) = max_duration_s {
        remaining_s = remaining_s.min(cap);
    }
    if !offset_s.is_finite() || !remaining_s.is_finite() || remaining_s <= 0.0 {
        return None;
    }

    let channels = channels as usize;
    let sample_rate = sample_rate as usize;
    let start_sample =
        ((offset_s * sample_rate as f64).round().max(0.0) as usize).saturating_mul(channels);
    let num_samples =
        ((remaining_s * sample_rate as f64).round().max(0.0) as usize).saturating_mul(channels);
    let start_sample = start_sample.min(total_samples);
    let end_sample = start_sample.saturating_add(num_samples).min(total_samples);
    if end_sample <= start_sample {
        return None;
    }

    Some(SegmentSlice {
        start_sample,
        end_sample,
    })
}

/// Decide whether preview audio sinks can continue smoothly or must restart at `time_s`.
///
/// Restarts on play transitions, backward seeks/loops, large forward jumps (>150ms),
/// or cumulative wall-clock drift (>80ms, such as across scene holds or frame hitches).
fn classify_playback_sync(
    was_playing: bool,
    last_sync_time_s: f64,
    time_s: f64,
    active_drift_s: Option<f64>,
) -> PlaybackSyncAction {
    if !was_playing {
        return PlaybackSyncAction::Restart;
    }
    if time_s < last_sync_time_s {
        return PlaybackSyncAction::Restart;
    }
    if (time_s - last_sync_time_s).abs() > JUMP_RESYNC_THRESHOLD_S {
        return PlaybackSyncAction::Restart;
    }
    if active_drift_s.is_some_and(|drift| drift.abs() > DRIFT_RESYNC_THRESHOLD_S) {
        return PlaybackSyncAction::Restart;
    }
    PlaybackSyncAction::Continue
}

fn should_trigger_scrub(time_diff_s: f64, last_scrub_at: Option<Instant>, now: Instant) -> bool {
    if time_diff_s <= 0.001 {
        return false;
    }
    last_scrub_at.is_none_or(|prev| now.saturating_duration_since(prev) >= SCRUB_COOLDOWN)
}

fn apply_preview_gain(sink: &Sink, segment: &AudioSegment, time_s: f64) {
    sink.set_volume(segment.volume_at(time_s).clamp(0.0, 1.0));
}

fn decode_audio(path: &str, cancel: &AtomicBool) -> Result<DecodedAudio, String> {
    let mut samples = Vec::new();
    let format = decode::blocks(path, cancel, |_, block| samples.extend_from_slice(block))?;
    let decode::AudioFormat {
        sample_rate,
        channels,
        duration_s: total_duration,
    } = format;
    let duration_s = if sample_rate > 0 && channels > 0 {
        samples.len() as f64 / (sample_rate as f64 * channels as f64)
    } else {
        0.0
    };

    Ok(DecodedAudio {
        samples,
        sample_rate,
        channels,
        duration_s: total_duration.max(duration_s),
    })
}

/// Decoded audio data cached in memory.
struct DecodedAudio {
    /// Interleaved PCM samples (f32, one channel per sample).
    samples: Vec<f32>,
    /// Sample rate (e.g. 44100 Hz).
    sample_rate: u32,
    /// Number of channels (1 = mono, 2 = stereo).
    channels: u16,
    /// Total duration in seconds.
    duration_s: f64,
}

/// Starts segments as they become active; seeks and drift restart sinks at the new position.
pub struct AudioEngine {
    document_media: Option<u64>,
    _stream: OutputStream,
    stream_handle: OutputStreamHandle,
    /// Bounded LRU cache of decoded audio files (keyed by source path).
    cache: HashMap<String, DecodedAudio>,
    cache_order: VecDeque<String>,
    /// Decode requests still running on background threads.
    pending: HashMap<String, Receiver<Result<DecodedAudio, String>>>,
    /// Cooperative cancellation flag shared with in-flight decode threads.
    decode_cancel: Arc<AtomicBool>,
    /// Currently active audio sinks with metadata.
    active: Vec<ActiveSegment>,
    /// Whether we were playing on the last sync call.
    last_playing: bool,
    /// Timeline time of the last sync call (for detecting seeks).
    last_sync_time_s: f64,
    /// Wall-clock timestamp of the last sync call while playing (for drift tracking).
    last_sync_instant: Option<Instant>,
    /// Expected timeline position of the active rodio sinks based on wall-clock advancement.
    expected_audio_time_s: Option<f64>,
    /// Wall-clock timestamp of the last paused scrub preview slice.
    last_scrub_at: Option<Instant>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SegmentKey {
    source: String,
    start_bits: u64,
    offset_bits: u64,
    duration_bits: Option<u64>,
}

impl SegmentKey {
    fn from_segment(seg: &AudioSegment) -> Self {
        Self {
            source: seg.source.clone(),
            start_bits: seg.start_time_s.to_bits(),
            offset_bits: seg.source_offset_s.to_bits(),
            duration_bits: seg.duration_s.map(f64::to_bits),
        }
    }
}

/// A currently playing audio segment.
struct ActiveSegment {
    key: SegmentKey,
    /// Source path used for cache eviction.
    source: String,
    /// Timeline end time of this segment in seconds.
    end_time_s: f64,
    /// The rodio sink controlling playback.
    sink: Sink,
}

impl AudioEngine {
    /// Create a new audio engine, opening the default audio output device.
    pub fn new() -> Result<Self, String> {
        let (_stream, stream_handle) =
            OutputStream::try_default().map_err(|e| format!("Failed to open audio output: {e}"))?;
        Ok(Self {
            document_media: None,
            _stream,
            stream_handle,
            cache: HashMap::new(),
            cache_order: VecDeque::new(),
            pending: HashMap::new(),
            decode_cancel: Arc::new(AtomicBool::new(false)),
            active: Vec::new(),
            last_playing: false,
            last_sync_time_s: 0.0,
            last_sync_instant: None,
            expected_audio_time_s: None,
            last_scrub_at: None,
        })
    }

    pub(crate) fn set_document_media(&mut self, identity: u64) {
        if self.document_media != Some(identity) {
            self.stop_all();
            self.cache.clear();
            self.cache_order.clear();
            self.decode_cancel.store(true, Ordering::Relaxed);
            self.decode_cancel = Arc::new(AtomicBool::new(false));
            self.pending.clear();
            self.last_playing = false;
            self.last_sync_instant = None;
            self.expected_audio_time_s = None;
            self.document_media = Some(identity);
        }
    }

    /// Queue an audio file for background decoding. Returns true if it is already usable.
    fn ensure_loaded(&mut self, path: &str) -> bool {
        if self.cache.contains_key(path) {
            self.touch_cache(path);
            return true;
        }
        if self.pending.contains_key(path) {
            return false;
        }

        let path_owned = path.to_string();
        let cancel = Arc::clone(&self.decode_cancel);
        let (tx, rx) = channel();
        self.pending.insert(path_owned.clone(), rx);
        std::thread::spawn(move || {
            let _ = tx.send(decode_audio(&path_owned, &cancel));
        });
        false
    }

    fn poll_loaded(&mut self) {
        let mut finished = Vec::new();
        for (path, rx) in &self.pending {
            match rx.try_recv() {
                Ok(result) => finished.push((path.clone(), result)),
                Err(TryRecvError::Disconnected) => {
                    finished.push((path.clone(), Err("audio decoder thread disconnected".into())));
                },
                Err(TryRecvError::Empty) => {},
            }
        }

        for (path, result) in finished {
            self.pending.remove(&path);
            match result {
                Ok(audio) => self.insert_cached(path, audio),
                Err(err) => tracing::warn!("Audio load failed for '{path}': {err}"),
            }
        }
    }

    fn insert_cached(&mut self, path: String, audio: DecodedAudio) {
        self.cache_order.retain(|p| p != &path);
        self.cache_order.push_back(path.clone());
        self.cache.insert(path.clone(), audio);

        let mut protected = 0;
        while self.cache.len() > MAX_CACHED_AUDIO {
            let Some(evict) = self.cache_order.pop_front() else {
                break;
            };
            if self.active.iter().any(|a| a.source == evict) {
                self.cache_order.push_back(evict);
                protected += 1;
                if protected >= self.cache.len() {
                    break;
                }
            } else {
                self.cache.remove(&evict);
            }
        }
    }

    fn touch_cache(&mut self, path: &str) {
        if let Some(pos) = self.cache_order.iter().position(|p| p == path)
            && let Some(cached_path) = self.cache_order.remove(pos)
        {
            self.cache_order.push_back(cached_path);
        }
    }

    /// Sync each frame. Restart on play, backward motion, jumps over 150 ms,
    /// or cumulative clock drift over 80 ms; stop all audio on pause.
    pub fn sync(
        &mut self,
        segments: &[AudioSegment],
        time_s: f64,
        playing: bool,
        playback_speed: f32,
    ) {
        self.poll_loaded();
        let now = Instant::now();

        if !playing {
            let time_diff = (time_s - self.last_sync_time_s).abs();
            if self.last_playing {
                self.stop_all();
            } else if should_trigger_scrub(time_diff, self.last_scrub_at, now) {
                self.last_scrub_at = Some(now);
                self.scrub_at(segments, time_s);
            }
            self.last_playing = false;
            self.last_sync_time_s = time_s;
            self.last_sync_instant = None;
            self.expected_audio_time_s = None;
            return;
        }

        let speed = if playback_speed.is_finite() {
            playback_speed.max(0.01)
        } else {
            1.0
        };

        let active_drift_s = if !self.active.is_empty() {
            match (self.expected_audio_time_s, self.last_sync_instant) {
                (Some(expected_s), Some(prev_instant)) => {
                    let wall_dt = now.saturating_duration_since(prev_instant).as_secs_f64();
                    let advanced_s = expected_s + wall_dt * speed as f64;
                    self.expected_audio_time_s = Some(advanced_s);
                    Some(advanced_s - time_s)
                },
                _ => None,
            }
        } else {
            self.expected_audio_time_s = Some(time_s);
            None
        };

        let action = classify_playback_sync(
            self.last_playing,
            self.last_sync_time_s,
            time_s,
            active_drift_s,
        );

        self.last_playing = true;
        self.last_sync_time_s = time_s;
        self.last_sync_instant = Some(now);

        if action == PlaybackSyncAction::Restart {
            self.expected_audio_time_s = Some(time_s);
            self.restart_at(segments, time_s, speed);
            return;
        }

        for seg in segments {
            self.ensure_loaded(&seg.source);
        }

        let mut i = 0;
        while i < self.active.len() {
            let matching =
                segments.iter().find(|seg| SegmentKey::from_segment(seg) == self.active[i].key);
            if let Some(seg) = matching
                && time_s < self.active[i].end_time_s
            {
                self.active[i].sink.set_speed(speed);
                apply_preview_gain(&self.active[i].sink, seg, time_s);
                i += 1;
            } else {
                let removed = self.active.swap_remove(i);
                removed.sink.stop();
            }
        }

        for seg in segments {
            let key = SegmentKey::from_segment(seg);
            if seg.start_time_s <= time_s && !self.is_active(&key) {
                self.start_segment(seg, time_s, speed);
            }
        }

        self.active.retain(|a| !a.sink.empty());
        if self.active.is_empty() {
            self.expected_audio_time_s = Some(time_s);
        }
    }

    /// Stop all currently playing audio.
    pub fn stop_all(&mut self) {
        for active in self.active.drain(..) {
            active.sink.stop();
        }
    }

    /// Play a short slice of audio (~45ms) at `time_s` when scrubbing while paused.
    pub fn scrub_at(&mut self, segments: &[AudioSegment], time_s: f64) {
        self.stop_all();
        self.poll_loaded();

        for seg in segments {
            self.ensure_loaded(&seg.source);
        }

        for seg in segments {
            let Some(audio) = self.cache.get(&seg.source) else {
                continue;
            };
            let Some(slice) = compute_segment_slice(
                seg,
                audio.sample_rate,
                audio.channels,
                audio.samples.len(),
                audio.duration_s,
                time_s,
                Some(SCRUB_SLICE_DURATION_S),
            ) else {
                continue;
            };

            let mut segment_data = audio.samples[slice.start_sample..slice.end_sample].to_vec();

            // Smooth 3ms linear ramp-in and ramp-out to avoid click/pop
            let channels = audio.channels as usize;
            let fade_len = ((audio.sample_rate as f64 * 0.003) as usize * channels)
                .min(segment_data.len() / 2);
            if fade_len > 0 {
                for f in 0..fade_len {
                    let frac = f as f32 / fade_len as f32;
                    segment_data[f] *= frac;
                    let end_idx = segment_data.len() - 1 - f;
                    segment_data[end_idx] *= frac;
                }
            }

            let source = SamplesBuffer::new(audio.channels, audio.sample_rate, segment_data);
            match Sink::try_new(&self.stream_handle) {
                Ok(sink) => {
                    apply_preview_gain(&sink, seg, time_s);
                    sink.append(source);
                    self.active.push(ActiveSegment {
                        key: SegmentKey::from_segment(seg),
                        source: seg.source.clone(),
                        end_time_s: segment_end_time_s(seg, audio.duration_s),
                        sink,
                    });
                },
                Err(err) => {
                    tracing::debug!("Audio scrub sink creation failed: {err}");
                },
            }
        }
    }

    /// Stop all audio and restart from the given timeline position.
    fn restart_at(&mut self, segments: &[AudioSegment], time_s: f64, speed: f32) {
        self.stop_all();

        // Queue every referenced file; decoding happens on background threads.
        for seg in segments {
            self.ensure_loaded(&seg.source);
        }

        // Start segments that are already decoded. Pending files will be picked
        // up by later sync calls once their decode finishes.
        for seg in segments {
            if let Err(e) = self.try_start_segment(seg, time_s, speed) {
                tracing::warn!("Audio start failed for '{}': {e}", seg.source);
            }
        }
    }

    /// Start a segment at the sampled time, or return why it could not start.
    fn try_start_segment(
        &mut self,
        seg: &AudioSegment,
        time_s: f64,
        speed: f32,
    ) -> Result<(), String> {
        let Some(audio) = self.cache.get(&seg.source) else {
            return Ok(()); // Still decoding on a background thread.
        };
        let Some(slice) = compute_segment_slice(
            seg,
            audio.sample_rate,
            audio.channels,
            audio.samples.len(),
            audio.duration_s,
            time_s,
            None,
        ) else {
            return Ok(());
        };

        let segment_data = audio.samples[slice.start_sample..slice.end_sample].to_vec();
        let source = SamplesBuffer::new(audio.channels, audio.sample_rate, segment_data);
        let sink = Sink::try_new(&self.stream_handle)
            .map_err(|e| format!("Failed to create audio sink: {e}"))?;

        sink.set_speed(speed);
        apply_preview_gain(&sink, seg, time_s);
        sink.append(source);
        self.active.push(ActiveSegment {
            key: SegmentKey::from_segment(seg),
            source: seg.source.clone(),
            end_time_s: segment_end_time_s(seg, audio.duration_s),
            sink,
        });

        Ok(())
    }

    /// Start a segment without error handling (logs on failure).
    fn start_segment(&mut self, seg: &AudioSegment, time_s: f64, speed: f32) {
        if let Err(e) = self.try_start_segment(seg, time_s, speed) {
            tracing::warn!("Audio: {e}");
        }
    }

    /// Check if a segment key is currently active.
    fn is_active(&self, key: &SegmentKey) -> bool {
        self.active.iter().any(|a| &a.key == key && !a.sink.empty())
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.decode_cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix_narration::timeline::{MarkerTarget, TimedWord, resolve_marker};

    fn test_segment(
        source: &str,
        start_time_s: f64,
        source_offset_s: f64,
        duration_s: Option<f64>,
    ) -> AudioSegment {
        AudioSegment {
            actor_id: None,
            source: source.into(),
            start_time_s,
            source_offset_s,
            duration_s,
            volume: 1.0,
            volume_envelope: None,
            looped: false,
            playback_rate: 1.0,
            fade_in_s: 0.0,
            fade_out_s: 0.0,
            duck_under: None,
            duck_gain: 1.0,
            language: None,
        }
    }

    #[test]
    fn preview_gain_respects_the_sampled_timeline_envelope() {
        let mut segment = test_segment("voice.wav", 0.0, 0.0, Some(4.0));
        segment.volume_envelope = Some(vec![(1.0, 1.0), (2.0, 0.0)]);
        let (sink, _output) = Sink::new_idle();
        for (time, expected) in [(0.0, 1.0), (1.5, 0.5), (2.5, 0.0)] {
            apply_preview_gain(&sink, &segment, time);
            assert_eq!(sink.volume(), expected);
        }
    }

    #[test]
    fn segment_slice_aligns_with_narration_cues_holds_and_forward_reverse_seeks() {
        // Two narrated chapters separated by a 1.5s silent hold gap:
        // Chapter 1: [0.0s, 3.0s)  (source 3.0s @ 1000 Hz mono for exact integer samples)
        // Hold gap:  [3.0s, 4.5s)  (must produce zero active audio)
        // Chapter 2: [4.5s, 7.5s)  (source_offset 0.5s, duration 3.0s from 4.0s source)
        let ch1 = test_segment("ch1.wav", 0.0, 0.0, Some(3.0));
        let ch2 = test_segment("ch2.wav", 4.5, 0.5, Some(3.0));

        let words = vec![
            TimedWord {
                word: "Intro".into(),
                start: 0.2,
                end: 0.8,
                confidence: Some(0.99),
            },
            TimedWord {
                word: "focus".into(),
                start: 1.5,
                end: 2.1,
                confidence: Some(0.99),
            },
        ];
        let cue_s = resolve_marker("focus_cue", &MarkerTarget::Word("focus".into()), &words)
            .expect("resolve narration marker");
        assert!((cue_s - 1.5).abs() < 1e-6);

        // Seeking directly to the narration cue lands on exact sample 1500 of ch1.
        let at_cue =
            compute_segment_slice(&ch1, 1000, 1, 3000, 3.0, cue_s, None).expect("active at cue");
        assert_eq!(
            at_cue,
            SegmentSlice {
                start_sample: 1500,
                end_sample: 3000
            }
        );

        // Exact end boundary (3.0s) and hold gap (3.75s) emit no audio for either chapter.
        assert_eq!(compute_segment_slice(&ch1, 1000, 1, 3000, 3.0, 3.0, None), None);
        assert_eq!(compute_segment_slice(&ch1, 1000, 1, 3000, 3.0, 3.75, None), None);
        assert_eq!(compute_segment_slice(&ch2, 1000, 1, 4000, 4.0, 3.75, None), None);

        // Chapter 2 at 5.5s (1.0s into ch2 + 0.5s source_offset = 1.5s -> sample 1500..3500).
        let in_ch2 = compute_segment_slice(&ch2, 1000, 1, 4000, 4.0, 5.5, None)
            .expect("active in chapter 2");
        assert_eq!(
            in_ch2,
            SegmentSlice {
                start_sample: 1500,
                end_sample: 3500
            }
        );

        // Paused scrub caps slice to 45ms (45 samples at 1000 Hz mono).
        let scrub =
            compute_segment_slice(&ch2, 1000, 1, 4000, 4.0, 5.5, Some(SCRUB_SLICE_DURATION_S))
                .expect("scrub slice");
        assert_eq!(
            scrub,
            SegmentSlice {
                start_sample: 1500,
                end_sample: 1545
            }
        );
    }

    #[test]
    fn playback_sync_detects_seeks_holds_and_cumulative_drift() {
        // Play start always restarts.
        assert_eq!(classify_playback_sync(false, 1.0, 1.0, None), PlaybackSyncAction::Restart);
        // Normal 60fps forward step with minimal drift continues smoothly.
        assert_eq!(
            classify_playback_sync(true, 1.0, 1.016, Some(0.005)),
            PlaybackSyncAction::Continue
        );
        // Backward seek or loop wrap restarts.
        assert_eq!(classify_playback_sync(true, 2.5, 2.4, Some(0.0)), PlaybackSyncAction::Restart);
        // Forward jump > 150ms restarts.
        assert_eq!(classify_playback_sync(true, 1.0, 1.25, Some(0.0)), PlaybackSyncAction::Restart);
        // Slow cumulative drift > 80ms (e.g. frozen hold frame where wall clock kept advancing)
        // triggers resync even though per-frame delta is 0.
        assert_eq!(
            classify_playback_sync(true, 3.0, 3.0, Some(0.095)),
            PlaybackSyncAction::Restart
        );
    }

    #[test]
    fn scrub_cooldown_throttles_rapid_drag_events() {
        let t0 = Instant::now();
        assert!(should_trigger_scrub(0.02, None, t0));
        assert!(!should_trigger_scrub(0.02, Some(t0), t0 + Duration::from_millis(10)));
        assert!(should_trigger_scrub(0.02, Some(t0), t0 + SCRUB_COOLDOWN));
        assert!(!should_trigger_scrub(0.0005, None, t0));
    }
}
