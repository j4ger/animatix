//! Colorscheme seeding, declaration parsing, inheritance resolution,
//! config processing, and auto-color assignment.

use super::*;

impl Timeline {
    // === Colorscheme Seeding ===

    /// Seed default theme tokens and highlight palette without changing the
    /// bare canvas background (`[0, 0, 0, 1]`) for scenes that do not select a
    /// `theme` or `bg`.
    pub(super) fn seed_default_colorscheme(&mut self, colorscheme: ResolvedColorscheme) {
        colorscheme.seed_environment(&mut self.env);
        self.colorscheme = colorscheme;
        self.text_compiler.borrow_mut().highlight_palette =
            Some(self.colorscheme.highlight_palette());
    }

    pub(super) fn apply_colorscheme(&mut self, colorscheme: ResolvedColorscheme) {
        colorscheme.seed_environment(&mut self.env);
        let background = self
            .configured_bg_color
            .or_else(|| colorscheme.color("theme.color.bg"))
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

    // === Config Processing ===

    pub(super) fn apply_config_settings(
        &mut self,
        settings: &[crate::ast::Property],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut deferred_bg: Vec<&Expr> = Vec::new();
        let mut deferred_accents: Vec<(&'static str, &Expr)> = Vec::new();
        let mut theme_touched = false;
        for setting in settings {
            use animatix_syntax::config_keys::ConfigKey;
            match ConfigKey::from_name(&setting.name) {
                Some(ConfigKey::Theme) => {
                    if self.apply_theme_config(&setting.value, diagnostics) {
                        theme_touched = true;
                    }
                },
                Some(ConfigKey::Appearance) => {
                    if self.apply_appearance_config(&setting.value, diagnostics) {
                        theme_touched = true;
                    }
                },
                Some(ConfigKey::Style) => {
                    self.apply_style_config(&setting.value, diagnostics);
                },
                Some(ConfigKey::RenderStyle) => {
                    self.apply_render_style_config(&setting.value, diagnostics);
                },
                Some(ConfigKey::RuntimeInputs) => {
                    let (names, specs) =
                        super::runtime_input_config::parse_runtime_input_specs(
                            &setting.value,
                            &self.env,
                            diagnostics,
                        );
                    for spec in specs.values() {
                        if let Some(default_val) = &spec.default {
                            self.env.set_host_global(&spec.name, default_val.clone());
                        }
                    }
                    self.runtime_input_names = names;
                    self.runtime_input_specs = specs;
                },
                Some(ConfigKey::Inputs) => {
                    let schema = super::runtime_input_config::parse_work_input_schema(
                        &setting.value,
                        &self.work_input_schema,
                        &self.env,
                        diagnostics,
                    );
                    for spec in schema.specs() {
                        if let Some(default_val) = &spec.default {
                            self.env.set_host_global(&spec.name, default_val.clone());
                        }
                    }
                    self.work_input_schema = schema;
                },
                Some(ConfigKey::Bpm) => match &setting.value {
                    Expr::Num(bpm) if bpm.is_finite() && *bpm > 0.0 => {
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
                        .with_subject(ConfigKey::Bpm.as_str()),
                    ),
                },
                Some(ConfigKey::SeamlessLoop) => match &setting.value {
                    Expr::Bool(b) => self.seamless_loop = *b,
                    other => diagnostics.push(
                        Diagnostic::warning(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            format!("Config key 'seamless_loop' expects a boolean, got {other:?}."),
                        )
                        .with_subject(ConfigKey::SeamlessLoop.as_str()),
                    ),
                },
                Some(ConfigKey::ExportPreset) => {
                    self.export_preset =
                        config_string_value(&setting.value).or_else(|| match &setting.value {
                            Expr::Ident(name) => Some(name.clone()),
                            _ => None,
                        });
                },
                Some(
                    ConfigKey::CanvasSize
                    | ConfigKey::Canvas
                    | ConfigKey::FontFiles
                    | ConfigKey::FontFilesOnly
                    | ConfigKey::Transition
                    | ConfigKey::TransitionDuration,
                ) => {
                    // Validated and applied in dedicated passes before/alongside build.
                },
                Some(ConfigKey::Duration) => {
                    self.apply_duration_config(&setting.value, diagnostics);
                },
                Some(ConfigKey::Tail) => {
                    self.apply_tail_config(&setting.value, diagnostics);
                },
                Some(ConfigKey::Ease) => {
                    self.apply_ease_config(&setting.value, diagnostics);
                },
                Some(ConfigKey::Accent) => {
                    deferred_accents.push(("theme.color.accent", &setting.value));
                },
                Some(ConfigKey::Accent2) => {
                    deferred_accents.push(("theme.color.accent_2", &setting.value));
                },
                Some(ConfigKey::Bg) => {
                    // Defer until after `theme`/`appearance` in this block so `bg` always wins
                    // and can reference palette tokens such as `theme.color.surface`.
                    deferred_bg.push(&setting.value);
                },
                None if setting.name == "resolution" => {
                    // Already diagnosed by `configured_canvas_size`.
                },
                None => {
                    let known_keys = animatix_syntax::config_keys::config_key_names();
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
                },
            }
        }

        if theme_touched {
            self.apply_active_theme();
        }

        for bg_expr in deferred_bg {
            self.apply_bg_config(bg_expr, diagnostics);
        }
        for (token, expr) in deferred_accents {
            self.apply_accent_config(token, expr, diagnostics);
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
        if let Expr::Str(raw) = value {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Config key 'ease' expects a bare identifier (e.g. ease: {raw}), not a quoted string."
                    ),
                )
                .with_subject("ease"),
            );
            return;
        }
        if let Some(easing) = crate::easing::parse_easing_expr(value) {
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

    fn apply_accent_config(&mut self, token: &str, expr: &Expr, diagnostics: &mut Vec<Diagnostic>) {
        let key = if token == "theme.color.accent" {
            "accent"
        } else {
            "accent_2"
        };
        match resolve_color_in_env(expr, &self.env) {
            Ok(Some(color)) => {
                self.colorscheme.set_color(token, color);
                self.env.set_host_global(
                    token,
                    Value::Color([color[0] as f64, color[1] as f64, color[2] as f64, color[3] as f64]),
                );
                self.text_compiler.borrow_mut().highlight_palette =
                    Some(self.colorscheme.highlight_palette());
            },
            Ok(None) | Err(_) => diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Config key '{key}' expects a color value (e.g. #ff5a36, rgb(…), or a palette token), got {expr:?}."
                    ),
                )
                .with_subject(key),
            ),
        }
    }

    pub(super) fn apply_theme_config(
        &mut self,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let Some(raw_name) = config_string_value(value) else {
            let builtins =
                BuiltInTheme::ALL.iter().map(|b| b.name()).collect::<Vec<_>>().join(", ");
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!("Config key 'theme' expects a theme name (built-in: {builtins}, or a custom theme)."),
                )
                .with_subject("theme"),
            );
            return false;
        };
        let resolved = self
            .theme_catalog
            .as_deref()
            .and_then(|catalog| catalog.resolve(&raw_name))
            .or_else(|| BuiltInTheme::from_name(&raw_name).map(ActiveTheme::BuiltIn));
        if let Some(theme) = resolved {
            self.style_preset.theme = Some(theme);
            return true;
        }
        let available = self.theme_catalog.as_deref().map_or_else(
            || BuiltInTheme::ALL.iter().map(|b| b.name()).collect::<Vec<_>>().join(", "),
            |catalog| catalog.available_names().join(", "),
        );
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!("Unknown theme '{raw_name}'; expected one of {available}."),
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
        let raw_name = match value {
            Expr::Ident(name) => name.as_str(),
            Expr::Str(raw) => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Config key 'appearance' expects a bare identifier (e.g. appearance: {raw}), not a quoted string; expected dark, light, or auto."
                        ),
                    )
                    .with_subject("appearance"),
                );
                return false;
            },
            _ => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        "Config key 'appearance' expects dark, light, or auto.".to_string(),
                    )
                    .with_subject("appearance"),
                );
                return false;
            },
        };
        if let Some(appearance) = Appearance::from_name(raw_name) {
            self.style_preset.appearance = Some(appearance);
            return true;
        }
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!("Unknown appearance '{raw_name}'; expected dark, light, or auto."),
            )
            .with_subject("appearance"),
        );
        false
    }

    pub(super) fn apply_active_theme(&mut self) {
        let theme = self
            .style_preset
            .theme
            .clone()
            .unwrap_or(ActiveTheme::BuiltIn(BuiltInTheme::Studio));
        let appearance = self.style_preset.appearance.unwrap_or(Appearance::Auto);
        self.apply_colorscheme(theme.resolved(appearance));
        if !self.style_preset.explicit_style {
            self.style_preset.kind = super::style_defaults::StylePresetKind::Editorial;
        }
        if !self.style_preset.explicit_ease {
            self.default_easing = Some(theme.default_easing());
        }
        if !self.style_preset.explicit_render_style {
            self.style_preset.render_style = theme
                .default_render_style()
                .and_then(crate::primitives::stylize::RenderStylePreset::parse_strict)
                .map(crate::primitives::stylize::RenderStylePreset::as_str);
        }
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
    use crate::timeline::{BuildOptions, Timeline};
    use std::collections::HashMap;

    #[test]
    fn theme_and_appearance_are_order_independent_and_seed_unified_tokens() {
        let source_a = r#"
config { theme: "paper", appearance: dark, canvas: (1280, 720) }
#0s
title: Text, text: "Hello", at: (640, 360), color: theme.color.accent
"#;
        let source_b = r#"
config { appearance: dark, theme: "paper", canvas: (1280, 720) }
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
config { theme: "paper", appearance: light, canvas: (640, 360) }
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

        let dark_defines = vec![("appearance".to_string(), "dark".to_string())];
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
            ("appearance".to_string(), "dark".to_string()),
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
    fn closed_enum_config_keys_reject_quoted_strings_and_accept_bare_idents() {
        let namespaces = HashMap::new();
        for (source, key) in [
            (r#"config { appearance: "dark" }"#, "appearance"),
            (r#"config { render_style: "risograph" }"#, "render_style"),
            (r#"config { ease: "in_out" }"#, "ease"),
        ] {
            let report = Timeline::build_with_diagnostics(&parse(source), &namespaces);
            let matching: Vec<_> = report
                .diagnostics
                .iter()
                .filter(|d| {
                    d.code == super::DiagnosticCode::InvalidConfigValue
                        && d.location.subject.as_deref() == Some(key)
                })
                .collect();
            assert_eq!(
                matching.len(),
                1,
                "expected one InvalidConfigValue for quoted '{key}' in {source:?}, got {:?}",
                report.diagnostics
            );
            assert!(
                matching[0].message.contains("bare identifier"),
                "expected actionable bare-identifier message for '{key}', got {:?}",
                matching[0].message
            );
        }

        let valid = "config { appearance: dark, render_style: risograph, ease: in_out }";
        let report = Timeline::build_with_diagnostics(&parse(valid), &namespaces);
        assert!(
            !report
                .diagnostics
                .iter()
                .any(|d| d.code == super::DiagnosticCode::InvalidConfigValue),
            "bare identifiers should not emit InvalidConfigValue: {:?}",
            report.diagnostics
        );
        assert_eq!(report.output.style_preset.appearance, Some(crate::timeline::Appearance::Dark));
        assert_eq!(report.output.style_preset.render_style, Some("risograph"));
        assert_eq!(report.output.default_easing, Some(crate::easing::Easing::EaseInOut));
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

    #[test]
    fn custom_theme_extends_and_projection_seed_timeline_tokens_and_diagnostics() {
        use crate::timeline::ThemeCatalog;
        use animatix_core::theme::{
            CustomThemeDef, ThemeCatalogRaw, ThemeOrigin, ThemePaletteOverrides, parse_hex_color,
        };
        use std::sync::Arc;

        let mut raw = ThemeCatalogRaw::default();
        raw.themes.insert(
            "nord".to_string(),
            CustomThemeDef {
                name: "nord".to_string(),
                extends: Some("studio".to_string()),
                default_appearance: Some("dark".to_string()),
                default_easing: Some("in_out".to_string()),
                default_render_style: None,
                shape_stroke: Some(3.0),
                shape_spacing: Some([60.0, 22.0, 18.0, 10.0]),
                motion_beat: Some(0.4),
                motion_stagger: Some(0.07),
                dark: ThemePaletteOverrides {
                    bg: parse_hex_color("#2e3440"),
                    ink: parse_hex_color("#eceff4"),
                    accent: parse_hex_color("#88c0d0"),
                    ..Default::default()
                },
                light: ThemePaletteOverrides {
                    bg: parse_hex_color("#eceff4"),
                    ink: parse_hex_color("#2e3440"),
                    accent: parse_hex_color("#5e81ac"),
                    ..Default::default()
                },
                origin: ThemeOrigin::ProjectConfig,
                source_path: None,
            },
        );
        let (catalog, warnings) = ThemeCatalog::from_raw(&raw);
        assert!(warnings.is_empty(), "unexpected resolve warnings: {warnings:?}");
        let catalog = Arc::new(catalog);

        let namespaces = HashMap::new();
        let source = r#"
config { theme: "nord", canvas: (1280, 720) }
#0s
title: Text, text: "Nord", at: (640, 360), color: theme.color.accent
"#;
        let report = Timeline::build_with_options(
            &parse(source),
            &namespaces,
            BuildOptions::default().with_theme_catalog(Arc::clone(&catalog)),
        );
        assert!(
            report.diagnostics.iter().all(|d| !d.is_error()),
            "unexpected errors: {:?}",
            report.diagnostics
        );
        let tl = report.output;
        let bg = tl.background_color.evaluate(0);
        let expected_bg = parse_hex_color("#2e3440").unwrap();
        assert!((bg[0] - expected_bg[0]).abs() < 1e-4 && (bg[2] - expected_bg[2]).abs() < 1e-4);
        assert_eq!(tl.default_easing, Some(crate::easing::Easing::EaseInOut));

        // Derived surface lies between new bg and new ink via relative-axis projection.
        let surface = match tl.env.get("theme.color.surface") {
            Some(crate::timeline::Value::Color(c)) => c,
            other => panic!("expected Color for theme.color.surface, got {other:?}"),
        };
        assert!(surface[0] > expected_bg[0] as f64 && surface[0] < 0.5);
        assert!(
            matches!(tl.env.get("theme.shape.stroke"), Some(crate::timeline::Value::Num(v)) if (v - 3.0).abs() < 1e-6)
        );
        assert!(
            matches!(tl.env.get("theme.motion.beat"), Some(crate::timeline::Value::Num(v)) if (v - 0.4).abs() < 1e-6)
        );

        // Unknown theme diagnostic lists custom themes alongside built-ins.
        let bad = Timeline::build_with_options(
            &parse(r#"config { theme: "missing" }"#),
            &namespaces,
            BuildOptions::default().with_theme_catalog(catalog),
        );
        let msg = bad
            .diagnostics
            .iter()
            .find(|d| d.code == super::DiagnosticCode::InvalidConfigValue)
            .map(|d| d.message.as_str())
            .expect("expected InvalidConfigValue");
        assert!(msg.contains("nord"), "diagnostic should list custom theme 'nord': {msg}");
        assert!(msg.contains("print-neutral"), "diagnostic should list 'print-neutral': {msg}");
    }

    #[test]
    fn custom_theme_default_render_style_respects_explicit_render_style_regardless_of_order() {
        use crate::timeline::ThemeCatalog;
        use animatix_core::theme::{CustomThemeDef, ThemeCatalogRaw, ThemeOrigin};
        use std::sync::Arc;

        let mut raw = ThemeCatalogRaw::default();
        let mut def = CustomThemeDef::new("custom_sketch", ThemeOrigin::ProjectConfig);
        def.extends = Some("paper".to_string());
        def.default_render_style = Some("sketch".to_string());
        raw.insert(def);

        let (catalog, warnings) = ThemeCatalog::from_raw(&raw);
        assert!(warnings.is_empty(), "{warnings:?}");
        let catalog = Arc::new(catalog);
        let namespaces = HashMap::new();

        // Applies default_render_style when omitted.
        let inherited = Timeline::build_with_options(
            &parse(r#"config { theme: "custom_sketch" }"#),
            &namespaces,
            BuildOptions::default().with_theme_catalog(Arc::clone(&catalog)),
        );
        assert_eq!(inherited.output.style_preset.render_style, Some("sketch"));

        // Explicit `render_style: none` wins both before and after `theme`.
        for src in [
            r#"config { render_style: none, theme: "custom_sketch" }"#,
            r#"config { theme: "custom_sketch", render_style: none }"#,
        ] {
            let report = Timeline::build_with_options(
                &parse(src),
                &namespaces,
                BuildOptions::default().with_theme_catalog(Arc::clone(&catalog)),
            );
            assert_eq!(
                report.output.style_preset.render_style,
                Some("none"),
                "explicit render_style: none must not be clobbered for {src:?}"
            );
        }
    }

    #[test]
    fn config_ease_accepts_named_spring_aliases() {
        let namespaces = HashMap::new();
        let report =
            Timeline::build_with_diagnostics(&parse("config { ease: spring_snappy }"), &namespaces);
        assert!(
            !report
                .diagnostics
                .iter()
                .any(|d| d.code == super::DiagnosticCode::InvalidConfigValue),
            "spring_snappy should be accepted: {:?}",
            report.diagnostics
        );
        assert_eq!(
            report.output.default_easing,
            animatix_core::builtins::easing::parse_easing_name("spring_snappy")
        );
    }
}
