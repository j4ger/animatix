//! Term-aware AsciiMath transition interpolation and per-term highlight collection.

use std::borrow::Cow;
use std::collections::HashMap;

use animatix_text::CachedGroupedText;
use kurbo::{Affine, Vec2};
use smallvec::SmallVec;

use crate::primitives::RenderCommand;
use crate::renderer::types::TextPath;
use crate::timeline::animation_track::HighlightTracks;

/// Collect a `HighlightLayer` command for one named AsciiMath term when its
/// cue is active at `time_ms` and its rendered glyphs have non-empty ink.
pub(crate) fn collect_term_highlight(
    name: &str,
    glyphs: &[TextPath],
    visibility: f32,
    term_tracks: Option<&HighlightTracks>,
    time_ms: u64,
    out: &mut Vec<RenderCommand>,
) {
    let Some(term) = term_tracks.and_then(|h| h.terms.get(name)) else {
        return;
    };
    let alpha = term.opacity_at(time_ms) * visibility;
    if alpha <= 0.001 {
        return;
    }
    let Some((_, style)) = term.styles.range(..=time_ms).next_back() else {
        return;
    };
    let Some(bounds) = glyphs
        .iter()
        .filter(|g| {
            g.opacity > 0.0 && g.color[3] > 0 && g.bounds.width() > 0.0 && g.bounds.height() > 0.0
        })
        .map(|g| g.bounds)
        .reduce(|a, b| a.union(b))
    else {
        return;
    };
    let [r, g, b, a] = animatix_text::f32_color_to_rgba8(&style.color);
    let padding = f64::from(style.padding.max(0.0));
    out.push(RenderCommand::HighlightLayer {
        rect: bounds.inflate(padding, padding),
        color: peniko::Color::from_rgba8(r, g, b, a),
        blend: style.blend.to_peniko_mix().unwrap_or(peniko::Mix::Normal),
        alpha,
        corner_radius: f64::from(style.radius.max(0.0)),
        outline: f64::from(style.outline),
    });
}

/// Interpolate two grouped AsciiMath formulas, sliding matching `@name{...}`
/// terms cleanly, cross-fading changed/unmatched terms, and preserving
/// stationary unmarked ink without translucent darkening.
pub(crate) fn tween_formula(
    from: &CachedGroupedText,
    to: &CachedGroupedText,
    progress: f64,
    anchor_from: f32,
    anchor_to: f32,
    mut highlight: impl FnMut(&str, &[TextPath], f32),
) -> Vec<TextPath> {
    let from_glyphs = anchored_glyphs(from, anchor_from);
    let to_glyphs = anchored_glyphs(to, anchor_to);
    let fade_in = progress.clamp(0.0, 1.0);
    let fade_out = (1.0 - progress).clamp(0.0, 1.0);

    let mut out = Vec::with_capacity(from_glyphs.len().max(to_glyphs.len()));
    for (old_index, name) in from.names.iter().enumerate() {
        let start = out.len();
        let old = group(&from_glyphs, &from.ranges, old_index);
        if let Some(index) = to.names.iter().position(|next| next == name) {
            let new = group(&to_glyphs, &to.ranges, index);
            let old_center = center(old);
            let new_center = center(new);
            let offset = old_center.zip(new_center).map_or(Vec2::ZERO, |(a, b)| b - a);
            let sim_scale = group_similarity_scale(old, new);
            let same_translate = !old.is_empty()
                && old.len() == new.len()
                && old.iter().zip(new).all(|(a, b)| {
                    a.clips.is_empty()
                        && b.clips.is_empty()
                        && a.color == b.color
                        && a.outline_matches(b, Affine::translate(offset), 0.01)
                });
            let same_similarity = !same_translate
                && !old.is_empty()
                && old.len() == new.len()
                && (sim_scale - 1.0).abs() > 1e-3
                && old_center.zip(new_center).is_some_and(|(oc, nc)| {
                    let xform = Affine::translate(nc.to_vec2())
                        * Affine::scale(sim_scale)
                        * Affine::translate(-oc.to_vec2());
                    old.iter().zip(new).all(|(a, b)| {
                        a.clips.is_empty()
                            && b.clips.is_empty()
                            && a.color == b.color
                            && a.outline_matches(b, xform, 0.05)
                    })
                });
            if same_translate {
                append(&mut out, old, offset * progress, 1.0);
            } else if same_similarity {
                let s = 1.0 + (sim_scale - 1.0) * progress;
                append_scaled(&mut out, old, old_center, offset * progress, s, 1.0);
            } else {
                append(&mut out, old, offset * progress, fade_out);
                append(&mut out, new, -offset * (1.0 - progress), fade_in);
            }
            highlight(name, &out[start..], 1.0);
        } else {
            append(&mut out, old, Vec2::ZERO, fade_out);
            highlight(name, &out[start..], fade_out as f32);
        }
    }
    for (new_index, name) in to.names.iter().enumerate() {
        if !from.names.contains(name) {
            let start = out.len();
            append(&mut out, group(&to_glyphs, &to.ranges, new_index), Vec2::ZERO, fade_in);
            highlight(name, &out[start..], fade_in as f32);
        }
    }
    tween_unmarked(&mut out, from, &from_glyphs, to, &to_glyphs, fade_in);
    out
}

fn anchored_glyphs(formula: &CachedGroupedText, anchor_x: f32) -> Cow<'_, [TextPath]> {
    if anchor_x == 0.0 {
        Cow::Borrowed(&formula.glyphs)
    } else {
        let mut shifted = formula.glyphs.to_vec();
        for glyph in &mut shifted {
            glyph.translate((f64::from(anchor_x), 0.0));
        }
        Cow::Owned(shifted)
    }
}

fn group<'a>(
    glyphs: &'a [TextPath],
    ranges: &[std::ops::Range<usize>],
    index: usize,
) -> &'a [TextPath] {
    ranges.get(index).and_then(|r| glyphs.get(r.clone())).unwrap_or(&[])
}

fn center(group: &[TextPath]) -> Option<kurbo::Point> {
    group
        .iter()
        .map(|glyph| glyph.bounds)
        .reduce(|a, b| a.union(b))
        .map(|ink| ink.center())
}

fn unmarked<'a>(
    glyphs: &'a [TextPath],
    ranges: &'a [std::ops::Range<usize>],
    name_count: usize,
) -> impl Iterator<Item = &'a TextPath> {
    let end = glyphs.len();
    let mut start = 0;
    ranges
        .iter()
        .take(name_count)
        .cloned()
        .chain(std::iter::once(end..end))
        .flat_map(move |range| {
            let slice = &glyphs[start..range.start];
            start = range.end;
            slice
        })
}

fn tween_unmarked(
    out: &mut Vec<TextPath>,
    from_meta: &CachedGroupedText,
    from_glyphs: &[TextPath],
    to_meta: &CachedGroupedText,
    to_glyphs: &[TextPath],
    progress: f64,
) {
    // Two translucent copies of unchanged ink darken under source-over. Match only
    // identical paint at the same position; moving unmarked material still fades.
    let incoming: Vec<_> = unmarked(to_glyphs, &to_meta.ranges, to_meta.names.len()).collect();
    let mut positions: HashMap<_, SmallVec<[usize; 1]>> = HashMap::new();
    for (i, glyph) in incoming.iter().enumerate() {
        positions.entry(glyph.glyph_center.map(f32::to_bits)).or_default().push(i);
    }
    // Advance only forwards. Each match anchors the paint order on both sides,
    // even when unmarked symbols overlap or glyphs were inserted before it.
    let mut next = 0;
    for old in unmarked(from_glyphs, &from_meta.ranges, from_meta.names.len()) {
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

/// Compute the uniform similarity scale ratio between two math groups using the
/// geometric mean `(sx * sy).sqrt()`, clamped to `0.25..=4.0`.
pub(crate) fn group_similarity_scale(old: &[TextPath], new: &[TextPath]) -> f64 {
    let old_box = old.iter().map(|g| g.bounds).reduce(|a, b| a.union(b));
    let new_box = new.iter().map(|g| g.bounds).reduce(|a, b| a.union(b));
    let (Some(a), Some(b)) = (old_box, new_box) else {
        return 1.0;
    };
    let (aw, ah) = (a.width(), a.height());
    let (bw, bh) = (b.width(), b.height());
    if aw <= 1e-6 || ah <= 1e-6 || bw <= 1e-6 || bh <= 1e-6 {
        return 1.0;
    }
    let sx = bw / aw;
    let sy = bh / ah;
    (sx * sy).sqrt().clamp(0.25, 4.0)
}

fn append_scaled(
    out: &mut Vec<TextPath>,
    group: &[TextPath],
    pivot: Option<kurbo::Point>,
    offset: Vec2,
    scale: f64,
    opacity: f64,
) {
    if opacity <= 0.0 {
        return;
    }
    let p = pivot.unwrap_or(kurbo::Point::ZERO).to_vec2();
    let xform = Affine::translate(p + offset) * Affine::scale(scale) * Affine::translate(-p);
    out.extend(group.iter().cloned().map(|mut glyph| {
        glyph.transform(xform);
        glyph.opacity *= opacity as f32;
        glyph
    }));
}

#[cfg(test)]
mod tests {
    use kurbo::{Rect, Shape};

    use super::*;

    fn test_formula(
        glyphs: Vec<TextPath>,
        names: Vec<String>,
        ranges: Vec<std::ops::Range<usize>>,
    ) -> CachedGroupedText {
        CachedGroupedText {
            glyphs: glyphs.into(),
            names: names.into(),
            ranges: ranges.into(),
            ascent: 0.0,
            descent: 0.0,
            baseline_offset: 0.0,
            half_size: [10.0, 4.0],
        }
    }

    #[test]
    fn stationary_unmarked_matches_are_one_to_one_and_respect_clips() {
        let glyph = TextPath::new(Rect::new(0.0, 0.0, 8.0, 8.0).to_path(0.1), [255; 4], 1.0);
        let mut clipped = glyph.clone();
        clipped.clips.push(Rect::new(0.0, 0.0, 2.0, 8.0).to_path(0.1));
        let old = test_formula(vec![glyph.clone(), glyph.clone()], Vec::new(), Vec::new());
        let new = test_formula(vec![clipped, glyph], Vec::new(), Vec::new());
        let paths = tween_formula(&old, &new, 0.25, 0.0, 0.0, |_, _, _| {});
        assert_eq!(paths.len(), 3);
        assert_eq!(paths[0].opacity, 0.25);
        assert_eq!(paths[0].clips.len(), 1, "the incoming clipped glyph paints below the match");
        assert_eq!(paths[1].opacity, 1.0);
        assert_eq!(paths[2].opacity, 0.75, "only one copy of the old outline was matched");
    }

    #[test]
    fn tween_formula_applies_anchor_offsets_before_computing_highlight_bounds() {
        let old_glyph = TextPath::new(Rect::new(-4.0, -4.0, 4.0, 4.0).to_path(0.1), [255; 4], 1.0);
        let new_glyph = TextPath::new(Rect::new(-4.0, -4.0, 4.0, 4.0).to_path(0.1), [255; 4], 1.0);
        let old = test_formula(vec![old_glyph], vec!["a".into()], std::iter::once(0..1).collect());
        let new = test_formula(vec![new_glyph], vec!["a".into()], std::iter::once(0..1).collect());
        let mut recorded_center = None;
        let paths = tween_formula(&old, &new, 0.5, 10.0, 30.0, |name, glyphs, _| {
            assert_eq!(name, "a");
            recorded_center = Some(glyphs[0].bounds.center().x);
        });
        assert_eq!(paths.len(), 1);
        assert!((paths[0].bounds.center().x - 20.0).abs() < 1e-6);
        assert_eq!(recorded_center, Some(paths[0].bounds.center().x));
    }
}
