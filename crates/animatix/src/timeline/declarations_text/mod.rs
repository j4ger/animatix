use super::property_engine::parse_property_value;
use super::property_registry::lookup_property;
use super::{
    DEFAULT_LAYOUT_HALF_SIZE, DEFAULT_WHITE, Diagnostic, DiagnosticCode, DiagnosticPhase, Easing,
    Expr, Modifier, ModifierHost, MorphOptions, ParsedTimingModifiers, Timeline, TrackAccessor,
    Value, apply_explicit_position_binding, evaluate_expr_with_lookup_diagnostic,
    has_non_default_morph_options, parse_color_in_env_with_lookup_diagnostic,
    preserve_discrete_position_state_before, preserve_instant_delayed_value,
    push_modifier_diagnostic,
};
use crate::ast::Property;
use crate::renderer::error::RenderError;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextDeclarationKind {
    Text,
    Code,
    Math,
    Counter,
}

mod declaration_impl;
mod text_impl;

/// Normalize a text `anchor` string to canonical alignment keyword.
///
/// Accepts `"start"` (alias for `"left"`) and `"end"` (alias for `"right"`),
/// plus `"baseline"`, `"baseline_left"`, and `"baseline_right"`,
/// matched case-insensitively. Returns `None` for unknown values.
pub(crate) fn canonical_text_anchor(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "left" | "start" => Some("left"),
        "center" => Some("center"),
        "right" | "end" => Some("right"),
        "baseline" => Some("baseline"),
        "baseline_left" => Some("baseline_left"),
        "baseline_right" => Some("baseline_right"),
        _ => None,
    }
}

/// Normalize a text `anchor` value, emitting a warning diagnostic and falling
/// back to `"center"` when the value is not one of the supported keywords.
pub(crate) fn normalize_text_anchor(
    raw: &str,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> String {
    if let Some(canonical) = canonical_text_anchor(raw) {
        return canonical.to_string();
    }
    diagnostics.push(
        Diagnostic::warning(
            crate::diagnostics::DiagnosticCode::InvalidPropertyValue,
            crate::diagnostics::DiagnosticPhase::Build,
            format!(
                "Unknown anchor '{raw}'; expected \"left\", \"center\", \"right\", \"start\", \"end\", \"baseline\", \"baseline_left\", or \"baseline_right\". Falling back to \"center\"."
            ),
        )
        .with_subject(subject),
    );
    "center".to_string()
}
