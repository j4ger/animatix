//! Early dispatch, prepare state, size spec and position binding helpers.

use super::*;
use crate::ast::{Expr, InlineItem, Property};
use crate::timeline::animation_track::GeometryTracks;

/// Resolve root size axes before dispatch so paths, plots and text wrapping
/// all see numeric dimensions in the logical canvas coordinate space.
pub(super) fn resolve_root_size(
    props: &[Property],
    canvas: SceneDimensions,
) -> (
    std::borrow::Cow<'_, [Property]>,
    Option<crate::timeline::taffy_layout::ChildSizeSpec>,
) {
    use crate::timeline::taffy_layout::{SizeSpec, parse_size_spec};
    let mut result = std::borrow::Cow::Borrowed(props);
    let mut authored = None;
    let mut first = true;
    for (index, prop) in props.iter().enumerate().filter(|(_, prop)| prop.name == "size") {
        let spec = parse_size_spec(&prop.value);
        if first {
            authored = spec.needs_parent_box().then_some(spec);
            first = false;
        }
        if !spec.needs_parent_box() {
            continue;
        }
        let mut axes = match &prop.value {
            Expr::Tuple(axes) => axes.clone(),
            _ => vec![prop.value.clone(), Expr::Ident("auto".into())],
        };
        for (axis, dimension, basis) in [
            (0, spec.width, canvas.width),
            (1, spec.height, canvas.height),
        ] {
            if matches!(dimension, SizeSpec::Percent(_) | SizeSpec::Fill) {
                axes[axis] = Expr::Num(f64::from(dimension.resolve_absolute(basis as f32)));
            }
        }
        result.to_mut()[index].value = Expr::Tuple(axes);
    }
    (result, authored)
}

/// Apply the prepared `size` declaration to a track's layout geometry.
///
/// Reuse the spec parsed by `extract_actor_properties`; parsing twice risks
/// inconsistent percent/keyword semantics.
pub(super) fn apply_size_spec(
    geometry: &mut GeometryTracks,
    primitive: &PrimitiveFamilyDescriptor,
    size: Option<&ParsedSizeDecl>,
    label: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(size) = size else {
        return;
    };
    let is_container = primitive.is_layout_container();
    geometry.size_spec = Some(size.spec);

    let keyword = match &size.value {
        Expr::Ident(s) | Expr::Str(s) => Some(s.as_str()),
        _ => None,
    };
    let Some(keyword) = keyword else {
        return;
    };

    if !is_container && matches!(keyword, "auto" | "fit") {
        diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::InvalidModifierValue,
                DiagnosticPhase::Build,
                format!(
                    "size: {} on non-container primitive '{}' — auto/fit sizing only applies to layout containers",
                    keyword, label
                ),
            )
            .with_subject(label),
        );
    }
}

impl Timeline {
    pub(super) fn try_dispatch_prior(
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
    ) -> bool {
        if let Some(def) = self.behavior_registry.find(ty).cloned()
            && let crate::timeline::behavior::BehaviorSource::Family(fam) = &def.source
            && let Some(build_extra) = fam.build_extra
        {
            let static_ty = crate::primitives::BUILT_INS
                .get(def.id.index())
                .expect("family behavior must map to a BUILT_INS row")
                .behavior
                .type_name();
            if let Err(mut diags) = build_extra(
                self,
                label,
                static_ty,
                props,
                modifiers,
                children,
                time_ms,
                parent_label,
                diagnostics,
            ) {
                diagnostics.append(&mut diags);
            }
            if let Some(id) = self.world.get_id(label)
                && self.world.decl_span.get(id).is_none()
                && let Some(span) = decl_span
            {
                std::sync::Arc::make_mut(&mut self.world)
                    .decl_span
                    .get_or_insert_with(id, || span);
            }
            return true;
        }

        // Use the runtime registry for extensions and static dispatch for built-ins.
        let registry = self.primitive_registry.clone();
        if let Some(primitive) = registry.find(ty)
            && !registry.is_builtin(ty)
        {
            let caps = registry
                .info_of(ty)
                .map(animatix_core::builtins::caps_from_info)
                .unwrap_or_default();
            return self.build_extension_actor(
                label,
                ty,
                primitive,
                caps,
                props,
                modifiers,
                children,
                time_ms,
                parent_label,
                diagnostics,
                decl_span,
            );
        }

        // Public `BehaviorRegistry` entries can exist without a primitive registration.
        if let Some(def) = self.behavior_registry.find(ty).cloned()
            && let crate::timeline::behavior::BehaviorSource::Extension(primitive) = &def.source
        {
            return self.build_extension_actor(
                label,
                ty,
                primitive.as_ref(),
                def.caps,
                props,
                modifiers,
                children,
                time_ms,
                parent_label,
                diagnostics,
                decl_span,
            );
        }
        false
    }

    /// Build an extension via the common prologue, then set its resolved behavior ID.
    fn build_extension_actor(
        &mut self,
        label: &str,
        ty: &str,
        primitive: &dyn crate::primitives::Primitive,
        caps: animatix_core::caps::ActorCaps,
        props: &[Property],
        modifiers: &[Modifier],
        children: &[InlineItem],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
        decl_span: Option<crate::ast::Span>,
    ) -> bool {
        let coordinate_context = self.resolve_coordinate_context(parent_label);
        let mut ctx = crate::primitives::BuildCtx {
            timeline: self,
            label,
            time_ms,
            parent_label,
            diagnostics,
            coordinate_context,
        };
        if let Err(mut diags) = primitive.build(&mut ctx, label, props, modifiers, children) {
            diagnostics.append(&mut diags);
        }
        let mut extension_id = None;
        if let Some(id) = self.world.get_id(label) {
            if self.world.decl_span.get(id).is_none()
                && let Some(span) = decl_span
            {
                std::sync::Arc::make_mut(&mut self.world)
                    .decl_span
                    .get_or_insert_with(id, || span);
            }
            extension_id = Some(id);
        }
        if let Some(id) = extension_id {
            let mount_id = self.build_plan_ownership.last().map(|owner| owner.mount_id());
            let method_table = self.env.bind_component_method_table(label, id, mount_id);
            if self.world.method_table_id(id) != method_table
                && let Some(mut entity) = self.entity_by_id_mut(id)
            {
                if let Some(method_table) = method_table {
                    entity.set_method_table_id(method_table);
                } else {
                    entity.clear_method_table_id();
                }
            }
            // Set World identity from registration so re-declaration cannot keep stale caps or plans.
            std::sync::Arc::make_mut(&mut self.world).set_identity(id, ty);
            std::sync::Arc::make_mut(&mut self.world).set_caps(id, caps);
            if let Some(def) = self.behavior_registry.find(ty) {
                let behavior_id = def.id;
                std::sync::Arc::make_mut(&mut self.world).set_behavior(id, behavior_id);
            }
            // Set first-seen time: the extension build only creates the track, seeded at MAX.
            std::sync::Arc::make_mut(&mut self.world).record_first_seen(id, time_ms as u64);
        }
        self.process_inline_items(time_ms, children, label, diagnostics);
        // Apply common position, opacity, and size so extensions match built-in actors.
        self.apply_extension_common_properties(label, ty, props, modifiers, time_ms, diagnostics);
        self.write_extension_properties_for_decl(label, ty, props, modifiers, time_ms, diagnostics);
        self.warn_unknown_declaration_properties(label, ty, props, diagnostics);
        let coordinate_context = self.resolve_coordinate_context(parent_label);
        let mut ctx = crate::primitives::BuildCtx {
            timeline: self,
            time_ms,
            parent_label,
            label,
            diagnostics,
            coordinate_context,
        };
        if let Err(mut diags) = primitive.finalize_container_build(&mut ctx, label, props) {
            diagnostics.append(&mut diags);
        }
        true
    }
}

pub(super) struct ActorPrep {
    pub(super) caps: animatix_core::caps::ActorCaps,
    pub(super) primitive: PrimitiveFamilyDescriptor,
    pub(super) extracted: ExtractedActorProperties,
    pub(super) eval_env: Option<Box<Environment>>,
}

impl Timeline {
    pub(super) fn prepare_actor_build(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        children: &[InlineItem],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<ActorPrep> {
        let Some(caps) = animatix_core::builtins::caps_for_type(ty) else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::UnknownActorType,
                    DiagnosticPhase::Build,
                    format!("Unknown actor type '{}'", ty),
                )
                .with_subject(label),
            );
            return None;
        };

        let mut primitive = self
            .primitive_registry
            .info_of(ty)
            .map(PrimitiveFamilyDescriptor::from_info)
            .unwrap_or_default();
        // Map to screen pixels when the parent carries a coordinate frame.
        let mapped_props: std::borrow::Cow<'_, [Property]> = if let Some(p_label) = parent_label
            && self.coordinate_frame_for(p_label).is_some()
        {
            std::borrow::Cow::Owned(self.map_props_to_graph_parent(
                p_label,
                props,
                time_ms,
                diagnostics,
            ))
        } else {
            std::borrow::Cow::Borrowed(props)
        };
        let props_reused = matches!(mapped_props, std::borrow::Cow::Borrowed(_));
        let props_ref: &[Property] = &mapped_props;

        let defer_extract = !primitive.is_graph_host()
            && animatix_core::spatial::role_for_type(ty)
                == animatix_core::spatial::SpatialRole::Group
            && has_component_body(children);
        if defer_extract {
            return Some(self.prepare_component_group_actor_build(
                label,
                ty,
                caps,
                primitive,
                props_ref,
                children,
                time_ms,
                diagnostics,
            ));
        }

        let reuse_if_dynamic = children.is_empty() && !primitive.is_graph_host() && props_reused;
        let (extracted, eval_env) = self.prepare_extract_actor_props(
            label,
            ty,
            props_ref,
            time_ms,
            reuse_if_dynamic,
            diagnostics,
        );

        if primitive.is_graph_host() {
            let frame = crate::timeline::CoordinateFrameComponent {
                x_domain: extracted.x_domain,
                y_domain: extracted.y_domain,
                x_scale: extracted.x_scale,
                y_scale: extracted.y_scale,
                padding: extracted.graph_padding,
                grid: false,
                ticks: false,
                tick_labels: "auto".to_string(),
                axis_options: Default::default(),
            };
            if let Some(host_id) = self.world.tracks.get_id(label) {
                self.set_coordinate_frame(host_id, frame.clone());
            }
            // Derived env entries for authored expressions, never a source.
            self.env.set(&format!("{}_x_domain", label), Value::Vec2(frame.x_domain));
            self.env.set(&format!("{}_y_domain", label), Value::Vec2(frame.y_domain));
            self.env.set(
                &format!("{}_size", label),
                Value::Vec2([
                    extracted.initial_size[0] as f64 * 2.0,
                    extracted.initial_size[1] as f64 * 2.0,
                ]),
            );
        }

        self.spawn_actor_children_host(label, ty, children);
        self.process_inline_items(time_ms, children, label, diagnostics);
        let caps = self.resolve_filter_caps(label, ty, caps, &mut primitive);
        Some(ActorPrep {
            caps,
            primitive,
            extracted,
            eval_env,
        })
    }

    fn spawn_actor_children_host(&mut self, label: &str, ty: &str, children: &[InlineItem]) {
        // Set parent identity before checking layout children. Do not create a
        // childless actor early; that would hide its first-declaration status.
        if !children.is_empty() {
            let track_id = std::sync::Arc::make_mut(&mut self.world).spawn(label, ty);
            std::sync::Arc::make_mut(&mut self.world).set_declared_identity(track_id, ty);
        }
    }

    fn resolve_filter_caps(
        &self,
        label: &str,
        ty: &str,
        caps: animatix_core::caps::ActorCaps,
        primitive: &mut PrimitiveFamilyDescriptor,
    ) -> animatix_core::caps::ActorCaps {
        if caps.child_processing == animatix_core::caps::ChildProcessingKind::Filter
            && let Some(id) = self.world.get_id(label)
            && self.world.actor_type(id) == ty
        {
            let resolved = self.world.caps(id);
            primitive.caps = resolved;
            resolved
        } else {
            caps
        }
    }

    /// Component wrapper Groups can promote `size` from a part whose expression
    /// references a `let` in `InlineItem::ComponentBody`, so extract after
    /// component statements run. Kept out-of-line so deep Group recursion does
    /// not enlarge every `prepare_actor_build` frame.
    #[inline(never)]
    fn prepare_component_group_actor_build(
        &mut self,
        label: &str,
        ty: &str,
        caps: animatix_core::caps::ActorCaps,
        mut primitive: PrimitiveFamilyDescriptor,
        props_ref: &[Property],
        children: &[InlineItem],
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> ActorPrep {
        self.spawn_actor_children_host(label, ty, children);
        self.process_inline_items(time_ms, children, label, diagnostics);
        let (extracted, eval_env) =
            self.prepare_extract_actor_props(label, ty, props_ref, time_ms, false, diagnostics);
        let caps = self.resolve_filter_caps(label, ty, caps, &mut primitive);
        ActorPrep {
            caps,
            primitive,
            extracted,
            eval_env,
        }
    }

    /// Out-of-line so `Environment` never inflates recursive `prepare_actor_build` frames.
    #[inline(never)]
    fn prepare_extract_actor_props(
        &self,
        label: &str,
        ty: &str,
        props_ref: &[Property],
        time_ms: f64,
        reuse_if_dynamic: bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> (ExtractedActorProperties, Option<Box<Environment>>) {
        let eval_env = self.build_declaration_eval_env(ty, props_ref, time_ms as u64);
        let stroke_primary =
            animatix_core::builtins::caps_for_type(ty).is_some_and(|caps| caps.stroke_primary);
        let extracted =
            self.extract_actor_properties(label, stroke_primary, props_ref, &eval_env, diagnostics);
        let reused = reuse_if_dynamic.then(|| Box::new(eval_env));
        (extracted, reused)
    }
}

/// Whether a wrapper Group's subtree executes expanded component statements
/// (`InlineItem::ComponentBody`), including via nested wrapper Groups whose
/// `size` may have been promoted onto the outer wrapper.
fn has_component_body(items: &[InlineItem]) -> bool {
    let mut stack = vec![items];
    while let Some(slice) = stack.pop() {
        for item in slice {
            match item {
                InlineItem::ComponentBody(_) => return true,
                InlineItem::Labeled { ty, children, .. }
                | InlineItem::Anonymous { ty, children, .. }
                    if animatix_core::spatial::role_for_type(ty)
                        == animatix_core::spatial::SpatialRole::Group =>
                {
                    stack.push(children);
                },
                _ => {},
            }
        }
    }
    false
}

fn preserve_discrete_track_before<T: Clone + crate::timeline::Interpolate + 'static>(
    track: &mut Option<Box<crate::timeline::PropertyTrack<T>>>,
    default: T,
    time_ms: u64,
) {
    use crate::timeline::TrackAccessor;

    if time_ms == 0 {
        return;
    }
    let previous_time = time_ms - 1;
    if track.as_ref().is_some_and(|t| t.keyframes.contains_key(&previous_time)) {
        return;
    }
    let previous_val = track.get(previous_time, default.clone());
    track.ensure(default).add_keyframe(
        previous_time,
        previous_val,
        crate::timeline::Easing::Linear,
    );
}

pub(super) fn apply_position_binding(
    geometry: &mut GeometryTracks,
    position_binding: Option<(PositionBinding, Option<[f32; 2]>)>,
    is_layout_container: bool,
    parent_label: Option<&str>,
    t_start_ms: u64,
) -> Option<[f32; 2]> {
    let mut bound_position = None;
    if let Some((binding, bound)) = position_binding {
        if binding != PositionBinding::Absolute || geometry.position_binding.is_some() {
            preserve_discrete_track_before(
                &mut geometry.position_binding,
                PositionBinding::Absolute,
                t_start_ms,
            );
            set_track_position_binding(geometry, t_start_ms, binding);
        }
        if let Some(bound) = bound {
            bound_position = Some(bound);
        }
        if parent_label.is_some() || geometry.placement_mode.is_some() {
            preserve_discrete_track_before(
                &mut geometry.placement_mode,
                PlacementMode::LayoutManaged,
                t_start_ms,
            );
            mark_track_manual_position(geometry, t_start_ms);
        }
    } else if is_layout_container && parent_label.is_none() {
        preserve_discrete_track_before(
            &mut geometry.position_binding,
            PositionBinding::Absolute,
            t_start_ms,
        );
        set_track_position_binding(
            geometry,
            t_start_ms,
            PositionBinding::ContainerDefault {
                anchor: SceneAnchor::Center,
            },
        );
    }
    bound_position
}

impl Timeline {
    pub(super) fn finalize_actor_container(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let primitive_registry = std::sync::Arc::clone(&self.primitive_registry);
        if let Some(p) = primitive_registry.find(ty) {
            let coordinate_context = self.resolve_coordinate_context(parent_label);
            let mut ctx = crate::primitives::BuildCtx {
                timeline: self,
                time_ms,
                parent_label,
                label,
                diagnostics,
                coordinate_context,
            };
            if let Err(mut diags) = p.finalize_container_build(&mut ctx, label, props) {
                diagnostics.append(&mut diags);
            }
        }
    }
}
