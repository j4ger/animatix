//! ECS component and per-unit transform/style tracks for shaped `Text`
//! `.chars` / `.words` / `.lines` sub-unit views.

use std::collections::HashSet;
use std::ops::Range;

use kurbo::{Affine, Point};

use crate::ast::{Expr, Stmt};
use crate::easing::Easing;
use crate::renderer::types::TextPath;
use crate::timeline::property_track::PropertyTrack;

/// Granularity of a shaped `Text` sub-unit view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubUnitKind {
    /// Individual shaped glyphs (`.chars`).
    Chars,
    /// Whitespace-separated word clusters (`.words`).
    Words,
    /// Line-grouped glyph runs (`.lines`).
    Lines,
}

impl SubUnitKind {
    /// Parse a member name (`"chars"`, `"words"`, or `"lines"`) into a `SubUnitKind`.
    pub fn from_member(name: &str) -> Option<Self> {
        match name {
            "chars" => Some(Self::Chars),
            "words" => Some(Self::Words),
            "lines" => Some(Self::Lines),
            _ => None, // Non-subunit member name.
        }
    }

    /// Return the canonical DSL member name for this granularity.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chars => "chars",
            Self::Words => "words",
            Self::Lines => "lines",
        }
    }
}

/// Index selector on a sub-unit view (`[i]`, `[*]`, `[a..=b]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubUnitSelector {
    /// Single zero-based unit index (`[i]`).
    Single(usize),
    /// Wildcard matching every unit (`[*]`).
    All,
    /// Inclusive index range (`[a..=b]`).
    RangeInclusive(usize, usize),
}

impl SubUnitSelector {
    /// Return `true` if `index` is selected by this selector.
    pub fn matches(self, index: usize) -> bool {
        match self {
            Self::Single(i) => index == i,
            Self::All => true,
            Self::RangeInclusive(a, b) => (a..=b).contains(&index),
        }
    }
}

/// Keyframeable / per-frame writable sub-unit properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubUnitProp {
    /// RGBA fill color override.
    Color,
    /// Opacity multiplier in `[0.0, 1.0]`.
    Opacity,
    /// 2D translation offset `[dx, dy]`.
    Shift,
    /// Horizontal translation offset `dx`.
    X,
    /// Vertical translation offset `dy`.
    Y,
    /// Uniform scale factor around the unit center.
    Scale,
    /// Rotation angle in radians around the unit center.
    Rotation,
    /// Advance-locked font weight override.
    FontWeight,
}

impl SubUnitProp {
    /// Parse a DSL property name into a `SubUnitProp`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "color" => Some(Self::Color),
            "opacity" => Some(Self::Opacity),
            "shift" => Some(Self::Shift),
            "x" => Some(Self::X),
            "y" => Some(Self::Y),
            "scale" => Some(Self::Scale),
            "rotation" => Some(Self::Rotation),
            "font_weight" => Some(Self::FontWeight),
            _ => None, // Unsupported subunit property.
        }
    }
}

/// Animated property tracks targeting one sub-unit selector.
#[derive(Clone, Debug, Default)]
pub struct SubUnitOverride {
    /// Keyframed RGBA color track.
    pub color: Option<PropertyTrack<[f32; 4]>>,
    /// Keyframed opacity track.
    pub opacity: Option<PropertyTrack<f32>>,
    /// Keyframed 2D translation offset track.
    pub shift: Option<PropertyTrack<[f32; 2]>>,
    /// Keyframed horizontal offset track.
    pub x: Option<PropertyTrack<f32>>,
    /// Keyframed vertical offset track.
    pub y: Option<PropertyTrack<f32>>,
    /// Keyframed uniform scale track.
    pub scale: Option<PropertyTrack<f32>>,
    /// Keyframed rotation track (radians).
    pub rotation: Option<PropertyTrack<f32>>,
    /// Advance-locked font weight override (does not trigger line reshape).
    pub font_weight: Option<PropertyTrack<f32>>,
}

/// Per-frame scalar/vector overrides applied during `always` evaluation with
/// zero reshape.
#[derive(Clone, Debug, Default)]
pub struct SubUnitFrameValues {
    /// Per-frame RGBA color override.
    pub color: Option<[f32; 4]>,
    /// Per-frame opacity multiplier.
    pub opacity: Option<f32>,
    /// Per-frame 2D translation offset `[dx, dy]`.
    pub shift: Option<[f32; 2]>,
    /// Per-frame horizontal offset `dx`.
    pub x: Option<f32>,
    /// Per-frame vertical offset `dy`.
    pub y: Option<f32>,
    /// Per-frame uniform scale factor.
    pub scale: Option<f32>,
    /// Per-frame rotation angle in radians.
    pub rotation: Option<f32>,
    /// Per-frame advance-locked font weight override.
    pub font_weight: Option<f32>,
}

/// ECS component storing `.chars` / `.words` / `.lines` tracks on a `Text` actor.
#[derive(Clone, Debug, Default)]
pub struct TextSubUnitTracks {
    /// Automatically set when `.chars` is targeted, injecting `-liga` / `-clig`.
    pub disable_ligatures: bool,
    /// Per-character selector tracks.
    pub chars: Vec<(SubUnitSelector, SubUnitOverride)>,
    /// Per-word selector tracks.
    pub words: Vec<(SubUnitSelector, SubUnitOverride)>,
    /// Per-line selector tracks.
    pub lines: Vec<(SubUnitSelector, SubUnitOverride)>,
    /// Live per-frame overrides written by `always` (zero reshape).
    pub live_overrides: Vec<(SubUnitKind, SubUnitSelector, SubUnitFrameValues)>,
}

impl TextSubUnitTracks {
    /// OpenType feature tags injected when `.chars` is targeted.
    pub const CHAR_MODE_DISABLED_FEATURES: &'static [&'static str] = &["-liga", "-clig"];

    /// Look up or create the mutable `SubUnitOverride` entry for `(kind, selector)`.
    pub fn entry_mut(
        &mut self,
        kind: SubUnitKind,
        selector: SubUnitSelector,
    ) -> &mut SubUnitOverride {
        if kind == SubUnitKind::Chars {
            self.disable_ligatures = true;
        }
        let list = match kind {
            SubUnitKind::Chars => &mut self.chars,
            SubUnitKind::Words => &mut self.words,
            SubUnitKind::Lines => &mut self.lines,
        };
        if let Some(pos) = list.iter().position(|(s, _)| *s == selector) {
            &mut list[pos].1
        } else {
            list.push((selector, SubUnitOverride::default()));
            &mut list.last_mut().expect("just pushed").1
        }
    }

    /// Record a scalar `f32` keyframe on `(kind, selector, prop)`.
    pub fn add_f32_keyframe(
        &mut self,
        kind: SubUnitKind,
        selector: SubUnitSelector,
        prop: SubUnitProp,
        time_ms: u64,
        value: f32,
        easing: Easing,
    ) {
        let entry = self.entry_mut(kind, selector);
        match prop {
            SubUnitProp::Opacity => {
                entry
                    .opacity
                    .get_or_insert_with(|| PropertyTrack::new(1.0))
                    .add_keyframe(time_ms, value, easing);
            },
            SubUnitProp::X => {
                entry
                    .x
                    .get_or_insert_with(|| PropertyTrack::new(0.0))
                    .add_keyframe(time_ms, value, easing);
            },
            SubUnitProp::Y => {
                entry
                    .y
                    .get_or_insert_with(|| PropertyTrack::new(0.0))
                    .add_keyframe(time_ms, value, easing);
            },
            SubUnitProp::Scale => {
                entry
                    .scale
                    .get_or_insert_with(|| PropertyTrack::new(1.0))
                    .add_keyframe(time_ms, value, easing);
            },
            SubUnitProp::Rotation => {
                entry
                    .rotation
                    .get_or_insert_with(|| PropertyTrack::new(0.0))
                    .add_keyframe(time_ms, value, easing);
            },
            SubUnitProp::FontWeight => {
                entry
                    .font_weight
                    .get_or_insert_with(|| PropertyTrack::new(400.0))
                    .add_keyframe(time_ms, value, easing);
            },
            SubUnitProp::Color | SubUnitProp::Shift => {}, // Wrong value kind ignored by caller.
        }
    }

    /// Clear transient `always` overrides before evaluating a new frame.
    pub fn clear_live_overrides(&mut self) {
        self.live_overrides.clear();
    }

    /// Record a zero-reshape per-frame override from `always`.
    pub fn set_live_override(
        &mut self,
        kind: SubUnitKind,
        selector: SubUnitSelector,
        values: SubUnitFrameValues,
    ) {
        if kind == SubUnitKind::Chars {
            self.disable_ligatures = true;
        }
        self.live_overrides.push((kind, selector, values));
    }

    /// Group shaped glyph indices into `(chars | words | lines)` ranges using
    /// glyph bounding boxes and horizontal/vertical gaps.
    pub fn unit_ranges(glyphs: &[TextPath], kind: SubUnitKind) -> Vec<Range<usize>> {
        if glyphs.is_empty() {
            return Vec::new();
        }
        match kind {
            SubUnitKind::Chars => (0..glyphs.len()).map(|i| i..i + 1).collect(),
            SubUnitKind::Lines => split_by_line_gaps(glyphs),
            SubUnitKind::Words => {
                let mut words = Vec::new();
                for line in split_by_line_gaps(glyphs) {
                    words.extend(split_line_into_words(glyphs, line));
                }
                words
            },
        }
    }

    /// Compute the bounding-box center of unit `index` under `kind`.
    pub fn unit_center(glyphs: &[TextPath], kind: SubUnitKind, index: usize) -> Option<Point> {
        let range = Self::unit_ranges(glyphs, kind).into_iter().nth(index)?;
        glyphs[range]
            .iter()
            .map(|g| g.bounds)
            .reduce(|a, b| a.union(b))
            .map(|r| r.center())
    }

    /// Apply keyframed and live `always` overrides to shaped `glyphs` in place
    /// without reshaping.
    pub fn apply_to_glyphs(&self, glyphs: &mut [TextPath], time_ms: u64) {
        for (kind, tracks) in [
            (SubUnitKind::Lines, &self.lines),
            (SubUnitKind::Words, &self.words),
            (SubUnitKind::Chars, &self.chars),
        ] {
            if tracks.is_empty() {
                continue;
            }
            let ranges = Self::unit_ranges(glyphs, kind);
            for (unit_idx, range) in ranges.into_iter().enumerate() {
                let mut frame = SubUnitFrameValues::default();
                for (sel, ov) in tracks {
                    if !sel.matches(unit_idx) {
                        continue;
                    }
                    if let Some(c) = &ov.color {
                        frame.color = Some(c.evaluate(time_ms));
                    }
                    if let Some(o) = &ov.opacity {
                        frame.opacity = Some(o.evaluate(time_ms));
                    }
                    if let Some(s) = &ov.shift {
                        frame.shift = Some(s.evaluate(time_ms));
                    }
                    if let Some(x) = &ov.x {
                        frame.x = Some(x.evaluate(time_ms));
                    }
                    if let Some(y) = &ov.y {
                        frame.y = Some(y.evaluate(time_ms));
                    }
                    if let Some(sc) = &ov.scale {
                        frame.scale = Some(sc.evaluate(time_ms));
                    }
                    if let Some(r) = &ov.rotation {
                        frame.rotation = Some(r.evaluate(time_ms));
                    }
                    if let Some(fw) = &ov.font_weight {
                        frame.font_weight = Some(fw.evaluate(time_ms));
                    }
                }
                apply_frame_values(&mut glyphs[range], &frame);
            }
        }
        for (kind, sel, frame) in &self.live_overrides {
            let ranges = Self::unit_ranges(glyphs, *kind);
            for (unit_idx, range) in ranges.into_iter().enumerate() {
                if sel.matches(unit_idx) {
                    apply_frame_values(&mut glyphs[range], frame);
                }
            }
        }
    }
}

fn split_by_line_gaps(glyphs: &[TextPath]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    let avg_h = glyphs.iter().map(|g| g.bounds.height()).sum::<f64>() / glyphs.len().max(1) as f64;
    let line_threshold = (avg_h * 0.6).max(6.0);
    for i in 1..glyphs.len() {
        let prev_y = glyphs[i - 1].bounds.center().y;
        let curr_y = glyphs[i].bounds.center().y;
        if (curr_y - prev_y).abs() > line_threshold {
            ranges.push(start..i);
            start = i;
        }
    }
    ranges.push(start..glyphs.len());
    ranges
}

fn split_line_into_words(glyphs: &[TextPath], line: Range<usize>) -> Vec<Range<usize>> {
    if line.is_empty() {
        return Vec::new();
    }
    let avg_w = glyphs[line.clone()].iter().map(|g| g.bounds.width()).sum::<f64>()
        / line.len().max(1) as f64;
    let gap_threshold = (avg_w * 0.35).max(3.0);
    let mut words = Vec::new();
    let mut start = line.start;
    for i in (line.start + 1)..line.end {
        let gap = glyphs[i].bounds.x0 - glyphs[i - 1].bounds.x1;
        if gap > gap_threshold {
            words.push(start..i);
            start = i;
        }
    }
    words.push(start..line.end);
    words
}

fn apply_frame_values(slice: &mut [TextPath], frame: &SubUnitFrameValues) {
    let pivot = slice
        .iter()
        .map(|g| g.bounds)
        .reduce(|a, b| a.union(b))
        .map_or(Point::ZERO, |r| r.center());
    let tx = f64::from(frame.shift.unwrap_or([0.0, 0.0])[0] + frame.x.unwrap_or(0.0));
    let ty = f64::from(frame.shift.unwrap_or([0.0, 0.0])[1] + frame.y.unwrap_or(0.0));
    let scale = f64::from(frame.scale.unwrap_or(1.0));
    let rot = f64::from(frame.rotation.unwrap_or(0.0));
    let has_xform = tx != 0.0 || ty != 0.0 || (scale - 1.0).abs() > 1e-6 || rot.abs() > 1e-6;
    let xform = if has_xform {
        let p = pivot.to_vec2();
        Some(
            Affine::translate(p + kurbo::Vec2::new(tx, ty))
                * Affine::rotate(rot)
                * Affine::scale(scale)
                * Affine::translate(-p),
        )
    } else {
        None
    };
    for glyph in slice.iter_mut() {
        if let Some(xf) = xform {
            glyph.transform(xf);
        }
        if let Some(c) = frame.color {
            glyph.color = animatix_text::f32_color_to_rgba8(&c);
        }
        if let Some(op) = frame.opacity {
            glyph.opacity *= op;
        }
    }
}

/// Scan an entire statement list for any actor whose `.chars` view is targeted
/// so `-liga` / `-clig` OpenType features can be injected automatically.
///
/// Recurses into `Keyframe`, `ForLoop`, `Block`, `Always`, `Conditional`, and
/// `Match` so `.chars` inside nested control flow still disables ligatures.
pub fn scan_all_stmts_for_chars(stmts: &[Stmt]) -> HashSet<String> {
    let mut actors = HashSet::new();
    for stmt in stmts {
        scan_stmt_for_chars(stmt, &mut actors);
    }
    actors
}

fn scan_stmt_for_chars(stmt: &Stmt, out: &mut HashSet<String>) {
    match stmt {
        Stmt::Keyframe { body, .. }
        | Stmt::RelativeKeyframe { body, .. }
        | Stmt::RelativeEndKeyframe { body, .. }
        | Stmt::OnEvent { body, .. }
        | Stmt::Block { body, .. }
        | Stmt::Always { body, .. }
        | Stmt::ForLoop { body, .. } => {
            for inner in body {
                scan_stmt_for_chars(inner, out);
            }
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            scan_expr_for_chars(condition, out);
            for inner in then_branch {
                scan_stmt_for_chars(inner, out);
            }
            if let Some(else_stmts) = else_branch {
                for inner in else_stmts {
                    scan_stmt_for_chars(inner, out);
                }
            }
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            scan_expr_for_chars(scrutinee, out);
            for (_, body) in arms {
                for inner in body {
                    scan_stmt_for_chars(inner, out);
                }
            }
        },
        Stmt::Assignment { target, value, .. } => {
            if let Some(actor) = chars_actor_from_path(target) {
                out.insert(actor);
            }
            scan_expr_for_chars(value, out);
        },
        Stmt::LetDecl { value, .. } => scan_expr_for_chars(value, out),
        _ => {}, // Other statements cannot target `.chars`.
    }
}

fn chars_actor_from_path(path: &[animatix_syntax::ast::TargetSegment]) -> Option<String> {
    use animatix_syntax::ast::TargetSegment;
    if path.len() >= 2 {
        let first = match &path[0] {
            TargetSegment::Static(s) => s,
            _ => return None,
        };
        let is_chars = match &path[1] {
            TargetSegment::Static(s) => {
                s == "chars" || s.starts_with("chars__") || s.starts_with("chars[")
            },
            TargetSegment::Indexed { base, .. }
            | TargetSegment::Wildcard { base }
            | TargetSegment::Slice { base, .. } => base == "chars",
        };
        if is_chars {
            return Some(first.clone());
        }
    }
    None
}

fn scan_expr_for_chars(expr: &Expr, out: &mut HashSet<String>) {
    match expr {
        Expr::Path(parts) if parts.len() >= 2 && parts[1] == "chars" => {
            out.insert(parts[0].clone());
        },
        Expr::Field(obj, member) if member == "chars" => {
            if let Expr::Ident(name) = obj.as_ref() {
                out.insert(name.clone());
            } else {
                scan_expr_for_chars(obj, out);
            }
        },
        Expr::Field(obj, _) => scan_expr_for_chars(obj, out),
        Expr::Index(obj, idx) => {
            scan_expr_for_chars(obj, out);
            scan_expr_for_chars(idx, out);
        },
        Expr::Binary(l, _, r) => {
            scan_expr_for_chars(l, out);
            scan_expr_for_chars(r, out);
        },
        Expr::Unary(_, inner) => scan_expr_for_chars(inner, out),
        Expr::Call(callee, args) => {
            scan_expr_for_chars(callee, out);
            for arg in args {
                scan_expr_for_chars(&arg.value, out);
            }
        },
        Expr::Tuple(items) | Expr::List(items) => {
            for item in items {
                scan_expr_for_chars(item, out);
            }
        },
        _ => {}, // Leaf expressions cannot reference `.chars`.
    }
}
