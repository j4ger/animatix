//! Managed chapter timeline state, paragraph retake splicing, and assembly.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::{NarrationError, Result};
use crate::pcm::{SAMPLE_RATE, slice_samples};

use super::external::{DiffOp, diff_opcodes, rebase_markers};
use super::lexicon::normalized_text;
use super::{
    ChapterTranscript, SegmentRange, SentenceSpec, TimelineSegment, shift_segments, shifted_time,
};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Region {
    pub pcm: Vec<i16>,
    pub segments: Vec<TimelineSegment>,
    pub markers: BTreeMap<String, f64>,
}

/// Serializable metadata for a `Region` (audio frames are stored in the chapter WAV).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RegionState {
    pub frames: usize,
    #[serde(default)]
    pub segments: Vec<TimelineSegment>,
    #[serde(default)]
    pub markers: BTreeMap<String, f64>,
}

impl Region {
    pub fn state(&self) -> RegionState {
        RegionState {
            frames: self.pcm.len(),
            segments: self.segments.clone(),
            markers: self.markers.clone(),
        }
    }
}

/// A single paragraph take within a `ChapterTimeline`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParagraphTake {
    pub text: String,
    pub speech: Region,
    pub after: Region,
    pub voice: Option<String>,
    pub rate: Option<String>,
    pub candidate: Option<String>,
    pub pause: usize,
    pub authored_markers: Vec<String>,
    pub unmapped: bool,
}

/// Serializable state for a `ParagraphTake`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParagraphTakeState {
    pub text: String,
    pub speech: RegionState,
    #[serde(default)]
    pub after: RegionState,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub rate: Option<String>,
    #[serde(default)]
    pub candidate: Option<String>,
    #[serde(default)]
    pub pause: usize,
    #[serde(default)]
    pub authored_markers: Vec<String>,
    #[serde(default)]
    pub unmapped: bool,
}

impl ParagraphTake {
    pub fn state(&self) -> ParagraphTakeState {
        ParagraphTakeState {
            text: self.text.clone(),
            speech: self.speech.state(),
            after: self.after.state(),
            voice: self.voice.clone(),
            rate: self.rate.clone(),
            candidate: self.candidate.clone(),
            pause: self.pause,
            authored_markers: self.authored_markers.clone(),
            unmapped: self.unmapped,
        }
    }
}

/// Serializable chapter state stored in `state.json` (and GUI `.amxn` mix layout).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChapterState {
    pub order: Vec<String>,
    #[serde(default)]
    pub leading: RegionState,
    #[serde(default)]
    pub takes: BTreeMap<String, ParagraphTakeState>,
}

/// Sample-accurate chapter layout supporting paragraph retakes, splicing, and marker rebasing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChapterTimeline {
    pub order: Vec<String>,
    pub takes: HashMap<String, ParagraphTake>,
    pub leading: Region,
}

fn is_managed_paragraph_id(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("p_") else {
        return false;
    };
    if rest.len() < 18 || !rest.is_ascii() {
        return false;
    }
    let (hex_part, tail) = rest.split_at(16);
    if !hex_part.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return false;
    }
    let Some(num_part) = tail.strip_prefix('_') else {
        return false;
    };
    !num_part.is_empty()
        && !num_part.starts_with('0')
        && num_part.bytes().all(|b| b.is_ascii_digit())
}

impl ChapterTimeline {
    /// Create an empty timeline with the given paragraph order.
    pub fn empty(sentences: &[SentenceSpec]) -> Self {
        Self {
            order: sentences.iter().map(|s| s.id.clone()).collect(),
            takes: HashMap::new(),
            leading: Region::default(),
        }
    }

    /// Assemble the full chapter into `(pcm_clips, ChapterTranscript)`.
    pub fn assemble(&self) -> (Vec<(Vec<i16>, usize)>, ChapterTranscript) {
        let mut chunks: Vec<(Vec<i16>, usize)> = Vec::new();
        let mut segments: Vec<TimelineSegment> = Vec::new();
        let mut markers: BTreeMap<String, f64> = BTreeMap::new();
        let mut narration_takes: BTreeMap<String, SegmentRange> = BTreeMap::new();
        let mut managed = false;
        let mut offset: i64 = 0;

        fn push_region(
            region: &Region,
            pause: usize,
            offset: &mut i64,
            chunks: &mut Vec<(Vec<i16>, usize)>,
            segments: &mut Vec<TimelineSegment>,
            markers: &mut BTreeMap<String, f64>,
        ) {
            chunks.push((region.pcm.clone(), pause));
            segments.extend(shift_segments(&region.segments, *offset));
            for (name, &time) in &region.markers {
                markers.insert(name.clone(), shifted_time(time, *offset));
            }
            *offset = offset
                .saturating_add(i64::try_from(region.pcm.len()).unwrap_or(i64::MAX))
                .saturating_add(i64::try_from(pause).unwrap_or(i64::MAX));
        }

        push_region(&self.leading, 0, &mut offset, &mut chunks, &mut segments, &mut markers);
        for name in &self.order {
            let is_managed = is_managed_paragraph_id(name);
            managed |= is_managed;
            if let Some(take) = self.takes.get(name) {
                let start = segments.len();
                push_region(
                    &take.speech,
                    take.pause,
                    &mut offset,
                    &mut chunks,
                    &mut segments,
                    &mut markers,
                );
                if is_managed && !take.unmapped && segments.len() > start {
                    narration_takes.insert(
                        name.clone(),
                        SegmentRange {
                            start,
                            end: segments.len(),
                        },
                    );
                }
                push_region(&take.after, 0, &mut offset, &mut chunks, &mut segments, &mut markers);
            }
        }
        for (index, segment) in segments.iter_mut().enumerate() {
            segment.id = index;
        }
        let transcript = ChapterTranscript {
            duration: shifted_time(0.0, offset),
            markers,
            segments,
            narration_takes: managed.then_some(narration_takes),
        };
        (chunks, transcript)
    }

    /// Snapshot the chapter structure without audio bytes (stored alongside the WAV).
    pub fn state(&self) -> ChapterState {
        ChapterState {
            order: self.order.clone(),
            leading: self.leading.state(),
            takes: self.takes.iter().map(|(k, v)| (k.clone(), v.state())).collect(),
        }
    }

    /// Reconstruct a `ChapterTimeline` from its saved `ChapterState` and chapter PCM buffer.
    pub fn from_state(state: &ChapterState, pcm: &[i16]) -> Result<Self> {
        let mut offset = 0usize;
        let total = pcm.len();

        let take_region = |record: &RegionState, offset: &mut usize| -> Result<Region> {
            let end =
                offset.checked_add(record.frames).filter(|&end| end <= total).ok_or_else(|| {
                    NarrationError::InvalidInput("revision contains an invalid sample range".into())
                })?;
            let clip = slice_samples(pcm, *offset, end).to_vec();
            *offset = end;
            Ok(Region {
                pcm: clip,
                segments: record.segments.clone(),
                markers: record.markers.clone(),
            })
        };

        let leading = take_region(&state.leading, &mut offset)?;
        let order_set: HashSet<&String> = state.order.iter().collect();
        if order_set.len() != state.order.len()
            || !state.takes.keys().all(|k| order_set.contains(k))
        {
            return Err(NarrationError::InvalidInput(
                "revision contains an invalid paragraph order".into(),
            ));
        }

        let mut takes = HashMap::new();
        for name in &state.order {
            if let Some(record) = state.takes.get(name) {
                let speech = take_region(&record.speech, &mut offset)?;
                offset = offset.checked_add(record.pause).filter(|&end| end <= total).ok_or_else(
                    || {
                        NarrationError::InvalidInput(
                            "revision contains an invalid sample range".into(),
                        )
                    },
                )?;
                let after = take_region(&record.after, &mut offset)?;
                takes.insert(
                    name.clone(),
                    ParagraphTake {
                        text: record.text.clone(),
                        speech,
                        after,
                        voice: record.voice.clone(),
                        rate: record.rate.clone(),
                        candidate: record.candidate.clone(),
                        pause: record.pause,
                        authored_markers: record.authored_markers.clone(),
                        unmapped: record.unmapped,
                    },
                );
            }
        }

        if offset != total {
            return Err(NarrationError::InvalidInput(
                "revision sample ranges do not cover the chapter".into(),
            ));
        }

        Ok(Self {
            order: state.order.clone(),
            takes,
            leading,
        })
    }

    /// Reconcile paragraph order against updated script sentences, optionally transferring
    /// an unambiguous single-paragraph edit's take identity.
    pub fn reconcile(&mut self, sentences: &[SentenceSpec], transfer_edited: bool) {
        let current: Vec<String> = sentences.iter().map(|s| s.id.clone()).collect();
        let current_set: HashSet<&str> = current.iter().map(String::as_str).collect();
        let text_map: HashMap<&str, String> =
            sentences.iter().map(|s| (s.id.as_str(), normalized_text(&s.text))).collect();

        let opcodes = diff_opcodes(&self.order, &current);
        let mut layout = Vec::new();
        for op in opcodes {
            match op {
                DiffOp::Equal(_, new_range) => {
                    layout.extend(current[new_range].iter().cloned());
                },
                DiffOp::Insert(new_range) => {
                    layout.extend(current[new_range].iter().cloned());
                },
                DiffOp::Delete(old_range) => {
                    for name in &self.order[old_range] {
                        if !current_set.contains(name.as_str()) && self.takes.contains_key(name) {
                            layout.push(name.clone());
                        }
                    }
                },
                DiffOp::Replace(old_range, new_range) => {
                    let old_slice = &self.order[old_range.clone()];
                    let new_slice = &current[new_range.clone()];
                    let mut consumed_old = false;
                    if transfer_edited
                        && old_slice.len() == 1
                        && new_slice.len() == 1
                        && self.takes.contains_key(&old_slice[0])
                    {
                        let old_id = &old_slice[0];
                        let new_id = &new_slice[0];
                        let can_transfer = !current_set.contains(old_id.as_str())
                            && !self.takes.contains_key(new_id)
                            && {
                                let prev = &self.takes[old_id];
                                !prev.unmapped
                                    || normalized_text(&prev.text) == text_map[new_id.as_str()]
                            };
                        if can_transfer {
                            let mut prev = self.takes.remove(old_id).unwrap();
                            prev.unmapped = false;
                            if normalized_text(&prev.text) == text_map[new_id.as_str()] {
                                prev.text = sentences[new_range.start].text.clone();
                            }
                            self.takes.insert(new_id.clone(), prev);
                            consumed_old = true;
                        }
                    }
                    if !consumed_old {
                        for name in old_slice {
                            if !current_set.contains(name.as_str()) && self.takes.contains_key(name)
                            {
                                layout.push(name.clone());
                            }
                        }
                    }
                    layout.extend(new_slice.iter().cloned());
                },
            }
        }
        self.order = layout;
    }

    /// Reconcile GUI workbench take bindings (take UUID -> current paragraph selector).
    pub fn reconcile_workbench(
        &mut self,
        sentences: &[SentenceSpec],
        bindings: &HashMap<String, String>,
        selected: &str,
    ) -> Result<()> {
        let current: HashSet<&str> = sentences.iter().map(|s| s.id.as_str()).collect();
        let mut takes: HashMap<String, ParagraphTake> = HashMap::new();
        let mut new_order = Vec::with_capacity(self.order.len());

        for (index, name) in self.order.iter().enumerate() {
            let Some(mut take) = self.takes.remove(name) else {
                new_order.push(name.clone());
                continue;
            };
            let mapped = match &take.candidate {
                None => Some(name.as_str()),
                Some(cand) => bindings.get(cand).map(String::as_str),
            };
            let target = match mapped {
                Some(id) if current.contains(id) => id.to_owned(),
                _ => format!("unmapped-workbench-{index}"),
            };
            if takes.contains_key(&target) {
                return Err(NarrationError::InvalidInput(
                    "Could not uniquely match the current narration paragraphs.".into(),
                ));
            }
            take.unmapped = !current.contains(target.as_str());
            new_order.push(target.clone());
            takes.insert(target, take);
        }

        // Deduplicate order preserving first occurrence.
        let mut seen = HashSet::new();
        new_order.retain(|id| seen.insert(id.clone()));
        self.order = new_order;
        self.takes = takes;

        if !self.takes.contains_key(selected) && self.takes.values().any(|t| t.unmapped) {
            return Err(NarrationError::InvalidInput(
                "Could not safely place this take in the current narration.".into(),
            ));
        }
        self.reconcile(sentences, false);
        Ok(())
    }

    /// Adopt a new candidate region for `sentence`, rebasing inherited markers and preserving `after`.
    pub fn adopt_take(
        &mut self,
        sentence: &SentenceSpec,
        mut region: Region,
        voice: Option<String>,
        rate: Option<String>,
        candidate_id: Option<String>,
    ) {
        let (rebased, after) = {
            let old = self.takes.get(&sentence.id);
            let rebased = rebase_markers(old, &region);
            let after = old.map(|o| o.after.clone()).unwrap_or_default();
            (rebased, after)
        };
        let mut merged_markers = rebased;
        merged_markers.extend(region.markers);
        region.markers = merged_markers;

        // Explicit definitions take precedence over marks inherited from a prior transcript.
        for name in sentence.markers.keys() {
            self.leading.markers.remove(name);
            for take in self.takes.values_mut() {
                take.speech.markers.remove(name);
                take.after.markers.remove(name);
            }
        }
        let clamped_pause = if sentence.pause_after.is_finite() {
            sentence.pause_after.clamp(0.0, 3600.0)
        } else {
            0.0
        };
        let pause_frames = (clamped_pause * f64::from(SAMPLE_RATE)).round() as usize;
        self.takes.insert(
            sentence.id.clone(),
            ParagraphTake {
                text: sentence.text.clone(),
                speech: region,
                after,
                voice,
                rate,
                candidate: candidate_id,
                pause: pause_frames,
                authored_markers: sentence.markers.keys().cloned().collect(),
                unmapped: false,
            },
        );
    }
}

#[cfg(test)]
mod managed_id_utf8_tests {
    use super::is_managed_paragraph_id;

    #[test]
    fn non_ascii_paragraph_id_starting_with_p_underscore_does_not_panic() {
        assert!(!is_managed_paragraph_id("p_开场介绍第一段讲解"));
    }
}
