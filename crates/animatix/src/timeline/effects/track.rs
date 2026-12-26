//! Effect-chain storage owned by a compositing scope.
//!
//! Effects are not primitives or actors: a `Filter` scope lowers its effect
//! children into an [`EffectChainTrack`] component on its own entity. The chain
//! holds ordered [`EffectStage`]s whose parameters animate through [`DynTrack`],
//! and is sampled into the renderer-facing [`EffectChain`] at frame time.

use std::collections::BTreeMap;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use super::{
    EffectChain, EffectId, EffectInstance, EffectParamKind, EffectParamValue, EffectParams, effect,
};
use crate::timeline::actor_points::track::{DEFAULT_CENTER, PointValue, sample_point, write_point};
use crate::timeline::plan::{DynTrack, PropertyKind};
use crate::timeline::property_engine::PropertyValue;
use crate::timeline::{EntityId, PropertyTrack, actor_points::ActorPoint};

/// An ordered effect chain owned by a compositing scope's track.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct EffectChainTrack {
    /// Effect stages in application order.
    pub stages: Vec<EffectStage>,
}

/// One effect instance inside a scope's chain.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct EffectStage {
    /// Author-visible label within the scope (`bg.soft.radius`).
    pub label: String,
    /// Which effect to run.
    pub kind: EffectId,
    /// Parameter tracks keyed by the descriptor's parameter name.
    pub params: BTreeMap<String, DynTrack>,
    /// Implicit `enabled` flag; an absent track means `true`.
    pub enabled: DynTrack,
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub(crate) center: Option<Box<PropertyTrack<PointValue>>>,
}

impl EffectStage {
    /// Create an empty stage: parameters at identity, enabled.
    pub fn new(label: String, kind: EffectId) -> Self {
        Self {
            label,
            kind,
            params: BTreeMap::new(),
            center: None,
            enabled: DynTrack::empty(PropertyKind::Bool),
        }
    }

    pub(crate) fn write_center(
        &mut self,
        value: PointValue,
        start: u64,
        end: u64,
        easing: crate::easing::Easing,
    ) {
        if let PointValue::Literal(uv) = value
            && self.center.is_none()
        {
            let track = self.param_track_mut("center", EffectParamKind::Vec2);
            if start != end {
                let initial = track.sample(start).unwrap_or(PropertyValue::Vec2([0.5, 0.5]));
                track.add_keyframe_eased(start, initial, crate::easing::Easing::Linear);
            }
            track.add_keyframe_eased(end, PropertyValue::Vec2(uv), easing);
            return;
        }
        if self.center.is_none() {
            let mut center = PropertyTrack::new(DEFAULT_CENTER);
            if let Some(previous) = self.params.remove("center") {
                for time in previous.keyframe_times() {
                    if let Some(PropertyValue::Vec2(uv)) = previous.sample(time) {
                        let easing =
                            previous.keyframe_easing(time).unwrap_or(crate::easing::Easing::Linear);
                        center.add_keyframe(time, PointValue::Literal(uv), easing);
                    }
                }
            }
            self.center = Some(Box::new(center));
        }
        if let Some(track) = &mut self.center {
            write_point(track, value, start, end, easing);
        }
    }

    /// Mutable parameter track for `name`, created lazily with `kind`.
    pub fn param_track_mut(&mut self, name: &str, kind: EffectParamKind) -> &mut DynTrack {
        self.params
            .entry(name.to_string())
            .or_insert_with(|| DynTrack::empty(effect_property_kind(kind)))
    }
}

impl EffectChainTrack {
    /// `true` when no stage is declared.
    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
    }

    /// Look up a stage by its authored label.
    pub fn stage(&self, label: &str) -> Option<&EffectStage> {
        self.stages.iter().find(|stage| stage.label == label)
    }

    /// Mutable lookup by authored label.
    pub fn stage_mut(&mut self, label: &str) -> Option<&mut EffectStage> {
        self.stages.iter_mut().find(|stage| stage.label == label)
    }

    /// All keyframe times across every stage parameter and `enabled` flag.
    pub fn keyframe_times(&self) -> Vec<u64> {
        let mut times: Vec<u64> = self
            .stages
            .iter()
            .flat_map(|stage| stage.params.values())
            .flat_map(|track| track.keyframe_times())
            .chain(self.stages.iter().flat_map(|stage| stage.enabled.keyframe_times()))
            .chain(
                self.stages
                    .iter()
                    .filter_map(|stage| stage.center.as_ref())
                    .flat_map(|track| track.keyframes.as_slice().iter().map(|key| key.time_ms)),
            )
            .collect();
        times.sort_unstable();
        times.dedup();
        times
    }

    /// Maximum keyframe time across the chain.
    pub fn max_keyframe_time(&self) -> Option<u64> {
        self.stages
            .iter()
            .flat_map(|stage| {
                stage
                    .params
                    .values()
                    .filter_map(|track| track.max_keyframe_time())
                    .chain(stage.enabled.max_keyframe_time())
                    .chain(stage.center.as_ref().and_then(|track| track.last_keyframe_time()))
            })
            .max()
    }

    /// `true` when any stage parameter or `enabled` flag is animated.
    pub fn has_any_keyframes(&self) -> bool {
        self.stages.iter().any(|stage| {
            stage.enabled.has_any_keyframes()
                || stage.center.is_some()
                || stage.params.values().any(|track| track.has_any_keyframes())
        })
    }

    /// Worst-case spatial support across the chain, in scene pixels.
    ///
    /// Each stage's support is evaluated at every parametric keyframe time
    /// (plus t=0) and the per-stage maxima are summed, so a padded region of
    /// interest stays valid for the whole animation. This is the "worst-case
    /// support" from `docs/effects.md` §3: constant per track, no per-frame
    /// reallocation.
    pub fn worst_case_support(&self) -> f32 {
        let mut total = 0.0f32;
        for stage in &self.stages {
            let Some(effect) = effect(&stage.kind) else {
                continue;
            };
            let mut times: Vec<u64> =
                stage.params.values().flat_map(|track| track.keyframe_times()).collect();
            times.push(0);
            times.sort_unstable();
            times.dedup();
            let mut stage_max = 0.0f32;
            for time in times {
                let params = sample_params(effect.as_effect(), stage, time);
                stage_max = stage_max.max(effect.support(&params));
            }
            total += stage_max;
        }
        total
    }

    /// Write a keyframed value to a stage parameter (or its `enabled` flag).
    ///
    /// Returns `false` when the stage or parameter does not exist on the chain.
    /// Used by the GUI's in-memory edit path; the build-time path lives in
    /// `timeline::build::effect`.
    pub fn write_param(
        &mut self,
        stage_label: &str,
        param: &str,
        value: PropertyValue,
        t_start_ms: u64,
        t_end_ms: u64,
        easing: crate::easing::Easing,
    ) -> bool {
        let Some(stage) = self.stage_mut(stage_label) else {
            return false;
        };
        let Some(effect) = effect(&stage.kind) else {
            tracing::warn!("effect stage '{stage_label}' has no registered descriptor");
            return false;
        };
        if effect.scene_point_param() == Some(param) {
            let PropertyValue::Vec2(uv) = value else {
                return false;
            };
            stage.write_center(PointValue::Literal(uv), t_start_ms, t_end_ms, easing);
            return true;
        }
        let (track, default) = if param == "enabled" {
            (&mut stage.enabled, PropertyValue::Bool(true))
        } else {
            let Some(spec) = effect.params().iter().find(|spec| spec.name == param) else {
                return false;
            };
            let default = identity_to_property(spec.identity);
            (stage.param_track_mut(spec.name.as_ref(), spec.kind), default)
        };
        if t_start_ms != t_end_ms {
            let start = track.sample(t_start_ms).unwrap_or(default.clone());
            track.add_keyframe_eased(t_start_ms, start, crate::easing::Easing::Linear);
        }
        track.add_keyframe_eased(t_end_ms, value, easing);
        true
    }

    /// Sample a `stage.param` lane (or `stage.enabled`) at `time_ms`.
    ///
    /// Returns the authored identity when the parameter has no keyframes yet.
    /// Used by the GUI's empty-lane keyframe-add path.
    pub fn sample_lane(&self, lane: &str, time_ms: u64) -> Option<PropertyValue> {
        let (stage_label, param) = lane.split_once('.')?;
        let stage = self.stage(stage_label)?;
        if param == "enabled" {
            return Some(match stage.enabled.sample(time_ms) {
                Some(PropertyValue::Bool(enabled)) => PropertyValue::Bool(enabled),
                _ => PropertyValue::Bool(true),
            });
        }
        if param == "center"
            && let Some(track) = &stage.center
        {
            let sample = sample_point(track, time_ms, None, [0.5, 0.5], &|_, _| None);
            return Some(PropertyValue::Vec2(sample.uv.map(|axis| axis as f32)));
        }
        let effect = effect(&stage.kind)?;
        let spec = effect.params().iter().find(|spec| spec.name == param)?;
        Some(
            stage
                .params
                .get(param)
                .and_then(|track| track.sample(time_ms))
                .unwrap_or_else(|| identity_to_property(spec.identity)),
        )
    }

    /// Sample the chain at `time_ms`, dropping disabled and identity stages.
    pub fn build_chain(&self, time_ms: u64) -> EffectChain {
        self.build_chain_with_points(time_ms, None, |_, _| None)
    }

    pub(crate) fn build_chain_with_points(
        &self,
        time_ms: u64,
        dims: Option<crate::timeline::SceneDimensions>,
        resolve: impl Fn(EntityId, ActorPoint) -> Option<kurbo::Point>,
    ) -> EffectChain {
        let mut chain = EffectChain {
            time_ms: time_ms as f32,
            ..Default::default()
        };
        for stage in &self.stages {
            let Some(effect) = effect(&stage.kind) else {
                tracing::warn!(
                    "effect stage '{}' has no registered descriptor; skipping",
                    stage.label
                );
                continue;
            };
            let enabled = match stage.enabled.sample(time_ms) {
                Some(PropertyValue::Bool(enabled)) => enabled,
                _ => true,
            };
            if !enabled {
                continue;
            }
            let mut params = sample_params(effect.as_effect(), stage, time_ms);
            let mut point = None;
            if stage.center.is_some() && params.f32_at(0) <= 0.0 {
                // A bound center makes no visual contribution at zero amount.
                continue;
            }
            if let Some(track) = &stage.center
                && let Some(parameter) =
                    effect.params().iter().position(|param| param.name == "center")
            {
                let center = sample_point(track, time_ms, dims, [0.5, 0.5], &resolve);
                params.values[parameter] =
                    EffectParamValue::Vec2(center.uv.map(|axis| axis as f32));
                if center.weight > 0.0 {
                    point = Some((chain.instances.len(), parameter, center));
                }
            }
            if point.is_none() && effect.is_identity(&params) {
                continue;
            }
            chain.point_centers.extend(point);
            chain.instances.push(EffectInstance {
                id: stage.kind.clone(),
                enabled: true,
                params,
            });
        }
        chain
    }
}

/// Sample every declared parameter, falling back to its identity value.
pub fn sample_params(
    effect: &dyn super::Effect,
    stage: &EffectStage,
    time_ms: u64,
) -> EffectParams {
    EffectParams {
        values: effect
            .params()
            .iter()
            .map(|spec| {
                stage
                    .params
                    .get(spec.name.as_ref())
                    .and_then(|track| track.sample(time_ms))
                    .and_then(|value| effect_param_value(value, spec.kind))
                    .unwrap_or(spec.identity)
            })
            .collect(),
    }
}

/// Map an effect parameter's declared kind to its dynamic-track kind.
pub fn effect_property_kind(kind: EffectParamKind) -> PropertyKind {
    match kind {
        EffectParamKind::F32 => PropertyKind::F32,
        EffectParamKind::U32 => PropertyKind::U32,
        EffectParamKind::Vec2 => PropertyKind::Vec2,
        EffectParamKind::Vec4 => PropertyKind::Vec4,
        EffectParamKind::Bool => PropertyKind::Bool,
    }
}

/// Convert an evaluated `.amx` value into a parameter's declared storage kind.
///
/// Returns `None` (with a warning) on a kind mismatch; callers report or skip.
pub fn value_to_property(
    kind: EffectParamKind,
    value: crate::timeline::Value,
    subject: &str,
) -> Option<PropertyValue> {
    use crate::timeline::Value;
    let converted = match (kind, value) {
        (EffectParamKind::F32, Value::Num(n)) => PropertyValue::F32(n as f32),
        (EffectParamKind::U32, Value::Num(n)) if n >= 0.0 => PropertyValue::U32(n as u32),
        (EffectParamKind::Bool, Value::Bool(b)) => PropertyValue::Bool(b),
        (EffectParamKind::Vec2, Value::Vec2(v)) => PropertyValue::Vec2([v[0] as f32, v[1] as f32]),
        (EffectParamKind::Vec4, Value::Vec4(v)) | (EffectParamKind::Vec4, Value::Color(v)) => {
            PropertyValue::Vec4([v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32])
        },
        (kind, other) => {
            tracing::warn!(
                "{subject}: effect parameter expects {kind:?}, got {:?}; ignoring",
                other
            );
            return None;
        },
    };
    Some(converted)
}

/// Evaluate an `.amx` expression against an [`super::EffectParamSpec`], resolving
/// bare enum variants (`Pattern.kind`) alongside legacy numeric indices.
pub fn parse_effect_param_expr(
    spec: &super::EffectParamSpec,
    expr: &crate::ast::Expr,
    eval_env: &crate::timeline::Environment,
    diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
    subject: &str,
) -> Option<PropertyValue> {
    use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
    use crate::timeline::Value;

    if let Some(variants) = spec.enum_variants {
        match crate::timeline::utils::eval_enum_expr(expr, variants, eval_env) {
            Ok(Value::Str(text)) => {
                if let Some(index) = variants.iter().position(|&v| v == text) {
                    return Some(PropertyValue::U32(index as u32));
                }
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "'{subject}' expects one of {}, got '{text}'",
                            variants.join(" | ")
                        ),
                    )
                    .with_subject(subject),
                );
                return None;
            },
            Ok(Value::Num(n)) if spec.kind == EffectParamKind::U32 && n.is_finite() && n >= 0.0 => {
                return Some(PropertyValue::U32(n as u32));
            },
            Ok(other) => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "'{subject}' expects one of {} (or integer index), got {other:?}",
                            variants.join(" | ")
                        ),
                    )
                    .with_subject(subject),
                );
                return None;
            },
            Err(err) => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("'{subject}': {err}"),
                    )
                    .with_subject(subject),
                );
                return None;
            },
        }
    }

    let value = crate::timeline::lookup::evaluate_expr_with_lookup_diagnostic(
        expr,
        eval_env,
        diagnostics,
        subject,
    )?;
    value_to_property(spec.kind, value, subject)
}

/// Declared identity value as a `PropertyValue`, for keyframe starts.
pub fn identity_to_property(identity: EffectParamValue) -> PropertyValue {
    match identity {
        EffectParamValue::F32(v) => PropertyValue::F32(v),
        EffectParamValue::U32(v) => PropertyValue::U32(v),
        EffectParamValue::Vec2(v) => PropertyValue::Vec2(v),
        EffectParamValue::Vec4(v) => PropertyValue::Vec4(v),
        EffectParamValue::Bool(v) => PropertyValue::Bool(v),
    }
}

/// Coerce a stored `PropertyValue` into the declared parameter value.
///
/// Returns `None` (with a warning) when the stored value kind does not match
/// the declaration, so the caller can fall back to the declared identity.
fn effect_param_value(value: PropertyValue, kind: EffectParamKind) -> Option<EffectParamValue> {
    let coerced = match (kind, value) {
        (EffectParamKind::F32, PropertyValue::F32(v)) => EffectParamValue::F32(v),
        (EffectParamKind::F32, PropertyValue::U32(v)) => EffectParamValue::F32(v as f32),
        (EffectParamKind::U32, PropertyValue::U32(v)) => EffectParamValue::U32(v),
        (EffectParamKind::Bool, PropertyValue::Bool(v)) => EffectParamValue::Bool(v),
        (EffectParamKind::Vec2, PropertyValue::Vec2(v)) => EffectParamValue::Vec2(v),
        (EffectParamKind::Vec4, PropertyValue::Vec4(v))
        | (EffectParamKind::Vec4, PropertyValue::Color(v)) => EffectParamValue::Vec4(v),
        (kind, other) => {
            tracing::warn!(
                "effect parameter stored as {other:?} does not match declared {kind:?}; using identity"
            );
            return None;
        },
    };
    Some(coerced)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Identity and disabled stages are dropped when sampling the chain.
    #[test]
    fn build_chain_skips_identity_and_disabled_stages() {
        let mut track = EffectChainTrack::default();

        let mut identity = EffectStage::new("identity".into(), EffectId::new("Blur"));
        identity
            .param_track_mut("radius", EffectParamKind::F32)
            .add_keyframe(0, PropertyValue::F32(0.0));
        track.stages.push(identity);

        let mut active = EffectStage::new("active".into(), EffectId::new("Blur"));
        active
            .param_track_mut("radius", EffectParamKind::F32)
            .add_keyframe(0, PropertyValue::F32(8.0));
        track.stages.push(active);

        let mut disabled = EffectStage::new("disabled".into(), EffectId::new("Blur"));
        disabled
            .param_track_mut("radius", EffectParamKind::F32)
            .add_keyframe(0, PropertyValue::F32(8.0));
        disabled.enabled.add_keyframe(0, PropertyValue::Bool(false));
        track.stages.push(disabled);

        let chain = track.build_chain(0);
        assert_eq!(chain.instances.len(), 1);
        assert_eq!(chain.instances[0].params.f32_at(0), 8.0);
    }

    /// `Bloom.intensity` starts at its identity 0, so a bare Bloom stage adds
    /// nothing and must not cost a pass; `intensity > 0` is what makes it
    /// contribute.
    #[test]
    fn bare_bloom_is_skipped() {
        let mut track = EffectChainTrack::default();
        track.stages.push(EffectStage::new("glow".into(), EffectId::new("Bloom")));

        assert!(
            track.build_chain(0).instances.is_empty(),
            "a bare Bloom at intensity 0 must be skipped as identity"
        );

        let stage = track.stage_mut("glow").expect("glow stage");
        stage
            .param_track_mut("intensity", EffectParamKind::F32)
            .add_keyframe(0, PropertyValue::F32(0.8));
        assert_eq!(
            track.build_chain(0).instances.len(),
            1,
            "Bloom above identity must stay in the chain"
        );
    }
}
