//! Extension and plot actor build helpers.

use super::super::plot::ProcessedPlotActor;
use super::helpers::{ActorKeyframeTiming, ActorKeyframeValues};
use super::*;
use crate::ast::{InlineItem, Property};

impl Timeline {
    pub(super) fn apply_extension_common_properties(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        modifiers: &[Modifier],
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let eval_env = self.build_eval_env(time_ms as u64);
        if let Some((binding, bound_position)) = self.resolve_declaration_position_binding(
            label,
            props,
            &eval_env,
            time_ms as u64,
            diagnostics,
        ) && let Some(id) = self.world.get_id(label)
        {
            let t_start_ms = time_ms as u64;
            let geometry = std::sync::Arc::make_mut(&mut self.world).geometry_mut(id);
            preserve_discrete_position_state_before(geometry, t_start_ms);
            set_track_position_binding(geometry, t_start_ms, binding);
            if let Some(bound_position) = bound_position {
                geometry.position.ensure([0.0, 0.0]).add_keyframe(
                    t_start_ms,
                    bound_position,
                    Easing::Linear,
                );
            }
            mark_track_manual_position(geometry, t_start_ms);
        }

        let _ = (ty, modifiers);
        for prop in props {
            match prop.name.as_str() {
                "opacity" => {
                    if let Ok(crate::timeline::Value::Num(v)) =
                        super::evaluate_expr(&prop.value, &eval_env)
                        && let Some(id) = self.world.get_id(label)
                    {
                        std::sync::Arc::make_mut(&mut self.world)
                            .style_mut(id)
                            .opacity
                            .ensure(1.0)
                            .add_keyframe(time_ms as u64, v.clamp(0.0, 1.0) as f32, Easing::Linear);
                    }
                },
                "size" => {
                    if let Ok(crate::timeline::Value::Vec2(v)) =
                        super::evaluate_expr(&prop.value, &eval_env)
                        && let Some(id) = self.world.get_id(label)
                    {
                        let geometry = std::sync::Arc::make_mut(&mut self.world).geometry_mut(id);
                        geometry
                            .size
                            .ensure(crate::timeline::DEFAULT_LAYOUT_HALF_SIZE)
                            .add_keyframe(
                                time_ms as u64,
                                [v[0] as f32, v[1] as f32],
                                Easing::Linear,
                            );
                    }
                },
                _ => {}, // Remaining properties write through property plan slots.
            }
        }
    }

    pub(super) fn write_extension_properties_for_decl(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        modifiers: &[Modifier],
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(ctx) = self.extensions.clone() else {
            return;
        };
        let primitive = self.primitive_registry.find(ty);
        if !props.iter().any(|prop| {
            ctx.property_spec(ty, &prop.name).is_some()
                || primitive.is_some_and(|primitive| primitive.declares_property(&prop.name))
        }) {
            return;
        }

        let ParsedTimingModifiers {
            duration_ms,
            delay_ms,
            easing,
            ..
        } = self.resolve_timing_modifiers(
            modifiers,
            ModifierHost::ActorDeclaration,
            Some(label),
            None,
            diagnostics,
        );
        if duration_ms > 0.0 || delay_ms > 0.0 {
            let end_ms = time_ms + delay_ms + duration_ms;
            if end_ms.is_finite() {
                self.current_block_max_end_ms = self.current_block_max_end_ms.max(end_ms);
            }
        }
        let t_start_ms = (time_ms + delay_ms) as u64;
        let t_end_ms = (time_ms + delay_ms + duration_ms) as u64;
        let eval_env = self.build_eval_env(time_ms as u64);
        let Some(track_id) = self.world.tracks.get_id(label) else {
            return;
        };
        let actor_caps = self.world.caps(track_id);

        for prop in props {
            let subject = format!("{}.{}", label, prop.name);
            if ctx.property_spec(ty, &prop.name).is_none()
                && let Some(schema) =
                    crate::timeline::property_registry::lookup_property(&prop.name)
            {
                if primitive.is_some_and(|primitive| primitive.declares_property(&prop.name))
                    && let Some(pv) = crate::timeline::property_engine::parse_property_value(
                        schema.value_type,
                        &prop.value,
                        &eval_env,
                        diagnostics,
                        &subject,
                    )
                {
                    std::sync::Arc::make_mut(&mut self.world).write_property_field(
                        track_id,
                        schema.field_for_actor(&actor_caps, ty),
                        pv,
                        t_start_ms,
                        t_end_ms,
                        easing,
                        diagnostics,
                    );
                }
                continue;
            }
            let Some(spec) = ctx.property_spec(ty, &prop.name) else {
                continue;
            };
            if let Some(pv) = crate::timeline::property_engine::parse_extension_property_value(
                spec.kind,
                spec.ty.as_ref(),
                &prop.value,
                &eval_env,
                diagnostics,
                &subject,
            ) {
                crate::timeline::property_engine::write_extension_property_slot(
                    std::sync::Arc::make_mut(&mut self.world).property_plan_mut(track_id),
                    &ctx,
                    ty,
                    &prop.name,
                    pv,
                    t_start_ms,
                    t_end_ms,
                    easing,
                );
            }
        }
    }

    /// Route dash and gradient properties through the generic engine: plot
    /// keyframes do not carry them, but `Applicable::AllStrokePaths` includes
    /// `PlotCurve` and `stamp_stroke_decoration` reads the track at frame time.
    pub(super) fn insert_plot_decoration_keyframes(
        style: &mut crate::timeline::StyleTracks,
        props: &[Property],
        eval_env: &Environment,
        label: &str,
        t_start_ms: u64,
        t_end_ms: u64,
        easing: Easing,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        const PLOT_DECORATIONS: [&str; 6] = [
            "dash_pattern",
            "dash_offset",
            "fill_gradient",
            "stroke_gradient",
            "gradient_extend",
            "gradient_space",
        ];
        for prop in props {
            if !PLOT_DECORATIONS.contains(&prop.name.as_str()) {
                continue;
            }
            let Some(schema) = crate::timeline::property_registry::lookup_property(&prop.name)
            else {
                continue;
            };
            let subject = format!("{label}.{}", prop.name);
            let default_caps = animatix_core::builtins::caps_for_type("PlotCurve")
                .expect("PlotCurve must exist in builtin catalog");
            let pv_default = schema.default_value(&default_caps);
            let has_duration = t_end_ms > t_start_ms;
            let has_delay = t_start_ms > 0 && !has_duration;
            if let Some(pv) = crate::timeline::property_engine::parse_property_value(
                schema.value_type,
                &prop.value,
                eval_env,
                diagnostics,
                &subject,
            ) {
                use crate::timeline::property_engine::{
                    write_f32_into, write_f32_list_into, write_gradient_into, write_string_into,
                };
                match schema.field {
                    crate::timeline::ActorField::DashPattern => write_f32_list_into(
                        &mut style.extras_mut().dash_pattern,
                        pv,
                        t_start_ms,
                        t_end_ms,
                        easing,
                        match pv_default {
                            PropertyValue::F32List(d) => d,
                            _ => Vec::new(),
                        },
                        has_duration,
                        has_delay,
                    ),
                    crate::timeline::ActorField::DashOffset => write_f32_into(
                        &mut style.extras_mut().dash_offset,
                        pv,
                        t_start_ms,
                        t_end_ms,
                        easing,
                        match pv_default {
                            PropertyValue::F32(d) => d,
                            _ => 0.0,
                        },
                        has_duration,
                        has_delay,
                    ),
                    crate::timeline::ActorField::FillGradient => write_gradient_into(
                        &mut style.extras_mut().fill_gradient,
                        pv,
                        t_start_ms,
                        t_end_ms,
                        easing,
                        match pv_default {
                            PropertyValue::Gradient(d) => d,
                            _ => Default::default(),
                        },
                        has_duration,
                        has_delay,
                    ),
                    crate::timeline::ActorField::StrokeGradient => write_gradient_into(
                        &mut style.extras_mut().stroke_gradient,
                        pv,
                        t_start_ms,
                        t_end_ms,
                        easing,
                        match pv_default {
                            PropertyValue::Gradient(d) => d,
                            _ => Default::default(),
                        },
                        has_duration,
                        has_delay,
                    ),
                    crate::timeline::ActorField::GradientExtend => write_string_into(
                        &mut style.extras_mut().gradient_extend,
                        pv,
                        t_start_ms,
                        t_end_ms,
                        easing,
                        match pv_default.clone() {
                            PropertyValue::String(d) | PropertyValue::Enum(d) => d,
                            _ => String::new(),
                        },
                        has_duration,
                        has_delay,
                    ),
                    crate::timeline::ActorField::GradientSpace => write_string_into(
                        &mut style.extras_mut().gradient_space,
                        pv,
                        t_start_ms,
                        t_end_ms,
                        easing,
                        match pv_default.clone() {
                            PropertyValue::String(d) | PropertyValue::Enum(d) => d,
                            _ => String::new(),
                        },
                        has_duration,
                        has_delay,
                    ),
                    _ => {}, // Fields not bound to style are written by their dedicated component stores.
                }
            }
        }
    }

    /// Dispatch method for plot actor kinds (called from Primitive::build impl)
    pub fn process_plot_actor_dispatch(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        modifiers: &[Modifier],
        children: &[InlineItem],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if animatix_core::builtins::caps_for_type(ty).is_none() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::UnknownActorType,
                    DiagnosticPhase::Build,
                    super::unknown_actor_type_message(ty),
                )
                .with_subject(label),
            );
            return;
        }

        // `add_node` requires an existing plot parent. Seed hidden-by-default opacity
        // before capturing any start state.
        let frame = self.begin_actor_decl(label, ty, props, None);
        let existing_track_id = frame.track_id;

        if let Some(processed) = self.process_plot_actor(
            label,
            ty,
            props,
            time_ms,
            parent_label,
            children,
            diagnostics,
            existing_track_id,
        ) {
            self.finish_plot_actor_dispatch(
                label,
                props,
                modifiers,
                time_ms,
                parent_label,
                diagnostics,
                frame,
                existing_track_id,
                processed,
            );
        }
    }

    /// Keyframe a resolved plot declaration onto the track the prologue spawned.
    fn finish_plot_actor_dispatch(
        &mut self,
        label: &str,
        props: &[Property],
        modifiers: &[Modifier],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
        frame: super::helpers::ActorDeclFrame,
        existing_track_id: crate::timeline::EntityId,
        processed: ProcessedPlotActor,
    ) {
        let ProcessedPlotActor {
            initial_size,
            line_from,
            line_to,
            arc_angles,
            color,
            stroke_width,
            stroke_color,
            stroke_progress,
            fill_opacity,
            shape_type,
            vello_paths,
            procedural_plot,
            tick_label_data,
            bar_layout,
            bar_data,
            color_scale,
        } = processed;

        let mut position = self.world.geometry(existing_track_id).position.last([0.0, 0.0]);
        let eval_env = self.build_eval_env(time_ms as u64);
        for prop in props {
            if (prop.name == "at" || prop.name == "position")
                && let Ok(super::Value::Vec2(pos)) = super::evaluate_expr(&prop.value, &eval_env)
            {
                position = [pos[0] as f32, pos[1] as f32];
            }
        }

        // Use the common binding path so plots honor scene anchors, offsets, and relative placement.
        let position_binding = self.resolve_declaration_position_binding(
            label,
            props,
            &eval_env,
            time_ms as u64,
            diagnostics,
        );
        let size = initial_size;
        // Explicit opacity wins. Otherwise default only on first declaration;
        // re-declarations keep prior opacity, including values such as 0.05.
        let existing_opacity = self.world.style(frame.track_id).opacity.last(1.0);
        let mut opacity = self.declaration_opacity(
            frame.is_first_decl,
            frame.has_explicit_opacity,
            existing_opacity,
        );
        if let Some(prop) = props.iter().find(|p| p.name == "opacity") {
            let subject = format!("{}.{}", label, prop.name);
            opacity =
                evaluate_expr_with_lookup_diagnostic(&prop.value, &eval_env, diagnostics, &subject)
                    .unwrap_or(Value::Num(1.0))
                    .as_num() as f32;
        }

        let ParsedTimingModifiers {
            duration_ms,
            delay_ms,
            easing,
            ..
        } = self.resolve_timing_modifiers(
            modifiers,
            ModifierHost::ActorDeclaration,
            Some(label),
            None,
            diagnostics,
        );
        if duration_ms > 0.0 || delay_ms > 0.0 {
            let end_ms = time_ms + delay_ms + duration_ms;
            if end_ms.is_finite() {
                self.current_block_max_end_ms = self.current_block_max_end_ms.max(end_ms);
            }
        }
        let t_start_ms = (time_ms + delay_ms) as u64;
        let t_end_ms = (time_ms + delay_ms + duration_ms) as u64;

        // Re-declare onto the entity already prepared by the prologue.
        let track_id = existing_track_id;
        // Plot-family declarations own the payload, including clearing it on re-declaration.
        let payload = std::sync::Arc::make_mut(&mut self.world).ensure_plot_payload(track_id);
        payload.procedural_plot = procedural_plot;
        payload.bar_layout = bar_layout;
        payload.bar_data = bar_data;
        if color_scale.is_some() {
            payload.color_scale = color_scale;
        }

        // Seed only missing parameter tracks so re-declarations preserve keyframes.
        self.seed_plot_param_tracks(track_id);

        // Plot hosts are neither layout containers nor Rects; retain their corner/dash tracks.
        let corner_radius = self.world.shape_or_default(track_id).corner_radius.last(0.0);
        let style_extras = self.world.style(track_id).extras();
        let dash_pattern = style_extras.map_or_else(Vec::new, |e| e.dash_pattern.last(Vec::new()));
        let dash_offset = style_extras.map_or(0.0, |e| e.dash_offset.last(0.0));
        let timing =
            ActorKeyframeTiming::plain(t_start_ms, t_end_ms, easing, duration_ms, delay_ms);
        let plot_swatch = if stroke_color[3] > 0.0 {
            stroke_color
        } else {
            color
        };
        let values = ActorKeyframeValues {
            position,
            size,
            line_from,
            line_to,
            arc_angles,
            corner_radius,
            color,
            shape_type,
            opacity,
            stroke_width,
            stroke_color,
            stroke_progress,
            fill_opacity,
            dash_pattern,
            dash_offset,
            vello_paths,
        };
        self.finish_actor_decl(
            &frame,
            false, // plot hosts are never layout containers
            position_binding,
            parent_label,
            &timing,
            values,
        );

        Self::insert_plot_decoration_keyframes(
            std::sync::Arc::make_mut(&mut self.world).style.get_mut(track_id),
            props,
            &eval_env,
            label,
            t_start_ms,
            t_end_ms,
            easing,
            diagnostics,
        );

        let actor_caps = self.world.caps(track_id);
        if !actor_caps.plot_host
            && props
                .iter()
                .any(|p| matches!(p.name.as_str(), "color" | "stroke" | "stroke_color"))
        {
            std::sync::Arc::make_mut(&mut self.world).ensure_legend(track_id).color =
                Some(plot_swatch);
        }
        let actor_type = self.world.actor_type(track_id).to_string();
        let own_props = animatix_core::builtins::catalog_lookup(&actor_type)
            .map_or(&[][..], |info| info.own_properties);
        for prop in props {
            if self
                .world
                .procedural_plot(track_id)
                .is_some_and(|plot| plot.params.iter().any(|(name, _)| name == &prop.name))
            {
                continue;
            }
            let Some(schema) = crate::timeline::property_registry::lookup_property(&prop.name)
            else {
                continue;
            };
            if !schema.applicable.includes(&actor_caps, &actor_type)
                && !own_props.contains(&prop.name.as_str())
            {
                continue;
            }
            let field = schema.field_for_actor(&actor_caps, &actor_type);
            let crate::timeline::ActorField::Tagged(_) = field else {
                continue;
            };
            let prop_subject = format!("{label}.{}", prop.name);
            if let Some(pv) = crate::timeline::property_engine::parse_property_value(
                schema.value_type_for_actor(&actor_type),
                &prop.value,
                &eval_env,
                diagnostics,
                &prop_subject,
            ) {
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

        // Axis and bar labels share a builder and differ only in suffix, position, and text.
        if let Some(ref tick_data) = tick_label_data {
            self.spawn_plot_tick_labels(label, tick_data, time_ms, diagnostics);
        }
    }

    /// Seed `plot_param_tracks` from a procedural plot's initial parameters.
    fn seed_plot_param_tracks(&mut self, track_id: crate::timeline::EntityId) {
        let param_names: Vec<(String, f64)> = self
            .world
            .procedural_plot(track_id)
            .map(|plot| plot.params.iter().map(|(n, v)| (n.clone(), *v)).collect())
            .unwrap_or_default();
        if !param_names.is_empty() {
            let param_tracks = &mut std::sync::Arc::make_mut(&mut self.world)
                .ensure_plot_payload(track_id)
                .plot_param_tracks;
            for (name, default_val) in param_names {
                param_tracks.entry(name).or_insert_with(|| {
                    let mut t = super::PropertyTrack::new(default_val);
                    t.add_keyframe(0, default_val, super::Easing::Linear);
                    t
                });
            }
        }
    }

    /// Lower a plot declaration's axis and bar labels into `Text` children.
    fn spawn_plot_tick_labels(
        &mut self,
        label: &str,
        tick_data: &super::super::plot::TickLabelData,
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut tick_actors: Vec<(String, f64, f64, String)> = Vec::new();
        for (i, (sx, sy, text)) in tick_data.x_labels.iter().enumerate() {
            tick_actors.push((format!("{}_tick_x_{}", label, i), *sx, *sy, text.clone()));
        }
        for (i, (sx, sy, text)) in tick_data.y_labels.iter().enumerate() {
            tick_actors.push((format!("{}_tick_y_{}", label, i), *sx, *sy, text.clone()));
        }
        for (i, &(sx, sy, ref text)) in tick_data.bar_labels.iter().enumerate() {
            tick_actors.push((format!("{}_bar_label_{}", label, i), sx, sy, text.clone()));
        }

        for (child_label, sx, sy, text) in tick_actors {
            self.spawn_plot_label_with_size(
                label,
                &child_label,
                [sx, sy],
                text,
                tick_data.font_size,
                time_ms,
                diagnostics,
            );
        }
    }

    pub(crate) fn spawn_plot_label(
        &mut self,
        parent: &str,
        label: &str,
        [x, y]: [f64; 2],
        text: String,
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.spawn_plot_label_with_size(parent, label, [x, y], text, None, time_ms, diagnostics);
    }

    fn spawn_plot_label_with_size(
        &mut self,
        parent: &str,
        label: &str,
        [x, y]: [f64; 2],
        text: String,
        font_size: Option<f64>,
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut props = vec![
            Property::new("text", Expr::Str(text)),
            Property::new("at", Expr::Tuple(vec![Expr::Num(x), Expr::Num(y)])),
            Property::new("coord", Expr::Ident("local".into())),
            Property::new("font_size", Expr::Num(font_size.unwrap_or(10.0))),
            Property::new(
                "color",
                Expr::Path(vec![
                    "theme".into(),
                    "color".into(),
                    if font_size.is_some() {
                        "ink_secondary"
                    } else {
                        "ink_muted"
                    }
                    .into(),
                ]),
            ),
        ];
        if font_size.is_some() {
            props.push(Property::new("role", Expr::Str("note".into())));
        }
        // The text builder already reports declaration diagnostics.
        let _ = self.process_text_actor_decl(
            "Text",
            label,
            &props,
            &[],
            time_ms,
            Some(parent),
            diagnostics,
        );
        if let Some(entity_id) = self.world.get_id(label) {
            let parent_is_bar_chart = self.world.get_id(parent).is_some_and(|pid| {
                animatix_core::builtins::catalog::catalog_lookup(self.world.actor_type(pid))
                    .is_some_and(|info| {
                        info.archetype.plot_kind() == Some(animatix_core::caps::PlotKind::BarChart)
                    })
            });
            let generator = if parent_is_bar_chart || label.contains("_bar_label_") {
                "BarChart"
            } else {
                "Graph"
            };
            let mut prov = self.world.provenance(entity_id).cloned().unwrap_or_default();
            prov.synthesized =
                Some(crate::timeline::world::SynthesizedOrigin::PlotHelper { generator });
            std::sync::Arc::make_mut(&mut self.world).set_provenance(entity_id, prov);
        }
    }
}
