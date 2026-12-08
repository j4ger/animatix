use std::collections::BTreeMap;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::easing::{Easing, apply_easing};
use crate::timeline::property_track::PropertyTrack;

/// Appearance of a named term's highlight from a particular cue onward.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub(crate) struct TermHighlightStyle {
    /// Solid RGBA fill or stroke color.
    pub color: [f32; 4],
    /// Clearance around the typeset ink, in equation-local units.
    pub padding: f32,
    /// Radius of the rounded corners, in equation-local units.
    pub radius: f32,
    /// Local stroke width, or zero for a filled highlight.
    pub outline: f32,
    /// Authored compositing mode.
    pub blend: String,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
struct TermFade {
    end: u64,
    from: f32,
    to: f32,
    easing: Easing,
}

impl TermFade {
    fn at(self, start: u64, time: u64) -> f32 {
        if time >= self.end {
            return self.to;
        }
        let progress = (time - start) as f32 / (self.end - start) as f32;
        self.from + (self.to - self.from) * apply_easing(progress, self.easing)
    }
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct TermHighlight {
    fades: BTreeMap<u64, TermFade>,
    pub(crate) styles: BTreeMap<u64, TermHighlightStyle>,
    // An inherited selection may be absent from every formula in the next scene.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) authored_here: bool,
}

impl TermHighlight {
    pub(crate) fn cue_times(&self) -> impl Iterator<Item = u64> + '_ {
        let next_starts = self.fades.keys().skip(1).copied().chain(std::iter::once(u64::MAX));
        self.fades
            .iter()
            .zip(next_starts)
            .flat_map(|((&start, fade), next)| [start, fade.end.min(next)])
    }

    pub(crate) fn opacity_at(&self, time: u64) -> f32 {
        self.fades
            .range(..=time)
            .next_back()
            .map_or(0.0, |(&start, fade)| fade.at(start, time))
    }

    pub(crate) fn fade_to(&mut self, start: u64, end: u64, to: f32, easing: Easing) {
        self.authored_here = true;
        let from = self
            .fades
            .range(..start)
            .next_back()
            .map_or(0.0, |(&t, fade)| fade.at(t, start));
        let mut fade = TermFade {
            end,
            from,
            to,
            easing,
        };
        self.fades.insert(start, fade);
        // A delayed cue may already exist. Each later fade takes over from the
        // opacity actually reached at its start, including an interrupted fade.
        let mut previous_start = start;
        for (&time, next) in self
            .fades
            .range_mut((std::ops::Bound::Excluded(start), std::ops::Bound::Unbounded))
        {
            next.from = fade.at(previous_start, time);
            previous_start = time;
            fade = *next;
        }
    }

    pub(crate) fn collapse_at(&mut self, time: u64) {
        let opacity = self.opacity_at(time);
        let style = self.styles.range(..=time).next_back().map(|(_, style)| style.clone());
        self.styles.clear();
        self.fades.clear();
        if let Some(style) = style {
            self.styles.insert(0, style);
            self.fade_to(0, 0, opacity, Easing::Linear);
        }
        self.authored_here = false;
    }
}

// HighlightTracks

/// Per-actor highlight property tracks (for equation fragment highlights).
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct HighlightTracks {
    /// Highlight background color (RGBA) for equation fragments.
    pub highlight_color: Option<PropertyTrack<[f32; 4]>>,
    /// Highlight opacity for equation fragments.
    pub highlight_opacity: Option<PropertyTrack<f32>>,
    /// Highlight padding (in logical pixels) around equation fragments.
    pub highlight_padding: Option<PropertyTrack<f32>>,
    /// Highlight corner radius for equation fragments.
    pub highlight_radius: Option<PropertyTrack<f32>>,
    /// Each action's outline width takes effect at its cue.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub outlines: BTreeMap<u64, f32>,
    /// Independently cued highlights belonging to named `@name{...}` Math terms.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub terms: BTreeMap<String, TermHighlight>,
    /// Highlight blend mode for equation fragments (non-animated configuration).
    #[cfg_attr(
        feature = "serde",
        serde(skip, default = "HighlightTracks::default_blend")
    )]
    pub highlight_blend: peniko::Mix,
}

impl Default for HighlightTracks {
    fn default() -> Self {
        Self {
            outlines: BTreeMap::new(),
            terms: BTreeMap::new(),
            highlight_color: None,
            highlight_opacity: None,
            highlight_padding: None,
            highlight_radius: None,
            highlight_blend: peniko::Mix::Difference,
        }
    }
}

impl HighlightTracks {
    #[allow(dead_code)] // Used as serde `default` attribute target; not directly called.
    fn default_blend() -> peniko::Mix {
        peniko::Mix::Difference
    }
}
impl HighlightTracks {
    /// Latest keyframe across the highlight property tracks.
    pub fn max_keyframe_time(&self) -> Option<u64> {
        [
            self.highlight_color.as_ref().and_then(|t| t.last_keyframe_time()),
            self.highlight_opacity.as_ref().and_then(|t| t.last_keyframe_time()),
            self.highlight_padding.as_ref().and_then(|t| t.last_keyframe_time()),
            self.highlight_radius.as_ref().and_then(|t| t.last_keyframe_time()),
        ]
        .into_iter()
        .flatten()
        .chain(self.outlines.keys().next_back().copied())
        .chain(
            self.terms
                .values()
                .filter_map(|term| term.fades.last_key_value().map(|(_, fade)| fade.end)),
        )
        .max()
    }

    /// Whether any highlight property track has animated keyframes.
    pub fn has_any_keyframes(&self) -> bool {
        self.outlines.keys().any(|&time| time > 0)
            || self
                .terms
                .values()
                .any(|term| term.fades.last_key_value().is_some_and(|(_, f)| f.end > 0))
            || self.highlight_color.as_ref().is_some_and(|t| !t.is_effectively_static())
            || self.highlight_opacity.as_ref().is_some_and(|t| !t.is_effectively_static())
            || self.highlight_padding.as_ref().is_some_and(|t| !t.is_effectively_static())
            || self.highlight_radius.as_ref().is_some_and(|t| !t.is_effectively_static())
    }
}

impl HighlightTracks {
    /// Outline width at this frame, including earlier highlight cues.
    pub(crate) fn outline_at(&self, time_ms: u64) -> f32 {
        self.outlines.range(..=time_ms).next_back().map_or(0.0, |(_, width)| *width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carrying_a_term_samples_its_current_style_and_opacity_once() {
        let mut term = TermHighlight::default();
        let style = TermHighlightStyle {
            color: [1.0, 0.0, 0.0, 1.0],
            padding: 4.0,
            radius: 2.0,
            outline: 3.0,
            blend: "normal".into(),
        };
        term.styles.insert(100, style.clone());
        term.styles.insert(
            500,
            TermHighlightStyle {
                outline: 1.0,
                ..style
            },
        );
        term.fade_to(100, 500, 1.0, Easing::Linear);
        term.fade_to(600, 700, 0.0, Easing::Linear);
        term.collapse_at(300);
        assert!(!term.authored_here);
        assert_eq!(term.opacity_at(0), 0.5);
        assert_eq!(term.opacity_at(900), 0.5);
        assert_eq!(term.styles.len(), 1);
        assert_eq!(term.styles[&0].outline, 3.0);
        term.fade_to(50, 150, 0.0, Easing::Linear);
        assert_eq!(term.opacity_at(100), 0.25);
        assert!(term.authored_here);
    }

    #[test]
    fn an_interrupted_fade_starts_at_the_visible_opacity_even_for_out_of_order_cues() {
        let mut term = TermHighlight::default();
        term.fade_to(300, 500, 0.0, Easing::Linear);
        term.fade_to(100, 1100, 1.0, Easing::Linear);
        assert_eq!(term.opacity_at(300), 0.2);
        assert_eq!(term.opacity_at(400), 0.1);
        assert_eq!(term.opacity_at(1100), 0.0);
        assert_eq!(term.opacity_at(200), 0.1);
    }
}
