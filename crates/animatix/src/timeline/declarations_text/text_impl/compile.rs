use crate::renderer::text::{TextCompileRequest, TextStyle};

use super::*;

impl Timeline {
    pub(super) fn process_counter_declaration(
        &mut self,
        label_str: &str,
        props: &[Property],
        eval_env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
        parsed: &ParsedTextProperties,
        t_end_ms: u64,
        easing: Easing,
        track_id: EntityId,
    ) -> Result<(), RenderError> {
        let mut initial_val = 0.0f32;
        let mut prefix_str = String::new();
        let mut suffix_str = String::new();
        let mut decimals_val = 0u32;
        let mut use_comma_val = false;

        for prop in props {
            match prop.name.as_str() {
                "value" => {
                    if let Some(v) = evaluate_expr_with_lookup_diagnostic(
                        &prop.value,
                        eval_env,
                        diagnostics,
                        &format!("{}.value", label_str),
                    ) {
                        initial_val = v.as_num() as f32;
                    }
                },
                "prefix" => {
                    if let Some(v) = evaluate_expr_with_lookup_diagnostic(
                        &prop.value,
                        eval_env,
                        diagnostics,
                        &format!("{}.prefix", label_str),
                    ) {
                        prefix_str = v.as_str();
                    }
                },
                "suffix" => {
                    if let Some(v) = evaluate_expr_with_lookup_diagnostic(
                        &prop.value,
                        eval_env,
                        diagnostics,
                        &format!("{}.suffix", label_str),
                    ) {
                        suffix_str = v.as_str();
                    }
                },
                "decimals" => {
                    if let Some(v) = evaluate_expr_with_lookup_diagnostic(
                        &prop.value,
                        eval_env,
                        diagnostics,
                        &format!("{}.decimals", label_str),
                    ) {
                        decimals_val = v.as_num() as u32;
                    }
                },
                "comma" => {
                    if let Expr::Bool(b) = &prop.value {
                        use_comma_val = *b;
                    }
                },
                _ => {}, // Remaining Counter properties are handled by general text/style pipeline.
            }
        }

        let font_family = if parsed.font_family.is_empty() {
            crate::renderer::text::DEFAULT_FONT_FAMILY.to_string()
        } else {
            parsed.font_family.clone()
        };

        let prebaked = crate::primitives::counter::prebake_counter(
            &font_family,
            parsed.font_size,
            parsed.font_weight,
            &parsed.font_style,
            parsed.line_height,
            parsed.color_rgba,
            initial_val,
            decimals_val,
            use_comma_val,
            &prefix_str,
            &suffix_str,
            self.font_context.as_ref(),
        )?;

        // Seed Counter-specific defaults at its declaration. Without a
        // declaration-time slot, the first later assignment becomes the
        // property's first keyframe and PropertyTrack samples that boundary
        // value even before its timestamp (for example, `decimals = 2` at 1s
        // would affect frame 0).
        let counter_property_defaults = [
            ("value", crate::timeline::property_engine::PropertyValue::F32(0.0)),
            ("prefix", crate::timeline::property_engine::PropertyValue::String(String::new())),
            ("suffix", crate::timeline::property_engine::PropertyValue::String(String::new())),
            ("decimals", crate::timeline::property_engine::PropertyValue::U32(0)),
            ("comma", crate::timeline::property_engine::PropertyValue::Bool(false)),
            ("roll", crate::timeline::property_engine::PropertyValue::Bool(true)),
        ];
        for (name, default) in counter_property_defaults {
            if !props.iter().any(|property| property.name == name) {
                std::sync::Arc::make_mut(&mut self.world).write_property_field(
                    track_id,
                    crate::timeline::property_registry::ActorField::Tagged(name),
                    default,
                    t_end_ms,
                    t_end_ms,
                    Easing::Linear,
                    diagnostics,
                );
            }
        }

        let world = std::sync::Arc::make_mut(&mut self.world);
        let text = world.text.get_mut(track_id).expect("text component");
        let geometry = world.geometry.get_mut(track_id);

        text.set_metrics(t_end_ms, prebaked.data.ascent, prebaked.data.descent, 0.0);
        text.counter_data = Some(Box::new(prebaked.data));
        geometry.size.ensure(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
            t_end_ms,
            prebaked.initial_half_size,
            easing,
        );
        geometry.ensure_layout_size(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
            t_end_ms,
            prebaked.initial_half_size,
            easing,
        );
        Ok(())
    }

    fn compile_text_for_declaration(
        &self,
        kind: TextDeclarationKind,
        label: Option<&str>,
        parsed: &ParsedTextProperties,
        language: &str,
        code_options: animatix_text::CodeOptions,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<std::sync::Arc<crate::renderer::text::CachedText>, RenderError> {
        let text_kind = match kind {
            TextDeclarationKind::Text | TextDeclarationKind::Counter => {
                crate::renderer::text::TextKind::Text
            },
            TextDeclarationKind::Code => crate::renderer::text::TextKind::Code,
            TextDeclarationKind::Math => crate::renderer::text::TextKind::Math,
        };
        let font_family = if parsed.font_family.is_empty() {
            kind.default_font_family().to_string()
        } else {
            parsed.font_family.clone()
        };

        let text_compiler = self.text_compiler.borrow();
        let request = TextCompileRequest {
            kind: text_kind,
            content: &parsed.text_content,
            language,
            palette: text_compiler.highlight_palette.as_ref(),
            style: TextStyle {
                font_family: &font_family,
                font_size: parsed.font_size,
                font_weight: parsed.font_weight,
                font_style: &parsed.font_style,
                line_height: parsed.line_height,
                letter_spacing: parsed.letter_spacing,
                word_spacing: parsed.word_spacing,
                color: parsed.color_rgba,
            },
            max_width: parsed.max_width,
            max_lines: None,
            text_align: &parsed.text_align,
            overflow: &parsed.overflow,
            code: code_options,
        };
        let compiled =
            crate::renderer::text::compile_text_cached(&request, self.font_context.as_ref())?;
        let missing_glyphs = compiled.missing_glyphs(&request, self.font_context.as_ref());
        if !missing_glyphs.is_empty() {
            let listed = missing_glyphs
                .iter()
                .map(|c| format!("{c} (U+{:04X})", *c as u32))
                .collect::<Vec<_>>()
                .join(", ");
            let subject = label.unwrap_or(kind.unnamed_label());
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::MissingGlyph,
                    DiagnosticPhase::Build,
                    format!("Text '{subject}' has no glyph for {listed} in the fast-path face set; they will be skipped or drawn as boxes. Use characters the font covers, or register a font that has them."),
                )
                .with_subject(subject),
            );
        }
        Ok(compiled)
    }

    pub(super) fn compile_and_apply_text_paths(
        &mut self,
        track_id: EntityId,
        kind: TextDeclarationKind,
        label: Option<&str>,
        _label_str: &str,
        parsed: &ParsedTextProperties,
        duration_ms: f64,
        t_start_ms: u64,
        t_end_ms: u64,
        easing: Easing,
        supports_morph_options: bool,
        morph_options: MorphOptions,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<(), RenderError> {
        let (language, code_options) = {
            let text = std::sync::Arc::make_mut(&mut self.world)
                .text
                .get_mut(track_id)
                .expect("text component");
            (text.language.get(t_end_ms, String::new()), text.code_options)
        };
        let compiled = self.compile_text_for_declaration(
            kind,
            label,
            parsed,
            &language,
            code_options,
            diagnostics,
        )?;

        let new_half_size = compiled.half_size;
        let anchor_offset_x = match parsed.text_anchor.as_str() {
            "left" | "baseline_left" => new_half_size[0],
            "right" | "baseline_right" => -new_half_size[0],
            _ => 0.0,
        };
        let anchor_offset_y = match parsed.text_anchor.as_str() {
            "baseline" | "baseline_left" | "baseline_right" => -compiled.baseline_offset,
            _ => 0.0,
        };

        let world = std::sync::Arc::make_mut(&mut self.world);
        let text = world.text.get_mut(track_id).expect("text component");
        let style = world.style.get_mut(track_id);
        let geometry = world.geometry.get_mut(track_id);

        text.set_metrics(t_end_ms, compiled.ascent, compiled.descent, compiled.baseline_offset);

        // The static glyph cache is valid only for a single, timeless content
        // state. Later declarations need frame-time sampling of their tracks.
        let has_static_content = duration_ms == 0.0
            && text.text_content.as_ref().is_some_and(|track| track.keyframes().len() == 1);
        let static_only = has_static_content
            && anchor_offset_x == 0.0
            && anchor_offset_y == 0.0
            && text.text_paths.is_none();

        if duration_ms > 0.0 {
            let start_val = text.evaluate_paths(style, t_start_ms);
            text.text_paths
                .ensure(Vec::new())
                .add_keyframe(t_start_ms, start_val, Easing::Linear);
            let start_size = geometry.size.get(t_start_ms, DEFAULT_LAYOUT_HALF_SIZE);
            let start_layout_size =
                geometry.layout_size_get(t_start_ms).unwrap_or(DEFAULT_LAYOUT_HALF_SIZE);
            geometry.size.ensure(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
                t_start_ms,
                start_size,
                Easing::Linear,
            );
            geometry.ensure_layout_size(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
                t_start_ms,
                start_layout_size,
                Easing::Linear,
            );
        } else {
            if !static_only
                && text.text_paths.is_none()
                && t_start_ms > 0
                && let Some(prev_static) = text.static_paths.as_ref()
            {
                text.text_paths.ensure(Vec::new()).add_keyframe(
                    0,
                    prev_static.to_vec(),
                    Easing::Linear,
                );
            }
            preserve_instant_delayed_value(&mut text.text_paths, t_start_ms);
            preserve_instant_delayed_value(&mut geometry.size, t_start_ms);
            preserve_instant_delayed_value(&mut geometry.layout_size, t_start_ms);
        }
        if supports_morph_options {
            style.extras_mut().morph_options.ensure(MorphOptions::default()).add_keyframe(
                t_end_ms,
                morph_options,
                Easing::Linear,
            );
        }

        text.hardware_layout = if has_static_content {
            compiled.hardware_layout.as_ref().map(|hw| {
                if anchor_offset_x == 0.0 && anchor_offset_y == 0.0 {
                    std::sync::Arc::clone(hw)
                } else {
                    let mut shifted = (**hw).clone();
                    for run in &mut shifted.runs {
                        for glyph in &mut run.glyphs {
                            glyph.x += anchor_offset_x;
                            glyph.y += anchor_offset_y;
                        }
                    }
                    std::sync::Arc::new(shifted)
                }
            })
        } else {
            None
        };
        let union_bounds = |paths: &[crate::renderer::types::TextPath]| {
            paths
                .iter()
                .map(|p| p.bounds)
                .filter(|b| b.area() > 0.0)
                .reduce(|a, b| a.union(b))
        };
        let text_bounds = if static_only {
            // `static_paths` IS the exact unclipped, unshifted glyph geometry;
            // skip deep-cloning `compiled.paths` into `text.text_paths`.
            text.static_paths = Some(std::sync::Arc::clone(&compiled.paths));
            union_bounds(&compiled.paths)
        } else {
            let mut new_paths = compiled.paths.to_vec();
            if anchor_offset_x != 0.0 || anchor_offset_y != 0.0 {
                for p in &mut new_paths {
                    p.translate((anchor_offset_x as f64, anchor_offset_y as f64));
                }
            }
            text.static_paths = if !has_static_content {
                None
            } else if anchor_offset_x == 0.0 && anchor_offset_y == 0.0 {
                Some(std::sync::Arc::clone(&compiled.paths))
            } else {
                Some(std::sync::Arc::from(new_paths.clone()))
            };
            let bounds = (duration_ms == 0.0).then(|| union_bounds(&new_paths)).flatten();
            text.text_paths.ensure(Vec::new()).add_keyframe(t_end_ms, new_paths, easing);
            bounds
        };
        geometry.size.ensure(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
            t_end_ms,
            new_half_size,
            easing,
        );
        geometry.ensure_layout_size(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
            t_end_ms,
            new_half_size,
            easing,
        );
        if let Some(b) = text_bounds {
            std::sync::Arc::make_mut(&mut self.world).set_local_bounds(track_id, b);
        }
        Ok(())
    }
}
