//! Timing/stagger modifier diagnostics and shared statement helpers.

use super::ModifierHost;
use crate::ast::{Expr, Stmt};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::easing::{EASING_REGISTRY, easing_expects_args};
use crate::timeline::morph::MorphOptions;

pub(crate) fn sequence_stmt_kind(stmt: &Stmt) -> &'static str {
    match stmt {
        Stmt::Assignment { .. } => "assignment",
        Stmt::Sequence { .. } => "sequence",
        Stmt::Stagger { .. } => "stagger",
        Stmt::LetDecl { .. } => "let declaration",
        Stmt::TypeAlias { .. } => "type alias",
        Stmt::ActorDecl { .. } => "actor declaration",
        Stmt::Import { .. } => "import",
        Stmt::Keyframe { .. } => "keyframe",
        Stmt::RelativeKeyframe { .. } => "relative keyframe",
        Stmt::RelativeEndKeyframe { .. } => "relative-end keyframe",
        Stmt::Always { .. } => "always block",
        Stmt::Evolve { .. } => "evolve block",
        Stmt::StateDecl { .. } => "state declaration",
        Stmt::ReactiveBinding { .. } => "reactive binding",
        Stmt::PublicProp { .. } => "public property",
        Stmt::Conditional { .. } => "conditional",
        Stmt::Match { .. } => "match",
        Stmt::ForLoop { .. } => "for loop",
        Stmt::ComponentDef(..) => "component definition",
        Stmt::FnDecl { .. } => "function",
        Stmt::Block { .. } => "block",
        Stmt::Return { .. } => "return",
        Stmt::Expr { .. } => "expression",
        Stmt::Config { .. } => "config block",
        Stmt::Comment(..) => "comment",
        Stmt::Scene { .. } => "scene declaration",
        Stmt::Play { .. } => "play statement",
        Stmt::Step { .. } => "step marker",
    }
}

pub(crate) fn push_unsupported_stagger_statement_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    kind: &str,
) {
    let message = if kind == "actor declaration" {
        "Stagger blocks do not support actor declarations. Declare actors before the composition block, then reference them inside.".to_string()
    } else {
        format!(
            "Stagger blocks support only timeline calls and assignments; '{kind}' is not supported."
        )
    };
    diagnostics.push(
        Diagnostic::error(
            DiagnosticCode::UnsupportedStaggerStatement,
            DiagnosticPhase::Build,
            message,
        )
        .with_subject("stagger"),
    );
}

pub(crate) fn config_string_value(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Str(value) | Expr::Ident(value) => Some(value.clone()),
        _ => None,
    }
}

pub(crate) fn push_unknown_target_path_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
    target_key: &str,
    suggestion: Option<&str>,
    span: Option<crate::ast::Span>,
) {
    let hint = suggestion
        .map(|candidate| format!(" Did you mean '{candidate}'?"))
        .unwrap_or_default();
    diagnostics.push(
        Diagnostic::error(
            DiagnosticCode::UnknownTargetPath,
            DiagnosticPhase::Build,
            format!(
                "Assignment target '{target_key}' does not resolve to a declared actor or nested label; ignoring this assignment.{hint}"
            ),
        )
        .with_subject(subject)
        .with_ast_span(span),
    );
}

impl ModifierHost {
    pub(super) fn display_name(self) -> &'static str {
        match self {
            ModifierHost::Action => "timeline call",
            ModifierHost::Assignment => "assignment",
            ModifierHost::Keyframe => "keyframe",
            ModifierHost::Text => "text declaration",
            ModifierHost::Math => "math declaration",
            ModifierHost::Code => "code declaration",
            ModifierHost::ActorDeclaration => "actor declaration",
        }
    }

    pub(super) fn supports_morph_modifiers(self) -> bool {
        matches!(
            self,
            ModifierHost::Text
                | ModifierHost::Math
                | ModifierHost::Code
                | ModifierHost::ActorDeclaration
        )
    }
}

/// Convert a resolved [`crate::easing::Easing`] back into an AST expression
/// accepted by [`crate::easing::parse_easing_expr`].
pub(crate) fn easing_to_expr(easing: crate::easing::Easing) -> Expr {
    use crate::easing::Easing;
    let call =
        |name: &str, args: Vec<f64>| Expr::call(name, args.into_iter().map(Expr::Num).collect());
    match easing {
        Easing::Linear => Expr::Ident("linear".to_string()),
        Easing::EaseIn => Expr::Ident("ease_in".to_string()),
        Easing::EaseOut => Expr::Ident("ease_out".to_string()),
        Easing::EaseInOut => Expr::Ident("ease_in_out".to_string()),
        Easing::Bounce => Expr::Ident("bounce_in".to_string()),
        Easing::Elastic => Expr::Ident("elastic".to_string()),
        Easing::Back => Expr::Ident("back".to_string()),
        Easing::Expo => Expr::Ident("expo".to_string()),
        Easing::ExpoOut => Expr::Ident("expo_out".to_string()),
        Easing::ExpoInOut => Expr::Ident("expo_in_out".to_string()),
        Easing::Spring { damping, frequency } => {
            call("spring", vec![f64::from(damping), f64::from(frequency)])
        },
        Easing::SpringV0 {
            damping,
            frequency,
            v0,
        } => call("spring_v0", vec![f64::from(damping), f64::from(frequency), f64::from(v0)]),
        Easing::CubicBezier([x1, y1, x2, y2]) => {
            call("cubic_bezier", vec![f64::from(x1), f64::from(y1), f64::from(x2), f64::from(y2)])
        },
        // Mirror-only variants are produced by a yoyo return leg and never
        // authored; render the curve they mirror if one reaches the AST layer.
        Easing::BounceOut => Expr::Ident("bounce_in".to_string()),
        Easing::ElasticOut => Expr::Ident("elastic".to_string()),
        Easing::BackOut => Expr::Ident("back".to_string()),
        Easing::SpringOut { damping, frequency } => {
            call("spring", vec![f64::from(damping), f64::from(frequency)])
        },
        Easing::SpringV0Out {
            damping,
            frequency,
            v0,
        } => call("spring_v0", vec![f64::from(damping), f64::from(frequency), f64::from(v0)]),
    }
}

/// Whether the action named by `subject` declares this modifier key.
///
/// The action signatures are the single source for accepted keys, so an action
/// that grows a parameter cannot go stale here; `validate_action_modifiers` is
/// what reports a real typo.
pub(super) fn action_declares_modifier(subject: Option<&str>, name: &str) -> bool {
    let Some(verb) = subject else {
        return false;
    };
    crate::timeline::actions::get_action_signatures()
        .into_iter()
        .find(|sig| sig.name == verb)
        .is_some_and(|sig| sig.params.iter().any(|p| p.name == name))
}

/// Explain an `ease:` value the build layer could not resolve.
///
/// The supported-name list is read from the registry rather than written out
/// here, so adding a curve cannot leave this message behind — the previous
/// version of this string had already gone stale.
pub(super) fn ease_value_diagnostic(value: &Expr, host: ModifierHost) -> String {
    let supported = EASING_REGISTRY.iter().map(|(id, _)| *id).collect::<Vec<_>>().join(", ");
    match value {
        Expr::Call(callee, _) => {
            let name = callee.callable_name().unwrap_or_else(|| "<expression>".into());
            match easing_expects_args(&name) {
                Some(form) => {
                    format!("Ease '{name}' on {} expects the form {form}.", host.display_name())
                },
                None => format!(
                    "Unknown easing '{name}' on {}; supported values are {supported}, or cubic_bezier(x1, y1, x2, y2).",
                    host.display_name()
                ),
            }
        },
        Expr::Ident(raw) => format!(
            "Unsupported ease value '{raw}' on {}; supported values are {supported}, or a cubic_bezier(…) / spring(…) call.",
            host.display_name()
        ),
        other => format!(
            "Unsupported ease modifier value {other:?} on {}; expected an easing name or a cubic_bezier(…) / spring(…) call.",
            host.display_name()
        ),
    }
}

pub(crate) fn parse_duration_literal(raw: &str) -> Option<f64> {
    if let Some(ms) = raw.strip_suffix("ms") {
        ms.parse::<f64>().ok()
    } else if let Some(seconds) = raw.strip_suffix('s') {
        seconds.parse::<f64>().ok().map(|seconds| seconds * 1000.0)
    } else {
        None
    }
}

/// Block-level timing defaults authored on a keyframe header (`#0.25s [1.75s, in_out]`).
/// Inherited by child assignments and actions that omit the corresponding modifier.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct BlockTimingDefaults {
    pub duration_ms: Option<f64>,
    pub delay_ms: Option<f64>,
    pub easing: Option<crate::easing::Easing>,
    /// `[dur, yoyo]` on a keyframe header. Inherited only by assignments.
    pub yoyo: bool,
    /// `hold:` on a keyframe header. Inherited only by assignments.
    pub hold_ms: Option<u64>,
}

impl BlockTimingDefaults {
    pub(crate) fn scale(self, rate: f64) -> Self {
        Self {
            duration_ms: self.duration_ms.map(|ms| ms * rate),
            delay_ms: self.delay_ms.map(|ms| ms * rate),
            easing: self.easing,
            // `yoyo` is a flag, not a time value: never scale it.
            yoyo: self.yoyo,
            hold_ms: self.hold_ms.map(|ms| (ms as f64 * rate).round() as u64),
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        self.duration_ms.is_none()
            && self.delay_ms.is_none()
            && self.easing.is_none()
            && !self.yoyo
            && self.hold_ms.is_none()
    }
}

/// A bare `yoyo` modifier (`Expr::Ident("yoyo")`) rather than an easing name.
pub(crate) fn is_bare_yoyo(expr: &Expr) -> bool {
    matches!(expr, Expr::Ident(name) if name == "yoyo")
}

/// Resolve a statically written duration expression to milliseconds.
pub(crate) fn duration_expr_to_ms(expression: &Expr) -> Option<f64> {
    let milliseconds = match expression {
        Expr::Duration(seconds) => seconds * 1000.0,
        Expr::Ident(raw) => parse_duration_literal(raw)?,
        _ => return None,
    };
    (milliseconds.is_finite() && milliseconds >= 0.0).then_some(milliseconds)
}

pub(crate) fn push_conflicting_modifier_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    logical_name: &str,
    host: ModifierHost,
    subject: Option<&str>,
) {
    push_modifier_diagnostic(
        diagnostics,
        DiagnosticCode::ConflictingModifierKey,
        format!(
            "Conflicting '{logical_name}' modifiers on {}; using the last value provided.",
            host.display_name()
        ),
        subject,
    );
}

pub(crate) fn has_non_default_morph_options(options: MorphOptions) -> bool {
    options != MorphOptions::default()
}

pub(crate) fn push_modifier_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    code: DiagnosticCode,
    message: String,
    subject: Option<&str>,
) {
    let diagnostic = Diagnostic::warning(code, DiagnosticPhase::Build, message);
    diagnostics.push(match subject {
        Some(subject) => diagnostic.with_subject(subject),
        None => diagnostic,
    });
}
