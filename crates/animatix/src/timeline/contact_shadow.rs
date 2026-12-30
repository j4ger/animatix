//! A caster owns its contact with a receiving surface. The receiver draws the
//! footprint immediately after its own ink, inside the same compositing scope.
use super::{EntityId, Environment, EvalError, Timeline, Value};
use crate::ast::Property;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::primitives::RenderFrame;
use kurbo::{Affine, Circle, Point};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(crate) struct ContactShadow {
    receiver: EntityId,
    footprint: [f64; 2],
    point: [f64; 3],
    implicit_point: bool,
    fade_height: f64,
}

impl ContactShadow {
    pub(crate) fn receiver(&self) -> EntityId {
        self.receiver
    }

    #[cfg(test)]
    pub(crate) fn for_test(receiver: EntityId) -> Self {
        Self {
            receiver,
            footprint: [1.0, 1.0],
            point: [0.0, 0.0, 0.0],
            implicit_point: true,
            fade_height: 1.0,
        }
    }
}

pub(super) fn register(env: &mut Environment) {
    env.set(
        "contact",
        Value::NativeFn(Arc::new(|args, _| {
            let [
                receiver @ Value::ActorRef(_),
                size @ Value::Vec2(dimensions),
                offset,
                fade,
            ] = args
            else {
                return Err(EvalError::TypeMismatch(
                    "contact expects receiver, footprint, and optional point and fade_height"
                        .into(),
                ));
            };
            if !dimensions.iter().all(|n| n.is_finite() && *n > 0.) {
                return Err(EvalError::TypeMismatch(
                    "contact footprint needs positive finite width and depth".into(),
                ));
            }
            let point = match offset {
                Value::Null => Value::Null,
                Value::Vec2(p) if p.iter().all(|v| v.is_finite()) => offset.clone(),
                Value::Vec3(p) if p.iter().all(|v| v.is_finite()) => offset.clone(),
                _ => {
                    return Err(EvalError::TypeMismatch(
                        "contact point needs finite coordinates (x,y) or (x,y,z)".into(),
                    ));
                },
            };
            let fade_height = match fade {
                Value::Null => dimensions[1],
                Value::Num(h) if h.is_finite() && *h > 0. => *h,
                _ => {
                    return Err(EvalError::TypeMismatch(
                        "contact fade_height must be positive and finite".into(),
                    ));
                },
            };
            Ok(Value::List(
                vec![
                    receiver.clone(),
                    size.clone(),
                    point,
                    Value::Num(fade_height),
                ]
                .into(),
            ))
        })),
    );
}

impl Timeline {
    pub(super) fn set_contact_shadow(
        &mut self,
        id: EntityId,
        prop: &Property,
        env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let parse = || -> Result<ContactShadow, String> {
            let value = super::evaluate_expr(&prop.value, env).map_err(|e| e.to_string())?;
            if let Value::List(args) = value
                && let [Value::ActorRef(actor), Value::Vec2(size), offset, tail @ ..] =
                    args.as_ref()
                && let Some(fade_height) = (match tail {
                    [] => Some(size[1]),
                    [Value::Num(h)] if h.is_finite() && *h > 0. => Some(*h),
                    _ => None,
                })
                && size.iter().all(|v| v.is_finite() && *v > 0.)
                && let Some(point) = (match offset {
                    Value::Vec2([x, y]) => Some([*x, *y, 0.]),
                    Value::Vec3(p) => Some(*p),
                    Value::Null => Some([0.; 3]),
                    _ => None,
                })
                && point.iter().all(|v| v.is_finite())
                && let Some(receiver) = self.world.get_id(actor.label())
                && id != receiver
                && ((self.world.spatial_role(receiver)
                    == animatix_core::spatial::SpatialRole::Plane
                    && self
                        .world
                        .hierarchy(receiver)
                        .parent
                        .is_some_and(|p| !self.world.spatial_role(p).face_slots().is_empty()))
                    || matches!(
                        self.world.caps(receiver).shape,
                        Some(
                            super::ShapeKind::Rect
                                | super::ShapeKind::Ellipse
                                | super::ShapeKind::Polygon
                                | super::ShapeKind::Path
                        )
                    ))
            {
                return Ok(ContactShadow {
                    receiver,
                    footprint: [size[0], size[1]],
                    point,
                    implicit_point: matches!(offset, Value::Null),
                    fade_height,
                });
            }
            Err("expected contact(receiver: previously declared flat shape, footprint: (width, depth))".into())
        };
        match parse() {
            Ok(link) => {
                std::sync::Arc::make_mut(&mut self.world).contact_shadows.insert(id, link);
            },
            Err(message) => diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_subject(format!("{}.contact_shadow", self.world.label(id).unwrap_or("")))
                .with_byte_span(prop.value_span),
            ),
        }
    }

    pub(super) fn index_contact_shadows(&mut self, diagnostics: &mut Vec<Diagnostic>) {
        let world = &self.world;
        let links: Vec<_> = world
            .contact_shadows
            .iter_by_id()
            .into_iter()
            .map(|(caster, c)| (caster, c.receiver))
            .collect();
        if links.is_empty() {
            return;
        }
        // Use the actual depth-first paint order, including mounted components.
        let mut order = vec![usize::MAX; world.len()];
        let mut pending: Vec<_> = world.root_entities().iter().rev().copied().collect();
        let mut index = 0;
        while let Some(node) = pending.pop() {
            order[node.index()] = index;
            index += 1;
            pending.extend(world.hierarchy(node).children.iter().rev().copied());
        }
        for (caster, receiver) in links {
            let spatial = match self.contact_domain(caster, receiver, self.world.first_seen(caster))
            {
                Ok(v) => v,
                Err(m) => {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidPropertyValue,
                            DiagnosticPhase::Build,
                            m,
                        )
                        .with_subject(self.world.label(caster).unwrap_or("")),
                    );
                    continue;
                },
            };
            if !spatial && order[receiver.index()] >= order[caster.index()] {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        "contact receiver must paint before its caster",
                    )
                    .with_subject(format!(
                        "{}.contact_shadow",
                        self.world.label(caster).unwrap_or("")
                    )),
                );
                continue;
            }
            std::sync::Arc::make_mut(&mut self.world)
                .contact_casters
                .get_or_insert_with(receiver, Vec::new)
                .push(caster);
        }
    }

    pub(super) fn elevation(
        &self,
        id: EntityId,
        t: u64,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> f64 {
        let elevation_id = crate::timeline::modifiers::hot_property_ids().elevation;
        super::property_engine::effective_f32_resolved(
            self.world.fields(id).as_ref(),
            self.world.actor_type(id),
            overrides,
            t,
            elevation_id,
            "elevation",
            super::property_registry::transform_property_reads().elevation,
            0.0,
        )
        .max(0.) as f64
    }

    pub(super) fn paint_contacts(
        &self,
        receiver: EntityId,
        casters: &[EntityId],
        surface: Affine,
        opacity: f32,
        frame: &RenderFrame<'_>,
        scene: &mut crate::scene::Scene,
    ) {
        let solo = self.eval_caches.solo_active.get().then(|| self.eval_caches.solo.borrow());
        if !self.world.meta(receiver).visible
            || frame.time_ms < self.world.first_seen(receiver)
            || solo.as_ref().is_some_and(|set| !set.is_soloed(receiver))
        {
            return;
        }
        let mut clipping = false;
        for &caster in casters {
            if !self.world.meta(caster).visible
                || frame.time_ms < self.world.first_seen(caster)
                || solo.as_ref().is_some_and(|set| !set.is_reachable(caster))
            {
                continue;
            }
            let Some(link) = self.world.contact_shadows.get(caster) else {
                continue;
            };
            let [width, depth] = link.footprint;
            let overrides = frame.overrides.get_by_id(&self.world, caster);
            let spatial = self.world.geometry(caster).projection.is_some();
            let model_stamp = if spatial {
                let Some(s) = self.model_contact_stamp(
                    caster,
                    receiver,
                    link.point,
                    link.implicit_point,
                    frame,
                ) else {
                    continue;
                };
                Some(s)
            } else {
                None
            };
            let height = model_stamp
                .map_or_else(|| self.elevation(caster, frame.time_ms, overrides), |s| s.0);
            // Compare height and falloff in the same parent-space elevation units.
            let near = (1.0 - height / link.fade_height).clamp(0., 1.);
            if near <= 0. {
                continue;
            }
            let (pose, parent) = self.actor_point_pose(caster, frame, true);
            let alpha = (near * near * f64::from(opacity * pose.opacity) * 0.65) as f32;
            if alpha <= 0. {
                continue;
            }
            if !clipping
                && self.world.spatial_role(receiver) != animatix_core::spatial::SpatialRole::Plane
            {
                let Some(path) = self.local_clip_path(
                    receiver,
                    frame.time_ms,
                    frame.scene_dimensions,
                    frame.overrides,
                ) else {
                    return;
                };
                scene.push_clip(peniko::Fill::NonZero, surface, &path);
                clipping = true;
            }
            // Elevation translates along the parent's up axis, before local
            // rotation and scale. Undo only that displacement for the ground contact.
            let lift = parent * Point::new(0., height) - parent * Point::ORIGIN;
            let spread = 1.0 + 0.25 * (1.0 - near);
            let base = model_stamp.map(|s| surface * s.1).unwrap_or_else(|| {
                Affine::translate(lift)
                    * pose.local_transform
                    * Affine::translate((link.point[0], link.point[1]))
            });
            let stamp =
                base * Affine::scale_non_uniform(width * 0.5 * spread, depth * 0.5 * spread);
            let ink = |a| peniko::Color::new([0.08, 0.10, 0.10, a]);
            let gradient = peniko::Gradient::new_radial(Point::ORIGIN, 1.).with_stops(
                [(0., ink(alpha)), (0.45, ink(alpha * 0.65)), (1., ink(0.))].as_slice(),
            );
            scene.fill(
                peniko::Fill::NonZero,
                stamp,
                gradient,
                None,
                &Circle::new(Point::ORIGIN, 1.),
            );
        }
        if clipping {
            scene.pop_layer();
        }
    }
}
