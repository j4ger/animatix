//! Build-time validation for `Math` actors and their `@name{...}` term highlights.

use std::collections::BTreeSet;

use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::renderer::text::{
    DEFAULT_FONT_FAMILY, TextCompileRequest, TextKind, TextStyle, compile_math_grouped_cached,
    default_font_size,
};
use crate::timeline::{DEFAULT_WHITE, Timeline, TrackAccessor};

impl Timeline {
    /// Validate every authored `Math` state with the AsciiMath compiler and
    /// verify that every named-term highlight matches at least one state.
    pub(crate) fn validate_math(&self, diagnostics: &mut Vec<Diagnostic>) {
        for (label, id) in self.world.tracks.iter() {
            if self.world.caps(id).text != Some(crate::timeline::TextKind::Math) {
                continue;
            }
            let Some(text) = self.world.text(id) else {
                continue;
            };
            let mut times = BTreeSet::from([self.world.first_seen(id)]);
            if let Some(track) = text.text_content.as_ref() {
                times.extend(track.keyframes().keys().copied());
            }
            let mut unresolved: BTreeSet<&str> = self
                .world
                .highlight(id)
                .into_iter()
                .flat_map(|h| {
                    h.terms
                        .iter()
                        .filter(|(_, term)| term.authored_here)
                        .map(|(name, _)| name.as_str())
                })
                .collect();
            let style = self.world.style(id);
            let default_size = default_font_size(TextKind::Math);
            let text_compiler = self.text_compiler.borrow();

            for time_ms in times {
                let content = text.text_content.get(time_ms, String::new());
                let raw_family = text.font_family.get(time_ms, String::new());
                let font_family = if raw_family.is_empty() {
                    DEFAULT_FONT_FAMILY
                } else {
                    raw_family.as_str()
                };
                let font_style = text.font_style.get(time_ms, "normal".to_string());
                let text_align = text.text_align.get(time_ms, "left".to_string());
                let overflow = text.overflow.get(time_ms, "visible".to_string());
                let request = TextCompileRequest {
                    code: text.code_options,
                    kind: TextKind::Math,
                    content: &content,
                    language: "",
                    palette: text_compiler.highlight_palette.as_ref(),
                    style: TextStyle {
                        font_family,
                        font_size: text.font_size.get(time_ms, default_size),
                        font_weight: text.font_weight.get(time_ms, 400.0),
                        font_style: &font_style,
                        line_height: text.line_height.get(time_ms, 1.2),
                        letter_spacing: text.letter_spacing.get(time_ms, 0.0),
                        word_spacing: text.word_spacing.get(time_ms, 0.0),
                        color: style.color.get(time_ms, DEFAULT_WHITE),
                    },
                    max_width: text.text_max_width.get(time_ms, 0.0),
                    max_lines: None,
                    text_align: &text_align,
                    overflow: &overflow,
                    allow_fast_path: text_compiler.text_fast_path,
                };
                match compile_math_grouped_cached(&request, self.font_context.as_ref()) {
                    Ok(formula) => {
                        for name in formula.names.iter() {
                            unresolved.remove(name.as_str());
                        }
                    },
                    Err(error) => {
                        let already_reported = diagnostics.iter().any(|d| {
                            d.is_error()
                                && d.location.subject.as_deref().is_some_and(|s| {
                                    s == label
                                        || s.strip_prefix(label)
                                            .is_some_and(|rest| rest.starts_with('.'))
                                })
                                && d.message.contains(&error.to_string())
                        });
                        if !already_reported {
                            diagnostics.push(
                                Diagnostic::error(
                                    DiagnosticCode::InvalidPropertyValue,
                                    DiagnosticPhase::Build,
                                    format!(
                                        "Math '{label}' at {:.3}s: {error}",
                                        time_ms as f64 / 1000.0
                                    ),
                                )
                                .with_subject(label)
                                .with_ast_span(self.world.decl_span(id).cloned()),
                            );
                        }
                    },
                }
            }

            for name in unresolved {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidModifierValue,
                        DiagnosticPhase::Build,
                        format!("Math '{label}' has no named term '{name}'"),
                    )
                    .with_subject(label)
                    .with_ast_span(self.world.decl_span(id).cloned()),
                );
            }
        }
    }
}
