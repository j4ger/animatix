use crate::timeline::PropertyTrack;

use super::*;

impl Timeline {
    fn parse_text_split_prop(
        &mut self,
        prop: &Property,
        eval_env: &Environment,
        label_str: &str,
        split_by: &mut Option<String>,
        split_stagger: &mut Option<f32>,
        split_offset_y: &mut Option<f32>,
        split_mask: &mut Option<bool>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let prop_subject = format!("{}.{}", label_str, prop.name);
        match prop.name.as_str() {
            "split_by" => {
                *split_by = crate::timeline::lookup::eval_enum_prop(
                    "split_by",
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                );
                true
            },
            "split_stagger" => {
                *split_stagger = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                )
                .map(|v| match v {
                    Value::Duration(seconds) => seconds as f32,
                    other => other.as_num() as f32,
                });
                true
            },
            "split_offset_y" => {
                *split_offset_y = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                )
                .map(|v| v.as_num() as f32);
                true
            },
            "split_mask" => {
                *split_mask = match &prop.value {
                    Expr::Bool(b) => Some(*b),
                    Expr::Ident(s) => Some(s == "true" || s == "baseline"),
                    _ => Some(false),
                };
                true
            },
            _ => false,
        }
    }

    fn resolve_text_color(
        &mut self,
        prop: &Property,
        label_str: &str,
        eval_env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<[f32; 4]> {
        let prop_subject = format!("{}.{}", label_str, prop.name);
        if matches!(&prop.value, Expr::Ident(name) if name == "auto") {
            self.auto_color_for_label(label_str).or_else(|| {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::UnknownColorReference,
                        DiagnosticPhase::Build,
                        format!(
                            "Color value 'auto' on '{label_str}.color' requests automatic colorscheme assignment, but the selected colorscheme has no auto-assignment colors; using the default color instead."
                        ),
                    )
                    .with_subject(&prop_subject),
                );
                None
            })
        } else {
            parse_color_in_env_with_lookup_diagnostic(
                label_str,
                "color",
                &prop.value,
                eval_env,
                diagnostics,
                &prop_subject,
            )
        }
    }

    fn resolve_default_text_color(&self, kind: TextDeclarationKind) -> Option<[f32; 4]> {
        let primitive_type = kind.type_name();
        let primitive = self.primitive_registry.find(primitive_type)?;
        let caps = animatix_core::builtins::caps_for_type(primitive_type).unwrap_or_default();
        self.get_default_color(primitive, &caps, "color")
    }

    pub(super) fn parse_text_properties(
        &mut self,
        kind: TextDeclarationKind,
        label_str: &str,
        props: &[Property],
        eval_env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> ParsedTextProperties {
        let mut parsed = ParsedTextProperties::new(kind);

        for prop in props {
            if self.parse_text_split_prop(
                prop,
                eval_env,
                label_str,
                &mut parsed.split_by,
                &mut parsed.split_stagger,
                &mut parsed.split_offset_y,
                &mut parsed.split_mask,
                diagnostics,
            ) {
                continue;
            }
            self.apply_parsed_text_prop(kind, label_str, prop, eval_env, diagnostics, &mut parsed);
        }

        if parsed.initial_track_color.is_none()
            && let Some(scheme_color) = self.resolve_default_text_color(kind)
        {
            parsed.initial_track_color = Some(scheme_color);
            parsed.color_rgba = scheme_color;
        }

        parsed
    }

    fn is_preparsed_text_prop(kind: TextDeclarationKind, name: &str) -> bool {
        kind.content_matches(name)
            || matches!(
                name,
                "font_family"
                    | "font_size"
                    | "font_weight"
                    | "font_style"
                    | "line_height"
                    | "letter_spacing"
                    | "word_spacing"
                    | "max_width"
                    | "text_align"
                    | "overflow"
                    | "color"
                    | "at"
                    | "anchor"
                    | "offset"
            )
    }

    fn apply_parsed_text_prop(
        &mut self,
        kind: TextDeclarationKind,
        label_str: &str,
        prop: &Property,
        eval_env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
        parsed: &mut ParsedTextProperties,
    ) {
        if !Self::is_preparsed_text_prop(kind, prop.name.as_str()) {
            return;
        }
        let prop_subject = format!("{}.{}", label_str, prop.name);
        let eval = |diagnostics: &mut Vec<Diagnostic>| {
            evaluate_expr_with_lookup_diagnostic(&prop.value, eval_env, diagnostics, &prop_subject)
        };
        match prop.name.as_str() {
            name if kind.content_matches(name) => {
                parsed.text_content = eval(diagnostics).map(|v| v.as_str()).unwrap_or_default();
            },
            "font_family" => {
                parsed.font_family =
                    eval(diagnostics).map(|v| v.as_str().to_string()).unwrap_or_default();
            },
            "font_size" => {
                parsed.font_size = eval(diagnostics).map_or(0.0, |v| v.as_num() as f32);
            },
            "font_weight" => {
                if let Some(s) = crate::timeline::lookup::extract_enum_ident_or_str(
                    "font_weight",
                    &prop.value,
                    eval_env,
                ) {
                    parsed.font_weight = crate::renderer::text::parse_font_weight(&s);
                } else if let Some(val) = eval(diagnostics) {
                    match val {
                        Value::Str(s) => {
                            parsed.font_weight = crate::renderer::text::parse_font_weight(&s);
                        },
                        Value::Num(n) => {
                            parsed.font_weight = n as f32;
                        },
                        _ => {}, // Unrecognized font weight value kinds fall back to default.
                    }
                }
            },
            "font_style" => {
                parsed.font_style = crate::timeline::lookup::eval_enum_prop(
                    "font_style",
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                )
                .unwrap_or_else(|| "normal".to_string());
            },
            "line_height" => {
                parsed.line_height = eval(diagnostics).map_or(1.2, |v| v.as_num() as f32);
            },
            "letter_spacing" => {
                parsed.letter_spacing = eval(diagnostics).map_or(0.0, |v| v.as_num() as f32);
            },
            "word_spacing" => {
                parsed.word_spacing = eval(diagnostics).map_or(0.0, |v| v.as_num() as f32);
            },
            "max_width" => {
                parsed.max_width = eval(diagnostics).map_or(0.0, |v| v.as_num() as f32);
            },
            "text_align" => {
                parsed.text_align = crate::timeline::lookup::eval_enum_prop(
                    "text_align",
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                )
                .unwrap_or_else(|| "left".to_string());
            },
            "anchor" => {
                let is_text_kw = match &prop.value {
                    Expr::Ident(s) | Expr::Str(s) => {
                        crate::timeline::declarations_text::canonical_text_anchor(s).is_some()
                    },
                    _ => false,
                };
                let is_pos_binding = crate::timeline::position::parse_scene_anchor(&prop.value)
                    .is_some()
                    || matches!(
                        &prop.value,
                        Expr::Field(..) | Expr::Path(_) | Expr::Tuple(_) | Expr::Percent(_)
                    );
                if !is_text_kw && is_pos_binding {
                    parsed.anchor_expr = Some(prop.value.clone());
                    return;
                }
                let raw = match &prop.value {
                    Expr::Str(s) => s.clone(),
                    Expr::Ident(s) => {
                        if crate::timeline::declarations_text::canonical_text_anchor(s).is_some() {
                            s.clone()
                        } else if let Ok(v) = crate::timeline::evaluate_expr(&prop.value, eval_env)
                        {
                            v.as_str()
                        } else {
                            s.clone()
                        }
                    },
                    _ => eval(diagnostics)
                        .map(|v| v.as_str())
                        .unwrap_or_else(|| "center".to_string()),
                };
                parsed.text_anchor = normalize_text_anchor(&raw, diagnostics, &prop_subject);
            },
            "overflow" => {
                parsed.overflow = crate::timeline::lookup::eval_enum_prop(
                    "overflow",
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                )
                .unwrap_or_else(|| "visible".to_string());
            },
            "color" => {
                if let Some(resolved_color) =
                    self.resolve_text_color(prop, label_str, eval_env, diagnostics)
                {
                    parsed.initial_track_color = Some(resolved_color);
                    parsed.color_rgba = resolved_color;
                }
            },
            "at" => parsed.at_expr = Some(prop.value.clone()),
            "offset" => parsed.offset_expr = Some(prop.value.clone()),
            _ => {}, // Non-position properties are parsed by apply_remaining_text_properties.
        }
    }

    pub(super) fn apply_remaining_text_properties(
        &mut self,
        track_id: EntityId,
        kind: TextDeclarationKind,
        label_str: &str,
        props: &[Property],
        eval_env: &Environment,
        t_start_ms: u64,
        t_end_ms: u64,
        easing: Easing,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut pending_writes: Vec<(
            crate::timeline::property_registry::ActorField,
            crate::timeline::property_engine::PropertyValue,
        )> = Vec::new();
        let actor_caps = self.world.caps(track_id);
        let has_relative = crate::timeline::relative_layout::has_relative_placement_prop(props);
        for prop in props {
            let already_handled = Self::is_preparsed_text_prop(kind, prop.name.as_str())
                || matches!(prop.name.as_str(), "above" | "below" | "left_of" | "right_of")
                || (has_relative && prop.name == "gap");
            if already_handled {
                continue;
            }
            let prop_subject = format!("{}.{}", label_str, prop.name);
            if let Some(schema) = lookup_property(&prop.name) {
                let field = schema.field_for_actor(&actor_caps);
                if field == crate::timeline::ActorField::Tagged("text_path") {
                    let target_str = crate::timeline::lookup::parse_actor_ref_literal(&prop.value)
                        .or_else(|| match crate::timeline::evaluate_expr(&prop.value, eval_env) {
                            Ok(Value::Str(s)) => Some(s),
                            _ => None,
                        });
                    if let Some(target) = target_str {
                        pending_writes.push((
                            field,
                            crate::timeline::property_engine::PropertyValue::String(target),
                        ));
                    }
                    continue;
                }
                if let Some(pv) = parse_property_value(
                    schema.value_type,
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    pending_writes.push((field, pv));
                }
            }
        }

        for (field, pv) in pending_writes {
            std::sync::Arc::make_mut(&mut self.world).write_property_field(
                track_id,
                field,
                pv,
                t_start_ms,
                t_end_ms,
                easing,
                diagnostics,
            );
        }
    }

    pub(super) fn apply_text_track_keyframes(
        text: &mut TextTracks,
        parsed: &ParsedTextProperties,
        t_end_ms: u64,
        easing: Easing,
        kind: TextDeclarationKind,
    ) {
        text.text_content.ensure(String::new()).add_keyframe(
            t_end_ms,
            parsed.text_content.clone(),
            easing,
        );
        let font_family = if parsed.font_family.is_empty() {
            kind.default_font_family().to_string()
        } else {
            parsed.font_family.clone()
        };
        text.font_family.ensure(kind.default_font_family().to_string()).add_keyframe(
            t_end_ms,
            font_family,
            easing,
        );
        text.font_size.ensure(kind.default_font_size()).add_keyframe(
            t_end_ms,
            parsed.font_size,
            easing,
        );
        let set_f32 = |slot: &mut Option<Box<PropertyTrack<f32>>>, default: f32, value: f32| {
            if slot.is_some() || value != default {
                slot.ensure(default).add_keyframe(t_end_ms, value, easing);
            }
        };
        let set_str = |slot: &mut Option<Box<PropertyTrack<String>>>,
                       default: &str,
                       value: &str| {
            if slot.is_some() || value != default {
                slot.ensure(default.to_string())
                    .add_keyframe(t_end_ms, value.to_string(), easing);
            }
        };
        set_f32(&mut text.font_weight, 400.0, parsed.font_weight);
        set_str(&mut text.font_style, "normal", &parsed.font_style);
        set_f32(&mut text.line_height, 1.2, parsed.line_height);
        set_f32(&mut text.letter_spacing, 0.0, parsed.letter_spacing);
        set_f32(&mut text.word_spacing, 0.0, parsed.word_spacing);
        set_f32(&mut text.text_max_width, 0.0, parsed.max_width);
        set_str(&mut text.text_align, "left", &parsed.text_align);
        set_str(&mut text.text_anchor, "center", &parsed.text_anchor);
        set_str(&mut text.overflow, "visible", &parsed.overflow);
        if let Some(ref by) = parsed.split_by {
            text.split_by
                .ensure("char".to_string())
                .add_keyframe(t_end_ms, by.clone(), easing);
        }
        if let Some(stagger) = parsed.split_stagger {
            text.split_stagger.ensure(0.0).add_keyframe(t_end_ms, stagger, easing);
        }
        if let Some(offset_y) = parsed.split_offset_y {
            text.split_offset_y.ensure(0.0).add_keyframe(t_end_ms, offset_y, easing);
        }
        if let Some(mask) = parsed.split_mask {
            text.split_mask.ensure(false).add_keyframe(t_end_ms, mask, easing);
        }
    }
}
