use animatix_core::stroke_icons::{
    stroke_icon, stroke_icon_from_ident, stroke_icon_ident, stroke_icon_names,
};
use animatix_syntax::ast::{
    ByteSpan, CallArgument, Expr, InlineItem, Modifier, Property, Span, Stmt, TargetSegment,
};
use animatix_syntax::visit::{AstVisitor, walk_expr, walk_inline_item, walk_stmt};

use crate::diagnostics::{AnalyzerDiagnosticCode, Diagnostic, DiagnosticSeverity};
use crate::positions::LineStartsRef;

/// Collect compile-time warnings for unknown built-in `icon:` literals / `icons::*`
/// paths, high literal `pulse(..., intensity: x)` values (`x > 1.0`), and coupled
/// spatial transform tweens in the same cue with mismatched explicit easings.
pub(crate) fn collect_motion_and_icon_diagnostics(
    stmts: &[Stmt],
    line_index: LineStartsRef<'_>,
) -> Vec<Diagnostic> {
    let icons_shadowed = stmts
        .iter()
        .any(|s| matches!(s, Stmt::Import { alias: Some(alias), .. } if alias == "icons"));
    let mut visitor = MotionLintVisitor {
        line_index,
        icons_shadowed,
        current_stmt_span: None,
        diagnostics: Vec::new(),
    };
    visitor.check_coupled_eases_in_block(stmts);
    for stmt in stmts {
        visitor.visit_stmt(stmt);
    }
    visitor.diagnostics
}

struct MotionLintVisitor<'a> {
    line_index: LineStartsRef<'a>,
    icons_shadowed: bool,
    current_stmt_span: Option<Span>,
    diagnostics: Vec<Diagnostic>,
}

impl MotionLintVisitor<'_> {
    fn check_icon_props(&mut self, props: &[Property], fallback_span: Option<&Span>) {
        for prop in props {
            if prop.name == "icon" {
                self.check_icon_str_literal(&prop.value, prop.value_span, fallback_span);
            }
        }
    }

    fn check_icon_str_literal(
        &mut self,
        value: &Expr,
        span: Option<ByteSpan>,
        fallback_span: Option<&Span>,
    ) {
        let Expr::Str(name) = value else {
            return;
        };
        if stroke_icon(name).is_some() {
            return;
        }
        let valid = stroke_icon_names().join(", ");
        self.push_warning(
            AnalyzerDiagnosticCode::UnknownIcon,
            format!("Unknown stroke icon '{name}'. Valid icons: {valid}."),
            Some(name.as_str()),
            span,
            fallback_span,
        );
    }

    fn check_icons_qualified_path(&mut self, parts: &[String]) {
        if self.icons_shadowed || parts.first().map(String::as_str) != Some("icons") {
            return;
        }
        if parts.len() == 2 && stroke_icon_from_ident(&parts[1]).is_some() {
            return;
        }
        let raw = parts.join("::");
        let valid = stroke_icon_names()
            .iter()
            .map(|n| format!("icons::{}", stroke_icon_ident(n)))
            .collect::<Vec<_>>()
            .join(", ");
        let fallback = self.current_stmt_span;
        self.push_warning(
            AnalyzerDiagnosticCode::UnknownIcon,
            format!("Unknown stroke icon '{raw}'. Valid typed icons: {valid}."),
            Some(raw.as_str()),
            None,
            fallback.as_ref(),
        );
    }

    fn check_pulse_call(&mut self, callee: &Expr, args: &[CallArgument]) {
        let Some(name) = callee.callable_name() else {
            return;
        };
        let short = name.strip_prefix("std::").unwrap_or(&name);
        if short != "pulse" {
            return;
        }
        let intensity_arg = args.iter().find(|arg| arg.name.as_deref() == Some("intensity"));
        let Some(arg) = intensity_arg else {
            return;
        };
        let Expr::Num(intensity) = arg.value else {
            return;
        };
        if !intensity.is_finite() || intensity <= 1.0 {
            return;
        }
        let peak = 1.0 + intensity;
        let suggested = intensity - 1.0;
        let message = format!(
            "`pulse` intensity {intensity} is multiplicative: peak_scale = start_scale * (1.0 + intensity) = {peak:.2}x. Use {suggested:.2} for a +{:.0}% pulse.",
            suggested * 100.0
        );
        self.push_warning(
            AnalyzerDiagnosticCode::PulseIntensityHigh,
            message,
            Some("pulse"),
            arg.byte_span,
            None,
        );
    }

    fn check_coupled_eases_in_block(&mut self, stmts: &[Stmt]) {
        struct SeenTween<'a> {
            actor_key: String,
            property: &'a str,
            duration_bits: Option<u64>,
            delay_bits: u64,
            ease_label: String,
        }

        let mut seen: Vec<SeenTween<'_>> = Vec::new();
        for stmt in stmts {
            let Stmt::Assignment {
                target,
                property,
                modifiers,
                easing,
                span,
                ..
            } = stmt
            else {
                continue;
            };
            if !animatix_core::property::is_coupled_transform_property(property.as_str()) {
                continue;
            }
            let Some(ease_label) = explicit_ease_label(*easing, modifiers) else {
                continue;
            };
            let duration_bits = explicit_duration_bits(modifiers);
            let delay_bits = explicit_delay_bits(modifiers);
            let actor_key = format_target_key(target);

            if let Some(first) = seen.iter().find(|prev| {
                prev.actor_key == actor_key
                    && prev.duration_bits == duration_bits
                    && prev.delay_bits == delay_bits
                    && prev.property != property.as_str()
                    && prev.ease_label != ease_label
            }) {
                self.push_warning(
                    AnalyzerDiagnosticCode::CoupledEaseMismatch,
                    format!(
                        "Actor '{actor_key}' animates coupled transform properties ('{}' and '{property}') in the same cue with mismatched easings ('{}' vs '{ease_label}'); align easing curves so motion arcs stay synchronized.",
                        first.property, first.ease_label
                    ),
                    Some(actor_key.as_str()),
                    None,
                    span.as_ref(),
                );
            } else {
                seen.push(SeenTween {
                    actor_key,
                    property: property.as_str(),
                    duration_bits,
                    delay_bits,
                    ease_label,
                });
            }
        }
    }

    fn push_warning(
        &mut self,
        code: AnalyzerDiagnosticCode,
        message: String,
        subject: Option<&str>,
        span: Option<ByteSpan>,
        fallback_span: Option<&Span>,
    ) {
        let (line, col, end_line, end_col) = if let Some(byte_span) = span {
            self.line_index.byte_range_to_line_col(byte_span)
        } else if let Some(s) = fallback_span {
            (
                s.start_line.saturating_sub(1),
                s.start_col.saturating_sub(1),
                s.end_line.saturating_sub(1),
                s.end_col.saturating_sub(1),
            )
        } else {
            (0, 0, 0, 0)
        };
        self.diagnostics.push(Diagnostic {
            severity: DiagnosticSeverity::Warning,
            line,
            col,
            end_line,
            end_col,
            message,
            code: Some(code.into()),
            subject: subject.map(std::sync::Arc::from),
        });
    }
}

fn format_target_key(segments: &[TargetSegment]) -> String {
    segments.iter().map(ToString::to_string).collect::<Vec<_>>().join(".")
}

fn explicit_duration_bits(modifiers: &[Modifier]) -> Option<u64> {
    for m in modifiers {
        if (m.name.is_none() || m.name.as_deref() == Some("duration"))
            && let Expr::Duration(sec) | Expr::Num(sec) = m.value
        {
            return Some((sec + 0.0).to_bits());
        }
    }
    None
}

fn explicit_delay_bits(modifiers: &[Modifier]) -> u64 {
    for m in modifiers {
        if m.name.as_deref() == Some("delay")
            && let Expr::Duration(sec) | Expr::Num(sec) = m.value
        {
            return (sec + 0.0).to_bits();
        }
    }
    0.0_f64.to_bits()
}

fn explicit_ease_label(
    stmt_easing: Option<animatix_syntax::easing::Easing>,
    modifiers: &[Modifier],
) -> Option<String> {
    if let Some(ease) = stmt_easing {
        return Some(animatix_syntax::easing::easing_source_form(ease));
    }
    for m in modifiers {
        if m.name.as_deref() == Some("ease") {
            return match &m.value {
                Expr::Ident(name) | Expr::Str(name) => {
                    animatix_syntax::easing::parse_easing_name(name)
                        .map(animatix_syntax::easing::easing_source_form)
                        .or_else(|| Some(name.clone()))
                },
                other => Some(format!("{other:?}")),
            };
        }
    }
    None
}

impl<'ast> AstVisitor<'ast> for MotionLintVisitor<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        let prev_span = self.current_stmt_span;
        if let Some(sp) = stmt_span(stmt) {
            self.current_stmt_span = Some(sp);
        }
        match stmt {
            Stmt::ActorDecl {
                ty, props, span, ..
            } if animatix_core::caps::ShapeKind::from_type_name(ty)
                == Some(animatix_core::caps::ShapeKind::Path) =>
            {
                self.check_icon_props(props, span.as_ref());
            },
            Stmt::Keyframe { body, .. }
            | Stmt::RelativeKeyframe { body, .. }
            | Stmt::RelativeEndKeyframe { body, .. } => {
                self.check_coupled_eases_in_block(body);
            },
            _ => {},
        }
        walk_stmt(self, stmt);
        self.current_stmt_span = prev_span;
    }

    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        match item {
            InlineItem::Anonymous { ty, props, .. }
                if animatix_core::caps::ShapeKind::from_type_name(ty)
                    == Some(animatix_core::caps::ShapeKind::Path) =>
            {
                self.check_icon_props(props, None);
            },
            InlineItem::Labeled {
                ty, props, span, ..
            } if animatix_core::caps::ShapeKind::from_type_name(ty)
                == Some(animatix_core::caps::ShapeKind::Path) =>
            {
                self.check_icon_props(props, span.as_ref());
            },
            _ => {},
        }
        walk_inline_item(self, item);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Construct(ty, props)
                if animatix_core::caps::ShapeKind::from_type_name(ty)
                    == Some(animatix_core::caps::ShapeKind::Path) =>
            {
                self.check_icon_props(props, None);
            },
            Expr::Call(callee, args) => {
                self.check_pulse_call(callee, args);
            },
            Expr::QualifiedPath(parts) => {
                self.check_icons_qualified_path(parts);
            },
            _ => {},
        }
        walk_expr(self, expr);
    }
}

fn stmt_span(stmt: &Stmt) -> Option<Span> {
    match stmt {
        Stmt::ActorDecl { span, .. }
        | Stmt::LetDecl { span, .. }
        | Stmt::StateDecl { span, .. }
        | Stmt::Evolve { span, .. }
        | Stmt::Integrate { span, .. }
        | Stmt::TypeAlias { span, .. }
        | Stmt::Import { span, .. }
        | Stmt::Keyframe { span, .. }
        | Stmt::RelativeKeyframe { span, .. }
        | Stmt::RelativeEndKeyframe { span, .. }
        | Stmt::Assignment { span, .. }
        | Stmt::Sequence { span, .. }
        | Stmt::Stagger { span, .. }
        | Stmt::Always { span, .. }
        | Stmt::ReactiveBinding { span, .. }
        | Stmt::PublicProp { span, .. }
        | Stmt::Conditional { span, .. }
        | Stmt::Match { span, .. }
        | Stmt::ForLoop { span, .. }
        | Stmt::ComponentDef(_, span)
        | Stmt::FnDecl { span, .. }
        | Stmt::Block { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Expr { span, .. }
        | Stmt::Config { span, .. }
        | Stmt::Scene { span, .. }
        | Stmt::Play { span, .. }
        | Stmt::Step { span, .. }
        | Stmt::PoseDecl { span, .. }
        | Stmt::OnEvent { span, .. }
        | Stmt::Comment(_, span) => *span,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Analyzer;

    #[test]
    fn unknown_icon_emits_warning_with_valid_names() {
        let src = r#"
#0s
  bad: Path, icon: "definitely-not-an-icon"
"#;
        let analyzer = Analyzer::new(src);
        let diags = analyzer.diagnostics();
        let diag = diags
            .iter()
            .find(|d| d.code.as_deref() == Some(AnalyzerDiagnosticCode::UnknownIcon.as_str()))
            .expect("expected unknown-icon warning");
        assert_eq!(diag.severity, DiagnosticSeverity::Warning);
        assert!(diag.message.contains("definitely-not-an-icon"));
        assert!(diag.message.contains("Valid icons:"));
    }

    #[test]
    fn typed_icons_namespace_validates_and_avoids_unresolved_noise() {
        let ok_src = r#"
#0s
  ok1: Path, icon: icons::check
  ok2: Path, icon: icons::arrow_down
"#;
        let ok_diags = Analyzer::new(ok_src).diagnostics();
        assert!(
            ok_diags.iter().all(|d| d.severity == DiagnosticSeverity::Hint),
            "expected zero diagnostics for valid icons::*: {ok_diags:?}"
        );

        let bad_src = r#"
#0s
  bad: Path, icon: icons::not_a_real_icon
"#;
        let bad_diags = Analyzer::new(bad_src).diagnostics();
        let unknown: Vec<_> = bad_diags
            .iter()
            .filter(|d| d.code.as_deref() == Some(AnalyzerDiagnosticCode::UnknownIcon.as_str()))
            .collect();
        assert_eq!(unknown.len(), 1, "expected exactly 1 unknown-icon warning: {bad_diags:?}");
        assert!(
            !bad_diags.iter().any(|d| {
                d.code.as_deref() == Some(AnalyzerDiagnosticCode::UnresolvedVariable.as_str())
            }),
            "icons::* should not emit duplicate unresolved-variable: {bad_diags:?}"
        );
    }

    #[test]
    fn known_icon_emits_no_warning() {
        let first_icon = stroke_icon_names()[0];
        let src = format!(
            r#"
#0s
  ok: Path, icon: "{first_icon}"
"#
        );
        let analyzer = Analyzer::new(&src);
        let diags = analyzer.diagnostics();
        assert!(
            !diags
                .iter()
                .any(|d| d.code.as_deref() == Some(AnalyzerDiagnosticCode::UnknownIcon.as_str())),
            "unexpected unknown-icon warning: {diags:?}"
        );
    }

    #[test]
    fn coupled_ease_mismatch_warns_on_same_actor_cue_and_allows_aligned_or_opacity() {
        let bad_src = r#"
#0s
  card: Rect((120, 80)), at: (100, 100)
#1s
  card.at = (300, 200) [800ms, ease: ease_out]
  card.scale = 1.4 [800ms, ease: linear]
"#;
        let bad_diags = Analyzer::new(bad_src).diagnostics();
        let mismatch = bad_diags
            .iter()
            .find(|d| {
                d.code.as_deref() == Some(AnalyzerDiagnosticCode::CoupledEaseMismatch.as_str())
            })
            .expect("expected coupled-ease-mismatch warning");
        assert!(mismatch.message.contains("card") && mismatch.message.contains("at"));

        let ok_src = r#"
#0s
  card: Rect((120, 80)), at: (100, 100)
#1s
  card.at = (300, 200) [800ms, ease: ease_out]
  card.scale = 1.4 [800ms, ease: out]
  card.opacity = 0.5 [800ms, ease: linear]
  card.rotation = 0.5 [400ms, ease: ease_in]
"#;
        let ok_diags = Analyzer::new(ok_src).diagnostics();
        assert!(
            !ok_diags.iter().any(|d| {
                d.code.as_deref() == Some(AnalyzerDiagnosticCode::CoupledEaseMismatch.as_str())
            }),
            "aligned eases (`ease_out`/`out`), `opacity`, and distinct durations must not warn: {ok_diags:?}"
        );
    }

    #[test]
    fn pulse_intensity_above_one_emits_multiplicative_warning() {
        let src = r#"
#0s
  a: Circle, radius: 40
#0.2s
  pulse(a, intensity: 1.35) [500ms]
"#;
        let analyzer = Analyzer::new(src);
        let diags = analyzer.diagnostics();
        let diag = diags
            .iter()
            .find(|d| {
                d.code.as_deref() == Some(AnalyzerDiagnosticCode::PulseIntensityHigh.as_str())
            })
            .expect("expected pulse-intensity-high warning");
        assert_eq!(diag.severity, DiagnosticSeverity::Warning);
        assert!(diag.message.contains("peak_scale = start_scale * (1.0 + intensity)"));
        assert!(diag.message.contains("2.35x"));
    }

    #[test]
    fn pulse_intensity_at_or_below_one_emits_no_warning() {
        let src = r#"
#0s
  a: Circle, radius: 40
#0.2s
  pulse(a, intensity: 0.35) [500ms]
#1s
  pulse(a, intensity: 1.0) [500ms]
"#;
        let analyzer = Analyzer::new(src);
        let diags = analyzer.diagnostics();
        assert!(
            !diags.iter().any(|d| {
                d.code.as_deref() == Some(AnalyzerDiagnosticCode::PulseIntensityHigh.as_str())
            }),
            "unexpected pulse-intensity-high warning: {diags:?}"
        );
    }

    #[test]
    fn delayed_stagger_and_shadowed_icons_import_do_not_false_positive() {
        let src = r#"
import "custom.amx" as icons
#0s
  card: Rect, size: (120, 80), at: (100, 100)
  mark: Path, icon: icons::custom_brand_logo
#1s
  card.at = (300, 200) [800ms, ease: ease_out]
  card.scale = 1.4 [800ms, delay: 400ms, ease: linear]
"#;
        let diags = Analyzer::new(src).diagnostics();
        assert!(
            !diags.iter().any(|d| {
                d.code.as_deref() == Some(AnalyzerDiagnosticCode::CoupledEaseMismatch.as_str())
                    || d.code.as_deref() == Some(AnalyzerDiagnosticCode::UnknownIcon.as_str())
            }),
            "delayed tweens and shadowed `import ... as icons` must not warn: {diags:?}"
        );

        let bad_typed_src = "#0s
  p: Path, icon: icons::no_such_icon
";
        let bad_diags = Analyzer::new(bad_typed_src).diagnostics();
        let unknown = bad_diags
            .iter()
            .find(|d| d.code.as_deref() == Some(AnalyzerDiagnosticCode::UnknownIcon.as_str()))
            .expect("expected unknown-icon warning");
        assert_eq!(unknown.line, 1, "unknown typed icon must point to line 2 (0-indexed 1)");
    }
}
