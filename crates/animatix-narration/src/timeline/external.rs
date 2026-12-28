//! External `.speech.json` import, paragraph matching, and marker rebasing.

use std::collections::{BTreeMap, HashMap};

use crate::error::{NarrationError, Result};
use crate::pcm::{SAMPLE_RATE, slice_samples};

use super::lexicon::normalized_text;
use super::manifest::parse_nonneg_seconds;
use super::retake::{ChapterTimeline, ParagraphTake, Region};
use super::sidecar::{parse_word_value, validate_words};
use super::{SentenceSpec, TimedWord, TimelineSegment, round6, shift_segments, shifted_time};

impl ChapterTimeline {
    /// Import an external audio + `.speech.json` pair into a `ChapterTimeline`.
    pub fn from_external(
        sentences: &[SentenceSpec],
        pcm: &[i16],
        raw: &serde_json::Value,
        legacy_ranges: Option<&[(usize, usize)]>,
    ) -> Result<Self> {
        let segments = read_external_segments(raw, pcm.len())?;
        let partitions = match raw.get("narration_takes") {
            Some(tags) if !tags.is_null() => {
                match_tagged_paragraphs(sentences, segments.len(), tags)?
            },
            _ => match_paragraphs(sentences, &segments)?,
        };

        let mut boundaries: Vec<(Option<usize>, usize, usize, Vec<TimelineSegment>)> = Vec::new();
        for (index, first, limit) in partitions {
            let group = segments[first..limit].to_vec();
            let mut start = (group[0].start * f64::from(SAMPLE_RATE)).round() as usize;
            let max_end = group.iter().map(|s| s.end).fold(0.0_f64, f64::max);
            let mut end = (max_end * f64::from(SAMPLE_RATE)).round() as usize;
            if let Some(ranges) = legacy_ranges
                && limit == first + 1
                && first < ranges.len()
            {
                (start, end) = ranges[first];
            }
            if end <= start || boundaries.last().is_some_and(|last| start < last.2) {
                return Err(NarrationError::InvalidInput(
                    "existing transcript paragraph boundaries overlap or contain no audio".into(),
                ));
            }
            boundaries.push((index, start, end, group));
        }

        if boundaries.is_empty() {
            return Err(NarrationError::InvalidInput(
                "existing speech has no matching chapter paragraphs".into(),
            ));
        }

        let mut order: Vec<String> = sentences.iter().map(|s| s.id.clone()).collect();
        let leading_end = boundaries[0].1;
        let leading = Region {
            pcm: slice_samples(pcm, 0, leading_end).to_vec(),
            segments: Vec::new(),
            markers: BTreeMap::new(),
        };

        // Track region offsets for marker placement: (frame_offset, target_slot)
        enum MarkerTargetSlot {
            Leading,
            Speech(String),
            After(String),
        }
        let mut region_slots: Vec<(usize, MarkerTargetSlot)> = vec![(0, MarkerTargetSlot::Leading)];
        let mut takes: HashMap<String, ParagraphTake> = HashMap::new();

        for (ordinal, (index, start, end, group)) in boundaries.iter().enumerate() {
            let gap_end = boundaries.get(ordinal + 1).map(|next| next.1).unwrap_or(pcm.len());
            let speech = Region {
                pcm: slice_samples(pcm, *start, *end).to_vec(),
                segments: shift_segments(group, -(*start as i64)),
                markers: BTreeMap::new(),
            };
            let after = Region {
                pcm: slice_samples(pcm, *end, gap_end).to_vec(),
                segments: Vec::new(),
                markers: BTreeMap::new(),
            };
            let mut prior_text =
                group.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
            let name = match index {
                None => {
                    let next_id = boundaries[ordinal + 1..]
                        .iter()
                        .find_map(|(idx, _, _, _)| idx.map(|i| sentences[i].id.as_str()));
                    let mut candidate = format!("unmapped-{ordinal}");
                    while order.contains(&candidate) {
                        candidate = format!("_{candidate}");
                    }
                    let insert_pos = next_id
                        .and_then(|nid| order.iter().position(|id| id == nid))
                        .unwrap_or(order.len());
                    order.insert(insert_pos, candidate.clone());
                    candidate
                },
                Some(i) => {
                    let sentence = &sentences[*i];
                    if normalized_text(&prior_text) == normalized_text(&sentence.text) {
                        prior_text = sentence.text.clone();
                    }
                    sentence.id.clone()
                },
            };
            region_slots.push((*start, MarkerTargetSlot::Speech(name.clone())));
            region_slots.push((*end, MarkerTargetSlot::After(name.clone())));
            takes.insert(
                name,
                ParagraphTake {
                    text: prior_text,
                    speech,
                    after,
                    voice: None,
                    rate: None,
                    candidate: None,
                    pause: 0,
                    authored_markers: Vec::new(),
                    unmapped: index.is_none(),
                },
            );
        }

        let mut chapter = Self {
            order,
            takes,
            leading,
        };

        if let Some(markers_val) = raw.get("markers") {
            let markers_obj = markers_val.as_object().ok_or_else(|| {
                NarrationError::InvalidInput(
                    "existing transcript markers must be an object with numeric times".into(),
                )
            })?;
            for (name, val) in markers_obj {
                let time = parse_nonneg_seconds(val, &format!("marker '{name}'"))?;
                let frame = (time * f64::from(SAMPLE_RATE)).round() as usize;
                if frame > pcm.len() {
                    return Err(NarrationError::InvalidInput(format!(
                        "marker '{name}' is outside the existing audio"
                    )));
                }
                let (offset, slot) = region_slots
                    .iter()
                    .rev()
                    .find(|(off, _)| *off <= frame)
                    .ok_or_else(|| {
                        NarrationError::InvalidInput(format!(
                            "marker '{name}' could not be mapped to a narration region"
                        ))
                    })?;
                let local_time = shifted_time(time, -(*offset as i64));
                match slot {
                    MarkerTargetSlot::Leading => {
                        chapter.leading.markers.insert(name.clone(), local_time);
                    },
                    MarkerTargetSlot::Speech(id) => {
                        chapter
                            .takes
                            .get_mut(id)
                            .ok_or_else(|| {
                                NarrationError::InvalidInput(format!(
                                    "missing take '{id}' for marker '{name}'"
                                ))
                            })?
                            .speech
                            .markers
                            .insert(name.clone(), local_time);
                    },
                    MarkerTargetSlot::After(id) => {
                        chapter
                            .takes
                            .get_mut(id)
                            .ok_or_else(|| {
                                NarrationError::InvalidInput(format!(
                                    "missing take '{id}' for marker '{name}'"
                                ))
                            })?
                            .after
                            .markers
                            .insert(name.clone(), local_time);
                    },
                }
            }
        }

        Ok(chapter)
    }
}

fn read_external_segments(
    raw: &serde_json::Value,
    audio_frames: usize,
) -> Result<Vec<TimelineSegment>> {
    let segs = raw
        .as_object()
        .and_then(|o| o.get("segments"))
        .and_then(|v| v.as_array())
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| {
            NarrationError::InvalidInput(
                "existing chapter transcript requires timed segments".into(),
            )
        })?;

    let mut result = Vec::with_capacity(segs.len());
    let mut previous = 0.0_f64;
    for (idx, entry) in segs.iter().enumerate() {
        let obj = entry.as_object().ok_or_else(|| {
            NarrationError::InvalidInput("existing transcript segment must be an object".into())
        })?;
        let words = match obj.get("words") {
            Some(w_val) => {
                let arr = w_val.as_array().ok_or_else(|| {
                    NarrationError::InvalidInput(
                        "transcript segment must contain a word array".into(),
                    )
                })?;
                if arr.is_empty() {
                    Vec::new()
                } else {
                    let parsed: Vec<TimedWord> =
                        arr.iter().map(parse_word_value).collect::<Result<_>>()?;
                    validate_words(&parsed, audio_frames)?
                }
            },
            None => Vec::new(),
        };

        let start = obj
            .get("start")
            .or_else(|| obj.get("start_s"))
            .map(|v| parse_nonneg_seconds(v, "segment start"))
            .transpose()?
            .or_else(|| words.first().map(|w| w.start))
            .ok_or_else(|| {
                NarrationError::InvalidInput(
                    "segment start must be a finite, nonnegative number".into(),
                )
            })?;
        let word_end = words.iter().map(|w| w.end).fold(start, f64::max);
        let end = obj
            .get("end")
            .or_else(|| obj.get("end_s"))
            .map(|v| parse_nonneg_seconds(v, "segment end"))
            .transpose()?
            .unwrap_or(word_end);

        if start < previous
            || end < start
            || (end * f64::from(SAMPLE_RATE)).round() as usize > audio_frames
        {
            return Err(NarrationError::InvalidInput(
                "existing transcript segments must be ordered and within the audio".into(),
            ));
        }
        previous = start;

        let text = match obj.get("text") {
            Some(v) if !v.is_null() => v
                .as_str()
                .ok_or_else(|| {
                    NarrationError::InvalidInput(
                        "existing transcript segment text must be a string".into(),
                    )
                })?
                .trim()
                .to_owned(),
            _ => words.iter().map(|w| w.word.as_str()).collect::<Vec<_>>().join(" "),
        };
        let min_start = words.first().map(|w| w.start.min(start)).unwrap_or(start);
        result.push(TimelineSegment {
            id: idx,
            start: min_start,
            end: end.max(word_end),
            text,
            words,
        });
    }
    Ok(result)
}

fn match_paragraphs(
    sentences: &[SentenceSpec],
    segments: &[TimelineSegment],
) -> Result<Vec<(Option<usize>, usize, usize)>> {
    let seg_text: Vec<String> = segments.iter().map(|s| normalized_text(&s.text)).collect();
    let mut exact: Vec<(usize, usize, usize)> = Vec::new();
    let mut floor = 0usize;

    for (index, sentence) in sentences.iter().enumerate() {
        let target = normalized_text(&sentence.text);
        let mut matched_end = None;
        for start in floor..segments.len() {
            let mut prefix = String::new();
            for (end, text) in seg_text.iter().enumerate().skip(start) {
                prefix.push_str(text);
                if !target.is_empty() && prefix == target {
                    exact.push((index, start, end + 1));
                    matched_end = Some(end + 1);
                    break;
                }
                if !target.starts_with(&prefix) {
                    break;
                }
            }
            if matched_end.is_some() {
                break;
            }
        }
        if let Some(next_floor) = matched_end {
            floor = next_floor;
        }
    }

    let mut partitions = Vec::new();
    let mut next_paragraph = 0usize;
    let mut next_segment = 0usize;
    let sentinel = (sentences.len(), segments.len(), segments.len());
    for (index, start, end) in exact.iter().copied().chain(std::iter::once(sentinel)) {
        if start > next_segment {
            let gap = index.saturating_sub(next_paragraph);
            if gap == 1 && (!exact.is_empty() || segments.len() == 1) {
                partitions.push((Some(next_paragraph), next_segment, start));
            } else if gap == 0 && !exact.is_empty() {
                partitions.push((None, next_segment, start));
            } else {
                return Err(NarrationError::InvalidInput(
                    "cannot match existing speech to the chapter paragraphs; keep the original paragraph order and timed transcript".into(),
                ));
            }
        }
        if index < sentences.len() {
            partitions.push((Some(index), start, end));
        }
        next_paragraph = index + 1;
        next_segment = end;
    }
    Ok(partitions)
}

fn match_tagged_paragraphs(
    sentences: &[SentenceSpec],
    segment_count: usize,
    tags: &serde_json::Value,
) -> Result<Vec<(Option<usize>, usize, usize)>> {
    let obj = tags.as_object().ok_or_else(|| {
        NarrationError::InvalidInput(
            "narration_takes must map paragraph IDs to segment ranges".into(),
        )
    })?;
    let sentence_indexes: HashMap<&str, usize> =
        sentences.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
    let mut ranges: Vec<(usize, usize, Option<usize>)> = Vec::with_capacity(obj.len());
    for (name, span) in obj {
        let span_obj = span.as_object().ok_or_else(|| {
            NarrationError::InvalidInput(
                "managed narration transcript contains an invalid segment range".into(),
            )
        })?;
        let start = span_obj.get("start").and_then(|v| v.as_u64()).ok_or_else(|| {
            NarrationError::InvalidInput(
                "managed narration transcript contains an invalid segment range".into(),
            )
        })? as usize;
        let end = span_obj.get("end").and_then(|v| v.as_u64()).ok_or_else(|| {
            NarrationError::InvalidInput(
                "managed narration transcript contains an invalid segment range".into(),
            )
        })? as usize;
        if start >= end || end > segment_count {
            return Err(NarrationError::InvalidInput(
                "managed narration transcript contains an invalid segment range".into(),
            ));
        }
        ranges.push((start, end, sentence_indexes.get(name.as_str()).copied()));
    }
    ranges.sort_by_key(|&(start, _, _)| start);
    let mut partitions = Vec::new();
    let mut previous_end = 0usize;
    let mut previous_index: Option<usize> = None;
    for (start, end, index) in ranges {
        if start < previous_end
            || matches!((index, previous_index), (Some(idx), Some(prev)) if idx <= prev)
        {
            return Err(NarrationError::InvalidInput(
                "managed narration transcript overlaps or differs from the current paragraph order"
                    .into(),
            ));
        }
        if start > previous_end {
            partitions.push((None, previous_end, start));
        }
        partitions.push((index, start, end));
        previous_end = end;
        if index.is_some() {
            previous_index = index;
        }
    }
    if previous_end < segment_count {
        partitions.push((None, previous_end, segment_count));
    }
    Ok(partitions)
}

/// Rebase inherited (non-authored) markers from `previous` onto `current` using character-level alignment.
pub fn rebase_markers(previous: Option<&ParagraphTake>, current: &Region) -> BTreeMap<String, f64> {
    let Some(prev) = previous else {
        return BTreeMap::new();
    };
    let (old_chars, old_times) = character_times(&prev.speech);
    let (new_chars, new_times) = character_times(current);
    let matching = lcs_char_mapping(&old_chars, &new_chars);

    let max_duration = current.pcm.len() as f64 / f64::from(SAMPLE_RATE);
    let mut marks = BTreeMap::new();
    for (name, &orig_time) in &prev.speech.markers {
        if prev.authored_markers.iter().any(|m| m == name) || !orig_time.is_finite() {
            continue;
        }
        let mut time = orig_time;
        for (idx, &(start, end)) in old_times.iter().enumerate() {
            if (start <= time && time < end) || (start == end && end == time) {
                if let Some(&mapped_idx) = matching.get(&idx) {
                    let (new_start, new_end) = new_times[mapped_idx];
                    let fraction = if end > start {
                        (time - start) / (end - start)
                    } else {
                        0.0
                    };
                    time = new_start + fraction * (new_end - new_start);
                }
                break;
            }
        }
        marks.insert(name.clone(), round6(time.clamp(0.0, max_duration)));
    }
    marks
}

fn character_times(region: &Region) -> (Vec<char>, Vec<(f64, f64)>) {
    let mut chars = Vec::new();
    let mut times = Vec::new();
    for segment in &region.segments {
        for word in &segment.words {
            let value = normalized_text(&word.word);
            let char_count = value.chars().count();
            if char_count > 0 {
                let start = word.start;
                let step = (word.end - start) / char_count as f64;
                for (i, ch) in value.chars().enumerate() {
                    chars.push(ch);
                    times.push((start + i as f64 * step, start + (i + 1) as f64 * step));
                }
            }
        }
    }
    (chars, times)
}

#[derive(Debug)]
pub(super) enum DiffOp {
    Equal(std::ops::Range<usize>, std::ops::Range<usize>),
    Replace(std::ops::Range<usize>, std::ops::Range<usize>),
    Delete(std::ops::Range<usize>),
    Insert(std::ops::Range<usize>),
}

/// Compute LCS-based diff opcodes between two slices of strings (equivalent to Python's `SequenceMatcher::get_opcodes`).
pub(super) fn diff_opcodes(a: &[String], b: &[String]) -> Vec<DiffOp> {
    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut matches: Vec<(usize, usize)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            matches.push((i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }

    let mut ops = Vec::new();
    let (mut ai, mut bi) = (0, 0);
    for (mi, mj) in matches.into_iter().chain(std::iter::once((n, m))) {
        if ai < mi && bi < mj {
            ops.push(DiffOp::Replace(ai..mi, bi..mj));
        } else if ai < mi {
            ops.push(DiffOp::Delete(ai..mi));
        } else if bi < mj {
            ops.push(DiffOp::Insert(bi..mj));
        }
        if mi < n && mj < m {
            // Merge contiguous Equal ops.
            if let Some(DiffOp::Equal(prev_a, prev_b)) = ops.last_mut()
                && prev_a.end == mi
                && prev_b.end == mj
            {
                prev_a.end = mi + 1;
                prev_b.end = mj + 1;
            } else {
                ops.push(DiffOp::Equal(mi..mi + 1, mj..mj + 1));
            }
        }
        ai = mi + 1;
        bi = mj + 1;
    }
    ops
}

fn lcs_char_mapping(a: &[char], b: &[char]) -> HashMap<usize, usize> {
    let n = a.len();
    let m = b.len();
    if n == 0 || m == 0 {
        return HashMap::new();
    }
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut map = HashMap::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            map.insert(i, j);
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    map
}
