use animatix_core::stroke_icons::{stroke_icon, stroke_icon_names};
use animatix_syntax::ast::{ByteSpan, CallArgument, Expr, Property, Stmt};
use animatix_syntax::visit::{AstVisitor, walk_expr, walk_stmt};

use crate::diagnostics::{AnalyzerDiagnosticCode, Diagnostic, DiagnosticSeverity};
use crate::positions::LineStartsRef;

/// Collect compile-time warnings for unknown built-in `icon:` literals and
/// high literal `pulse(..., intensity: x)` values (`x > 1.0`).
pub(crate) fn collect_motion_and_icon_diagnostics(
    stmts: &[Stmt],
    line_index: LineStartsRef<'_>,
) -> Vec<Diagnostic> {
    let mut visitor = MotionLintVisitor {
        line_index,
        diagnostics: Vec::new(),
    };
    for stmt in stmts {
        visitor.visit_stmt(stmt);
    }
    visitor.diagnostics
}

struct MotionLintVisitor<'a> {
    line_index: LineStartsRef<'a>,
    diagnostics: Vec<Diagnostic>,
}

impl MotionLintVisitor<'_> {
    fn check_icon_props(&mut self, props: &[Property], fallback_span: Option<ByteSpan>) {
        for prop in props {
            if prop.name == "icon" {
                self.check_icon_value(&prop.value, prop.value_span.or(fallback_span));
            }
        }
    }

    fn check_icon_value(&mut self, value: &Expr, span: Option<ByteSpan>) {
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
            span,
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
        self.push_warning(AnalyzerDiagnosticCode::PulseIntensityHigh, message, arg.byte_span);
    }

    fn push_warning(
        &mut self,
        code: AnalyzerDiagnosticCode,
        message: String,
        span: Option<ByteSpan>,
    ) {
        let (line, col, end_line, end_col) = span
            .map(|byte_span| self.line_index.byte_range_to_line_col(byte_span))
            .unwrap_or((0, 0, 0, 0));
        self.diagnostics.push(Diagnostic {
            severity: DiagnosticSeverity::Warning,
            line,
            col,
            end_line,
            end_col,
            message,
            code: Some(code.into()),
        });
    }
}

impl<'ast> AstVisitor<'ast> for MotionLintVisitor<'_> {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        match stmt {
            Stmt::Labeled {
                ty, props, span, ..
            } if ty == "Path" => {
                let fallback = span.as_ref().map(|s| ByteSpan::new(s.start, s.end));
                self.check_icon_props(props, fallback);
            },
            Stmt::ActorDecl { ty, props, .. } if ty == "Path" => {
                self.check_icon_props(props, None);
            },
            Stmt::Assignment {
                property, value, ..
            } if property == "icon" => {
                self.check_icon_value(value, None);
            },
            _ => {},
        }
        walk_stmt(self, stmt);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Construct(ty, props) if ty == "Path" => {
                self.check_icon_props(props, None);
            },
            Expr::Call { callee, args, .. } => {
                self.check_pulse_call(callee, args);
            },
            _ => {},
        }
        walk_expr(self, expr);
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
    fn pulse_intensity_above_one_warns_with_multiplicative_formula() {
        let src = r#"
#0s
  a: Circle(40)
#0.3s
  pulse(a, intensity: 1.35) [700ms]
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
        assert!(diag.message.contains("multiplicative"));
        assert!(diag.message.contains("peak_scale = start_scale * (1.0 + intensity)"));
        assert!(diag.message.contains("2.35x"));
        assert!(diag.message.contains("0.35"));
    }

    #[test]
    fn pulse_intensity_within_one_emits_no_warning() {
        let src = r#"
#0s
  a: Circle(40)
#0.3s
  pulse(a, intensity: 0.35) [700ms]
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
}
