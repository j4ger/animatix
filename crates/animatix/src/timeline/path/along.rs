//! Declarative `along:` / `progress:` / `orient:` / `loop_path:` ECS component.

use kurbo::{Affine, BezPath};

use super::progress::sample_path_point_and_angle;
use crate::timeline::EntityId;

/// Source geometry bound by an actor's `along:` property.
#[derive(Clone, Debug)]
pub enum AlongSource {
    /// Static inline path command list `{move_to(...), line_to(...), ...}`.
    Inline(BezPath),
    /// Referenced `Path` actor whose own affine transform is applied at sample time.
    Actor(EntityId),
}

/// ECS component attached to actors with a declarative `along:` binding.
#[derive(Clone, Debug)]
pub struct AlongPath {
    /// Path geometry source (inline command list or referenced `Path` actor).
    pub source: AlongSource,
    /// Whether to align the actor's rotation with the path tangent.
    pub orient: bool,
    /// Whether `progress` wraps modulo 1.0 instead of clamping.
    pub loop_path: bool,
}

impl AlongPath {
    /// Build the local-to-parent affine transform for a referenced actor from its
    /// `position`, `rotation` (radians), and `scale`.
    pub fn actor_affine(pos: [f64; 2], rotation_rad: f64, scale: f64) -> Affine {
        Affine::translate((pos[0], pos[1])) * Affine::rotate(rotation_rad) * Affine::scale(scale)
    }

    /// Sample `(world_point, world_angle_degrees)` from a transformed path at `progress`.
    pub fn sample_transformed(
        path: &BezPath,
        affine: Affine,
        progress: f64,
        loop_path: bool,
    ) -> ([f64; 2], f64) {
        let transformed = if affine == Affine::IDENTITY {
            std::borrow::Cow::Borrowed(path)
        } else {
            let mut copy = path.clone();
            copy.apply_affine(affine);
            std::borrow::Cow::Owned(copy)
        };
        let (pt, angle_deg) = sample_path_point_and_angle(&transformed, progress, loop_path);
        ([pt.x, pt.y], angle_deg)
    }
}

impl crate::timeline::Timeline {
    /// Resolve `(local BezPath, actor affine)` for an entity with `vector_paths` (e.g. `Path`).
    pub(crate) fn resolve_actor_local_path_and_affine(
        &self,
        id: EntityId,
        time_ms: u64,
    ) -> Option<(BezPath, Affine)> {
        let shape = self.world.shape(id)?;
        let style = self.world.style(id);
        let paths = shape.evaluate_vector_paths(style, time_ms, self.world.shape_epoch());
        let first = paths.first()?;
        let geo = self.world.geometry(id);
        let pos = geo.position.as_ref().map(|t| t.evaluate(time_ms)).unwrap_or([0.0, 0.0]);
        let rot = f64::from(geo.rotation.as_ref().map(|t| t.evaluate(time_ms)).unwrap_or(0.0));
        let scale = f64::from(geo.scale.as_ref().map(|t| t.evaluate(time_ms)).unwrap_or(1.0));
        let affine = AlongPath::actor_affine([f64::from(pos[0]), f64::from(pos[1])], rot, scale);
        Some((first.path.as_ref().clone(), affine))
    }

    /// Evaluate an entity's `AlongPath` binding at `time_ms`, applying the
    /// referenced `Path` actor's affine transform.
    pub(crate) fn eval_along_path(
        &self,
        id: EntityId,
        time_ms: u64,
        progress_override: Option<f64>,
    ) -> Option<([f64; 2], f64, bool)> {
        let along = self.world.along_paths.get(id)?;
        let plan = self.world.property_plan(id);
        let progress = progress_override.unwrap_or_else(|| {
            f64::from(plan.sample_f32(
                const { animatix_core::property::const_descriptor_id("progress") },
                time_ms,
                0.0,
            ))
        });
        let orient = plan.sample_bool(
            const { animatix_core::property::const_descriptor_id("orient") },
            time_ms,
            along.orient,
        );
        let loop_path = plan.sample_bool(
            const { animatix_core::property::const_descriptor_id("loop_path") },
            time_ms,
            along.loop_path,
        );
        let (pt, angle_deg) = match &along.source {
            AlongSource::Inline(path) => {
                AlongPath::sample_transformed(path, Affine::IDENTITY, progress, loop_path)
            },
            AlongSource::Actor(target_id) => {
                let (path, affine) =
                    self.resolve_actor_local_path_and_affine(*target_id, time_ms)?;
                AlongPath::sample_transformed(&path, affine, progress, loop_path)
            },
        };
        Some((pt, angle_deg, orient))
    }

    /// Register `Path` actor geometry into `self.env.actor_paths` and attach
    /// `AlongPath` when an actor declares `along:`.
    pub(crate) fn sync_along_and_actor_path(
        &mut self,
        track_id: EntityId,
        label: &str,
        props: &[crate::ast::Property],
        time_ms: f64,
        eval_env: &crate::timeline::Environment,
        diagnostics: &mut Vec<crate::diagnostics::Diagnostic>,
    ) {
        if let Some((path, affine)) =
            self.resolve_actor_local_path_and_affine(track_id, time_ms as u64)
        {
            self.env.set_actor_path(label.to_owned(), path, affine);
        }
        let Some(along_prop) = props.iter().find(|p| p.name == "along") else {
            return;
        };
        let source = match crate::timeline::evaluate_expr(&along_prop.value, eval_env) {
            Ok(crate::timeline::Value::ActorRef(actor)) => {
                if let Some(target_id) = self.get_entity_id(actor.label()) {
                    AlongSource::Actor(target_id)
                } else {
                    diagnostics.push(
                        crate::diagnostics::Diagnostic::error(
                            crate::diagnostics::DiagnosticCode::InvalidPropertyValue,
                            crate::diagnostics::DiagnosticPhase::Build,
                            format!(
                                "`{label}`: 'along' references unknown actor `{}`",
                                actor.label()
                            ),
                        )
                        .with_subject(label),
                    );
                    return;
                }
            },
            Ok(val) => match super::commands::to_path(&val) {
                Ok(path) => AlongSource::Inline(path),
                Err(err) => {
                    diagnostics.push(
                        crate::diagnostics::Diagnostic::error(
                            crate::diagnostics::DiagnosticCode::InvalidPropertyValue,
                            crate::diagnostics::DiagnosticPhase::Build,
                            format!("`{label}`: invalid 'along' path: {err}"),
                        )
                        .with_subject(label),
                    );
                    return;
                },
            },
            Err(err) => {
                diagnostics.push(
                    crate::diagnostics::Diagnostic::error(
                        crate::diagnostics::DiagnosticCode::InvalidPropertyValue,
                        crate::diagnostics::DiagnosticPhase::Build,
                        format!("`{label}`: failed to evaluate 'along': {err}"),
                    )
                    .with_subject(label),
                );
                return;
            },
        };
        let orient = props
            .iter()
            .find(|p| p.name == "orient")
            .and_then(|p| crate::timeline::evaluate_expr(&p.value, eval_env).ok())
            .is_some_and(|v| matches!(v, crate::timeline::Value::Bool(true)));
        let loop_path = props
            .iter()
            .find(|p| p.name == "loop_path")
            .and_then(|p| crate::timeline::evaluate_expr(&p.value, eval_env).ok())
            .is_some_and(|v| matches!(v, crate::timeline::Value::Bool(true)));
        std::sync::Arc::make_mut(&mut self.world).along_paths.insert(
            track_id,
            AlongPath {
                source,
                orient,
                loop_path,
            },
        );
    }
}
