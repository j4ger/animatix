use std::borrow::Cow;
use std::path::Path;

use crate::app::commands::Command;
use animatix_syntax::diagnostics::DiagnosticLocation;

use animatix_i18n::FluentArgs;
pub(crate) use animatix_i18n::diagnostics::diagnostic_message;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticPhase};
use eparts::widget::diagnostics::{DiagnosticEntry, DiagnosticSourceTarget, DiagnosticTarget};

use crate::app::design_tokens::semantic::diagnostic as diag;
use crate::app::i18n::{current_language, format, text, text_for, with_arg};

struct AnimDiagnostic<'a> {
    diagnostic: &'a Diagnostic,
    message: Cow<'a, str>,
    phase: String,
    previous_label: Option<String>,
}

impl DiagnosticEntry for AnimDiagnostic<'_> {
    fn is_error(&self) -> bool {
        self.diagnostic.is_error()
    }

    fn message(&self) -> &str {
        &self.message
    }

    fn line(&self) -> Option<usize> {
        self.diagnostic.location.line
    }

    fn column(&self) -> Option<usize> {
        self.diagnostic.location.column
    }

    fn path(&self) -> Option<&Path> {
        self.diagnostic.location.path.as_deref()
    }

    fn related_location(&self) -> Option<(&str, DiagnosticSourceTarget)> {
        let location = self.diagnostic.previous_declaration.as_ref()?;
        Some((self.previous_label.as_deref()?, target_for(location)?))
    }

    fn phase_label(&self) -> Option<&str> {
        Some(&self.phase)
    }

    fn phase_color(&self) -> Option<egui::Color32> {
        Some(match self.diagnostic.phase {
            DiagnosticPhase::Parse => diag::PHASE_PARSE,
            DiagnosticPhase::Build => diag::PHASE_RESOLVE,
            DiagnosticPhase::Render => diag::PHASE_COMPILE,
        })
    }
}

fn target_for(location: &DiagnosticLocation) -> Option<DiagnosticSourceTarget> {
    Some(DiagnosticSourceTarget {
        path: location.path.clone(),
        position: DiagnosticTarget {
            line: location.line?.saturating_sub(1),
            column: location.column.unwrap_or(1).saturating_sub(1),
        },
    })
}

pub(crate) fn navigation_command(target: DiagnosticSourceTarget) -> Command {
    let DiagnosticTarget { line, column } = target.position;
    match target.path {
        Some(path) => Command::OpenFileAt(path, line, column),
        None => Command::ScrollToLine(line, column),
    }
}

fn position_label(location: &DiagnosticLocation) -> Option<String> {
    let line = location.line?;
    let column = location.column.unwrap_or(1);
    Some(match &location.path {
        Some(path) => format!("{}:{line}:{column}", path.display()),
        None => format!("{line}:{column}"),
    })
}

pub(crate) fn diagnostic_counts(ui: &egui::Ui, errors: usize, warnings: usize) -> String {
    if errors + warnings == 0 {
        return text(ui, "gui-diagnostics-none");
    }
    let language = current_language(ui.ctx());
    let mut args = FluentArgs::new();
    args.set("errors", with_arg(language, "gui-diagnostic-error-count", "count", errors));
    args.set(
        "warnings",
        with_arg(language, "gui-diagnostic-warning-count", "count", warnings),
    );
    format(language, "gui-diagnostics-counts", args)
}

fn wrap_diagnostics<'a>(ui: &egui::Ui, diagnostics: &'a [Diagnostic]) -> Vec<AnimDiagnostic<'a>> {
    let language = current_language(ui.ctx());
    diagnostics
        .iter()
        .map(|diagnostic| AnimDiagnostic {
            diagnostic,
            message: {
                let message = diagnostic_message(language, diagnostic);
                if diagnostic.previous_declaration.is_some()
                    && let Some(location) = position_label(&diagnostic.location)
                {
                    Cow::Owned(format!("{message}\n{location}"))
                } else {
                    message
                }
            },
            previous_label: diagnostic
                .previous_declaration
                .as_deref()
                .and_then(position_label)
                .map(|location| {
                    with_arg(language, "gui-diagnostic-previous-declaration", "location", location)
                }),
            phase: text_for(
                language,
                match diagnostic.phase {
                    DiagnosticPhase::Parse => "gui-diagnostic-parse",
                    DiagnosticPhase::Build => "gui-diagnostic-build",
                    DiagnosticPhase::Render => "gui-diagnostic-render",
                },
            ),
        })
        .collect()
}

pub(crate) fn diagnostics_list(
    ui: &mut egui::Ui,
    diagnostics: &[Diagnostic],
    visible: &mut bool,
) -> Option<DiagnosticSourceTarget> {
    let wrapped = wrap_diagnostics(ui, diagnostics);
    let title = text(ui, "gui-diagnostics-title");
    let close = text(ui, "gui-diagnostics-close");
    eparts::widget::diagnostics::diagnostics_list_with_sources(
        ui, &wrapped, visible, &title, &close,
    )
}

pub(crate) fn diagnostics_rows(
    ui: &mut egui::Ui,
    diagnostics: &[Diagnostic],
) -> Option<DiagnosticSourceTarget> {
    let wrapped = wrap_diagnostics(ui, diagnostics);
    eparts::widget::diagnostics::diagnostics_rows_with_sources(ui, &wrapped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix_i18n::Language;
    use animatix_syntax::diagnostics::DiagnosticCode;
    use animatix_syntax::diagnostics::DiagnosticPresentation;

    #[test]
    fn config_diagnostics_sharing_a_code_have_distinct_display_messages() {
        let source = "config { canvas_size: (0, 20) }\n\nconfig { canvas_size: (10, 20) }";
        let mut diagnostics = Vec::new();
        let (statements, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let statements = statements.expect("valid config syntax");
        animatix_syntax::config_keys::configured_canvas_size(&statements, &mut diagnostics);
        assert_eq!(diagnostics.len(), 2);
        assert!(diagnostics.iter().all(|d| d.code == DiagnosticCode::InvalidConfigValue));
        let canonical = diagnostics.clone();
        for diagnostic in &diagnostics {
            assert_eq!(diagnostic_message(Language::English, diagnostic), diagnostic.message);
        }
        let zh: Vec<_> = diagnostics
            .iter()
            .map(|d| diagnostic_message(Language::SimplifiedChinese, d))
            .collect();
        assert!(zh[0].contains("正整数"));
        assert!(zh[1].contains("只能声明一次"));
        assert_ne!(diagnostics[0].location.span, diagnostics[1].location.span);
        assert_eq!(diagnostics, canonical);
    }

    #[test]
    fn diagnostic_panel_wraps_long_localized_source_values() {
        use animatix_syntax::diagnostics::ParsePresentation;
        use egui::{Pos2, Rect, Vec2, epaint::Shape};

        let value = "叙事情节的时间参数".repeat(4);
        let diagnostic = Diagnostic::error(DiagnosticCode::ParseError, DiagnosticPhase::Parse, "")
            .with_presentation(DiagnosticPresentation::Parse {
                problem: ParsePresentation::Rule {
                    id: "diagnostic-parse-duplicate-argument".into(),
                    argument: Some(value.clone()),
                },
                context: vec!["actor declaration".into()],
            });

        for language in [Language::English, Language::SimplifiedChinese] {
            let ctx = egui::Context::default();
            crate::fonts::install_fonts(&ctx);
            crate::app::i18n::set_language(&ctx, language);
            let message = diagnostic_message(language, &diagnostic).into_owned();
            assert!(message.contains(&value));
            if language == Language::SimplifiedChinese {
                assert!(message.contains("命名参数"));
                assert!(message.contains("对象声明"));
            }
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 220.0))),
                    ..Default::default()
                },
                |ui| {
                    diagnostics_list(ui, std::slice::from_ref(&diagnostic), &mut true);
                },
            );
            output.textures_delta.clear();
            let (clip_rect, shape) = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    Shape::Text(shape) if shape.galley.job.text == message => {
                        Some((clipped.clip_rect, shape))
                    },
                    _ => None,
                })
                .expect("the translated diagnostic is painted");
            assert!(shape.galley.rows.len() > 2);
            assert!(!shape.galley.elided);
            assert!(shape.pos.x + shape.galley.size().x <= clip_rect.right() + 1.0);
        }
    }

    #[test]
    fn diagnostics_rows_omits_card_header_and_close_button() {
        use egui::{Pos2, Rect, Vec2, epaint::Shape};

        let diagnostic = Diagnostic::error(
            DiagnosticCode::ParseError,
            DiagnosticPhase::Parse,
            "Unexpected token",
        );
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        crate::app::i18n::set_language(&ctx, Language::English);
        let header_title = text_for(Language::English, "gui-diagnostics-title");

        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 220.0))),
                ..Default::default()
            },
            |ui| {
                let _ = diagnostics_rows(ui, std::slice::from_ref(&diagnostic));
            },
        );
        output.textures_delta.clear();

        let texts: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Text(shape) => Some(shape.galley.job.text.clone()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t == "Unexpected token"));
        assert!(
            !texts.iter().any(|t| t == &header_title),
            "diagnostics_rows must not emit a duplicate Diagnostics header: {texts:?}"
        );
    }
}
