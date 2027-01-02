//! Actor declaration pipeline.

use super::helpers::ActorKeyframeTiming;
use super::prepare::ActorPrep;
use super::*;
use crate::ast::{InlineItem, Property};
use animatix_syntax::diagnostics::DiagnosticPresentation;
use props::DeclarationSeed;

mod isolation;
mod label_slot;
mod mask;
mod space_source;
pub(in crate::timeline::build) use mask::bind_mask_clips;
pub(in crate::timeline::build) use space_source::bind_space_sources;
mod props;

impl Timeline {
    /// Error when a later declaration reuses an existing scene-global label
    /// under a different parent. Same-parent re-declaration is legal morphing;
    /// cross-parent reuse silently moves the shared entity and leaves the old
    /// scope without that child.
    fn error_duplicate_label_parent(
        &mut self,
        label: &str,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
        decl_span: Option<crate::ast::Span>,
    ) {
        // A declaration without a parent leaves an existing actor where it is.
        let (Some(existing_id), Some(parent)) = (self.world.get_id(label), parent_label) else {
            return;
        };
        let previous = self.world.hierarchy(existing_id).parent.and_then(|id| self.world.label(id));
        if previous == Some(parent) {
            return;
        }
        let message = match previous {
            Some(previous) => format!(
                "Actor label '{label}' is already declared under '{previous}'; reusing it under \
                 '{parent}' re-parents it and leaves the old scope without that child"
            ),
            None => format!(
                "Actor label '{label}' is already declared at scene root; reusing it inside \
                 '{parent}' re-parents the shared actor"
            ),
        };
        let mut error =
            Diagnostic::error(DiagnosticCode::DuplicateLabel, DiagnosticPhase::Build, message)
                .with_presentation(DiagnosticPresentation::DuplicateLabelParent {
                    previous: previous.map(str::to_owned),
                    parent: parent.to_owned(),
                });
        let locate = |span: crate::ast::Span| {
            let path = span.file.and_then(|file| {
                self.env.function_context.as_ref()?.source_files.get(&file).cloned()
            });
            animatix_syntax::diagnostics::DiagnosticLocation {
                path,
                line: Some(span.start_line),
                column: Some(span.start_col),
                end_line: Some(span.end_line),
                end_col: Some(span.end_col),
                ..Default::default()
            }
        };
        if let Some(span) = decl_span {
            error.location = locate(span);
        }
        error.previous_declaration = self
            .world
            .hierarchy(existing_id)
            .reparented_at
            .clone()
            .or_else(|| self.world.decl_span(existing_id).copied().map(locate).map(Box::new))
            .filter(|location| location.line.is_some());
        std::sync::Arc::make_mut(&mut self.world)
            .hierarchy_mut(existing_id)
            .reparented_at = Some(Box::new(error.location.clone()));
        diagnostics.push(error.with_subject(label));
    }

    pub(crate) fn process_actor_decl(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        modifiers: &[Modifier],
        children: &[InlineItem],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
        decl_span: Option<crate::ast::Span>,
    ) {
        use animatix_core::spatial::{Domain, SpatialRole, role_for_type};
        let role = role_for_type(ty);
        if role.no_children() && !children.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("{ty} cannot contain children"),
                )
                .with_subject(label)
                .with_ast_span(decl_span),
            );
            return;
        }
        let outer = self.env.spatial_domain;
        let existing = self.world.get_id(label);
        let is_mounted_face_on_mixed_solid = role == SpatialRole::Plane
            && props.iter().any(|p| p.name == "mount")
            && parent_label.and_then(|p| self.world.get_id(p)).is_some_and(|id| {
                animatix_core::spatial::role_for_type(self.world.actor_type(id))
                    .allows_default_children_with_face_slots()
            });
        let domain = if is_mounted_face_on_mixed_solid {
            Domain::Model
        } else if parent_label.is_none()
            && let Some(id) = existing
            && let Some(parent) = self.world.hierarchy(id).parent
        {
            self.child_coordinate_domain(parent)
        } else {
            outer
        };
        if let Some(id) = existing
            && self.world.actor_type(id) != ty
            && (self.world.geometry(id).projection.is_some()
                || (role.model_only() || role == SpatialRole::Space)
                || domain == Domain::Model)
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Cannot change the spatial type of '{label}' from {} to {ty}",
                        self.world.actor_type(id)
                    ),
                )
                .with_subject(label)
                .with_ast_span(decl_span),
            );
            return;
        }
        if let (Some(id), Some(new_parent)) = (existing, parent_label) {
            let previous_parent = self.world.hierarchy(id).parent;
            let previous =
                previous_parent.map_or(Domain::Canvas, |p| self.child_coordinate_domain(p));
            if (previous == Domain::Model) != (domain == Domain::Model) {
                let old_parent =
                    previous_parent.and_then(|p| self.world.label(p)).unwrap_or("canvas");
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Cannot move '{label}' from '{old_parent}' to '{new_parent}' across model and drawing coordinates"),
                ).with_subject(label).with_ast_span(decl_span));
                return;
            }
        }
        self.env.spatial_domain = domain;
        let outer_render_style = self.style_preset.active_render_style;
        if let Some(prop) = props.iter().rev().find(|p| p.name == "render_style") {
            let evaluated = match &prop.value {
                crate::ast::Expr::Str(s) => Some(s.clone()),
                _ => match crate::timeline::utils::evaluate_expr(&prop.value, &self.env) {
                    Ok(crate::timeline::Value::Str(s)) => Some(s),
                    _ => match &prop.value {
                        crate::ast::Expr::Ident(s) => Some(s.clone()),
                        _ => None,
                    },
                },
            };
            if let Some(preset) = evaluated
                .as_deref()
                .and_then(crate::primitives::stylize::RenderStylePreset::parse_strict)
            {
                self.style_preset.active_render_style = Some(preset.as_str());
            }
        }
        let styled = self.style_declaration_props(label, ty, props, time_ms, diagnostics);
        let (sized, authored_root_size) = if parent_label.is_none() {
            super::prepare::resolve_root_size(styled.as_ref(), self.canvas_dimensions())
        } else {
            (std::borrow::Cow::Borrowed(styled.as_ref()), None)
        };
        let spatial = self.spatial_declaration(label, ty, &sized, time_ms, diagnostics);
        self.env.spatial_domain = domain.children(ty);
        let is_loft_child = parent_label.and_then(|p| self.world.get_id(p)).is_some_and(|id| {
            animatix_core::spatial::role_for_type(self.world.actor_type(id))
                == animatix_core::spatial::SpatialRole::Loft
        });
        let mut props = crate::timeline::projection::ordinary_props(ty, &sized, spatial.is_some());
        if is_loft_child {
            props.to_mut().retain(|p| p.name != "at");
        }
        let dimensions = spatial.as_ref().and_then(|g| g.face_dimensions(time_ms as u64));
        let slots = crate::timeline::projection::face_slots(
            ty,
            label,
            children,
            dimensions,
            self.faces_referenced,
            diagnostics,
        );
        let (slots, slot_clip_label) =
            mask::extract_mask_clip_slot(ty, label, &props, &slots, diagnostics);
        let (slots, has_label_slot) =
            label_slot::extract_label_slot(ty, label, &sized, &slots, diagnostics);
        self.process_sized_actor_decl(
            label,
            ty,
            &props,
            modifiers,
            &slots,
            spatial,
            time_ms,
            parent_label,
            diagnostics,
            decl_span,
        );
        self.record_loft_section_pose(parent_label, label, &sized, time_ms as u64);
        if let Some(clip_label) = slot_clip_label
            && let Some(mask_id) = self.world.get_id(label)
        {
            std::sync::Arc::make_mut(&mut self.world)
                .geometry_mut(mask_id)
                .extras_mut()
                .mask_clip = Some(Box::new(crate::timeline::animation_track::MaskClip {
                label: clip_label,
                id: None,
            }));
        }
        if has_label_slot && let Some(actor_id) = self.world.get_id(label) {
            std::sync::Arc::make_mut(&mut self.world)
                .geometry_mut(actor_id)
                .extras_mut()
                .has_label_slot = true;
        }
        if !animatix_core::spatial::role_for_type(ty).face_slots().is_empty() {
            for slot in animatix_core::spatial::role_for_type(ty).face_slots() {
                let face_label = format!("{label}.faces.{slot}");
                if let Some(face_id) = self.world.get_id(&face_label) {
                    let mut prov = self.world.provenance(face_id).cloned().unwrap_or_default();
                    if prov.synthesized.is_none() {
                        prov.synthesized =
                            Some(crate::timeline::world::SynthesizedOrigin::ExtrudedFace);
                        std::sync::Arc::make_mut(&mut self.world).set_provenance(face_id, prov);
                    }
                }
            }
        }
        self.env.spatial_domain = outer;
        self.style_preset.active_render_style = outer_render_style;
        // Scene statistics and legends recognize explicitly full-canvas shapes.
        if let Some(spec) = authored_root_size
            && let Some(id) = self.world.get_id(label)
            && self.world.caps(id).is_shape
        {
            std::sync::Arc::make_mut(&mut self.world).geometry.get_mut(id).size_spec = Some(spec);
        }
    }

    fn process_sized_actor_decl(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        modifiers: &[Modifier],
        children: &[InlineItem],
        spatial: Option<crate::timeline::projection::ProjectedGeometry>,
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
        decl_span: Option<crate::ast::Span>,
    ) {
        self.error_duplicate_label_parent(label, parent_label, diagnostics, decl_span);
        self.add_node(label.to_string(), parent_label);

        let was_unseen_prior =
            self.world.get_id(label).is_none_or(|id| self.world.first_seen(id) == u64::MAX);
        if spatial.is_none()
            && self.try_dispatch_prior(
                label,
                ty,
                props,
                modifiers,
                children,
                time_ms,
                parent_label,
                diagnostics,
                decl_span,
            )
        {
            if was_unseen_prior && let Some(track_id) = self.world.get_id(label) {
                let timing = self.declaration_timing(label, modifiers, time_ms, &mut Vec::new());
                {
                    let world = std::sync::Arc::make_mut(&mut self.world);
                    if timing.birth_entrance
                        == Some(crate::timeline::timing::BirthEntranceSpec::None)
                    {
                        world.set_explicit_no_entrance(track_id, true);
                    }
                    if let Some(crate::timeline::timing::ExitVerbSpec::Verb(exit_verb)) =
                        timing.exit_verb
                    {
                        let exit_dur = if timing.duration_authored && timing.duration_ms > 0.0 {
                            timing.duration_ms
                        } else {
                            350.0
                        };
                        let exit_ease = Easing::EaseIn;
                        world.set_default_exit(track_id, Some((exit_verb, exit_dur, exit_ease)));
                    }
                }
                let caps = self.world.caps(track_id);
                if let Some((t_eff, verb, dur_ms, opt_ease)) = self.plan_birth_entrance(
                    ty,
                    &caps,
                    parent_label,
                    !modifiers.is_empty(),
                    &timing,
                    time_ms,
                ) {
                    self.execute_birth_entrance(
                        track_id,
                        label,
                        t_eff,
                        verb,
                        dur_ms,
                        opt_ease,
                        diagnostics,
                    );
                }
            }
            return;
        }

        let model_children = spatial.is_some();
        let Some(prep) = self.prepare_actor_build(
            label,
            ty,
            props,
            if model_children { &[] } else { children },
            time_ms,
            parent_label,
            diagnostics,
        ) else {
            return;
        };
        self.finish_sized_actor_decl(
            label,
            ty,
            props,
            modifiers,
            children,
            spatial,
            time_ms,
            parent_label,
            diagnostics,
            decl_span,
            prep,
        );
    }

    /// Out-of-line tail after `prepare_actor_build` so declaration temporaries do
    /// not inflate recursive `Group` frames during child traversal.
    #[inline(never)]
    fn finish_sized_actor_decl(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        modifiers: &[Modifier],
        children: &[InlineItem],
        spatial: Option<crate::timeline::projection::ProjectedGeometry>,
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
        decl_span: Option<crate::ast::Span>,
        ActorPrep {
            caps,
            primitive,
            extracted,
            eval_env,
        }: ActorPrep,
    ) {
        let eval_env = eval_env
            .map(|boxed| *boxed)
            .unwrap_or_else(|| self.build_declaration_eval_env(ty, props, time_ms as u64));

        let timing = self.declaration_timing(label, modifiers, time_ms, diagnostics);
        if timing.duration_ms > 0.0 || timing.delay_ms > 0.0 {
            self.record_block_end_ms(time_ms + timing.delay_ms + timing.duration_ms);
        }
        let (t_start_ms, t_end_ms, easing) = (timing.t_start_ms, timing.t_end_ms, timing.easing);

        let DeclarationSeed {
            mut state,
            position,
            shape_type,
            vector_shape,
            legend_color: existing_legend_color,
            has_explicit_color,
            has_explicit_stroke,
        } = self.seed_declaration_property_state(
            label,
            ty,
            props,
            &eval_env,
            &caps,
            t_start_ms,
            diagnostics,
        );
        self.apply_scheme_default_colors(
            ty,
            &caps,
            has_explicit_color,
            has_explicit_stroke,
            &mut state,
        );
        self.apply_explicit_declaration_style_props(
            &mut state,
            label,
            props,
            &eval_env,
            &primitive,
            diagnostics,
        );

        self.warn_unknown_declaration_properties(label, ty, props, diagnostics);

        let legend_color = if has_explicit_color {
            Some(state.color)
        } else if has_explicit_stroke {
            Some(state.stroke_color)
        } else {
            existing_legend_color
        };

        Self::finalize_declaration_state(
            &mut state,
            ty,
            &caps,
            &primitive,
            props,
            has_explicit_color,
            has_explicit_stroke,
            vector_shape,
        );

        let vello_paths = self.generate_actor_paths(
            label,
            ty,
            caps,
            state.size,
            state.line_from,
            state.line_to,
            state.arc_angles,
            state.color,
            state.stroke_width,
            state.stroke_color,
            state.fill_opacity,
            &extracted,
            &eval_env,
            &state.vector_shape_state,
            parent_label,
        );

        self.warn_layout_managed_position(label, parent_label, &extracted, props, diagnostics);

        let position_binding = self.resolve_declaration_position_binding(
            label,
            props,
            &eval_env,
            t_start_ms,
            diagnostics,
        );

        let is_first_unseen_decl = self
            .world
            .get_id(label)
            .is_none_or(|id| self.world.meta(id).first_seen_ms == u64::MAX);
        let frame = self.begin_actor_decl(label, ty, props, decl_span);
        let track_id = frame.track_id;
        self.bind_declared_line_endpoints(
            track_id,
            props,
            &eval_env,
            (t_start_ms, t_end_ms, easing),
            diagnostics,
            label,
        );
        self.apply_spawned_declaration_props(
            track_id,
            &caps,
            &primitive,
            legend_color,
            &extracted,
            props,
            &eval_env,
            label,
            t_start_ms,
            t_end_ms,
            easing,
            diagnostics,
            &mut state,
        );

        // Non-empty layout containers are pre-spawned by `spawn_actor_children_host`
        // before `begin_actor_decl`, so only `first_seen_ms == u64::MAX` reveals their
        // true first declaration. Seed `hidden_by_default` exclusively on `backdrop: true`
        // layout containers (keeping plain `Group`, `Filter`, and transparent layout
        // containers at `opacity = 1.0` so child entrances never double-multiply).
        if is_first_unseen_decl
            && !frame.has_explicit_opacity
            && self.default_opacity != 1.0
            && primitive.is_layout_container()
            && crate::timeline::actions::container_has_own_backdrop(self, track_id)
        {
            let world = std::sync::Arc::make_mut(&mut self.world);
            world.meta_mut(track_id).hidden_by_default = true;
            world.style_mut(track_id).opacity.ensure(1.0).add_keyframe(
                0,
                self.default_opacity,
                Easing::Linear,
            );
            state.opacity = self.default_opacity;
        }

        let birth_plan = if is_first_unseen_decl {
            self.plan_birth_entrance(
                ty,
                &caps,
                parent_label,
                !modifiers.is_empty(),
                &timing,
                time_ms,
            )
        } else {
            None
        };
        if is_first_unseen_decl {
            self.record_birth_motion_meta(track_id, &timing);
        }
        let finish_timing = if is_first_unseen_decl && timing.birth_entrance.is_some() {
            ActorKeyframeTiming::static_at(time_ms.round().max(0.0) as u64)
        } else {
            timing
        };
        let values = state.into_keyframe_values(position, shape_type, vello_paths);
        self.finish_actor_decl(
            &frame,
            primitive.is_layout_container(),
            position_binding,
            parent_label,
            &finish_timing,
            values,
        );

        self.finish_spatial_decl(
            track_id,
            label,
            ty,
            decl_span,
            props,
            children,
            spatial,
            time_ms,
            diagnostics,
        );
        if caps.transcript {
            super::super::speech::attach_transcript_from_props(
                self,
                label,
                props,
                &eval_env,
                diagnostics,
            );
        }

        self.write_extension_properties_for_decl(label, ty, props, modifiers, time_ms, diagnostics);
        self.sync_along_and_actor_path(track_id, label, props, time_ms, &eval_env, diagnostics);
        self.finalize_actor_container(label, ty, props, time_ms, parent_label, diagnostics);

        if let Some((t_eff, verb, dur_ms, opt_ease)) = birth_plan {
            self.execute_birth_entrance(
                track_id,
                label,
                t_eff,
                verb,
                dur_ms,
                opt_ease,
                diagnostics,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_spatial_decl(
        &mut self,
        track_id: EntityId,
        label: &str,
        ty: &str,
        decl_span: Option<crate::ast::Span>,
        props: &[Property],
        children: &[InlineItem],
        spatial: Option<crate::timeline::projection::ProjectedGeometry>,
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        if let Some(geometry) = spatial {
            let role = animatix_core::spatial::role_for_type(ty);
            let has_faces = geometry.has_faces();
            // Model children may read an earlier sibling's face in scene coordinates.
            // Install the complete parent pose (including its 2D placement) first.
            std::sync::Arc::make_mut(&mut self.world).geometry_mut(track_id).projection =
                Some(Box::new(geometry));
            if has_faces {
                let solids = self
                    .env
                    .spatial_face_solids
                    .get_or_insert_with(|| std::sync::Arc::new(std::collections::HashMap::new()));
                std::sync::Arc::make_mut(solids).insert(label.to_string(), role);
            } else {
                self.clear_spatial_face_host(label, track_id);
            }
            if role == animatix_core::spatial::SpatialRole::Space {
                let eval_env = self.build_eval_env(time_ms as u64);
                self.set_space_source(track_id, props, &eval_env, diagnostics);
            }
            if role.leaf_in_model() && !children.is_empty() {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("{ty} cannot contain children in model space"),
                    )
                    .with_subject(label)
                    .with_ast_span(decl_span),
                );
            } else {
                if has_faces
                    && !children.is_empty()
                    && !self.declared_face_hosts.contains(&track_id)
                {
                    self.declared_face_hosts.push(track_id);
                }
                self.process_inline_items(time_ms, children, label, diagnostics);
                if has_faces {
                    self.sync_declared_face_host(label, track_id, role);
                }
            }
        } else {
            self.clear_spatial_face_host(label, track_id);
        }
    }

    fn record_birth_motion_meta(&mut self, track_id: EntityId, timing: &ActorKeyframeTiming) {
        let world = std::sync::Arc::make_mut(&mut self.world);
        if timing.birth_entrance == Some(crate::timeline::timing::BirthEntranceSpec::None) {
            world.set_explicit_no_entrance(track_id, true);
        }
        if let Some(crate::timeline::timing::ExitVerbSpec::Verb(exit_verb)) = timing.exit_verb {
            let exit_dur = if timing.duration_authored && timing.duration_ms > 0.0 {
                timing.duration_ms
            } else {
                350.0
            };
            world.set_default_exit(track_id, Some((exit_verb, exit_dur, Easing::EaseIn)));
        }
    }

    pub(in crate::timeline) fn clear_spatial_face_host(&mut self, label: &str, track_id: EntityId) {
        if self.env.spatial_face_solids.as_deref().is_some_and(|m| m.contains_key(label))
            && let Some(solids) = self.env.spatial_face_solids.as_mut()
        {
            std::sync::Arc::make_mut(solids).remove(label);
        }
        if !self.declared_face_hosts.is_empty() {
            self.declared_face_hosts.retain(|&id| id != track_id);
        }
    }

    fn sync_declared_face_host(
        &mut self,
        label: &str,
        track_id: EntityId,
        role: animatix_core::spatial::SpatialRole,
    ) {
        let has_face_child = role
            .face_slots()
            .iter()
            .any(|slot| self.world.get_id(&format!("{label}.faces.{slot}")).is_some());
        if has_face_child {
            if !self.declared_face_hosts.contains(&track_id) {
                self.declared_face_hosts.push(track_id);
            }
        } else if !self.declared_face_hosts.is_empty() {
            self.declared_face_hosts.retain(|&id| id != track_id);
        }
    }

    fn declaration_timing(
        &self,
        label: &str,
        modifiers: &[Modifier],
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> ActorKeyframeTiming {
        let ParsedTimingModifiers {
            duration_ms,
            delay_ms,
            duration_authored,
            easing,
            ease_authored,
            morph_options,
            birth_entrance,
            exit_verb,
            stagger_ms,
            ..
        } = self.resolve_timing_modifiers(
            modifiers,
            ModifierHost::ActorDeclaration,
            Some(label),
            None,
            diagnostics,
        );
        let t_start_ms = (time_ms + delay_ms) as u64;
        let t_end_ms = (time_ms + delay_ms + duration_ms) as u64;
        let supports_morph_options =
            self.validate_decl_morph_options(label, duration_ms, morph_options, diagnostics);

        ActorKeyframeTiming {
            t_start_ms,
            t_end_ms,
            easing,
            duration_ms,
            delay_ms,
            supports_morph_options,
            morph_options,
            duration_authored,
            ease_authored,
            birth_entrance,
            exit_verb,
            stagger_ms,
        }
    }

    fn validate_decl_morph_options(
        &self,
        label: &str,
        duration_ms: f64,
        morph_options: crate::timeline::morph::MorphOptions,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let supports_morph_options = self
            .world
            .get_id(label)
            .map(|id| self.world.shape_or_default(id))
            .and_then(|shape| shape.vector_paths.as_deref())
            .map(|track| !track.keyframes.is_empty())
            .unwrap_or(false)
            && duration_ms > 0.0;
        if has_non_default_morph_options(morph_options) && !supports_morph_options {
            push_modifier_diagnostic(
                diagnostics,
                DiagnosticCode::InvalidModifierValue,
                "Morph-specific modifiers on actor declarations require a path-morphing re-declaration with non-zero duration; ignoring them for now."
                    .to_string(),
                Some(label),
            );
        }
        supports_morph_options
    }

    fn plan_birth_entrance(
        &mut self,
        ty: &str,
        caps: &animatix_core::caps::ActorCaps,
        parent_label: Option<&str>,
        has_own_modifiers: bool,
        timing: &ActorKeyframeTiming,
        time_ms: f64,
    ) -> Option<(u64, &'static str, f64, Option<Easing>)> {
        use crate::timeline::timing::BirthEntranceSpec;
        if parent_label.is_some() && !has_own_modifiers {
            return None;
        }
        let is_exempt = matches!(
            ty,
            "Backdrop"
                | "Atmosphere"
                | "Filter"
                | "Camera"
                | "Audio"
                | "Captions"
                | "Cue"
                | "Anchor"
        );
        let verb = match timing.birth_entrance {
            Some(BirthEntranceSpec::None) => return None,
            Some(BirthEntranceSpec::Verb(v)) => {
                if is_exempt {
                    return None;
                }
                v
            },
            Some(BirthEntranceSpec::Semantic) => {
                if is_exempt {
                    return None;
                }
                Self::semantic_birth_verb(caps)
            },
            None => return None,
        };

        let stagger_offset_ms = if parent_label.is_none() {
            if let Some(step) = timing.stagger_ms {
                let offset = step * (self.active_block_birth_index as f64);
                self.active_block_birth_index += 1;
                offset
            } else {
                0.0
            }
        } else {
            0.0
        };

        let (default_dur, default_ease) = Self::default_birth_timing(verb);
        let dur_ms = if timing.duration_authored && timing.duration_ms > 0.0 {
            timing.duration_ms
        } else {
            default_dur
        };
        let t_eff = (time_ms + timing.delay_ms + stagger_offset_ms).round().max(0.0) as u64;
        self.record_block_end_ms(t_eff as f64 + dur_ms);
        let opt_ease = Some(if timing.ease_authored {
            timing.easing
        } else {
            default_ease
        });
        Some((t_eff, verb, dur_ms, opt_ease))
    }

    fn semantic_birth_verb(caps: &animatix_core::caps::ActorCaps) -> &'static str {
        use animatix_core::caps::{PlotKind, ShapeKind, TextKind};
        if caps.stroke_primary
            || caps.callout
            || caps.connector
            || matches!(
                caps.shape,
                Some(ShapeKind::Line | ShapeKind::Arrow | ShapeKind::Path | ShapeKind::Polygon)
            )
            || matches!(caps.plot, Some(PlotKind::Curve))
        {
            "draw_in"
        } else if matches!(caps.text, Some(TextKind::Math | TextKind::Code)) {
            "wipe_in"
        } else {
            "settle_in"
        }
    }

    fn default_birth_timing(verb: &str) -> (f64, Easing) {
        match verb {
            "settle_in" => (350.0, Easing::EaseOut),
            "draw_in" => (450.0, Easing::EaseOut),
            "wipe_in" | "reveal_in" => (420.0, Easing::EaseOut),
            "pop_in" => (400.0, Easing::EaseOut),
            "grow_in" => (380.0, Easing::EaseOut),
            _ => (320.0, Easing::EaseOut),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_birth_entrance(
        &mut self,
        track_id: EntityId,
        label: &str,
        t_eff: u64,
        verb: &'static str,
        dur_ms: f64,
        opt_ease: Option<Easing>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let target_opacity = {
            let authored = self.world.style(track_id).opacity.last(1.0);
            if authored > 0.0 { authored } else { 1.0 }
        };
        if t_eff > 0 {
            let world = std::sync::Arc::make_mut(&mut self.world);
            world.meta_mut(track_id).hidden_by_default = true;
            let opacity = world.style_mut(track_id).opacity.ensure(1.0);
            opacity.keyframes_mut().clear();
            opacity.add_keyframe(0, 0.0, Easing::Linear);
            opacity.add_keyframe(t_eff.saturating_sub(1), 0.0, Easing::Linear);
        }
        let mut mods = vec![Modifier {
            name: Some("duration".to_string()),
            value: Expr::Duration(dur_ms / 1000.0),
        }];
        if let Some(easing) = opt_ease {
            mods.push(Modifier {
                name: Some("ease".to_string()),
                value: crate::timeline::timing::easing_to_expr(easing),
            });
        }
        let invocation = crate::timeline::actions::BuiltinInvocation {
            verb: verb.to_string(),
            targets: vec![label.to_string()],
            target_index: vec![None],
            target_index_position: vec![None],
            args: vec![],
            modifiers: mods,
            byte_span: None,
        };
        if let Some(kind) = animatix_core::builtins::callable::TimelineBuiltin::from_name(verb) {
            use crate::timeline::actions::registry::BuiltinAction;
            kind.execute(&invocation, t_eff as f64, self, diagnostics);
        }
        if t_eff > 0
            && (target_opacity - 1.0).abs() > f32::EPSILON
            && let Some(track) =
                std::sync::Arc::make_mut(&mut self.world).style_mut(track_id).opacity.as_mut()
            && let Some(last_t) = track.last_keyframe_time()
            && last_t >= t_eff
            && let Some((val, _)) = track.keyframes_mut().get_mut(&last_t)
            && (*val - 1.0).abs() <= f32::EPSILON
        {
            *val = target_opacity;
        }
    }
}
