use std::{collections::HashMap, sync::Arc};

use animatix_text::CachedGroupedText;
use kurbo::{Affine, Vec2};
use smallvec::SmallVec;

use super::{EntityId, TextPath, Timeline};
use crate::primitives::RenderCommand;
use crate::renderer::error::RenderError;

const PROPERTY: &str = "equation_source";
const TERM_HELPER: &str = r#"#let term(key, body) = {
  metadata("animatix:equation-fragment:start:name:" + key)
  body
  metadata("animatix:equation-fragment:end:name:" + key)
}
"#;

impl Timeline {
    pub(super) fn has_equation_source(&self, id: EntityId) -> bool {
        crate::timeline::property_id(PROPERTY)
            .is_some_and(|key| self.world.property_plan(id).keyframe_count(key) > 0)
    }

    pub(super) fn equation_source(&self, id: EntityId, time: u64) -> String {
        self.world.property_plan(id).sample_string_prop(PROPERTY, time, "")
    }

    pub(super) fn compile_source_equation(
        &self,
        id: EntityId,
        time: u64,
        source: &str,
    ) -> Result<Arc<CachedGroupedText>, RenderError> {
        let source = source.trim();
        if source.is_empty() {
            return Ok(Arc::new(CachedGroupedText {
                glyphs: Arc::from([]),
                ranges: Arc::from([]),
                names: Arc::from([]),
            }));
        }
        let body = source.strip_prefix('$').and_then(|s| s.strip_suffix('$')).unwrap_or(source);
        self.compile_equation_markup(id, time, &format!("{TERM_HELPER}$ {body} $"))
    }

    pub(super) fn render_source_equation(
        &self,
        id: EntityId,
        time: u64,
        transform: Affine,
        opacity: f32,
        scene: &mut crate::scene::Scene,
    ) {
        let source = self.equation_source(id, time);
        let mut highlights = Vec::new();
        let term_tracks = self.world.highlight(id).filter(|h| !h.terms.is_empty());
        let mut highlight = |name: &str, glyphs: &[TextPath], visibility: f32| {
            let Some(term) = term_tracks.and_then(|h| h.terms.get(name)) else {
                return;
            };
            let alpha = term.opacity_at(time) * visibility;
            if alpha <= 0.001 {
                return;
            }
            let Some((_, style)) = term.styles.range(..=time).next_back() else {
                return;
            };
            let Some(bounds) = glyphs
                .iter()
                .filter(|g| {
                    g.opacity > 0.0
                        && g.color[3] > 0
                        && g.bounds.width() > 0.0
                        && g.bounds.height() > 0.0
                })
                .map(|g| g.bounds)
                .reduce(|a, b| a.union(b))
            else {
                return;
            };
            let [r, g, b, a] = animatix_text::f32_color_to_rgba8(&style.color);
            let padding = f64::from(style.padding.max(0.0));
            highlights.push(RenderCommand::HighlightLayer {
                rect: bounds.inflate(padding, padding),
                color: peniko::Color::from_rgba8(r, g, b, a),
                blend: crate::timeline::actions::highlight::parse_blend_mode(&style.blend),
                alpha,
                corner_radius: f64::from(style.radius.max(0.0)),
                outline: f64::from(style.outline),
            });
        };
        let paths = match self.compile_source_equation(id, time, &source) {
            Ok(compiled) => {
                let previous =
                    self.previous_source(id, time, &source).and_then(|(previous, progress)| {
                        match self.compile_source_equation(id, time, &previous) {
                            Ok(from) => Some((from, progress)),
                            Err(error) => {
                                tracing::warn!(
                                    "could not compile previous equation_source: {error}"
                                );
                                None
                            },
                        }
                    });
                if let Some((from, progress)) = previous {
                    tween_formula(&from, &compiled, progress, &mut highlight).into()
                } else {
                    if term_tracks.is_some() {
                        for (index, name) in compiled.names.iter().enumerate() {
                            highlight(name, group(&compiled, index), 1.0);
                        }
                    }
                    Arc::clone(&compiled.glyphs)
                }
            },
            Err(error) => {
                use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
                self.eval_caches.runtime_diagnostics.borrow_mut().push(
                    Diagnostic::error(
                        DiagnosticCode::RenderFailure,
                        DiagnosticPhase::Render,
                        error.to_string(),
                    )
                    .with_subject(self.world.label(id).unwrap_or("Equation")),
                );
                return;
            },
        };
        super::draw_highlights(&highlights, true, scene, &transform, opacity);
        RenderCommand::Text {
            paths,
            fill_gradient: None,
            clip_path: None,
            tint_color: None,
            hardware_layout: None,
        }
        .execute(scene, &transform, opacity);
        super::draw_highlights(&highlights, false, scene, &transform, opacity);
    }

    fn previous_source(&self, id: EntityId, time: u64, source: &str) -> Option<(String, f64)> {
        let plan = self.world.property_plan(id);
        let duration =
            (f64::from(plan.sample_f32_prop("equation_transition", time, 0.0)) * 1000.0) as u64;
        if duration == 0 {
            return None;
        }
        let key = crate::timeline::property_id(PROPERTY)?;
        let seen = self.world.first_seen(id);
        plan.keyframe_times(key)
            .into_iter()
            .rev()
            .filter(|&change| change > seen && change <= time && time - change < duration)
            .find_map(|change| {
                let previous = self.equation_source(id, change - 1);
                (previous != source).then_some((previous, (time - change) as f64 / duration as f64))
            })
    }
}

fn tween_formula(
    from: &CachedGroupedText,
    to: &CachedGroupedText,
    progress: f64,
    mut highlight: impl FnMut(&str, &[TextPath], f32),
) -> Vec<TextPath> {
    let mut out = Vec::with_capacity(from.glyphs.len().max(to.glyphs.len()));
    for (old_index, name) in from.names.iter().enumerate() {
        let start = out.len();
        let old = group(from, old_index);
        if let Some(index) = to.names.iter().position(|next| next == name) {
            let new = group(to, index);
            let offset = center(old).zip(center(new)).map_or(Vec2::ZERO, |(a, b)| b - a);
            let same = !old.is_empty()
                && old.len() == new.len()
                && old.iter().zip(new).all(|(a, b)| {
                    a.clips.is_empty()
                        && b.clips.is_empty()
                        && a.color == b.color
                        && a.outline_matches(b, Affine::translate(offset), 0.01)
                });
            if same {
                append(&mut out, old, offset * progress, 1.0);
            } else {
                append(&mut out, old, offset * progress, 1.0 - progress);
                append(&mut out, new, -offset * (1.0 - progress), progress);
            }
            highlight(name, &out[start..], 1.0);
        } else {
            append(&mut out, old, Vec2::ZERO, 1.0 - progress);
            highlight(name, &out[start..], (1.0 - progress) as f32);
        }
    }
    for (new_index, name) in to.names.iter().enumerate() {
        if !from.names.contains(name) {
            let start = out.len();
            append(&mut out, group(to, new_index), Vec2::ZERO, progress);
            highlight(name, &out[start..], progress as f32);
        }
    }
    tween_unmarked(&mut out, from, to, progress);
    out
}

fn group(formula: &CachedGroupedText, index: usize) -> &[TextPath] {
    &formula.glyphs[formula.ranges[index].clone()]
}

fn center(group: &[TextPath]) -> Option<kurbo::Point> {
    group
        .iter()
        .map(|glyph| glyph.bounds)
        .reduce(|a, b| a.union(b))
        .map(|ink| ink.center())
}

fn unmarked(formula: &CachedGroupedText) -> impl Iterator<Item = &TextPath> {
    let end = formula.glyphs.len();
    let mut start = 0;
    formula
        .ranges
        .iter()
        .take(formula.names.len())
        .cloned()
        .chain(std::iter::once(end..end))
        .flat_map(move |range| {
            let glyphs = &formula.glyphs[start..range.start];
            start = range.end;
            glyphs
        })
}

fn tween_unmarked(
    out: &mut Vec<TextPath>,
    from: &CachedGroupedText,
    to: &CachedGroupedText,
    progress: f64,
) {
    // Two translucent copies of unchanged ink darken under source-over. Match only
    // identical paint at the same position; moving unmarked material still fades.
    let incoming: Vec<_> = unmarked(to).collect();
    let mut positions: HashMap<_, SmallVec<[usize; 1]>> = HashMap::new();
    for (i, glyph) in incoming.iter().enumerate() {
        positions.entry(glyph.glyph_center.map(f32::to_bits)).or_default().push(i);
    }
    // Advance only forwards. Each match anchors the paint order on both sides,
    // even when unmarked symbols overlap or glyphs were inserted before it.
    let mut next = 0;
    for old in unmarked(from) {
        let matched = positions.get(&old.glyph_center.map(f32::to_bits)).and_then(|indices| {
            let first = indices.partition_point(|&i| i < next);
            indices[first..].iter().copied().find(|&i| {
                let new = incoming[i];
                old.path == new.path
                    && old.clips == new.clips
                    && old.color == new.color
                    && old.opacity == new.opacity
            })
        });
        if let Some(index) = matched {
            for &new in &incoming[next..index] {
                append(out, std::slice::from_ref(new), Vec2::ZERO, progress);
            }
            out.push(old.clone());
            next = index + 1;
        } else {
            append(out, std::slice::from_ref(old), Vec2::ZERO, 1.0 - progress);
        }
    }
    for &new in &incoming[next..] {
        append(out, std::slice::from_ref(new), Vec2::ZERO, progress);
    }
}

fn append(out: &mut Vec<TextPath>, group: &[TextPath], offset: Vec2, opacity: f64) {
    if opacity > 0.0 {
        out.extend(group.iter().cloned().map(|mut glyph| {
            glyph.translate(offset);
            glyph.opacity *= opacity as f32;
            glyph
        }));
    }
}

#[cfg(test)]
mod tests {
    use kurbo::{Rect, Shape};

    use super::*;

    #[test]
    fn stationary_unmarked_matches_are_one_to_one_and_respect_clips() {
        let glyph = TextPath::new(Rect::new(0.0, 0.0, 8.0, 8.0).to_path(0.1), [255; 4], 1.0);
        let mut clipped = glyph.clone();
        clipped.clips.push(Rect::new(0.0, 0.0, 2.0, 8.0).to_path(0.1));
        let formula = |glyphs: Vec<TextPath>| CachedGroupedText {
            glyphs: glyphs.into(),
            names: Arc::from([]),
            ranges: Arc::from([]),
        };
        let old = formula(vec![glyph.clone(), glyph.clone()]);
        let new = formula(vec![clipped, glyph]);
        let paths = tween_formula(&old, &new, 0.25, |_, _, _| {});
        assert_eq!(paths.len(), 3);
        assert_eq!(paths[0].opacity, 0.25);
        assert_eq!(paths[0].clips.len(), 1, "the incoming clipped glyph paints below the match");
        assert_eq!(paths[1].opacity, 1.0);
        assert_eq!(paths[2].opacity, 0.75, "only one copy of the old outline was matched");
    }
}
