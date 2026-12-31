mod compile;
mod fit;
mod props;
mod sources;

use crate::timeline::TextTracks;
use crate::timeline::entity::EntityId;
use crate::timeline::env::Environment;

use super::*;

struct ParsedTextProperties {
    text_content: String,
    code_diff: bool,
    font_family: String,
    font_size: f32,
    font_weight: f32,
    font_style: String,
    line_height: f32,
    letter_spacing: f32,
    word_spacing: f32,
    max_width: f32,
    text_align: String,
    text_anchor: String,
    overflow: String,
    color_rgba: [f32; 4],
    initial_track_color: Option<[f32; 4]>,
    at_expr: Option<Expr>,
    anchor_expr: Option<Expr>,
    offset_expr: Option<Expr>,
    split_by: Option<String>,
    split_stagger: Option<f32>,
    split_offset_y: Option<f32>,
    split_mask: Option<bool>,
}

impl ParsedTextProperties {
    fn new(kind: TextDeclarationKind) -> Self {
        Self {
            text_content: String::new(),
            code_diff: false,
            font_family: String::new(),
            font_size: kind.default_font_size(),
            font_weight: 400.0,
            font_style: "normal".to_string(),
            line_height: 1.2,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            max_width: 0.0,
            text_align: "left".to_string(),
            text_anchor: "center".to_string(),
            overflow: "visible".to_string(),
            color_rgba: [1.0, 1.0, 1.0, 1.0],
            initial_track_color: None,
            at_expr: None,
            anchor_expr: None,
            offset_expr: None,
            split_by: None,
            split_stagger: None,
            split_offset_y: None,
            split_mask: None,
        }
    }
}

impl Timeline {
    pub(super) fn process_text_declaration(
        &mut self,
        kind: TextDeclarationKind,
        label: Option<&str>,
        props: &[Property],
        modifiers: &[Modifier],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<(), RenderError> {
        let label_str =
            label.map(str::to_string).unwrap_or_else(|| kind.unnamed_label().to_string());
        let eval_env = self.build_declaration_eval_env(kind.type_name(), props, time_ms as u64);
        self.add_node(label_str.clone(), parent_label);
        self.warn_unknown_declaration_properties(&label_str, kind.type_name(), props, diagnostics);
        let had_text_paths = self
            .world
            .get_id(&label_str)
            .and_then(|id| self.world.text(id))
            .is_some_and(TextTracks::has_paths);
        let ParsedTimingModifiers {
            duration_ms,
            delay_ms,
            easing,
            morph_options,
            ..
        } = self.resolve_timing_modifiers(
            modifiers,
            kind.modifier_host(),
            Some(&label_str),
            None,
            diagnostics,
        );
        if duration_ms > 0.0 || delay_ms > 0.0 {
            self.record_block_end_ms(time_ms + delay_ms + duration_ms);
        }
        let t_start_ms = (time_ms + delay_ms) as u64;
        let t_end_ms = (time_ms + delay_ms + duration_ms) as u64;
        let supports_morph_options = had_text_paths && duration_ms > 0.0;

        if has_non_default_morph_options(morph_options) && !supports_morph_options {
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                kind.morph_warning().to_string(),
                Some(&label_str),
            );
        }

        let mut parsed =
            self.parse_text_properties(kind, &label_str, props, &eval_env, diagnostics);
        if kind == TextDeclarationKind::Text {
            self.fit_text(&label_str, props, &eval_env, diagnostics, &mut parsed)?;
        }
        if kind == TextDeclarationKind::Code {
            self.prepare_text_sources(
                kind,
                &label_str,
                props,
                &eval_env,
                diagnostics,
                &mut parsed,
            )?;
        }
        let spans =
            sources::parse_spans(props, &eval_env, &label_str, &parsed.text_content, diagnostics)?;

        // Pre-seed opacity for pre-keyframe first declarations without explicit opacity.
        let has_explicit_opacity = props.iter().any(|p| p.name == "opacity");
        let is_first_decl = !self.world.tracks.contains_key(&label_str);

        let track_id =
            std::sync::Arc::make_mut(&mut self.world).spawn(&label_str, kind.type_name());
        self.apply_initial_text_actor_state(
            track_id,
            &label_str,
            props,
            &eval_env,
            &parsed,
            is_first_decl,
            has_explicit_opacity,
            delay_ms,
            duration_ms,
            t_start_ms,
            diagnostics,
        );

        self.apply_remaining_text_properties(
            track_id,
            kind,
            &label_str,
            props,
            &eval_env,
            t_start_ms,
            t_end_ms,
            easing,
            diagnostics,
        );

        self.configure_text_component(
            track_id,
            kind,
            &parsed,
            spans,
            duration_ms,
            t_start_ms,
            t_end_ms,
            easing,
        );

        if kind == TextDeclarationKind::Counter {
            return self.process_counter_declaration(
                &label_str,
                props,
                &eval_env,
                diagnostics,
                &parsed,
                t_end_ms,
                easing,
                track_id,
            );
        }

        self.compile_and_apply_text_paths(
            track_id,
            kind,
            label,
            &label_str,
            &parsed,
            duration_ms,
            t_start_ms,
            t_end_ms,
            easing,
            supports_morph_options,
            morph_options,
            diagnostics,
        )
    }

    fn apply_initial_text_actor_state(
        &mut self,
        track_id: EntityId,
        label_str: &str,
        props: &[Property],
        eval_env: &Environment,
        parsed: &ParsedTextProperties,
        is_first_decl: bool,
        has_explicit_opacity: bool,
        delay_ms: f64,
        duration_ms: f64,
        t_start_ms: u64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let world = std::sync::Arc::make_mut(&mut self.world);
        let style = world.style.get_mut(track_id);
        let meta = world.meta.get_mut(track_id);
        if meta.first_seen_ms == u64::MAX {
            meta.first_seen_ms = t_start_ms;
        }

        if is_first_decl && !has_explicit_opacity && self.default_opacity != 1.0 {
            meta.hidden_by_default = true;
            style.opacity.ensure(1.0).add_keyframe(0, self.default_opacity, Easing::Linear);
        }

        if let Some(track_color) = parsed.initial_track_color {
            if delay_ms > 0.0 && duration_ms == 0.0 {
                preserve_instant_delayed_value(&mut style.color, t_start_ms);
            }
            style
                .color
                .ensure(DEFAULT_WHITE)
                .add_keyframe(t_start_ms, track_color, Easing::Linear);
        }

        let pos_props: Vec<Property> = if parsed.anchor_expr.is_none() {
            props.iter().filter(|p| p.name != "anchor").cloned().collect()
        } else {
            props.to_vec()
        };
        if let Some((binding, position)) = self.resolve_declaration_position_binding(
            label_str,
            &pos_props,
            eval_env,
            t_start_ms,
            diagnostics,
        ) {
            let geometry = std::sync::Arc::make_mut(&mut self.world).geometry.get_mut(track_id);
            if delay_ms > 0.0 && duration_ms == 0.0 {
                preserve_discrete_position_state_before(geometry, t_start_ms);
                preserve_instant_delayed_value(&mut geometry.position, t_start_ms);
            }
            apply_explicit_position_binding(geometry, t_start_ms, binding, position);
        }
    }

    fn configure_text_component(
        &mut self,
        track_id: EntityId,
        kind: TextDeclarationKind,
        parsed: &ParsedTextProperties,
        spans: Option<Vec<crate::timeline::animation_track::TextSpan>>,
        duration_ms: f64,
        t_start_ms: u64,
        t_end_ms: u64,
        easing: Easing,
    ) {
        std::sync::Arc::make_mut(&mut self.world).ensure_text(track_id);
        let plan = self.world.property_plan(track_id);
        let code_options =
            (kind == TextDeclarationKind::Code).then(|| animatix_text::CodeOptions {
                tab_width: plan
                    .sample_u32(
                        const { animatix_core::property::const_descriptor_id("tab_width") },
                        t_end_ms,
                        4,
                    )
                    .clamp(1, 32) as u8,
                line_numbers: plan.sample_bool(
                    const { animatix_core::property::const_descriptor_id("line_numbers") },
                    t_end_ms,
                    false,
                ),
                first_line: plan
                    .sample_u32(
                        const { animatix_core::property::const_descriptor_id("first_line") },
                        t_end_ms,
                        1,
                    )
                    .max(1),
                track_lines: true,
            });
        let text = std::sync::Arc::make_mut(&mut self.world)
            .text
            .get_mut(track_id)
            .expect("text component");
        if let Some(options) = code_options {
            text.code_options = options;
        }
        if parsed.code_diff {
            text.language.ensure(String::new()).add_keyframe(
                t_end_ms,
                "diff".into(),
                Easing::Linear,
            );
        }
        if let Some(spans) = spans {
            text.spans = spans;
        }
        if duration_ms == 0.0 {
            // A declaration at a future keyframe is a step. Fence the discrete
            // content before adding the new endpoint so it cannot interpolate
            // or cross-fade through the preceding interval.
            preserve_instant_delayed_value(&mut text.text_content, t_start_ms);
        } else {
            let start_value = text.text_content.get(t_start_ms, String::new());
            text.text_content.ensure(String::new()).add_keyframe(
                t_start_ms,
                start_value,
                Easing::Linear,
            );
        }
        Self::apply_text_track_keyframes(text, parsed, t_end_ms, easing, kind);
    }
}
