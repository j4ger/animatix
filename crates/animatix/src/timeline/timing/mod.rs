use super::morph::{MorphOptions, MorphStrategy};
use super::plot::FuncBlendMode;
use crate::ast::{Expr, Modifier};
use crate::diagnostics::{Diagnostic, DiagnosticCode};
use crate::easing::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BirthEntranceSpec {
    /// Explicit `[none]` opt-out (instant snap-in).
    None,
    /// Semantic auto-selection by actor kind (`[semantic]` or bare `[dur]` on first decl).
    Semantic,
    /// Explicit built-in entrance verb (`settle_in`, `pop_in`, `grow_in`, `draw_in`, `reveal_in`, `wipe_in`, `fade_in`).
    Verb(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitVerbSpec {
    None,
    Verb(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ParsedTimingModifiers {
    pub duration_ms: f64,
    pub delay_ms: f64,
    /// True when the author explicitly wrote a duration modifier (including `[0s]`).
    pub duration_authored: bool,
    /// True when the author explicitly wrote a `delay:` modifier (including `[delay: 0s]`).
    pub delay_authored: bool,
    pub easing: Easing,
    /// True when the author passed `ease:` or a bare easing modifier explicitly.
    /// Preset entrances carry their own arrival curve and only fall back to it
    /// when this is false.
    pub ease_authored: bool,
    /// Length of the counter-move a motion verb should insert before its
    /// action (`[anticipate: 80ms]`); 0 = no anticipation.
    pub anticipate_ms: f64,
    pub morph_options: MorphOptions,
    pub func_blend_mode: FuncBlendMode,
    /// `[dur, yoyo]`: animate out to the value and back within `duration_ms`.
    pub yoyo: bool,
    /// True when the author wrote `yoyo` on this statement (as opposed to
    /// inheriting it from a keyframe header). Drives the non-interpolatable
    /// diagnostic: an explicit request is an error, an inherited one is skipped.
    pub yoyo_authored: bool,
    /// `hold:` plateau at the peak, in milliseconds. Requires `yoyo`.
    pub hold_ms: Option<u64>,
    /// Optional birth-entrance spec (`settle_in`, `draw_in`, `semantic`, `none`, etc.).
    pub birth_entrance: Option<BirthEntranceSpec>,
    /// Optional inherited exit verb (`exit: fade_out`, `exit: shrink_out`, `exit: none`).
    pub exit_verb: Option<ExitVerbSpec>,
    /// Optional beat-level stagger interval (`stagger: 0.15s` / `each: 0.15s`).
    pub stagger_ms: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModifierHost {
    Action,
    Assignment,
    Keyframe,
    Text,
    Math,
    Code,
    ActorDeclaration,
}

/// Easing names have one source of truth: `animatix_syntax::easing`, which
/// the engine re-exports as `crate::easing`. Duplicating the table risks the
/// parser and the evaluator disagreeing on a name.
pub use crate::easing::parse_easing_name;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StaggerOrigin {
    Center,
    TopLeft,
    Point([f64; 2]),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StaggerMetric {
    #[default]
    Euclidean,
    Manhattan,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedStaggerModifiers {
    pub interval_ms: f64,
    pub from: Option<StaggerOrigin>,
    pub metric: StaggerMetric,
}

mod modifiers;
mod parsing;
mod stagger;
#[cfg(test)]
mod tests;

pub(crate) use modifiers::{
    BlockTimingDefaults, config_string_value, duration_expr_to_ms, easing_to_expr,
    has_non_default_morph_options, is_bare_yoyo, parse_duration_literal,
    push_conflicting_modifier_diagnostic, push_modifier_diagnostic,
    push_unknown_target_path_diagnostic, push_unsupported_stagger_statement_diagnostic,
    sequence_stmt_kind,
};
pub(crate) use parsing::{
    parse_block_timing_modifiers, parse_timing_modifiers, resolve_timing_with_defaults,
};
pub(crate) use stagger::parse_stagger_modifiers;

pub(in crate::timeline::timing) use modifiers::{action_declares_modifier, ease_value_diagnostic};
