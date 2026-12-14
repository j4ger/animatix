//! Effect dispatch for the built-in catalog.

use super::{BLUR, COLOR_GRADE, EFFECTS};
use crate::effect::Effect;

/// Input requested by an authored effect declaration. The owning scope
/// resolves this once for its whole chain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EffectInput {
    #[default]
    Inherit,
    Backdrop,
}

/// An authoring name for an existing kernel, with an input requirement.
pub struct EffectAlias {
    pub type_name: &'static str,
    pub display_name: &'static str,
    pub effect: &'static dyn Effect,
    pub input: EffectInput,
}

pub static EFFECT_ALIASES: &[EffectAlias] = &[
    EffectAlias {
        type_name: "BackdropBlur",
        display_name: "Backdrop Blur",
        effect: &BLUR,
        input: EffectInput::Backdrop,
    },
    EffectAlias {
        type_name: "BackdropColorGrade",
        display_name: "Backdrop Color Grade",
        effect: &COLOR_GRADE,
        input: EffectInput::Backdrop,
    },
];

// ── Dispatch ────────────────────────────────────────────────────────────────

/// A resolved built-in effect handle.
///
/// Derefs to `dyn Effect`, so callers that only read metadata or call
/// `pack`/`support` never need to name this type.
#[derive(Clone, Copy)]
pub struct EffectHandle(&'static dyn Effect);

impl EffectHandle {
    /// The effect behind this handle.
    pub fn as_effect(&self) -> &(dyn Effect + 'static) {
        self.0
    }
}

impl std::ops::Deref for EffectHandle {
    type Target = dyn Effect;

    fn deref(&self) -> &(dyn Effect + 'static) {
        self.0
    }
}

/// Look up a built-in effect by identity.
///
/// Returns `None` for an unknown name — callers must skip the stage with a
/// diagnostic instead of panicking.
pub fn effect(id: &crate::effect::EffectId) -> Option<EffectHandle> {
    effect_by_name(id.as_str())
}

/// Look up a built-in effect by its authored type name.
pub fn effect_for_type(type_name: &str) -> Option<EffectHandle> {
    effect_declaration(type_name).map(|(effect, _)| effect)
}

/// Resolve an authored name to a canonical kernel and its scope input hint.
pub fn effect_declaration(type_name: &str) -> Option<(EffectHandle, EffectInput)> {
    if let Some(alias) = EFFECT_ALIASES.iter().find(|alias| alias.type_name == type_name) {
        return Some((EffectHandle(alias.effect), alias.input));
    }
    effect_by_name(type_name).map(|effect| (effect, EffectInput::Inherit))
}

fn effect_by_name(type_name: &str) -> Option<EffectHandle> {
    EFFECTS
        .iter()
        .find(|effect| effect.type_name() == type_name)
        .map(|builtin| EffectHandle(*builtin))
}
