//! Effect-chain lowering for compositing scopes.
//!
//! Effect children of a `Filter` scope are lowered into the scope's
//! [`EffectChainTrack`](crate::timeline::effects::EffectChainTrack) instead of
//! becoming scene-graph actors: they own no property tiers, no layout, and no
//! hit region, and are not rendered as content.

use super::*;
use crate::timeline::effects::{Effect, EffectStage, identity_to_property, value_to_property};
use crate::timeline::property_engine::PropertyValue;
use crate::timeline::timing::{ModifierHost, ParsedTimingModifiers};
use animatix_core::builtins::EffectInput;
use animatix_core::caps::ChildProcessingKind;

impl Timeline {
    /// Lower one effect declaration into its parent scope's chain.
    ///
    /// Emits a diagnostic and does nothing when the parent is not an effect
    /// scope or a parameter is not declared by the effect.
    pub(super) fn lower_effect_stage(
        &mut self,
        parent_label: &str,
        label: &str,
        effect: &dyn Effect,
        input: EffectInput,
        props: &[crate::ast::Property],
        modifiers: &[Modifier],
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(parent_id) = self.world.get_id(parent_label).filter(|&id| {
            self.world
                .insertion_slot(Some(id), animatix_core::actor_query::SlotName::Default)
                .is_some_and(|slot| {
                    slot.accepts_effect() == animatix_core::actor_query::Support::Allowed
                })
        }) else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::UnknownActorType,
                    DiagnosticPhase::Build,
                    format!(
                        "Effect '{}' must be declared inside a Filter scope",
                        effect.type_name()
                    ),
                )
                .with_subject(label),
            );
            return;
        };

        if input == EffectInput::Backdrop
            && !self.resolve_backdrop_input(parent_id, parent_label, diagnostics)
        {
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
            self.record_block_end_ms(time_ms + delay_ms + duration_ms);
        }
        let t_start_ms = (time_ms + delay_ms) as u64;
        let t_end_ms = (time_ms + delay_ms + duration_ms) as u64;
        let eval_env = self.build_eval_env(time_ms as u64);

        let mut stage = EffectStage::new(
            label.to_string(),
            crate::timeline::effects::EffectId::new(effect.type_name()),
        );
        for prop in props {
            let subject = format!("{}.{}", label, prop.name);

            if effect.scene_point_param() == Some(prop.name.as_str()) {
                if let Some(center) = crate::timeline::actor_points::track::PointValue::parse(
                    &prop.value,
                    &eval_env,
                    diagnostics,
                    &subject,
                ) {
                    stage.write_center(center, t_start_ms, t_end_ms, easing);
                }
                continue;
            }

            if prop.name == "enabled" {
                match crate::timeline::lookup::evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    &eval_env,
                    diagnostics,
                    &subject,
                ) {
                    Some(Value::Bool(enabled)) => {
                        if duration_ms > 0.0 {
                            let start = stage
                                .enabled
                                .sample(t_start_ms)
                                .unwrap_or(PropertyValue::Bool(true));
                            stage.enabled.add_keyframe_eased(t_start_ms, start, Easing::Linear);
                        }
                        stage.enabled.add_keyframe_eased(
                            t_end_ms,
                            PropertyValue::Bool(enabled),
                            easing,
                        );
                    },
                    Some(other) => tracing::warn!(
                        "{subject}: 'enabled' expects a bool, got {:?}; ignoring",
                        other
                    ),
                    None => {}, // Evaluation error already reported as a diagnostic.
                }
                continue;
            }

            let Some(spec) = effect.params().iter().find(|param| param.name == prop.name) else {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("Effect '{}' has no parameter '{}'", effect.type_name(), prop.name),
                    )
                    .with_subject(&subject),
                );
                continue;
            };

            let Some(value) = crate::timeline::lookup::evaluate_expr_with_lookup_diagnostic(
                &prop.value,
                &eval_env,
                diagnostics,
                &subject,
            ) else {
                continue;
            };
            let Some(parsed) = value_to_property(spec.kind, value, &subject) else {
                continue;
            };

            let track = stage.param_track_mut(spec.name.as_ref(), spec.kind);
            if duration_ms > 0.0 {
                let start =
                    track.sample(t_start_ms).unwrap_or_else(|| identity_to_property(spec.identity));
                track.add_keyframe_eased(t_start_ms, start, Easing::Linear);
            }
            track.add_keyframe_eased(t_end_ms, parsed, easing);
        }

        std::sync::Arc::make_mut(&mut self.world)
            .ensure_effects(parent_id)
            .stages
            .push(stage);
    }

    fn resolve_backdrop_input(
        &mut self,
        id: EntityId,
        label: &str,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        if self.world.caps(id).child_processing == ChildProcessingKind::Backdrop {
            return true;
        }
        let message = if self.world.actor_type(id) != "Filter" {
            "A backdrop effect requires a Filter scope"
        } else if self.world.meta(id).first_seen_ms != u64::MAX {
            "Declare a backdrop effect when first declaring this Filter to fix its input"
        } else {
            let caps = animatix_core::builtins::backdrop_filter_caps();
            std::sync::Arc::make_mut(&mut self.world).set_caps(id, caps);
            std::sync::Arc::make_mut(&mut self.world).ensure_shape(id);
            return true;
        };
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                message,
            )
            .with_subject(label),
        );
        false
    }
}
