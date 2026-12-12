//! Contact geometry in a shared horizontal support plane.
use super::*;
impl Timeline {
    pub(in crate::timeline) fn contact_domain(
        &self,
        caster: EntityId,
        receiver: EntityId,
        t: u64,
    ) -> Result<bool, &'static str> {
        let c = self.enclosing_model(caster);
        let r = self.enclosing_model(receiver);
        match (c, r) {
            (None, None) => Ok(false),
            (Some((root, _)), Some((other, plane))) if root == other && plane != root => {
                if !self.world.geometry(caster).projection.as_deref().is_some_and(|g| {
                    matches!(g.kind, Kind::Group | Kind::Sphere | Kind::Box | Kind::Cylinder)
                }) {
                    return Err("Spatial contact requires a model-space caster");
                }
                let (_, p, _) = self
                    .model_pose_at(
                        plane,
                        t,
                        crate::timeline::modifier_runtime::ir::FrameOverridesRef::Empty,
                    )
                    .ok_or("Missing receiver plane")?;
                if p.n[2] < 1. - 1e-7 {
                    return Err("Spatial contact requires an upward-facing horizontal receiver");
                }
                Ok(true)
            },
            _ => Err(
                "Contact requires a receiver in the same Space3D on a horizontal Plane or solid face",
            ),
        }
    }
    pub(in crate::timeline) fn model_contact_stamp(
        &self,
        caster: EntityId,
        receiver: EntityId,
        point: [f64; 3],
        implicit: bool,
        frame: &crate::primitives::RenderFrame,
    ) -> Option<(f64, Affine)> {
        let t = frame.time_ms;
        let (_, plane) = self.enclosing_model(receiver)?;
        let (_, pose, _) = self.model_pose_at(caster, t, frame.overrides)?;
        let (_, support, _) = self.model_pose_at(plane, t, frame.overrides)?;
        if support.n[2] < 1. - 1e-7 {
            let diagnostic=Diagnostic::error(DiagnosticCode::InvalidPropertyValue,DiagnosticPhase::Render,
                format!("Contact receiver is tilted at {t}ms; spatial contact requires a horizontal support"))
                .with_subject(self.world.label(receiver).unwrap_or(""));
            let mut diagnostics = self.eval_caches.runtime_diagnostics.borrow_mut();
            if !diagnostics.contains(&diagnostic) {
                diagnostics.push(diagnostic);
            }
            return None;
        }
        let mut at = add(pose.o, pose.vector(point));
        let g = self.world.geometry(caster).projection.as_ref()?;
        if implicit && matches!(g.kind, Kind::Sphere | Kind::Cylinder) {
            let s = self.model_sample(caster, t, frame.overrides)?;
            let radius = f64::from(s.radius);
            at[2] -= if g.kind == Kind::Sphere {
                radius
            } else {
                cylinder_extent(pose, radius, f64::from(s.height) * 0.5, [0., 0., 1.])
            };
        }
        let height = at[2] - support.o[2];
        if height < -1e-6 {
            return None;
        }
        at[2] = support.o[2];
        // The footprint follows yaw while gravity keeps it horizontal. At a vertical
        // local X axis the horizontal projection of local Y determines heading.
        let mut u = [pose.u[0], pose.u[1], 0.];
        if math::dot(u, u) < 1e-12 {
            u = [pose.v[1], -pose.v[0], 0.];
        }
        u = math::unit(u);
        let v = [-u[1], u[0], 0.];
        let [x, y, _] = support.local_point(at);
        let stamp = Affine::new([
            math::dot(support.u, u),
            math::dot(support.v, u),
            math::dot(support.u, v),
            math::dot(support.v, v),
            x,
            y,
        ]);
        Some((height.max(0.), stamp))
    }
}
