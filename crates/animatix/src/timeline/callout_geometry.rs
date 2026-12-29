//! Shared geometry derivation for `Callout` actors.

use crate::timeline::animation_track::{CalloutPlace, SceneAnchor};
use crate::timeline::{Environment, SceneDimensions, Timeline, TrackAccessor, Value};

// -- Resolver trait --

/// Narrow read-only interface that primitives need for target-mode layout.
///
/// This deliberately does **not** expose the full `Timeline`; primitives
/// must only query geometric data about other actors, not mutate state.
pub trait TargetResolver {
    /// Return the world-space AABB centre and half-size of the named actor at
    /// `time_ms`, or `None` if the actor does not exist.
    ///
    /// The half-size is the half-extent of the returned bounding box.
    fn target_bounds(
        &self,
        name: &str,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
    ) -> Option<([f32; 2], [f32; 2])>;

    /// Scene-space point at an emission time, before camera projection.
    fn particle_birth_point(
        &self,
        _id: super::EntityId,
        _point: super::ActorPoint,
        _ms: u64,
    ) -> Option<kurbo::Point> {
        None
    }
    /// Convert scene-space particle geometry to this actor's current local coordinates.
    fn world_to_particle_space(&self, _id: super::EntityId) -> Option<kurbo::Affine> {
        None
    }

    /// Read a named point from the actor's current transformed layout box.
    fn actor_point(&self, _id: super::EntityId, _point: super::ActorPoint) -> Option<kurbo::Point> {
        None
    }

    /// Resolve the live scientific color scale for a named target plot or `Graph` at `time_ms`.
    fn target_color_scale(
        &self,
        _name: &str,
        _time_ms: u64,
    ) -> Option<crate::timeline::plot::ResolvedColorScale> {
        None
    }

    /// Resolve a target shape actor's world-space [`kurbo::BezPath`] at `time_ms`,
    /// guarding against self-reference (`requester_id`).
    fn target_world_path(
        &self,
        _requester_id: super::EntityId,
        _name: &str,
        _time_ms: u64,
        _scene_dimensions: SceneDimensions,
    ) -> Option<kurbo::BezPath> {
        None
    }

    /// Resolve a frame-local `VectorFieldSampler` for
    /// a target `VectorField` actor at the current frame time.
    fn vector_field_sampler(
        &self,
        _id: super::EntityId,
    ) -> Option<crate::timeline::particles::VectorFieldSampler> {
        None
    }
}

pub(crate) struct FrameTargetResolver<'a, 'f> {
    pub timeline: &'a Timeline,
    pub frame: &'a crate::primitives::RenderFrame<'f>,
}

impl FrameTargetResolver<'_, '_> {
    pub(crate) fn scene_point_at(
        &self,
        id: super::EntityId,
        point: super::ActorPoint,
        ms: u64,
    ) -> Option<kurbo::Point> {
        self.with_frame_at(&[id], ms, |frame| self.timeline.actor_point(id, point, frame, false))
    }

    /// Evaluate all requested geometry against one modifier snapshot at a scene time.
    pub(crate) fn with_frame_at<T>(
        &self,
        ids: &[super::EntityId],
        ms: u64,
        read: impl FnOnce(&crate::primitives::RenderFrame<'_>) -> Option<T>,
    ) -> Option<T> {
        let dims = self.frame.scene_dimensions;
        let mut overrides = crate::timeline::modifiers::FrameOverrides::default();
        let needs_modifiers = !self.timeline.modifier_programs.is_empty()
            && ids.iter().any(|&id| {
                self.timeline.ancestor_layout_uses_modifiers(id) || {
                    let mut ancestor = Some(id);
                    std::iter::from_fn(|| {
                        let node = ancestor?;
                        ancestor = self.timeline.world.hierarchy(node).parent;
                        self.timeline.world.label(node)
                    })
                    .any(|label| self.timeline.is_targeted_by_modifier(label))
                }
            });
        if needs_modifiers {
            let mut env = self.timeline.build_frame_env_with_overrides_ref(
                ms,
                dims,
                crate::timeline::modifiers::FrameOverridesRef::Empty,
                None,
            );
            if let Some(current) = self.frame.frame_env {
                env.set_runtime_inputs(current.runtime_inputs.clone());
            }
            for program in &self.timeline.modifier_programs {
                if let Err(error) = self.timeline.apply_modifier_program(
                    program,
                    ms,
                    dims,
                    &mut env,
                    &mut overrides,
                ) {
                    tracing::warn!("actor point modifier at {ms}ms: {error:?}");
                    return None;
                }
            }
        }
        let frame = Timeline::point_query_frame(
            ms,
            dims,
            crate::timeline::modifiers::FrameOverridesRef::from(&overrides),
        );
        read(&frame)
    }
}

impl TargetResolver for FrameTargetResolver<'_, '_> {
    fn target_bounds(
        &self,
        name: &str,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
    ) -> Option<([f32; 2], [f32; 2])> {
        if self.frame.time_ms == time_ms {
            let resolved_owned;
            let resolved = if self.timeline.world.tracks.contains_key(name) {
                Some(name)
            } else if name.contains('.') {
                let segments: Vec<&str> = name.split('.').collect();
                resolved_owned = self.timeline.world.resolve_path(&segments);
                resolved_owned.as_deref()
            } else {
                Some(name)
            };
            if let Some(id) = resolved.and_then(|n| self.timeline.get_entity_id(n))
                && self.timeline.enclosing_model(id).is_some()
            {
                return self
                    .timeline
                    .projected_model_origin(id, self.frame, false)
                    .map(|pt| ([pt.x as f32, pt.y as f32], [0.0, 0.0]));
            }
        }
        self.timeline.target_bounds(name, time_ms, scene_dimensions)
    }

    fn world_to_particle_space(&self, id: super::EntityId) -> Option<kurbo::Affine> {
        let (transform, _) = self.timeline.actor_point_transform(id, self.frame, false);
        (transform.determinant().abs() > f64::EPSILON).then(|| transform.inverse())
    }

    fn particle_birth_point(
        &self,
        id: super::EntityId,
        point: super::ActorPoint,
        ms: u64,
    ) -> Option<kurbo::Point> {
        self.scene_point_at(id, point, ms)
    }

    fn actor_point(&self, id: super::EntityId, point: super::ActorPoint) -> Option<kurbo::Point> {
        self.timeline.actor_point(id, point, self.frame, true)
    }

    fn target_color_scale(
        &self,
        name: &str,
        time_ms: u64,
    ) -> Option<crate::timeline::plot::ResolvedColorScale> {
        self.timeline.resolve_target_color_scale(name, time_ms, self.frame.frame_env)
    }

    fn target_world_path(
        &self,
        requester_id: super::EntityId,
        name: &str,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
    ) -> Option<kurbo::BezPath> {
        self.timeline.resolve_target_world_path_with_frame(
            requester_id,
            name,
            time_ms,
            scene_dimensions,
            Some(self.frame),
        )
    }

    fn vector_field_sampler(
        &self,
        id: super::EntityId,
    ) -> Option<crate::timeline::particles::VectorFieldSampler> {
        let plot = self.timeline.world.procedural_plot(id)?;
        if plot.plot_type != crate::timeline::plot::ProceduralPlotKind::VectorField {
            return None;
        }
        let (field_to_world, _) = self.timeline.actor_point_transform(id, self.frame, false);
        let time_ms = self.frame.time_ms;
        let transitions = self.timeline.world.func_transitions(id);
        let active = transitions.iter().find_map(|t| t.active_at(time_ms));
        let func_ref = if let Some((progress, from, to, _)) = active {
            crate::timeline::plot::PlotFuncRef::Blended { from, to, progress }
        } else {
            match transitions.iter().rev().find(|t| t.is_complete_at(time_ms)) {
                Some(t) => crate::timeline::plot::PlotFuncRef::Single(&t.to),
                None => crate::timeline::plot::PlotFuncRef::Declaration(
                    &plot.func_args,
                    &plot.func_body,
                    &plot.extra_captures,
                ),
            }
        };
        let source = func_ref.to_func_source();

        let env = if let Some(frame_env) = self.frame.frame_env {
            frame_env.clone()
        } else {
            self.timeline.build_frame_env_with_overrides_ref(
                time_ms,
                self.frame.scene_dimensions,
                self.frame.overrides,
                None,
            )
        };
        let mut bindings = self.timeline.collect_plot_param_bindings(id, plot, time_ms);
        for (name, val) in &plot.params {
            if !bindings.iter().any(|(k, _)| k == name) && env.get(name).is_none() {
                bindings.push((name.clone(), Value::Num(*val)));
            }
        }
        if !bindings.is_empty() {
            env.push_let_scope(bindings);
        }

        crate::timeline::particles::VectorFieldSampler::new(field_to_world, plot, source, env)
    }
}

impl Timeline {
    /// Resolve a target shape actor's world-space `BezPath` for `Text.text_path`.
    pub(crate) fn resolve_target_world_path(
        &self,
        requester_id: super::EntityId,
        name: &str,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
    ) -> Option<kurbo::BezPath> {
        self.resolve_target_world_path_with_frame(
            requester_id,
            name,
            time_ms,
            scene_dimensions,
            None,
        )
    }

    pub(crate) fn resolve_target_world_path_with_frame(
        &self,
        requester_id: super::EntityId,
        name: &str,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        frame: Option<&crate::primitives::RenderFrame<'_>>,
    ) -> Option<kurbo::BezPath> {
        use kurbo::Shape;

        let resolved_owned;
        let resolved_name = if self.world.tracks.contains_key(name) {
            name
        } else if name.contains('.') {
            let segments: Vec<&str> = name.split('.').collect();
            resolved_owned = self.world.resolve_path(&segments)?;
            resolved_owned.as_str()
        } else {
            name
        };

        let target_id = self.get_entity_id(resolved_name)?;
        if target_id == requester_id {
            return None;
        }

        let shape = self.world.shape(target_id)?;
        let style = self.world.style(target_id);
        let vector_paths = shape.evaluate_vector_paths(style, time_ms, self.world.shape_epoch());
        let mut local_path = if let Some(first) = vector_paths.first() {
            first.path.as_ref().clone()
        } else {
            let geom = self.world.geometry(target_id);
            let half = geom
                .layout_size_get(time_ms)
                .unwrap_or_else(|| geom.size.get(time_ms, [50.0, 50.0]));
            let hw = f64::from(half[0]);
            let hh = f64::from(half[1]);
            use animatix_core::caps::ShapeKind;
            match self.world.caps(target_id).shape {
                Some(ShapeKind::Ellipse) => {
                    let plan = self.world.property_plan(target_id);
                    let start_rad = f64::from(plan.sample_f32(
                        const { animatix_core::property::const_descriptor_id("start_angle") },
                        time_ms,
                        0.0,
                    ));
                    let end_rad = f64::from(plan.sample_f32(
                        const { animatix_core::property::const_descriptor_id("end_angle") },
                        time_ms,
                        std::f32::consts::TAU,
                    ));
                    let inner_r = f64::from(plan.sample_f32(
                        const { animatix_core::property::const_descriptor_id("inner_radius") },
                        time_ms,
                        0.0,
                    ));
                    if (end_rad - start_rad).abs() < std::f64::consts::TAU - 1e-4 || inner_r > 0.0 {
                        crate::timeline::behavior::builtin::shape::build_ellipse_sector_path(
                            hw, hh, start_rad, end_rad, inner_r, false, 0.0,
                        )
                    } else {
                        kurbo::Ellipse::new((0.0, 0.0), (hw, hh), 0.0).to_path(0.1)
                    }
                },
                Some(ShapeKind::Rect) => {
                    let cr = f64::from(shape.corner_radius.get(time_ms, 0.0)).max(0.0);
                    kurbo::RoundedRect::new(-hw, -hh, hw, hh, cr).to_path(0.1)
                },
                Some(ShapeKind::Line | ShapeKind::Arrow) => {
                    let from = shape.line_from.get(time_ms, [-50.0, 0.0]);
                    let to = shape.line_to.get(time_ms, [50.0, 0.0]);
                    let mut bp = kurbo::BezPath::new();
                    bp.move_to((f64::from(from[0]), f64::from(from[1])));
                    bp.line_to((f64::from(to[0]), f64::from(to[1])));
                    bp
                },
                Some(ShapeKind::Polygon) => {
                    let pts = shape.points.get(time_ms, Vec::new());
                    let mut bp = kurbo::BezPath::new();
                    if let Some(first) = pts.first() {
                        bp.move_to((f64::from(first[0]), f64::from(first[1])));
                        for p in pts.iter().skip(1) {
                            bp.line_to((f64::from(p[0]), f64::from(p[1])));
                        }
                        bp.close_path();
                    }
                    bp
                },
                _ => return None,
            }
        };

        if local_path.is_empty() {
            return None;
        }
        if let Some(frame) = frame {
            let (world, _) = self.actor_point_transform(target_id, frame, false);
            local_path.apply_affine(world);
        } else if let Some(world) =
            self.actor_world_affine(resolved_name, time_ms, scene_dimensions)
        {
            local_path.apply_affine(world);
        }
        Some(local_path)
    }
}

impl TargetResolver for Timeline {
    fn target_world_path(
        &self,
        requester_id: super::EntityId,
        name: &str,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
    ) -> Option<kurbo::BezPath> {
        self.resolve_target_world_path(requester_id, name, time_ms, scene_dimensions)
    }
    fn target_color_scale(
        &self,
        name: &str,
        time_ms: u64,
    ) -> Option<crate::timeline::plot::ResolvedColorScale> {
        self.resolve_target_color_scale(name, time_ms, None)
    }

    fn target_bounds(
        &self,
        name: &str,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
    ) -> Option<([f32; 2], [f32; 2])> {
        let resolved_owned;
        let name = if self.world.tracks.contains_key(name) {
            name
        } else if name.contains('.') {
            let segments: Vec<&str> = name.split('.').collect();
            resolved_owned = self.world.resolve_path(&segments)?;
            resolved_owned.as_str()
        } else {
            name
        };

        // Prefer the exact world AABB emitted from render commands on the
        // current frame. This reflects text/path/image geometry in addition to
        // the declared size box and works for already-evaluated targets.
        if let Some(rect) = self.precise_bounds_for(name) {
            let centre = rect.center();
            let half = rect.size() * 0.5;
            return Some((
                [centre.x as f32, centre.y as f32],
                [half.width as f32, half.height as f32],
            ));
        }

        let id = self.get_entity_id(name)?;
        if self.enclosing_model(id).is_some() {
            let frame = Self::point_query_frame(
                time_ms,
                scene_dimensions,
                crate::timeline::modifiers::FrameOverridesRef::Empty,
            );
            return self
                .projected_model_origin(id, &frame, false)
                .map(|pt| ([pt.x as f32, pt.y as f32], [0.0, 0.0]));
        }
        let half_local = self
            .world
            .geometry(id)
            .layout_size_get(time_ms)
            .unwrap_or_else(|| self.world.geometry(id).size.get(time_ms, [50.0, 50.0]));
        // Use the world affine to get a transform-aware AABB.
        if let Some(world) = self.actor_world_affine(name, time_ms, scene_dimensions) {
            // Transform the four corners of the local rect through the world affine.
            let hw = half_local[0] as f64;
            let hh = half_local[1] as f64;
            let corners = [
                world * kurbo::Point::new(-hw, -hh),
                world * kurbo::Point::new(hw, -hh),
                world * kurbo::Point::new(-hw, hh),
                world * kurbo::Point::new(hw, hh),
            ];
            let x0 = corners.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
            let x1 = corners.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
            let y0 = corners.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
            let y1 = corners.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
            let centre = [((x0 + x1) / 2.0) as f32, ((y0 + y1) / 2.0) as f32];
            let half = [((x1 - x0) / 2.0) as f32, ((y1 - y0) / 2.0) as f32];
            Some((centre, half))
        } else {
            // Fallback for actors not yet in the scene graph: use raw position + size.
            let centre = self.world.geometry(id).position.get(time_ms, [0.0, 0.0]);
            Some((centre, half_local))
        }
    }
}

// -- Geometry output --

/// Minimal geometry produced by targeted-callout derivation.
pub struct CalloutGeometry {
    /// Scene-space tip point (`to`).
    pub to: [f32; 2],
    /// Scene-space tail origin point (`from`).
    pub from: [f32; 2],
    /// Scene-space label origin (absolute, i.e. `to + label_at`).
    pub label_point: [f32; 2],
    /// Whether the callout has a non-empty target (targeted mode).
    pub is_targeted: bool,
    /// Target AABB centre in scene space (only valid when `is_targeted`).
    pub target_centre: [f32; 2],
    /// Target AABB half-extents in scene space (only valid when `is_targeted`).
    pub target_half: [f32; 2],
    /// Current standoff value (distance from attach point to `from`).
    pub standoff: f32,
    /// Current place value.
    pub place: CalloutPlace,
}

// -- Public helpers --

/// Derive full callout geometry from the actor's animation track.
///
/// `resolver` is used only when `target` is non-empty.  Pass `None` to
/// always fall back to the track's manual `from`/`to` values.
///
/// `scene_dimensions` is forwarded to the resolver so world-transform-aware
/// bounds (translation, scale, rotation) can be computed correctly.
///
/// Attach-point formula (unrotated AABB):
/// - `"above"` / `"top"` -> centre top edge
/// - `"below"` / `"bottom"` -> centre bottom edge
/// - `"left"` -> centre left edge
/// - anything else (incl. `"right"`) -> centre right edge
pub fn derive_callout_geometry(
    geometry: &crate::timeline::animation_track::GeometryTracks,
    shape: &crate::timeline::animation_track::ShapeTracks,
    time_ms: u64,
    resolver: Option<&dyn TargetResolver>,
    scene_dimensions: SceneDimensions,
) -> CalloutGeometry {
    let extras = geometry.extras();
    let target_name =
        extras.map(|e| e.callout_target.get(time_ms, String::new())).unwrap_or_default();
    let manual_to = shape.line_to.get(time_ms, [100.0, 0.0]);
    let manual_from = shape.line_from.get(time_ms, [-100.0, 0.0]);
    let label_at = extras.map_or([0.0, 50.0], |e| e.label_at.get(time_ms, [0.0, 50.0]));
    let place =
        extras.map_or(CalloutPlace::Right, |e| e.callout_place.get(time_ms, CalloutPlace::Right));
    let standoff = extras.map_or(40.0, |e| e.callout_standoff.get(time_ms, 40.0));
    let to_offset = extras.map_or([0.0, 0.0], |e| e.callout_to_offset.get(time_ms, [0.0, 0.0]));

    let (to, from, is_targeted, target_centre, target_half) = if !target_name.is_empty() {
        if let Some(res) = resolver {
            if let Some((centre, half)) = res.target_bounds(&target_name, time_ms, scene_dimensions)
            {
                let attach = attach_point(place, centre, half);
                let to = [attach[0] + to_offset[0], attach[1] + to_offset[1]];
                let dir = place_direction(place);
                let from = [to[0] + dir[0] * standoff, to[1] + dir[1] * standoff];
                (to, from, true, centre, half)
            } else {
                (manual_to, manual_from, false, [0.0f32; 2], [0.0f32; 2])
            }
        } else {
            (manual_to, manual_from, false, [0.0f32; 2], [0.0f32; 2])
        }
    } else {
        (manual_to, manual_from, false, [0.0f32; 2], [0.0f32; 2])
    };

    CalloutGeometry {
        to,
        from,
        label_point: [to[0] + label_at[0], to[1] + label_at[1]],
        is_targeted,
        target_centre,
        target_half,
        standoff,
        place,
    }
}

// -- Public helpers (shared with G5/G6 actor-anchor-point resolution) --

/// Compute the world-space point for an anchor on an actor's world-space AABB.
///
/// `centre` and `half` are the world-space AABB centre and half-extents
/// (as returned by [`TargetResolver::target_bounds`]).
///
/// The 9-variant vocabulary mirrors [`SceneAnchor`] exactly.
pub fn bounds_anchor_point(anchor: SceneAnchor, centre: [f32; 2], half: [f32; 2]) -> [f32; 2] {
    match anchor {
        SceneAnchor::TopLeft => [centre[0] - half[0], centre[1] - half[1]],
        SceneAnchor::Top => [centre[0], centre[1] - half[1]],
        SceneAnchor::TopRight => [centre[0] + half[0], centre[1] - half[1]],
        SceneAnchor::Left => [centre[0] - half[0], centre[1]],
        SceneAnchor::Center => centre,
        SceneAnchor::Right => [centre[0] + half[0], centre[1]],
        SceneAnchor::BottomLeft => [centre[0] - half[0], centre[1] + half[1]],
        SceneAnchor::Bottom => [centre[0], centre[1] + half[1]],
        SceneAnchor::BottomRight => [centre[0] + half[0], centre[1] + half[1]],
    }
}

/// Compute an actor anchor point from the frame environment (lazy resolution).
///
/// Reads `{actor}.at` (centre position) and `{actor}.size` from `env`,
/// then computes the world-space anchor point using [`bounds_anchor_point`].
/// Returns `None` if `{actor}.at` is not in the environment.
///
/// This is the lazy alternative to the now-removed `resolve_anchor_point`: it does not
/// require the `Timeline` or `TargetResolver` — just the per-frame env.
/// Because it reads the env (which reflects `always`-block overrides),
/// it produces up-to-date positions even when modifiers move the actor.
pub fn env_anchor_point(env: &Environment, actor: &str, anchor: SceneAnchor) -> Option<[f64; 2]> {
    let at = env.get(&format!("{actor}.at"))?;
    let centre = match at {
        Value::Vec2(c) => c,
        _ => return None,
    };
    let half = match env.get(&format!("{actor}.size")) {
        Some(Value::Vec2(s)) => [s[0] / 2.0, s[1] / 2.0],
        _ => [0.0, 0.0], // No size → point anchor (treat as zero area)
    };
    let point = bounds_anchor_point(
        anchor,
        [centre[0] as f32, centre[1] as f32],
        [half[0] as f32, half[1] as f32],
    );
    Some([point[0] as f64, point[1] as f64])
}

// -- Private helpers --

fn attach_point(place: CalloutPlace, centre: [f32; 2], half: [f32; 2]) -> [f32; 2] {
    match place {
        CalloutPlace::Top => [centre[0], centre[1] - half[1]],
        CalloutPlace::Bottom => [centre[0], centre[1] + half[1]],
        CalloutPlace::Left => [centre[0] - half[0], centre[1]],
        CalloutPlace::Right | CalloutPlace::Auto => [centre[0] + half[0], centre[1]],
    }
}

pub(crate) fn place_direction(place: CalloutPlace) -> [f32; 2] {
    match place {
        CalloutPlace::Top => [0.0, -1.0],
        CalloutPlace::Bottom => [0.0, 1.0],
        CalloutPlace::Left => [-1.0, 0.0],
        CalloutPlace::Right | CalloutPlace::Auto => [1.0, 0.0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_anchor_point_returns_correct_world_point() {
        // A Rect at (200, 300) with size (40, 40): centre=(220, 320), half=(20, 20)
        let centre = [220.0, 320.0];
        let half = [20.0, 20.0];

        assert_eq!(bounds_anchor_point(SceneAnchor::Right, centre, half), [240.0, 320.0]);
        assert_eq!(bounds_anchor_point(SceneAnchor::Left, centre, half), [200.0, 320.0]);
        assert_eq!(bounds_anchor_point(SceneAnchor::Top, centre, half), [220.0, 300.0]);
        assert_eq!(bounds_anchor_point(SceneAnchor::Bottom, centre, half), [220.0, 340.0]);
        assert_eq!(bounds_anchor_point(SceneAnchor::Center, centre, half), [220.0, 320.0]);
        assert_eq!(bounds_anchor_point(SceneAnchor::TopLeft, centre, half), [200.0, 300.0]);
        assert_eq!(bounds_anchor_point(SceneAnchor::TopRight, centre, half), [240.0, 300.0]);
        assert_eq!(bounds_anchor_point(SceneAnchor::BottomLeft, centre, half), [200.0, 340.0]);
        assert_eq!(bounds_anchor_point(SceneAnchor::BottomRight, centre, half), [240.0, 340.0]);
    }

    #[test]
    fn scene_anchor_roundtrip() {
        let names = [
            (SceneAnchor::TopLeft, "top_left"),
            (SceneAnchor::Top, "top"),
            (SceneAnchor::TopRight, "top_right"),
            (SceneAnchor::Left, "left"),
            (SceneAnchor::Center, "center"),
            (SceneAnchor::Right, "right"),
            (SceneAnchor::BottomLeft, "bottom_left"),
            (SceneAnchor::Bottom, "bottom"),
            (SceneAnchor::BottomRight, "bottom_right"),
        ];
        for (anchor, name) in &names {
            assert_eq!(anchor.as_str(), *name);
            assert_eq!(SceneAnchor::from_str(name), Some(*anchor));
        }
        assert_eq!(SceneAnchor::from_str("invalid"), None);
    }

    #[test]
    fn env_anchor_point_uses_at_and_size_from_env() {
        // Rect at (100,100) size (40,40): centre=(100,100), half=(20,20)
        let mut env = Environment::new();
        env.set("r.at", Value::Vec2([100.0, 100.0]));
        env.set("r.size", Value::Vec2([40.0, 40.0]));

        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Right), Some([120.0, 100.0]));
        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Top), Some([100.0, 80.0]));
        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Center), Some([100.0, 100.0]));
        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Left), Some([80.0, 100.0]));
        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Bottom), Some([100.0, 120.0]));
    }

    #[test]
    fn env_anchor_point_reflects_overridden_at() {
        let mut env = Environment::new();
        env.set("r.at", Value::Vec2([200.0, 100.0])); // overridden from original (100,100)
        env.set("r.size", Value::Vec2([40.0, 40.0]));

        // right should be (200+20, 100) = (220, 100)
        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Right), Some([220.0, 100.0]));
        // top should be (200, 100-20) = (200, 80)
        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Top), Some([200.0, 80.0]));
    }

    #[test]
    fn env_anchor_point_returns_none_when_at_missing() {
        let env = Environment::new();
        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Right), None);
    }

    #[test]
    fn env_anchor_point_uses_zero_half_when_size_missing() {
        let mut env = Environment::new();
        env.set("r.at", Value::Vec2([100.0, 200.0]));
        // No r.size — defaults to point anchor
        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Center), Some([100.0, 200.0]));
        // With no half, all anchors collapse to centre
        assert_eq!(env_anchor_point(&env, "r", SceneAnchor::Right), Some([100.0, 200.0]));
    }
}
