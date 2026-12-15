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
        let mut deferred_colorscheme: Vec<&Expr> = Vec::new();
        let mut theme_touched = false;
        for setting in settings {
            if setting.name == "theme" {
                if self.apply_theme_config(&setting.value, diagnostics) {
                    theme_touched = true;
                }
                continue;
            }
            if setting.name == "appearance" {
                if self.apply_appearance_config(&setting.value, diagnostics) {
                    theme_touched = true;
                }
                continue;
            }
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

            if setting.name == "colorscheme" {
                deferred_colorscheme.push(&setting.value);
                continue;
            }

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
        }

        if theme_touched {
            self.apply_active_theme();
        }

        for cs_expr in deferred_colorscheme {
            self.apply_colorscheme_config(cs_expr, diagnostics);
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
            self.style_preset.explicit_ease = true;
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

    pub(super) fn apply_theme_config(
        &mut self,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let Some(raw_name) = config_string_value(value) else {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    "Config key 'theme' expects a built-in theme name (studio, paper, chalk, or blueprint)."
                        .to_string(),
                )
                .with_subject("theme"),
            );
            return false;
        };
        if let Some(theme) = BuiltInTheme::from_name(&raw_name) {
            self.style_preset.theme = Some(theme);
            return true;
        }
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!(
                    "Unknown theme '{raw_name}'; expected one of studio, paper, chalk, or blueprint."
                ),
            )
            .with_subject("theme"),
        );
        false
    }

    pub(super) fn apply_appearance_config(
        &mut self,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let Some(raw_name) = config_string_value(value) else {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    "Config key 'appearance' expects 'dark', 'light', or 'auto'.".to_string(),
                )
                .with_subject("appearance"),
            );
            return false;
        };
        if let Some(appearance) = Appearance::from_name(&raw_name) {
            self.style_preset.appearance = Some(appearance);
            return true;
        }
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!("Unknown appearance '{raw_name}'; expected 'dark', 'light', or 'auto'."),
            )
            .with_subject("appearance"),
        );
        false
    }

    pub(super) fn apply_active_theme(&mut self) {
        let theme = self.style_preset.theme.unwrap_or(BuiltInTheme::Studio);
        let appearance = self.style_preset.appearance.unwrap_or(Appearance::Auto);
        self.apply_colorscheme(theme.resolved(appearance));
        if !self.style_preset.explicit_style {
            self.style_preset.kind = super::style_defaults::StylePresetKind::Editorial;
        }
        if !self.style_preset.explicit_ease {
            self.default_easing = Some(theme.default_easing());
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

    #[test]
    fn theme_and_appearance_are_order_independent_and_seed_unified_tokens() {
        let source_a = r#"
config { theme: "paper", appearance: "dark", canvas: (1280, 720) }
#0s
title: Text, text: "Hello", at: (640, 360), color: theme.color.accent
"#;
        let source_b = r#"
config { appearance: "dark", theme: "paper", canvas: (1280, 720) }
#0s
title: Text, text: "Hello", at: (640, 360), color: theme.color.accent
"#;
        let namespaces = HashMap::new();
        let report_a = Timeline::build_with_diagnostics(&parse(source_a), &namespaces);
        let report_b = Timeline::build_with_diagnostics(&parse(source_b), &namespaces);
        assert!(
            report_a.diagnostics.iter().all(|d| !d.is_error()),
            "unexpected errors in A: {:?}",
            report_a.diagnostics
        );
        assert!(
            report_b.diagnostics.iter().all(|d| !d.is_error()),
            "unexpected errors in B: {:?}",
            report_b.diagnostics
        );
        let tl_a = report_a.output;
        let tl_b = report_b.output;

        assert_eq!(tl_a.background_color.evaluate(0), tl_b.background_color.evaluate(0));
        assert!(
            tl_a.background_color.evaluate(0)[0] < 0.2,
            "paper+dark should produce a dark background"
        );
        assert_eq!(tl_a.default_easing, Some(crate::easing::Easing::EaseInOut));
        assert_eq!(tl_b.default_easing, Some(crate::easing::Easing::EaseInOut));

        let num_var = |tl: &Timeline, key: &str| match tl.env.get(key) {
            Some(crate::timeline::Value::Num(v)) => v,
            other => panic!("expected Num for {key}, got {other:?}"),
        };
        let color_var = |tl: &Timeline, key: &str| match tl.env.get(key) {
            Some(crate::timeline::Value::Color(c)) => c,
            other => panic!("expected Color for {key}, got {other:?}"),
        };
        assert_eq!(color_var(&tl_a, "theme.color.accent"), color_var(&tl_b, "theme.color.accent"));
        assert_eq!(num_var(&tl_a, "theme.shape.margin"), 64.0);
        assert_eq!(num_var(&tl_a, "theme.margin"), 64.0);
        assert_eq!(num_var(&tl_a, "theme.shape.stroke"), 2.0);
        assert_eq!(num_var(&tl_a, "theme.motion.beat"), 0.55);
        assert_eq!(num_var(&tl_a, "theme.motion.stagger"), 0.10);

        // Explicit ease is not overwritten by theme default easing regardless of order.
        let explicit_ease = r#"
config { ease: linear, theme: "paper", canvas: (1280, 720) }
#0s
title: Text, text: "Hello", at: (640, 360)
"#;
        let ease_tl = Timeline::build_with_diagnostics(&parse(explicit_ease), &namespaces).output;
        assert_eq!(ease_tl.default_easing, Some(crate::easing::Easing::Linear));
    }

    #[test]
    fn cli_theme_and_appearance_defines_override_scene_config() {
        let source = r#"
config { theme: "paper", appearance: "light", canvas: (640, 360) }
#0s
title: Text, text: "Hello", at: (320, 180)
"#;
        let ast = parse(source);
        let namespaces = HashMap::new();
        let base_tl = Timeline::build_with_diagnostics(&ast, &namespaces).output;
        assert!(
            base_tl.background_color.evaluate(0)[0] > 0.8,
            "paper light background should be light"
        );

        let dark_defines = vec![("appearance".to_string(), "\"dark\"".to_string())];
        let dark_report = Timeline::build_with_options(
            &ast,
            &namespaces,
            BuildOptions::default().with_defines(&dark_defines),
        );
        assert!(
            dark_report.diagnostics.iter().all(|d| !d.is_error()),
            "unexpected errors: {:?}",
            dark_report.diagnostics
        );
        let dark_tl = dark_report.output;
        assert!(
            dark_tl.background_color.evaluate(0)[0] < 0.25,
            "CLI appearance=dark should darken paper background"
        );

        let bp_defines = vec![
            ("theme".to_string(), "\"blueprint\"".to_string()),
            ("appearance".to_string(), "\"dark\"".to_string()),
        ];
        let bp_report = Timeline::build_with_options(
            &ast,
            &namespaces,
            BuildOptions::default().with_defines(&bp_defines),
        );
        assert!(
            bp_report.diagnostics.iter().all(|d| !d.is_error()),
            "unexpected errors: {:?}",
            bp_report.diagnostics
        );
        let bp_tl = bp_report.output;
        let bp_bg = bp_tl.background_color.evaluate(0);
        assert!(
            bp_bg[2] > bp_bg[0] && bp_bg[0] < 0.15,
            "blueprint dark background should be deep blue, got {bp_bg:?}"
        );
        assert!(
            matches!(bp_tl.env.get("theme.shape.radius"), Some(crate::timeline::Value::Num(v)) if (v - 2.0).abs() < 1e-6),
            "expected blueprint scaled radius 2.0, got {:?}",
            bp_tl.env.get("theme.shape.radius")
        );
    }

    #[test]
    fn explicit_role_applies_typography_defaults_even_under_default_style() {
        let source = r#"
config { canvas: (1280, 720) }
#0s
heading: Text, text: "Heading", role: title, at: (640, 200)
plain: Text, text: "Plain", at: (640, 400)
"#;
        let ast = parse(source);
        let namespaces = HashMap::new();
        let report = Timeline::build_with_diagnostics(&ast, &namespaces);
        assert!(
            report.diagnostics.iter().all(|d| !d.is_error()),
            "unexpected errors: {:?}",
            report.diagnostics
        );
        let tl = report.output;
        let heading_id = tl.world.tracks.get_id("heading").expect("heading entity");
        let plain_id = tl.world.tracks.get_id("plain").expect("plain entity");

        let heading_size = tl
            .world
            .text(heading_id)
            .expect("heading text")
            .font_size
            .as_ref()
            .expect("heading font_size")
            .evaluate(0);
        assert_eq!(
            heading_size, 54.0,
            "explicit role: title should apply title font size under Default style"
        );

        let plain_size = tl
            .world
            .text(plain_id)
            .and_then(|t| t.font_size.as_ref())
            .map(|track| track.evaluate(0));
        assert_ne!(
            plain_size,
            Some(34.0),
            "plain Text without explicit role must remain untouched under Default style"
        );
    }
}
