//! GUI preview audio: decode PCM and synchronize rodio sinks with playback.

mod decode;
mod ffmpeg;
pub(crate) mod waveform;

pub(super) use ffmpeg::packaged_executable as packaged_ffmpeg;

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use animatix::timeline::AudioSegment;
use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, OutputStreamHandle, Sink};

const MAX_CACHED_AUDIO: usize = 8;

fn apply_preview_gain(sink: &Sink, segment: &AudioSegment, time_s: f64) {
    sink.set_volume(segment.volume_at(time_s).clamp(0.0, 1.0));
}

fn decode_audio(path: &str) -> Result<DecodedAudio, String> {
    let mut samples = Vec::new();
    let format = decode::blocks(path, |_, block| samples.extend_from_slice(block))?;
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

/// Starts segments as they become active; seeks restart sinks at the new position.
pub struct AudioEngine {
    document_media: Option<u64>,
    _stream: OutputStream,
    stream_handle: OutputStreamHandle,
    /// Bounded LRU cache of decoded audio files (keyed by source path).
    cache: HashMap<String, DecodedAudio>,
    cache_order: VecDeque<String>,
    /// Decode requests still running on background threads.
    pending: HashMap<String, Receiver<Result<DecodedAudio, String>>>,
    /// Currently active audio sinks with metadata.
    active: Vec<ActiveSegment>,
    /// Whether we were playing on the last sync call.
    last_playing: bool,
    /// Timeline time of the last sync call (for detecting seeks).
    last_sync_time_s: f64,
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
            active: Vec::new(),
            last_playing: false,
            last_sync_time_s: 0.0,
        })
    }

    pub(crate) fn set_document_media(&mut self, identity: u64) {
        if self.document_media != Some(identity) {
            self.stop_all();
            self.cache.clear();
            self.cache_order.clear();
            self.pending.clear();
            self.last_playing = false;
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
        let (tx, rx) = channel();
        self.pending.insert(path_owned.clone(), rx);
        std::thread::spawn(move || {
            let _ = tx.send(decode_audio(&path_owned));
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

    /// Sync each frame. Restart on play, backward motion or jumps over 150 ms;
    /// stop all audio on pause.
    pub fn sync(
        &mut self,
        segments: &[AudioSegment],
        time_s: f64,
        playing: bool,
        playback_speed: f32,
    ) {
        self.poll_loaded();

        if !playing {
            let time_diff = (time_s - self.last_sync_time_s).abs();
            if self.last_playing {
                self.stop_all();
            } else if time_diff > 0.001 {
                self.scrub_at(segments, time_s);
            }
            self.last_playing = false;
            self.last_sync_time_s = time_s;
            return;
        }

        let time_diff = (time_s - self.last_sync_time_s).abs();
        let moved_backward = time_s < self.last_sync_time_s;
        let was_playing = self.last_playing;

        self.last_playing = true;
        self.last_sync_time_s = time_s;

        let speed = if playback_speed.is_finite() {
            playback_speed.max(0.01)
        } else {
            1.0
        };

        // Ping-pong reversal also counts as backward motion.
        if !was_playing || moved_backward || time_diff > 0.15 {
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
            if let Some(seg) = matching {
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

        let slice_duration_s = 0.045; // 45ms preview slice

        for seg in segments {
            let Some(audio) = self.cache.get(&seg.source) else {
                continue;
            };
            if audio.sample_rate == 0 || audio.channels == 0 {
                continue;
            }

            let seg_end = if let Some(dur) = seg.duration_s {
                seg.start_time_s + dur
            } else {
                seg.start_time_s + (audio.duration_s - seg.source_offset_s).max(0.0)
            };

            if time_s < seg.start_time_s || time_s >= seg_end {
                continue;
            }

            let offset_s = seg.source_offset_s + time_s - seg.start_time_s;
            let available_s = (seg_end - time_s).min(audio.duration_s - offset_s);
            if available_s <= 0.0 {
                continue;
            }

            let slice_s = available_s.min(slice_duration_s);
            let channels = audio.channels as usize;
            let sample_rate = audio.sample_rate as usize;
            if !offset_s.is_finite() || !slice_s.is_finite() {
                continue;
            }
            let start_sample = ((offset_s * sample_rate as f64).round().max(0.0) as usize)
                .saturating_mul(channels);
            let num_samples =
                ((slice_s * sample_rate as f64).round().max(0.0) as usize).saturating_mul(channels);
            let start_sample = start_sample.min(audio.samples.len());
            let end_sample = start_sample.saturating_add(num_samples).min(audio.samples.len());

            if end_sample <= start_sample {
                continue;
            }

            let mut segment_data = audio.samples[start_sample..end_sample].to_vec();

            // Smooth 3ms linear ramp-in and ramp-out to avoid click/pop
            let fade_len =
                ((sample_rate as f64 * 0.003) as usize * channels).min(segment_data.len() / 2);
            if fade_len > 0 {
                for f in 0..fade_len {
                    let frac = f as f32 / fade_len as f32;
                    segment_data[f] *= frac;
                    let end_idx = segment_data.len() - 1 - f;
                    segment_data[end_idx] *= frac;
                }
            }

            let source = SamplesBuffer::new(audio.channels, audio.sample_rate, segment_data);
            if let Ok(sink) = Sink::try_new(&self.stream_handle) {
                apply_preview_gain(&sink, seg, time_s);
                sink.append(source);
                self.active.push(ActiveSegment {
                    key: SegmentKey::from_segment(seg),
                    source: seg.source.clone(),
                    sink,
                });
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
        if audio.sample_rate == 0 || audio.channels == 0 {
            return Ok(());
        }

        let seg_end = if let Some(dur) = seg.duration_s {
            seg.start_time_s + dur
        } else {
            seg.start_time_s + (audio.duration_s - seg.source_offset_s).max(0.0)
        };

        if time_s < seg.start_time_s || time_s >= seg_end {
            return Ok(()); // Not yet or already finished
        }

        let offset_s = seg.source_offset_s + time_s - seg.start_time_s;
        let remaining_s = seg_end - time_s;

        if remaining_s <= 0.0 {
            return Ok(());
        }

        let remaining_s = remaining_s.min(audio.duration_s - offset_s);
        if remaining_s <= 0.0 {
            return Ok(());
        }

        // Compute the sample range for this segment at the current time
        let channels = audio.channels as usize;
        let sample_rate = audio.sample_rate as usize;
        if !offset_s.is_finite() || !remaining_s.is_finite() {
            return Ok(());
        }
        let start_sample =
            ((offset_s * sample_rate as f64).round().max(0.0) as usize).saturating_mul(channels);
        let num_samples =
            ((remaining_s * sample_rate as f64).round().max(0.0) as usize).saturating_mul(channels);
        let start_sample = start_sample.min(audio.samples.len());
        let end_sample = start_sample.saturating_add(num_samples).min(audio.samples.len());

        if end_sample <= start_sample {
            return Ok(());
        }

        let segment_data = audio.samples[start_sample..end_sample].to_vec();
        let source = SamplesBuffer::new(audio.channels, audio.sample_rate, segment_data);
        let sink = Sink::try_new(&self.stream_handle)
            .map_err(|e| format!("Failed to create audio sink: {e}"))?;

        sink.set_speed(speed);
        apply_preview_gain(&sink, seg, time_s);
        sink.append(source);
        self.active.push(ActiveSegment {
            key: SegmentKey::from_segment(seg),
            source: seg.source.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_gain_respects_the_sampled_timeline_envelope() {
        let segment = AudioSegment {
            actor_id: None,
            source: "voice.wav".into(),
            start_time_s: 0.0,
            source_offset_s: 0.0,
            duration_s: Some(4.0),
            volume: 1.0,
            volume_envelope: Some(vec![(1.0, 1.0), (2.0, 0.0)]),
            looped: false,
            playback_rate: 1.0,
            fade_in_s: 0.0,
            fade_out_s: 0.0,
            duck_under: None,
            duck_gain: 1.0,
            language: None,
        };
        let (sink, _output) = Sink::new_idle();
        for (time, expected) in [(0.0, 1.0), (1.5, 0.5), (2.5, 0.0)] {
            apply_preview_gain(&sink, &segment, time);
            assert_eq!(sink.volume(), expected);
        }
    }
}
