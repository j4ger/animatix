//! FFmpeg CLI sidecar audio mixing and M4A rendering.
//!
//! Replaces the in-process `rsmpeg`/libavfilter pipeline so audio mixing works
//! across all platforms without FFmpeg C development headers.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use animatix::timeline::AudioSegment;

use super::ffmpeg_sidecar;
use super::impls::normalize_iso639_2_language;
use super::{ExportError, ExportWarning};

/// One logical output audio stream (either the single default mix or one language-specific mix).
#[derive(Debug, Clone)]
pub struct AudioTrackGroup {
    /// Authored language tag when language-keyed (e.g. `"en"`, `"zh"`), or `None` for a single untagged mix.
    pub language: Option<String>,
    /// Segments mixed into this output stream (including shared untagged music/SFX beds).
    pub segments: Vec<AudioSegment>,
}

/// Partition timeline audio segments into selectable output streams.
///
/// When no segment sets `language`, all segments mix into a single stream.
/// When one or more segments set `language`, distinct language tags form
/// separate output streams (in first-seen declaration order), and untagged
/// background/SFX segments (`language: None`) mix into every language stream.
pub fn group_audio_tracks(segments: &[AudioSegment]) -> Vec<AudioTrackGroup> {
    if segments.is_empty() {
        return Vec::new();
    }
    let mut languages: Vec<String> = Vec::new();
    for seg in segments {
        if let Some(lang) = seg.language.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && !languages.iter().any(|existing| existing.eq_ignore_ascii_case(lang))
        {
            languages.push(lang.to_string());
        }
    }
    if languages.is_empty() {
        return vec![AudioTrackGroup {
            language: None,
            segments: segments.to_vec(),
        }];
    }
    languages
        .into_iter()
        .map(|lang| {
            let group_segments = segments
                .iter()
                .filter(|seg| {
                    match seg.language.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        None => true,
                        Some(seg_lang) => seg_lang.eq_ignore_ascii_case(&lang),
                    }
                })
                .cloned()
                .collect();
            AudioTrackGroup {
                language: Some(lang),
                segments: group_segments,
            }
        })
        .collect()
}

/// One output audio stream pad produced by [`PreparedAudioMix`].
pub(crate) struct PreparedAudioStream {
    pub(crate) pad: String,
    pub(crate) language: Option<String>,
}

/// Prepared FFmpeg audio inputs and `-filter_complex` expression producing one or more output streams.
pub(crate) struct PreparedAudioMix {
    pub(crate) inputs: Vec<PathBuf>,
    /// Parallel to `inputs`: when `true`, emit `-stream_loop -1` before `-i`.
    pub(crate) looped: Vec<bool>,
    pub(crate) filter_complex: String,
    pub(crate) streams: Vec<PreparedAudioStream>,
}

fn check_segment_window(
    seg: &AudioSegment,
    window: &Range<f64>,
    warn_cutoff: bool,
    warn: &mut impl FnMut(ExportWarning),
) -> bool {
    let seg_start = seg.start_time_s.max(0.0);
    if seg_start >= window.end {
        if warn_cutoff {
            warn(ExportWarning::AudioStartsAfterExport {
                source: seg.source.clone(),
                cutoff_s: window.end,
                start_s: seg_start,
            });
        }
        return false;
    }
    if let Some(dur) = seg.duration_s {
        let seg_end = seg_start + dur.max(0.0);
        if seg_end <= window.start {
            return false;
        }
        if warn_cutoff && seg_end > window.end + 0.05 {
            warn(ExportWarning::AudioCutOff {
                source: seg.source.clone(),
                cutoff_s: window.end,
                end_s: seg_end,
            });
        }
    }
    true
}

/// Build an FFmpeg `-filter_complex` audio mixing graph for `segments` over `window`.
///
/// `input_index_offset` is `1` when muxing with a piped video stream at input `0`,
/// or `0` for audio-only `.m4a` rendering.
pub(crate) fn prepare_audio_mix(
    segments: &[AudioSegment],
    window: Range<f64>,
    input_index_offset: usize,
    sample_rate: u32,
    warn_cutoff: bool,
    mut warn: impl FnMut(ExportWarning),
) -> Result<Option<PreparedAudioMix>, ExportError> {
    if sample_rate == 0 {
        return Err(ExportError::VideoEncode("Audio sample rate must be positive".into()));
    }
    let window_len = (window.end - window.start).max(0.0);
    if !window_len.is_finite() || window_len <= 0.0 || segments.is_empty() {
        return Ok(None);
    }

    // Emit window cutoff warnings once per authored segment before duplicating shared beds.
    for seg in segments {
        let _ = check_segment_window(seg, &window, warn_cutoff, &mut warn);
    }

    let groups = group_audio_tracks(segments);
    let multi_stream = groups.len() > 1;
    let mut inputs = Vec::new();
    let mut looped = Vec::new();
    let mut filter_parts = Vec::new();
    let mut streams = Vec::new();

    for (group_idx, group) in groups.into_iter().enumerate() {
        let mut mix_labels = Vec::new();
        for seg in &group.segments {
            if !check_segment_window(seg, &window, false, &mut |_| {}) {
                continue;
            }
            let path = PathBuf::from(&seg.source);
            if !path.is_file() {
                return Err(ExportError::VideoEncode(format!(
                    "Audio source file not found: {}",
                    seg.source
                )));
            }

            let seg_start = seg.start_time_s.max(0.0);
            let skip_into_seg = (window.start - seg_start).max(0.0);
            let rate = if seg.playback_rate.is_finite() && seg.playback_rate > 0.0 {
                f64::from(seg.playback_rate)
            } else {
                1.0
            };
            let src_start = seg.source_offset_s.max(0.0) + skip_into_seg * rate;
            let delay_s = (seg_start - window.start).max(0.0);
            let max_rem = (window_len - delay_s).max(0.0);
            let trim_dur = match seg.duration_s {
                Some(dur) => (dur - skip_into_seg).max(0.0).min(max_rem),
                None => max_rem,
            };
            if trim_dur <= 1e-6 {
                continue;
            }
            let src_trim_dur = trim_dur * rate;

            let stream_idx = input_index_offset + inputs.len();
            let label = format!("g{group_idx}_a{}", mix_labels.len());
            inputs.push(path);
            looped.push(seg.looped);

            let mut chain = format!(
                "[{stream_idx}:a]aresample={sample_rate},aformat=sample_fmts=fltp:channel_layouts=stereo,\
                 atrim=start={src_start:.6}:duration={src_trim_dur:.6},asetpts=PTS-STARTPTS"
            );
            if let Some(tempo_filter) = build_atempo_filter(seg.playback_rate) {
                chain.push(',');
                chain.push_str(&tempo_filter);
            }
            let timeline_offset_s = seg_start + skip_into_seg;
            if let Some(vol_expr) = build_volume_filter(seg, timeline_offset_s) {
                chain.push(',');
                chain.push_str(&vol_expr);
            }
            let delay_ms = (delay_s * 1000.0).round() as u64;
            if delay_ms > 0 {
                chain.push_str(&format!(",adelay={delay_ms}|{delay_ms}"));
            }
            chain.push_str(&format!("[{label}]"));
            filter_parts.push(chain);
            mix_labels.push(format!("[{label}]"));
        }

        if mix_labels.is_empty() {
            continue;
        }

        let silence_pad = if multi_stream {
            format!("asilence{group_idx}")
        } else {
            "asilence".to_string()
        };
        let out_pad = if multi_stream {
            format!("[aout{group_idx}]")
        } else {
            "[aout]".to_string()
        };
        filter_parts.push(format!(
            "anullsrc=r={sample_rate}:cl=stereo,atrim=duration={window_len:.6}[{silence_pad}]"
        ));
        let total_inputs = mix_labels.len() + 1;
        let joined_labels = mix_labels.concat();
        filter_parts.push(format!(
            "[{silence_pad}]{joined_labels}amix=inputs={total_inputs}:duration=first:dropout_transition=0:normalize=0,\
             atrim=duration={window_len:.6},asetpts=PTS-STARTPTS{out_pad}"
        ));
        streams.push(PreparedAudioStream {
            pad: out_pad,
            language: group.language,
        });
    }

    if streams.is_empty() {
        return Ok(None);
    }

    Ok(Some(PreparedAudioMix {
        inputs,
        looped,
        filter_complex: filter_parts.join(";"),
        streams,
    }))
}

/// Append per-audio-stream language/title metadata and default disposition flags.
pub(crate) fn append_audio_stream_metadata(
    cmd: &mut std::process::Command,
    streams: &[PreparedAudioStream],
) {
    for (idx, stream) in streams.iter().enumerate() {
        if let Some(lang) = &stream.language {
            let iso = normalize_iso639_2_language(lang);
            cmd.args([&format!("-metadata:s:a:{idx}"), &format!("language={iso}")]);
            cmd.args([&format!("-metadata:s:a:{idx}"), &format!("title={lang}")]);
            cmd.args([
                &format!("-metadata:s:a:{idx}"),
                &format!("handler_name={lang}"),
            ]);
        }
        let disp = if idx == 0 { "default" } else { "0" };
        cmd.args([&format!("-disposition:a:{idx}"), disp]);
    }
}

/// Build chained FFmpeg `atempo=...` filters when `rate` differs from `1.0`.
/// Each stage is clamped to `[0.5, 2.0]` to satisfy FFmpeg's `atempo` range.
pub(crate) fn build_atempo_filter(rate: f32) -> Option<String> {
    if !rate.is_finite() || rate <= 0.0 || (rate - 1.0).abs() <= 1e-3 {
        return None;
    }
    let mut rem = rate as f64;
    let mut stages = Vec::new();
    while rem > 2.0 {
        stages.push("atempo=2.0".to_string());
        rem /= 2.0;
    }
    while rem < 0.5 {
        stages.push("atempo=0.5".to_string());
        rem /= 0.5;
    }
    if (rem - 1.0).abs() > 1e-3 {
        stages.push(format!("atempo={rem:.6}"));
    }
    (!stages.is_empty()).then(|| stages.join(","))
}

/// Build an FFmpeg `volume=...` filter string for constant gain or a piecewise-linear envelope.
fn sanitize_gain(gain: f32) -> f32 {
    if gain.is_finite() { gain.max(0.0) } else { 0.0 }
}

fn build_volume_filter(seg: &AudioSegment, timeline_offset_s: f64) -> Option<String> {
    let base = sanitize_gain(seg.volume);
    if let Some(env) = &seg.volume_envelope
        && !env.is_empty()
    {
        let mut points: Vec<(f64, f32)> =
            env.iter().filter(|(t, g)| t.is_finite() && g.is_finite()).copied().collect();
        if !points.is_empty() {
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            let expr = piecewise_volume_expr(&points, timeline_offset_s, base);
            return Some(format!("volume='{expr}':eval=frame"));
        }
    }
    if (base - 1.0).abs() > 1e-4 {
        Some(format!("volume={base:.6}"))
    } else {
        None
    }
}

fn piecewise_volume_expr(points: &[(f64, f32)], offset_s: f64, base_vol: f32) -> String {
    let time_var = if offset_s.is_finite() && offset_s > 1e-6 {
        format!("(t+{offset_s:.6})")
    } else {
        "t".to_owned()
    };
    let mut expr = format!("{:.6}", points.last().map_or(1.0, |p| sanitize_gain(p.1 * base_vol)));
    for pair in points.windows(2).rev() {
        let (t0, g0) = (pair[0].0, sanitize_gain(pair[0].1 * base_vol));
        let (t1, g1) = (pair[1].0, sanitize_gain(pair[1].1 * base_vol));
        let dt = (t1 - t0).max(1e-6);
        let seg_expr = if (g1 - g0).abs() < 1e-5 {
            format!("{g0:.6}")
        } else {
            format!("({g0:.6}+({:.6})*({time_var}-{t0:.6})/{dt:.6})", g1 - g0)
        };
        expr = format!("if(lt({time_var},{t1:.6}),{seg_expr},{expr})");
    }
    let (first_t, first_g) = (points[0].0, sanitize_gain(points[0].1 * base_vol));
    format!("if(lt({time_var},{first_t:.6}),{first_g:.6},{expr})")
}

/// Encode the full timeline's mixed audio track(s) as AAC in an M4A container, without rendering frames.
pub fn render_mixed_audio(
    segments: &[AudioSegment],
    duration_s: f64,
    output: &Path,
    warn: impl Fn(String),
) -> Result<(), ExportError> {
    if !duration_s.is_finite() || duration_s <= 0.0 {
        return Err(ExportError::VideoEncode("Duration must be positive".into()));
    }
    if !output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("m4a")) {
        return Err(ExportError::VideoEncode("Audio output must have an .m4a extension".into()));
    }

    let mix = prepare_audio_mix(segments, 0.0..duration_s, 0, 44_100, true, |event| {
        warn(event.to_string())
    })?
    .ok_or_else(|| ExportError::VideoEncode("No audio starts within the export duration".into()))?;

    let staged = super::output::StagedOutput::new(output, ".animatix-", ".m4a")?;
    let ffmpeg_bin = ffmpeg_sidecar::resolve_ffmpeg().map_err(ExportError::VideoEncode)?;

    let mut cmd = ffmpeg_sidecar::command_for(&ffmpeg_bin);
    cmd.arg("-y").args(["-hide_banner", "-loglevel", "error"]);
    for (idx, input) in mix.inputs.iter().enumerate() {
        if mix.looped.get(idx).copied().unwrap_or(false) {
            cmd.args(["-stream_loop", "-1"]);
        }
        cmd.arg("-i").arg(input);
    }
    cmd.args(["-filter_complex", &mix.filter_complex]);
    for stream in &mix.streams {
        cmd.args(["-map", &stream.pad]);
    }
    cmd.args(["-c:a", "aac", "-b:a", "192k"]);
    append_audio_stream_metadata(&mut cmd, &mix.streams);
    cmd.arg(staged.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let out = cmd.output().map_err(|err| {
        ExportError::VideoEncode(format!(
            "failed to run ffmpeg for audio mix ({}): {err}",
            ffmpeg_bin.path.display()
        ))
    })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(ExportError::VideoEncode(format!(
            "Audio muxing failed ({}): {}",
            out.status,
            stderr.trim()
        )));
    }

    staged.finish(None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wave(path: &Path) {
        let sample_rate: u32 = 44_100;
        let byte_count = sample_rate * 2;
        let mut wave = Vec::new();
        wave.extend(b"RIFF");
        wave.extend((36 + byte_count).to_le_bytes());
        wave.extend(b"WAVEfmt ");
        wave.extend(16_u32.to_le_bytes());
        wave.extend(1_u16.to_le_bytes());
        wave.extend(1_u16.to_le_bytes());
        wave.extend(sample_rate.to_le_bytes());
        wave.extend((sample_rate * 2).to_le_bytes());
        wave.extend(2_u16.to_le_bytes());
        wave.extend(16_u16.to_le_bytes());
        wave.extend(b"data");
        wave.extend(byte_count.to_le_bytes());
        for sample in 0..sample_rate {
            wave.extend(((sample / 2) as i16 - 10_000).to_le_bytes());
        }
        std::fs::write(path, wave).unwrap();
    }

    fn base_segment(source: &str) -> AudioSegment {
        AudioSegment {
            actor_id: None,
            source: source.to_string(),
            start_time_s: 0.0,
            source_offset_s: 0.0,
            duration_s: Some(0.5),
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
    fn group_audio_tracks_mixes_untagged_beds_into_each_language_stream() {
        let mut bgm = base_segment("bgm.wav");
        bgm.volume = 0.25;
        let mut en = base_segment("en.wav");
        en.language = Some("en".into());
        let mut zh = base_segment("zh.wav");
        zh.language = Some("zh-CN".into());

        let single = group_audio_tracks(std::slice::from_ref(&bgm));
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].language, None);

        let multi = group_audio_tracks(&[bgm, en, zh]);
        assert_eq!(multi.len(), 2);
        assert_eq!(multi[0].language.as_deref(), Some("en"));
        assert_eq!(multi[0].segments.len(), 2, "en stream includes bgm + en");
        assert_eq!(multi[1].language.as_deref(), Some("zh-CN"));
        assert_eq!(multi[1].segments.len(), 2, "zh stream includes bgm + zh");
    }

    #[test]
    fn prepare_audio_mix_builds_trim_delay_and_envelope_filters() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("voice.wav");
        write_wave(&wav);
        let mut seg = base_segment(wav.to_str().unwrap());
        seg.start_time_s = 0.5;
        seg.source_offset_s = 0.2;
        seg.volume = 0.8;
        seg.volume_envelope = Some(vec![(0.0, 1.0), (0.5, 0.25)]);
        let mix = prepare_audio_mix(&[seg], 0.0..2.0, 1, 48_000, true, |_| {})
            .unwrap()
            .expect("active segment should produce mix");
        assert_eq!(mix.inputs.len(), 1);
        assert_eq!(mix.streams.len(), 1);
        assert_eq!(mix.streams[0].pad, "[aout]");
        assert!(mix.filter_complex.contains("[1:a]aresample=48000"));
        assert!(mix.filter_complex.contains("atrim=start=0.200000:duration=0.500000"));
        assert!(mix.filter_complex.contains("adelay=500|500"));
        assert!(mix.filter_complex.contains("eval=frame"));
        assert!(mix.filter_complex.contains("[aout]"));
    }

    #[test]
    fn render_mixed_audio_writes_single_and_multi_language_m4a_via_sidecar() {
        if ffmpeg_sidecar::resolve_ffmpeg().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("voice.wav");
        let out_single = dir.path().join("mix.m4a");
        let out_multi = dir.path().join("multi.m4a");
        write_wave(&wav);
        let mut seg_en = base_segment(wav.to_str().unwrap());
        seg_en.start_time_s = 0.1;
        render_mixed_audio(std::slice::from_ref(&seg_en), 1.0, &out_single, |_| {}).unwrap();
        assert!(out_single.is_file());

        let mut bgm = base_segment(wav.to_str().unwrap());
        bgm.volume = 0.2;
        seg_en.language = Some("en".into());
        let mut seg_zh = base_segment(wav.to_str().unwrap());
        seg_zh.language = Some("zh".into());
        render_mixed_audio(&[bgm, seg_en, seg_zh], 1.0, &out_multi, |_| {}).unwrap();
        assert!(out_multi.is_file());
        assert!(std::fs::metadata(&out_multi).unwrap().len() > 0);
    }

    #[test]
    fn atempo_decomposes_out_of_range_rates() {
        assert_eq!(build_atempo_filter(1.0), None);
        assert_eq!(build_atempo_filter(1.5).as_deref(), Some("atempo=1.500000"));
        assert_eq!(build_atempo_filter(4.0).as_deref(), Some("atempo=2.0,atempo=2.000000"));
        assert_eq!(build_atempo_filter(0.25).as_deref(), Some("atempo=0.5,atempo=0.500000"));
    }

    #[test]
    fn prepare_audio_mix_offsets_volume_envelope_by_segment_start_and_scales_atrim_for_playback_rate()
     {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("voice.wav");
        write_wave(&wav);
        let mut seg = base_segment(wav.to_str().unwrap());
        seg.start_time_s = 5.0;
        seg.source_offset_s = 1.0;
        seg.duration_s = Some(3.0);
        seg.volume_envelope = Some(vec![(5.0, 0.0), (6.0, 1.0), (8.0, 1.0)]);
        seg.playback_rate = 2.0;
        seg.fade_in_s = 1.0;
        let mix = prepare_audio_mix(std::slice::from_ref(&seg), 0.0..10.0, 1, 48_000, true, |_| {})
            .unwrap()
            .expect("active segment");
        // 3.0s timeline duration at 2.0x rate requires 6.0s source trim before atempo=2.0.
        assert!(mix.filter_complex.contains("atrim=start=1.000000:duration=6.000000"));
        assert!(mix.filter_complex.contains("atempo=2.000000"));
        // Envelope timestamps are in global timeline seconds, so t=0 maps to (t+5.000000).
        assert!(mix.filter_complex.contains("(t+5.000000)"));

        // Partial window starting 1.0s into the segment skips 2.0s of source at 2.0x rate
        // and evaluates the envelope starting at timeline t=6.0s.
        let partial = prepare_audio_mix(&[seg], 6.0..10.0, 1, 48_000, true, |_| {})
            .unwrap()
            .expect("partial window segment");
        assert!(partial.filter_complex.contains("atrim=start=3.000000:duration=4.000000"));
        assert!(partial.filter_complex.contains("(t+6.000000)"));
    }
}
