//! Colorscheme seeding, declaration parsing, inheritance resolution,
//! config processing, and auto-color assignment.

use super::*;

impl Timeline {
    // === Colorscheme Seeding ===

    pub(super) fn apply_colorscheme(&mut self, colorscheme: ResolvedColorscheme) {
        colorscheme.seed_environment(&mut self.env);
        let background = self
            .configured_bg_color
            .or_else(|| colorscheme.color("scene.background"))
            .unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let mut bg_track = PropertyTrack::new(background);
        bg_track.add_keyframe(0, background, Easing::Linear);
        self.background_color = bg_track;
        self.colorscheme = colorscheme;
        // `Code` syntax highlighting recolours tokens through this palette so
        // it follows the active colorscheme. The palette is a timeline-wide
        // constant (every Code actor shares the current scheme's accents), so it
        // lives on the timeline-scoped TextCompiler — mirroring how every other
        // primitive's colour is resolved from the scheme at build time, only at
        // timeline scope instead of per-actor.
        self.text_compiler.borrow_mut().highlight_palette =
            Some(self.colorscheme.highlight_palette());
    }

    // === Colorscheme Declaration Parsing ===

    pub(super) fn load_colorscheme_declarations(
        &mut self,
        ast: &[Stmt],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.external_colorschemes =
            super::color_inputs::load_colorscheme_declarations(ast, diagnostics);
    }

    // === Config Processing ===

    pub(super) fn apply_config_settings(
        &mut self,
        settings: &[crate::ast::Property],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut deferred_bg: Vec<&Expr> = Vec::new();
        for setting in settings {
            if setting.name == "style" {
                self.apply_style_config(&setting.value, diagnostics);
                continue;
            }
            if setting.name == "runtime_inputs" {
                self.runtime_input_names = super::runtime_input_config::parse_runtime_input_names(
                    &setting.value,
                    &self.env,
                    diagnostics,
                );
                continue;
            }

            if setting.name == "dynamic_layout" {
                self.dynamic_layout = match &setting.value {
                    Expr::Bool(b) => *b,
                    Expr::Str(s) => s.parse().unwrap_or(false),
                    _ => false,
                };
                continue;
            }

            if setting.name == "bpm" {
                match &setting.value {
                    Expr::Num(bpm) if *bpm > 0.0 => {
                        self.beat_ms = Some(60_000.0 / bpm);
                    },
                    other => diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Config key 'bpm' expects a positive tempo in beats per minute, got {other:?}; beat stamps fall back to the default 120 bpm."
                            ),
                        )
                        .with_subject("bpm"),
                    ),
                }
                continue;
            }

            if setting.name == "seamless_loop" {
                self.seamless_loop = match &setting.value {
                    Expr::Bool(b) => *b,
                    Expr::Str(s) => s.parse().unwrap_or(false),
                    _ => false,
                };
                continue;
            }

            if setting.name == "text_fast_path" {
                // Accepted as a parser-level no-op for script compatibility.
                continue;
            }

            if setting.name == "export_preset" {
                self.export_preset =
                    config_string_value(&setting.value).or_else(|| match &setting.value {
                        Expr::Ident(name) => Some(name.clone()),
                        _ => None,
                    });
                continue;
            }

            if matches!(setting.name.as_str(), "canvas_size" | "canvas" | "resolution") {
                continue; // Validated together before build-time expressions are seeded.
            }

            if setting.name == "duration" {
                self.apply_duration_config(&setting.value, diagnostics);
                continue;
            }

            if setting.name == "tail" {
                self.apply_tail_config(&setting.value, diagnostics);
                continue;
            }

            if setting.name == "ease" {
                self.apply_ease_config(&setting.value, diagnostics);
                continue;
            }

            if setting.name == "bg" {
                // Defer until after `colorscheme` in this block so `bg` always wins
                // and can reference palette tokens such as `surface.primary`.
                deferred_bg.push(&setting.value);
                continue;
            }

            if setting.name != "colorscheme" {
                // Every key this builder handles was `continue`d above;
                // `strict_types` belongs to the typechecker pass. Anything else
                // reaching here is a key no pass reads, so report it rather than
                // dropping it silently — silence is indistinguishable from a
                // working key.
                let known_keys = animatix_syntax::config_keys::config_key_names();
                if !known_keys.contains(&setting.name.as_str()) {
                    diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::UnknownConfigKey,
                            DiagnosticPhase::Build,
                            format!(
                                "Unknown config key '{}': it is ignored. Valid keys are {}.",
                                setting.name,
                                known_keys.join(", ")
                            ),
                        )
                        .with_subject(&setting.name),
                    );
                }
                continue;
            }

            self.apply_colorscheme_config(&setting.value, diagnostics);
        }

        for bg_expr in deferred_bg {
            self.apply_bg_config(bg_expr, diagnostics);
        }
    }

    fn apply_duration_config(&mut self, value: &Expr, diagnostics: &mut Vec<Diagnostic>) {
        self.declared_duration_s = match value {
            Expr::Num(seconds) | Expr::Duration(seconds)
                if seconds.is_finite() && *seconds > 0.0 =>
            {
                Some(*seconds)
            },
            _ => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        "Config key 'duration' expects a positive number of seconds or duration literal (e.g. 3 or 3s)."
                            .to_string(),
                    )
                    .with_subject("duration"),
                );
                None
            },
        };
    }

    fn apply_tail_config(&mut self, value: &Expr, diagnostics: &mut Vec<Diagnostic>) {
        match value {
            Expr::Duration(seconds) | Expr::Num(seconds)
                if seconds.is_finite() && *seconds >= 0.0 =>
            {
                self.tail_seconds = Some(*seconds);
            },
            _ => diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    "Config key 'tail' expects a non-negative duration (e.g. 0.5s or 500ms)."
                        .to_string(),
                )
                .with_subject("tail"),
            ),
        }
    }

    fn apply_ease_config(&mut self, value: &Expr, diagnostics: &mut Vec<Diagnostic>) {
        let parsed = crate::easing::parse_easing_expr(value).or_else(|| match value {
            Expr::Str(raw) => crate::easing::parse_easing_name(raw),
            _ => None,
        });
        if let Some(easing) = parsed {
            self.default_easing = Some(easing);
        } else {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Config key 'ease' expects a valid easing curve (e.g. in_out, out, cubic_bezier(…)), got {value:?}."
                    ),
                )
                .with_subject("ease"),
            );
        }
    }

    fn apply_bg_config(&mut self, bg_expr: &Expr, diagnostics: &mut Vec<Diagnostic>) {
        match resolve_color_in_env(bg_expr, &self.env) {
            Ok(Some(color)) => {
                let mut bg_track = PropertyTrack::new(color);
                bg_track.add_keyframe(0, color, Easing::Linear);
                self.background_color = bg_track;
                self.configured_bg_color = Some(color);
            },
            Ok(None) | Err(_) => diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Config key 'bg' expects a color value (e.g. #202c39, rgb(…), or a palette token), got {bg_expr:?}."
                    ),
                )
                .with_subject("bg"),
            ),
        }
    }

    pub(super) fn apply_colorscheme_config(
        &mut self,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(raw_name) = config_string_value(value) else {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    "Config key 'colorscheme' expects a built-in scheme name string such as \"editorial-dark\"."
                        .to_string(),
                )
                .with_subject("colorscheme"),
            );
            return;
        };

        if let Some(colorscheme) =
            super::color_inputs::select_colorscheme(&raw_name, &self.external_colorschemes)
        {
            self.apply_colorscheme(colorscheme);
            return;
        }

        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::UnknownColorscheme,
                DiagnosticPhase::Build,
                format!(
                    "Unknown colorscheme '{raw_name}'; using the default-dark built-in scheme instead."
                ),
            )
            .with_subject("colorscheme"),
        );
    }

    pub(crate) fn auto_color_for_label(&mut self, label: &str) -> Option<[f32; 4]> {
        let cycle_len = self.colorscheme.auto_cycle.len();
        if cycle_len == 0 {
            return None;
        }

        let slot = match self.auto_color_slot(label) {
            Some(slot) => slot,
            None => {
                let slot = self.next_auto_color_index;
                // At build time the declaration's entity may not exist yet;
                // `set_auto_color_slot` buffers the slot until it is spawned.
                self.set_auto_color_slot(label, slot);
                self.next_auto_color_index += 1;
                slot
            },
        };

        Some(self.colorscheme.auto_cycle[slot % cycle_len])
    }
}

#[cfg(test)]
mod cli_override_tests {
    use crate::test_support::parse;
    use crate::timeline::{BuildOptions, Timeline, TrackAccessor};
    use std::collections::HashMap;

    #[test]
    fn cli_colorscheme_define_overrides_config_colorscheme() {
        let source = r#"
config { colorscheme: "paper", canvas: (640, 360) }
#0s
title: Text, text: "Hello", at: (320, 180)
"#;
        let ast = parse(source);
        let namespaces = HashMap::new();
        let paper_report = Timeline::build_with_diagnostics(&ast, &namespaces);
        assert!(
            paper_report.diagnostics.iter().all(|d| !d.is_error()),
            "unexpected errors: {:?}",
            paper_report.diagnostics
        );
        let paper_tl = paper_report.output;

        let defines = vec![("colorscheme".to_string(), "\"editorial-dark\"".to_string())];
        let options = BuildOptions::default().with_defines(&defines);
        let dark_report = Timeline::build_with_options(&ast, &namespaces, options);
        assert!(
            dark_report.diagnostics.iter().all(|d| !d.is_error()),
            "unexpected errors: {:?}",
            dark_report.diagnostics
        );
        let dark_tl = dark_report.output;

        let paper_bg = paper_tl.background_color.evaluate(0);
        let dark_bg = dark_tl.background_color.evaluate(0);
        assert!(paper_bg[0] > 0.8, "paper background should be light, got {paper_bg:?}");
        assert!(dark_bg[0] < 0.25, "editorial-dark background should be dark, got {dark_bg:?}");

        let paper_text = paper_tl.world.tracks.get_id("title").expect("paper title");
        let dark_text = dark_tl.world.tracks.get_id("title").expect("dark title");
        let paper_fg = paper_tl.world.style(paper_text).color.get(0, [0.0; 4]);
        let dark_fg = dark_tl.world.style(dark_text).color.get(0, [0.0; 4]);
        assert!(paper_fg[0] < 0.3, "paper text should be dark, got {paper_fg:?}");
        assert!(dark_fg[0] > 0.7, "editorial-dark text should be light, got {dark_fg:?}");
    }
}
