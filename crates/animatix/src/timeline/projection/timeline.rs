//! Timeline spatial declaration, sampling, and pose queries.

use super::*;

impl Timeline {
    pub(in crate::timeline) fn child_coordinate_domain(
        &self,
        parent: EntityId,
    ) -> animatix_core::spatial::Domain {
        role_for_type(self.world.actor_type(parent))
            .child_domain()
            .or_else(|| self.world.placement_domain(parent))
            .unwrap_or_default()
    }
    pub(in crate::timeline) fn spatial_declaration(
        &mut self,
        label: &str,
        ty: &str,
        props: &[Property],
        t: f64,
        diag: &mut Vec<Diagnostic>,
    ) -> Option<ProjectedGeometry> {
        let old = self
            .world
            .get_id(label)
            .and_then(|id| self.world.geometry(id).projection.as_deref());
        if ty == "Group" {
            for p in props {
                let tip = match p.name.as_str() {
                    "pitch_deg" => {
                        "Replace Group.pitch_deg with Space3D and view:ortho(pitch_deg:…)"
                    },
                    "plane_z" => {
                        "Replace Group.plane_z with a Plane inside Space3D and xyz:(0,0,height)"
                    },
                    _ => continue,
                };
                diag.push(error(label, tip).with_byte_span(p.value_span));
            }
        }
        let domain = self.env.spatial_domain;
        use animatix_core::actor_query::{Slot, Support};
        let placement_error = match Slot::root(Some(domain)).accepts(ty) {
            Support::Denied(reason) => Some(reason.message()),
            // Extension primitives retain the legacy planar placement rules.
            Support::Unknown => domain.placement_error(ty),
            Support::Allowed => None,
        };
        if let Some(message) = placement_error {
            diag.push(error(label, message));
            return None;
        }
        let role = role_for_type(ty);
        let kind = match (domain, role) {
            (_, SpatialRole::Space) => Kind::Space,
            (Domain::Model, SpatialRole::Group | SpatialRole::Group3D) => Kind::Group,
            (Domain::Model, SpatialRole::Anchor) => Kind::Anchor,
            (Domain::Model, SpatialRole::Plane) => Kind::Plane,
            (Domain::Model, SpatialRole::Sphere) => Kind::Sphere,
            (Domain::Model, SpatialRole::Box) => Kind::Box,
            (Domain::Model, SpatialRole::Cylinder) => Kind::Cylinder,
            (Domain::Model, SpatialRole::Line) => Kind::Line,
            (Domain::Model, SpatialRole::Arrow) => Kind::Arrow,
            (Domain::Model, SpatialRole::Curve) => Kind::Curve,
            (Domain::Model, SpatialRole::Tube) => Kind::Tube,
            (Domain::Model, SpatialRole::HeightField) => Kind::HeightField,
            (Domain::Model, SpatialRole::Mesh) => Kind::Mesh,
            (Domain::Model, SpatialRole::Torus) => Kind::Torus,
            (Domain::Model, SpatialRole::Extrude) => Kind::Extrude,
            (Domain::Model, SpatialRole::Lathe) => Kind::Lathe,
            (Domain::Model, SpatialRole::Boolean) => Kind::Boolean,
            (Domain::Model, SpatialRole::PointLight | SpatialRole::SpotLight) => Kind::PointLight,
            _ => {
                for p in props.iter().filter(|p| {
                    spatial_key(&p.name)
                        && p.name != "radius"
                        && !self
                            .extensions
                            .as_ref()
                            .is_some_and(|ctx| ctx.property_spec(ty, &p.name).is_some())
                }) {
                    diag.push(error(label, format!("{} requires a model-space actor", p.name)));
                }
                return None;
            },
        };
        let mut g = old.cloned().unwrap_or_else(|| {
            let mut g = ProjectedGeometry::new(kind);
            if kind == Kind::PointLight {
                g.local_light =
                    Some(Box::new(lighting::LocalLightTracks::new(role == SpatialRole::SpotLight)));
            }
            g
        });
        let env = self.build_eval_env(t as u64);
        let ordered_props = props
            .iter()
            .filter(|p| p.name == "section_normal")
            .chain(props.iter().filter(|p| p.name != "section_normal"));
        for p in ordered_props {
            if kind != Kind::Space
                && !(kind == Kind::Group && p.name == "scale")
                && let Some(message) = animatix_core::spatial::Domain::Model.property_error(&p.name)
            {
                diag.push(error(label, message).with_byte_span(p.value_span));
                continue;
            }
            if spatial_key(&p.name) || owns_dimension(kind, &p.name) {
                if old.is_some()
                    && t > 0.
                    && animatix_core::spatial::is_decl_only_spatial_prop(&p.name)
                {
                    // Synthetic box faces are redeclared by their owner.
                    let current = g.read(&p.name, t as u64);
                    if current != eval_spatial_prop(&p.name, &p.value, &env).ok() {
                        diag.push(
                            error(label, format!("{} is fixed on first declaration", p.name))
                                .with_byte_span(p.value_span),
                        );
                    }
                    continue;
                }
                let result = eval_spatial_prop(&p.name, &p.value, &env)
                    .and_then(|v| g.set(&p.name, v, t as u64, t as u64, Easing::Linear));
                if let Err(e) = result {
                    diag.push(error(label, e).with_byte_span(p.value_span));
                }
            }
        }
        if role.model_stroke() {
            match plot::ModelPath::declare(g.path.as_ref(), role, props, &env, t as u64) {
                Ok(path) => g.path = Some(path),
                Err(message) => diag.push(error(label, message)),
            }
        }
        if role == SpatialRole::Tube {
            match tube::Tube::declare(g.tube.as_deref(), props, &env, t as u64) {
                Ok(tube) => g.tube = Some(Box::new(tube)),
                Err(message) => diag.push(error(label, message)),
            }
        }
        if kind == Kind::HeightField {
            match surface::SurfacePlot::declare(g.surface.as_deref(), props, &env, t as u64) {
                Ok(surface) => g.surface = Some(Box::new(surface)),
                Err(message) => diag.push(error(label, message)),
            }
        }
        if old.is_none() {
            let required: &[&str] = match kind {
                Kind::Sphere => &["radius"],
                Kind::Box => &["size"],
                Kind::Cylinder => &["radius", "height"],
                Kind::Tube => &["radius"],
                _ => &[],
            };
            for &n in required {
                if !props.iter().any(|p| p.name == n) {
                    diag.push(error(label, format!("{ty} requires {n}")));
                }
            }
        }
        if kind == Kind::Mesh {
            self.declare_mesh(&mut g, label, props, &env, diag);
        }
        Some(g)
    }
    pub(super) fn model_sample(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<ModelSample> {
        self.model_sample_with_lighting(
            id,
            t,
            overrides,
            crate::scene::SpatialLightingPreset::Default,
        )
    }
    pub(super) fn model_sample_with_lighting(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        space_lighting: crate::scene::SpatialLightingPreset,
    ) -> Option<ModelSample> {
        let g = self.world.geometry(id).projection.as_ref()?;
        let lighting = if g.kind == Kind::Space {
            g.lighting_preset()
        } else {
            space_lighting
        };
        let default_light = lighting
            .default_light_dir()
            .map_or_else(|| math::unit(LEGACY_LIGHT_DIR), |d| math::unit(d.map(f64::from)));
        let normalize_dir = |raw: [f32; 3], fallback: V3| -> V3 {
            let v = raw.map(f64::from);
            let len_sq = math::dot(v, v);
            if len_sq.is_finite() && len_sq > 1e-12 {
                math::unit(v)
            } else {
                fallback
            }
        };
        let mat_default =
            (g.kind != Kind::Space).then(|| lighting.default_child_material()).flatten();
        let material = match g.material.as_ref() {
            Some(m) => crate::scene::SpatialMaterial {
                metallic: if m.authored & AUTH_METALLIC != 0 {
                    m.metallic.evaluate(t)
                } else {
                    mat_default.map_or_else(|| m.metallic.evaluate(t), |(val, _, _)| val)
                },
                roughness: if m.authored & AUTH_ROUGHNESS != 0 {
                    m.roughness.evaluate(t)
                } else {
                    mat_default.map_or_else(|| m.roughness.evaluate(t), |(_, val, _)| val)
                },
                rim: if m.authored & AUTH_RIM != 0 {
                    m.rim.evaluate(t)
                } else {
                    mat_default.map_or_else(|| m.rim.evaluate(t), |(_, _, val)| val)
                },
                emissive: m.emissive.evaluate(t),
                pattern: m.spatial_pattern_at(t),
                pattern_phase: m.pattern_phase.evaluate(t) + m.pattern_speed.integrate_seconds(t),
                ..crate::scene::SpatialMaterial::default()
            },
            None => match mat_default {
                Some((metallic, roughness, rim)) => crate::scene::SpatialMaterial {
                    metallic,
                    roughness,
                    rim,
                    ..crate::scene::SpatialMaterial::default()
                },
                None => crate::scene::SpatialMaterial::default(),
            },
        };
        let mut s = ModelSample {
            xyz: g.xyz.evaluate(t).map(f64::from),
            angles: g.angles.evaluate(t).map(f64::from),
            dimensions: g.dimensions.evaluate(t),
            view: [g.azimuth_deg.evaluate(t), g.pitch_deg.evaluate(t)],
            inverse_distance: g.inverse_distance.as_ref().map_or(0., |track| track.evaluate(t)),
            look_at: g.look_at.as_ref().map_or([0.; 3], |track| track.evaluate(t).map(f64::from)),
            viewport_size: g.viewport_size.as_ref().map(|track| track.evaluate(t).map(f64::from)),
            radius: g.radius.evaluate(t),
            height: g.height.as_ref().map_or(1., |h| h.evaluate(t)),
            top_radius: g.top_radius.as_ref().map(|tr| tr.evaluate(t)),
            tube_radius: g.tube_radius.as_ref().map_or(18., |tr| tr.evaluate(t)),
            segments: g.segments.as_ref().map_or(48., |s| s.evaluate(t)),
            depth: g.depth.as_ref().map_or(40., |d| d.evaluate(t)),
            bevel: g.bevel.as_ref().map_or(0., |b| b.evaluate(t)),
            sweep_deg: g.sweep_deg.as_ref().map_or(360., |s| s.evaluate(t)),
            scale: g.scale.as_ref().map_or(1., |s| s.evaluate(t)),
            light_dir: g
                .light
                .as_ref()
                .map_or(default_light, |track| normalize_dir(track.evaluate(t), default_light)),
            lighting,
            shadows: g.shadows.as_ref().is_none_or(|track| track.evaluate(t)),
            shadow_bias: g
                .shadow_bias
                .as_ref()
                .map_or(DEFAULT_SHADOW_BIAS, |track| track.evaluate(t).clamp(0.0, 0.05)),
            point_lights: g.point_lights.as_deref().map_or_else(Default::default, |lights| {
                std::array::from_fn(|i| lights[i].evaluate(t))
            }),
            fog: g.fog.as_deref().map_or_else(Default::default, |fog| fog.evaluate(t)),
            dof: g.dof.as_deref().map_or_else(Default::default, |dof| dof.evaluate(t)),
            spot_dir: g
                .local_light
                .as_deref()
                .map_or([0.0, 0.0, -1.0], |ll| ll.direction.evaluate(t)),
            cone_deg: g.local_light.as_deref().map_or(0.0, |ll| ll.cone_deg.evaluate(t)),
            penumbra: g.local_light.as_deref().map_or(0.0, |ll| ll.penumbra.evaluate(t)),
            intensity: g.local_light.as_deref().map_or(1.0, |ll| ll.intensity.evaluate(t)),
            section_normal: g
                .section
                .as_ref()
                .map(|section| normalize_dir(section.normal.evaluate(t), [0., 0., 1.])),
            section_offset: g.section.as_ref().map(|section| section.offset.evaluate(t)),
            section_cap_color: g
                .section
                .as_ref()
                .map_or([0.0; 4], |section| section.cap_color.evaluate(t)),
            section_hatch: g.section.as_ref().is_some_and(|section| section.hatch.evaluate(t)),
            material,
        };
        if let Some(map) = overrides.get_by_id(&self.world, id) {
            // Apply whole-view overrides before sub-field overrides so ordering is deterministic.
            let mut apply_pair = |key: &str, value: &Value| -> Result<(), ()> {
                if let Err(message) = s.apply(g.kind, key, value) {
                    let diagnostic = Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Render,
                        format!("{message} at {t}ms"),
                    )
                    .with_subject(format!("{}.{key}", self.world.label(id).unwrap_or("")));
                    let mut diagnostics = self.eval_caches.runtime_diagnostics.borrow_mut();
                    if !diagnostics.contains(&diagnostic) {
                        diagnostics.push(diagnostic);
                    }
                    return Err(());
                }
                Ok(())
            };
            if let Some(view) = map.get("view")
                && apply_pair("view", view).is_err()
            {
                return None;
            }
            let mut failed = false;
            map.for_each(|key, value| {
                if !failed && key != "view" && apply_pair(key, value).is_err() {
                    failed = true;
                }
            });
            if failed {
                return None;
            }
        }
        Some(s)
    }
    pub(super) fn model_pose_at(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<(Camera, Pose, Pose)> {
        let (cam, pose, par, _) = self.model_pose_and_scale_at(id, t, overrides)?;
        Some((cam, pose, par))
    }
    pub(super) fn model_pose_and_scale_at(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<(Camera, Pose, Pose, f64)> {
        let g = self.world.geometry(id).projection.as_ref()?;
        let s = self.model_sample(id, t, overrides)?;
        if g.kind == Kind::Space {
            return Some((s.camera(), s.root_pose(), Pose::ID, 1.0));
        }
        let parent = self.world.hierarchy(id).parent?;
        let (cam, par, _, parent_scale) = self.model_pose_and_scale_at(parent, t, overrides)?;
        let owner = self
            .world
            .geometry(parent)
            .projection
            .as_ref()
            .filter(|g| g.kind.has_faces())
            .and_then(|g| {
                self.model_sample(parent, t, overrides)?
                    .with_scale(parent_scale)
                    .face_owner(g.kind)
            });
        let pose = s.placed(g, par, owner, cam, parent_scale);
        let accumulated_scale = if g.kind == Kind::Group {
            parent_scale * f64::from(s.scale)
        } else {
            parent_scale
        };
        Some((cam, pose, par, accumulated_scale))
    }
    pub(in crate::timeline) fn inject_build_face_members(
        &self,
        id: EntityId,
        label: &str,
        t: u64,
        env: &mut Environment,
    ) {
        let role = role_for_type(self.world.actor_type(id));
        let marker = if role == SpatialRole::Cylinder {
            "$cylinder"
        } else {
            "$box"
        };
        env.set(&format!("{label}.{marker}"), Value::Bool(true));
        let empty = crate::timeline::modifiers::FrameOverridesRef::Empty;
        let frame = Self::point_query_frame(t, self.canvas_dimensions(), empty);
        for name in role.face_slots() {
            let face = format!("{label}.faces.{name}");
            if let Some(id) = self.world.get_id(&face) {
                env.set(
                    &face,
                    Value::ActorRef(crate::timeline::plan_value::ActorRef::caller(face.as_str())),
                );
                let p = self.actor_point_transform(id, &frame, false).0 * kurbo::Point::ORIGIN;
                env.set(&format!("{face}.center"), Value::Vec2([p.x, p.y]));
            }
        }
    }
}

pub(super) fn eval_spatial_prop(
    name: &str,
    expr: &crate::ast::Expr,
    env: &crate::timeline::Environment,
) -> Result<Value, String> {
    if let Some(s) = crate::timeline::lookup::extract_enum_ident_or_str(name, expr, env) {
        return Ok(Value::Str(s));
    }
    crate::timeline::evaluate_expr(expr, env).map_err(|e| e.to_string())
}
