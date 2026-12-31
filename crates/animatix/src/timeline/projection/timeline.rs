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
        if animatix_core::spatial::role_for_type(ty) == animatix_core::spatial::SpatialRole::Group {
            for p in props {
                let tip = match p.name.as_str() {
                    "pitch_deg" => "Replace Group.pitch_deg with Space3D and view:ortho(pitch:…)",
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
            (Domain::Model, SpatialRole::Group) => Kind::Group,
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
            (Domain::Model, SpatialRole::Sweep) => Kind::Sweep,
            (Domain::Model, SpatialRole::Loft) => Kind::Loft,
            (Domain::Model, SpatialRole::Boolean) => Kind::Boolean,
            (Domain::Model, SpatialRole::Light) => Kind::Light,
            _ => {
                for p in props.iter().filter(|p| {
                    spatial_key(&p.name)
                        && !matches!(
                            p.name.as_str(),
                            "radius" | "rotate" | "at" | "anchor" | "offset" | "orient"
                        )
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
        let mut g = old.cloned().unwrap_or_else(|| ProjectedGeometry::new(kind));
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
            if kind == Kind::Space
                && matches!(p.name.as_str(), "at" | "anchor" | "offset" | "orient")
            {
                continue;
            }
            if spatial_key(&p.name) || kind.owns_dimension(&p.name) {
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
                if (role == SpatialRole::Sweep
                    && matches!(p.name.as_str(), "spine" | "domain" | "closed" | "caps"))
                    || (role == SpatialRole::Loft
                        && matches!(p.name.as_str(), "interpolation" | "closed" | "caps"))
                {
                    continue;
                }
                if p.name == "at"
                    && let Some(target_path) = expr_to_target_path(&p.value)
                {
                    let mut cyclic = false;
                    let mut visited_roots = std::collections::HashSet::new();
                    visited_roots.insert(label.to_string());
                    let mut cur_target = target_path.clone();
                    loop {
                        if cur_target == label || cur_target.starts_with(&format!("{label}.")) {
                            cyclic = true;
                            break;
                        }
                        let Some(cur_root) = cur_target.split('.').next() else {
                            break;
                        };
                        if !visited_roots.insert(cur_root.to_string()) {
                            break;
                        }
                        let next_target = self
                            .world
                            .get_id(cur_root)
                            .and_then(|tid| self.world.geometry(tid).projection.as_ref())
                            .and_then(|tg| tg.at_target().map(str::to_string));
                        match next_target {
                            Some(nt) => cur_target = nt,
                            None => break,
                        }
                    }
                    if cyclic {
                        diag.push(
                            error(
                                label,
                                format!(
                                    "Actor '{label}' cannot have a cyclic 3D `at` reference to '{target_path}'"
                                ),
                            )
                            .with_byte_span(p.value_span),
                        );
                    } else {
                        g.set_at_target(Some(target_path));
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
        if let Some(sw) = g.sweep_data_mut()
            && let Err(e) = sw.declare(props, &env)
        {
            diag.push(error(label, e));
        }
        if let Some(lf) = g.loft_data_mut() {
            lf.declare(props, &env);
        }
        if role.model_stroke() {
            match plot::ModelPath::declare(g.path(), role, props, &env, t as u64) {
                Ok(path) => g.set_path(path),
                Err(message) => diag.push(error(label, message)),
            }
        }
        if role == SpatialRole::Tube {
            match tube::Tube::declare(g.tube(), props, &env, t as u64) {
                Ok(tube) => g.set_tube(tube),
                Err(message) => diag.push(error(label, message)),
            }
        }
        if kind == Kind::HeightField {
            match surface::SurfacePlot::declare(g.surface(), props, &env, t as u64) {
                Ok(surface) => g.set_surface(surface),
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
        let lighting = if g.kind() == Kind::Space {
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
            (g.kind() != Kind::Space).then(|| lighting.default_child_material()).flatten();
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
            offset: g.offset.evaluate(t).map(f64::from),
            angles: g.angles.evaluate(t).map(f64::from),
            dimensions: [1.; 3],
            view: super::view::ISO,
            inverse_distance: 0.,
            look_at: [0.; 3],
            viewport_size: None,
            radius: 1.,
            npr: Default::default(),
            height: 1.,
            top_radius: None,
            tube_radius: 18.,
            segments: 48.,
            depth: 40.,
            bevel: 0.,
            sweep: std::f32::consts::TAU,
            twist: 0.,
            taper: 1.,
            scale: 1.,
            light_dir: default_light,
            lighting,
            shadows: true,
            shadow_bias: DEFAULT_SHADOW_BIAS,
            fog: Default::default(),
            dof: Default::default(),
            spot_dir: [0.0, 0.0, -1.0],
            cone: 0.0,
            penumbra: 0.3,
            intensity: 1.0,
            section_normal: None,
            section_offset: None,
            section_cap_color: [0.0; 4],
            section_hatch: false,
            material,
        };
        match &g.data {
            KindData::Space(sp) => {
                s.view = [sp.azimuth.evaluate(t), sp.pitch.evaluate(t)];
                s.inverse_distance = sp.inverse_distance.as_ref().map_or(0., |tr| tr.evaluate(t));
                s.look_at = sp.look_at.as_ref().map_or([0.; 3], |tr| tr.evaluate(t).map(f64::from));
                s.viewport_size = sp.viewport_size.as_ref().map(|tr| tr.evaluate(t).map(f64::from));
                s.light_dir = sp
                    .light
                    .as_ref()
                    .map_or(default_light, |tr| normalize_dir(tr.evaluate(t), default_light));
                s.shadows = sp.shadows.as_ref().is_none_or(|tr| tr.evaluate(t));
                s.shadow_bias = sp
                    .shadow_bias
                    .as_ref()
                    .map_or(DEFAULT_SHADOW_BIAS, |tr| tr.evaluate(t).clamp(0.0, 0.05));
                s.fog = sp.fog.as_ref().map_or_else(Default::default, |f| f.evaluate(t));
                s.dof = sp.dof.as_ref().map_or_else(Default::default, |d| d.evaluate(t));
                s.npr = sp.npr.as_ref().map_or_else(Default::default, |n| n.evaluate(t));
            },
            KindData::Group(gr) => {
                s.scale = gr.scale.evaluate(t);
            },
            KindData::Box(bx) => {
                s.dimensions = bx.dimensions.evaluate(t);
                s.bevel = bx.bevel.evaluate(t);
            },
            KindData::Sphere(r) => {
                s.radius = r.evaluate(t);
            },
            KindData::Cylinder(c) => {
                s.radius = c.radius.evaluate(t);
                s.height = c.height.evaluate(t);
                s.top_radius = c.top_radius.as_ref().map(|tr| tr.evaluate(t));
            },
            KindData::Tube(tb) => {
                s.radius = tb.radius.evaluate(t);
            },
            KindData::Torus(tr) => {
                s.radius = tr.radius.evaluate(t);
                s.tube_radius = tr.tube_radius.evaluate(t);
                s.segments = tr.segments.evaluate(t);
            },
            KindData::Extrude(ex) => {
                s.depth = ex.depth.evaluate(t);
                s.bevel = ex.bevel.evaluate(t);
            },
            KindData::Lathe(lt) => {
                s.segments = lt.segments.evaluate(t);
                s.sweep = lt.sweep.evaluate(t);
            },
            KindData::Sweep(sw) => {
                s.segments = sw.segments.evaluate(t);
                s.twist = sw.twist.evaluate(t);
                s.taper = sw.taper.evaluate(t);
            },
            KindData::Loft(lf) => {
                s.segments = lf.segments.evaluate(t);
            },
            KindData::Light(l) => {
                s.radius = l.radius.evaluate(t);
                s.spot_dir = l.tracks.direction.evaluate(t);
                s.cone = l.tracks.cone.evaluate(t);
                s.penumbra = l.tracks.penumbra.evaluate(t);
                s.intensity = l.tracks.intensity.evaluate(t);
            },
            KindData::Plane(_)
            | KindData::Line(_)
            | KindData::Arrow(_)
            | KindData::Curve(_)
            | KindData::HeightField(_)
            | KindData::Anchor
            | KindData::Mesh(_)
            | KindData::Boolean => {},
        }
        if let Some(section) = g.section() {
            s.section_normal = Some(normalize_dir(section.normal.evaluate(t), [0., 0., 1.]));
            s.section_offset = Some(section.offset.evaluate(t));
            s.section_cap_color = section.cap_color.evaluate(t);
            s.section_hatch = section.hatch.evaluate(t);
        }
        if let Some(map) = overrides.get_by_id(&self.world, id) {
            // Apply whole-view overrides before sub-field overrides so ordering is deterministic.
            let mut apply_pair = |key: &str, value: &Value| -> Result<(), ()> {
                if let Err(message) = s.apply(g.kind(), key, value) {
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
    #[cfg(test)]
    pub(in crate::timeline) fn debug_model_pose_at(
        &self,
        id: EntityId,
        t: u64,
    ) -> Option<[[f64; 3]; 4]> {
        let (_, pose, _) =
            self.model_pose_at(id, t, crate::timeline::modifiers::FrameOverridesRef::Empty)?;
        Some([pose.o, pose.u, pose.v, pose.n])
    }
    pub(super) fn external_anchor_bounds(
        &self,
        id: EntityId,
        g: &ProjectedGeometry,
        sample: &ModelSample,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<[[f64; 3]; 2]> {
        if g.anchor_z == AnchorZ::Center {
            return None;
        }
        match g.kind() {
            Kind::Extrude | Kind::Lathe | Kind::Sweep | Kind::Loft => self
                .procedural_mesh_for(id, g, *sample, t, self.canvas_dimensions(), overrides)
                .map(|mesh| mesh.bounds),
            Kind::Boolean => {
                let frame = Self::point_query_frame(t, self.canvas_dimensions(), overrides);
                let batches =
                    self.evaluate_3d_boolean_batches(id, g, *sample, [1.0; 4], 1.0, &frame);
                let mut lower = [f64::INFINITY; 3];
                let mut upper = [f64::NEG_INFINITY; 3];
                for batch in &batches {
                    let [b_lo, b_hi] = batch.mesh.bounds;
                    for axis in 0..3 {
                        lower[axis] = lower[axis].min(b_lo[axis]);
                        upper[axis] = upper[axis].max(b_hi[axis]);
                    }
                }
                (lower[0].is_finite() && upper[0].is_finite()).then_some([lower, upper])
            },
            _ => None,
        }
    }

    pub(super) fn resolve_actor_port_offset(
        &self,
        actor_id: EntityId,
        port_name: &str,
        parent_scale: f64,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<[f64; 3]> {
        let suffix = format!(".{port_name}");
        let direct_id = self
            .world
            .label(actor_id)
            .and_then(|lbl| self.world.get_id(&format!("{lbl}.{port_name}")));
        let port_id = direct_id.or_else(|| {
            let mut stack: Vec<EntityId> = self.world.hierarchy(actor_id).children.to_vec();
            while let Some(cid) = stack.pop() {
                if let Some(lbl) = self.world.label(cid)
                    && (lbl == port_name || lbl.ends_with(&suffix))
                    && self.world.geometry(cid).projection.is_some()
                {
                    return Some(cid);
                }
                stack.extend_from_slice(&self.world.hierarchy(cid).children);
            }
            None
        })?;
        // Walk from port_id up to actor_id to accumulate local offset inside this actor.
        let mut chain = Vec::new();
        let mut cur = port_id;
        while cur != actor_id {
            chain.push(cur);
            cur = self.world.hierarchy(cur).parent?;
        }
        let mut local_pose = Pose::ID;
        let mut cur_scale = parent_scale;
        for cid in chain.into_iter().rev() {
            let cg = self.world.geometry(cid).projection.as_ref()?;
            let cs = self.model_sample(cid, t, overrides)?;
            local_pose = local_pose.compose(cs.local_pose(cg, None, cur_scale));
            if cg.kind() == Kind::Group {
                cur_scale *= f64::from(cs.scale);
            }
        }
        Some(local_pose.o.map(|c| -c))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_placed_pose(
        &self,
        id: EntityId,
        g: &ProjectedGeometry,
        sample: &ModelSample,
        par: Pose,
        owner: Option<[f32; 3]>,
        camera: Camera,
        parent_scale: f64,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        visited: &mut std::collections::HashSet<EntityId>,
    ) -> Pose {
        let external_bounds = self.external_anchor_bounds(id, g, sample, t, overrides);
        let anchor_port_offset = g
            .anchor_port()
            .and_then(|port| self.resolve_actor_port_offset(id, port, parent_scale, t, overrides));
        let target_id = g.at_target().and_then(|target_path| {
            let segs: Vec<&str> = target_path.split('.').collect();
            self.world
                .resolve_path(&segs)
                .and_then(|lbl| self.world.get_id(&lbl))
                .or_else(|| self.world.get_id(target_path))
        });
        if let Some(target_id) = target_id
            && !visited.contains(&target_id)
            && let Some((_, target_pose, _, _)) =
                self.model_pose_and_scale_at_inner(target_id, t, overrides, visited)
        {
            let orient = g.orient().unwrap_or(true);
            let base_pose = if orient {
                target_pose
            } else {
                Pose {
                    o: target_pose.o,
                    ..par
                }
            };
            let mut anchored_sample = *sample;
            anchored_sample.xyz = [0.0; 3];
            return anchored_sample.placed_with_anchors(
                g,
                base_pose,
                owner,
                camera,
                parent_scale,
                external_bounds,
                anchor_port_offset,
            );
        }
        sample.placed_with_anchors(
            g,
            par,
            owner,
            camera,
            parent_scale,
            external_bounds,
            anchor_port_offset,
        )
    }

    pub(super) fn model_pose_and_scale_at(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<(Camera, Pose, Pose, f64)> {
        let mut visited = std::collections::HashSet::new();
        self.model_pose_and_scale_at_inner(id, t, overrides, &mut visited)
    }

    pub(super) fn model_pose_and_scale_at_inner(
        &self,
        id: EntityId,
        t: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        visited: &mut std::collections::HashSet<EntityId>,
    ) -> Option<(Camera, Pose, Pose, f64)> {
        if !visited.insert(id) {
            return None;
        }
        let result = (|| {
            let g = self.world.geometry(id).projection.as_ref()?;
            let s = self.model_sample(id, t, overrides)?;
            if g.kind() == Kind::Space {
                return Some((s.camera(), s.root_pose(), Pose::ID, 1.0));
            }
            let parent = self.world.hierarchy(id).parent?;
            let (cam, par, _, parent_scale) =
                self.model_pose_and_scale_at_inner(parent, t, overrides, visited)?;
            let owner = self
                .world
                .geometry(parent)
                .projection
                .as_ref()
                .filter(|g| g.kind().has_faces())
                .and_then(|g| {
                    self.model_sample(parent, t, overrides)?
                        .with_scale(parent_scale)
                        .face_owner(g.kind())
                });
            let pose = self.resolve_placed_pose(
                id,
                g,
                &s,
                par,
                owner,
                cam,
                parent_scale,
                t,
                overrides,
                visited,
            );
            let accumulated_scale = if g.kind() == Kind::Group {
                parent_scale * f64::from(s.scale)
            } else {
                parent_scale
            };
            Some((cam, pose, par, accumulated_scale))
        })();
        visited.remove(&id);
        result
    }
    pub(in crate::timeline) fn inject_build_face_members(
        &self,
        id: EntityId,
        label: &str,
        t: u64,
        env: &mut Environment,
    ) {
        let role = role_for_type(self.world.actor_type(id));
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

fn expr_to_target_path(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Path(parts) if parts.len() >= 2 => Some(parts.join(".")),
        Expr::Field(base, field) => {
            let mut segments = vec![field.clone()];
            let mut cur = base.as_ref();
            loop {
                match cur {
                    Expr::Ident(id) => {
                        segments.push(id.clone());
                        break;
                    },
                    Expr::Path(parts) => {
                        for p in parts.iter().rev() {
                            segments.push(p.clone());
                        }
                        break;
                    },
                    Expr::Field(next, f) => {
                        segments.push(f.clone());
                        cur = next.as_ref();
                    },
                    _ => return None,
                }
            }
            segments.reverse();
            Some(segments.join("."))
        },
        _ => None,
    }
}

pub(super) fn eval_spatial_prop(
    name: &str,
    expr: &crate::ast::Expr,
    env: &crate::timeline::Environment,
) -> Result<Value, String> {
    if name == "anchor"
        && let crate::ast::Expr::Ident(s) = expr
    {
        return Ok(Value::Str(s.clone()));
    }
    if let Some(s) = crate::timeline::lookup::extract_enum_ident_or_str(name, expr, env) {
        return Ok(Value::Str(s));
    }
    crate::timeline::evaluate_expr(expr, env).map_err(|e| e.to_string())
}
