//! Build frame environments for rendering and modifier execution.

use super::{
    EntityId, Environment, RuntimeInputs, SceneAnchor, SceneDimensions, Timeline, Value,
    scene_anchor_point, set_lookup_color_into, set_lookup_vec2_into,
};

thread_local! {
    /// Reuse keys for allocation-free pooled writes; `env.set` does not re-enter here.
    static OVERRIDE_KEY: std::cell::RefCell<String> =
        std::cell::RefCell::new(String::with_capacity(96));
}

/// Update the changed override and its derived values without rebuilding the environment.
pub(crate) fn apply_override_incremental(
    env: &mut Environment,
    label: &str,
    property: &str,
    value: Value,
) {
    OVERRIDE_KEY.with_borrow_mut(|key| {
        crate::timeline::env_keys::property_into(label, property, key);
        env.set(key, value.clone());

        match &value {
            Value::Vec3(v) => inject_vec3_channels(env, key, *v),
            Value::Vec2([x, y]) => {
                let base_len = key.len();
                key.push_str(".x");
                env.set(key, Value::Num(*x));
                key.truncate(base_len);
                key.push_str(".y");
                env.set(key, Value::Num(*y));
            },
            Value::Color([r, g, b, a]) => {
                let base_len = key.len();
                for (suffix, channel) in [(".r", *r), (".g", *g), (".b", *b), (".a", *a)] {
                    key.push_str(suffix);
                    env.set(key, Value::Num(channel));
                    key.truncate(base_len);
                }
            },
            _ => {}, // Non-composite values have no sub-channel suffixes to expose.
        }

        // Size changes derive radius only when no radius override exists.
        if property == "size"
            && let Value::Vec2([w, h]) = value
        {
            crate::timeline::env_keys::property_into(label, "radius", key);
            if env.get_ref(key).is_none() {
                env.set(key, Value::Num(w.min(h) / 2.0));
            }
            crate::timeline::env_keys::property_into(label, "radius_x", key);
            env.set(key, Value::Num(w / 2.0));
            crate::timeline::env_keys::property_into(label, "radius_y", key);
            env.set(key, Value::Num(h / 2.0));
        }

        // Keep Space3D view and view.{azimuth_deg, pitch_deg, distance} synchronized in env.
        if property == "view" {
            let parts = match &value {
                Value::Vec2([a, p]) => Some((*a, *p, 0.0)),
                Value::Vec3([a, p, d]) => Some((*a, *p, *d)),
                _ => None,
            };
            if let Some((a, p, d)) = parts {
                for (sub, val) in [
                    ("view.azimuth_deg", a),
                    ("view.pitch_deg", p),
                    ("view.distance", d),
                ] {
                    crate::timeline::env_keys::property_into(label, sub, key);
                    env.set(key, Value::Num(val));
                }
            }
        } else if let Value::Num(n) = value
            && matches!(property, "view.azimuth_deg" | "view.pitch_deg" | "view.distance")
        {
            crate::timeline::env_keys::property_into(label, "view", key);
            if let Some(existing) = env.get_ref(key).cloned() {
                let updated = match (existing, property) {
                    (Value::Vec2([_, p]), "view.azimuth_deg") => Some(Value::Vec2([n, p])),
                    (Value::Vec3([_, p, d]), "view.azimuth_deg") => Some(Value::Vec3([n, p, d])),
                    (Value::Vec2([a, _]), "view.pitch_deg") => Some(Value::Vec2([a, n])),
                    (Value::Vec3([a, _, d]), "view.pitch_deg") => Some(Value::Vec3([a, n, d])),
                    (Value::Vec2([a, p]), "view.distance") if n > 0.0 => {
                        Some(Value::Vec3([a, p, n]))
                    },
                    (Value::Vec3([a, p, _]), "view.distance") if n > 0.0 => {
                        Some(Value::Vec3([a, p, n]))
                    },
                    _ => None,
                };
                if let Some(updated) = updated {
                    env.set(key, updated);
                }
            }
        }
    });
}

fn inject_vec3_channels(env: &mut Environment, key: &mut String, values: [f64; 3]) {
    let base = key.len();
    for (field, value) in [".x", ".y", ".z"].into_iter().zip(values) {
        key.truncate(base);
        key.push_str(field);
        env.set(key, Value::Num(value));
    }
    key.truncate(base);
}

/// Collect direct reads in expression forms that cannot execute callbacks or
/// capture the environment. Everything else uses the scene-wide lookup path.
fn collect_direct_reads<'a>(
    expr: &'a crate::ast::Expr,
    reads: &mut Vec<(&'a str, &'a str)>,
) -> bool {
    use crate::ast::{Expr, UnaryOp};

    let (root, field) = match expr {
        Expr::Num(_)
        | Expr::Duration(_)
        | Expr::Unit
        | Expr::Percent(_)
        | Expr::Str(_)
        | Expr::Color(_)
        | Expr::Bool(_)
        | Expr::Null => return true,
        Expr::Tuple(items) | Expr::List(items) => {
            return items.iter().all(|expr| collect_direct_reads(expr, reads));
        },
        Expr::Binary(a, _, b) => {
            return collect_direct_reads(a, reads) && collect_direct_reads(b, reads);
        },
        Expr::Unary(UnaryOp::Neg | UnaryOp::Not, expr) => {
            return collect_direct_reads(expr, reads);
        },
        Expr::Ident(name)
            if matches!(
                name.as_str(),
                "w" | "h" | "center" | "pi" | "e" | "tau" | "deg" | "rad"
            ) =>
        {
            reads.push((name.as_str(), ""));
            return true;
        },
        Expr::Field(receiver, field) => match receiver.as_ref() {
            Expr::Ident(root) => (root.as_str(), field.as_str()),
            Expr::Field(inner, outer_field) => match inner.as_ref() {
                Expr::Ident(root) => (root.as_str(), outer_field.as_str()),
                _ => return false,
            },
            _ => return false,
        },
        Expr::Path(parts) => match parts.as_slice() {
            [root, field] | [root, field, _] => (root.as_str(), field.as_str()),
            _ => return false,
        },
        // Bare handles, aliases, indexed or nested paths, closures, and calls
        // can read properties other than those spelled at this call site.
        _ => return false,
    };
    if root.contains('.') {
        return false;
    }
    if root == "scene" {
        reads.push((root, field));
        return true;
    }
    if !super::property_registry::lookup_property(field).is_some_and(|schema| {
        schema.name == field && schema.flags.contains(super::PropertyFlags::INJECTABLE)
    }) {
        return false;
    }
    reads.push((root, field));
    true
}

/// Candidate actor IDs in world slot order. Ordinary builds extend this only
/// for new actors; expanding the referenced-root set invalidates the prefix.
#[derive(Default)]
pub(super) struct BuildLookupIndex {
    scanned: usize,
    ids: Vec<EntityId>,
}

impl Timeline {
    fn build_lookup_ids(&self) -> Option<std::cell::Ref<'_, [EntityId]>> {
        let tracks = &self.world.tracks;
        {
            let mut cache = self.eval_caches.build_lookup_index.borrow_mut();
            let index = cache.as_mut()?;
            for n in index.scanned..tracks.len() {
                let id = EntityId(n as u32);
                let label = tracks.get_label(id).expect("live entity slot");
                if !matches!(
                    self.env_inject_decision(label),
                    super::timeline_impl::EnvInjectDecision::Skip
                ) {
                    index.ids.push(id);
                }
            }
            index.scanned = tracks.len();
        }
        Some(std::cell::Ref::map(self.eval_caches.build_lookup_index.borrow(), |cache| {
            cache.as_ref().expect("build lookup index").ids.as_slice()
        }))
    }

    pub(crate) fn build_eval_env(&self, time_ms: u64) -> Environment {
        self.build_eval_env_with_selection(time_ms, None)
    }

    pub(super) fn build_declaration_eval_env(
        &self,
        ty: &str,
        props: &[crate::ast::Property],
        time_ms: u64,
    ) -> Environment {
        // Pure 2D shapes, text/math/code, image, and layout-container
        // declarations evaluate authored values directly; other families can
        // have implicit or deferred reads.
        if !DIRECT_DECL_FAMILIES.contains(&ty)
            || self.eval_caches.build_lookup_index.borrow().is_none()
        {
            return self.build_eval_env(time_ms);
        }
        let mut reads = Vec::new();
        let direct = props.iter().all(|prop| collect_direct_reads(&prop.value, &mut reads));
        let selection = direct.then(|| self.declaration_lookup_ids(&reads)).flatten();
        if matches!(selection.as_deref(), Some([])) {
            return self.env.clone_without_overrides();
        }
        self.build_eval_env_with_selection(time_ms, selection)
    }

    fn build_eval_env_with_selection(
        &self,
        time_ms: u64,
        selection: Option<Vec<EntityId>>,
    ) -> Environment {
        let mut env = self.env.clone();
        let tracks = self.world.tracks.len();
        let reserved = if let Some(ids) = &selection {
            self.variable_tracks.len() + ids.len() * 12
        } else {
            let referenced = if self.eval_caches.build_lookup_index.borrow().is_some() {
                self.referenced_roots.as_ref().map_or(tracks, |roots| tracks.min(roots.len()))
            } else {
                tracks
            };
            self.variable_tracks.len() + referenced * 12
        };
        // A capacity hint only: array and wildcard reads can still grow the map.
        env.reserve_overrides(reserved);
        // Inject previously declared scene variables unless a block-local binding shadows them.
        for (name, track) in &self.variable_tracks {
            if self.block_scope.iter().any(|scope| scope.contains_key(name))
                || self.build_loop_scopes.iter().any(|scope| scope.contains(name))
            {
                continue;
            }
            if let Some(value) = track.evaluate(time_ms) {
                env.set(name, value);
            }
        }
        if !matches!(selection.as_deref(), Some([])) {
            self.inject_runtime_lookup_values(
                &mut env,
                time_ms,
                None,
                None,
                None,
                selection.as_deref(),
            );
        }
        env
    }

    fn declaration_lookup_ids(&self, reads: &[(&str, &str)]) -> Option<Vec<EntityId>> {
        let mut ids = Vec::with_capacity(reads.len());
        for &(root, field) in reads {
            if field.is_empty() {
                if self.world.get_id(root).is_some()
                    || self.variable_tracks.contains_key(root)
                    || self.env.is_locally_bound(root)
                {
                    return None;
                }
                continue;
            }
            if root == "scene" {
                if matches!(
                    field,
                    "top_left"
                        | "top"
                        | "top_right"
                        | "left"
                        | "center"
                        | "right"
                        | "bottom_left"
                        | "bottom"
                        | "bottom_right"
                ) && self.world.get_id("scene").is_none()
                    && !self.variable_tracks.contains_key("scene")
                    && !self.env.is_locally_bound("scene")
                {
                    continue;
                }
                return None;
            }
            // If this identifier resolves through an alias or a shadowed
            // binding, the actual key can belong to another entity.
            if self.variable_tracks.contains_key(root)
                || !matches!(self.env.get(root), Some(Value::ActorRef(actor)) if actor.label() == root)
                || !self.referenced_properties.get(root).is_some_and(|names| names.contains(field))
            {
                return None;
            }
            ids.push(self.world.get_id(root)?);
        }
        ids.sort_unstable_by_key(|id| id.0);
        ids.dedup();
        Some(ids)
    }

    /// Internal implementation of [`Timeline::build_frame_env`].
    pub(super) fn build_frame_env_internal(
        &self,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: &std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
    ) -> Environment {
        self.build_frame_env_with_inputs_internal(time_ms, scene_dimensions, overrides, None)
    }

    /// Build a frame environment with an optional read-only external input
    /// snapshot. The legacy path leaves the overlay absent.
    pub(super) fn build_frame_env_with_inputs_internal(
        &self,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: &std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
        runtime_inputs: Option<&RuntimeInputs>,
    ) -> Environment {
        let _stage = crate::perf::ScopedStage::new(crate::perf::stage::BUILD_FRAME_ENV);
        // Reuse the injection plan until invalidation. Reserve generously for
        // properties, animation flags, and override sub-keys to avoid rehashing.
        let plan = self.env_injection_plan();
        let estimated_capacity = 16 + self.variable_tracks.len() + plan.estimated_prop_entries;
        let has_runtime_injection = self.needs_frame_env();
        // Overwrite build-fixed keys in place. Remove stale variables when seeking
        // before their first key, and recheck capacity after taking a pooled env.
        // `invalidate_frame_cache` clears the pool on mutation.
        let mut env = match self.env_pool.borrow_mut().take() {
            Some(mut pooled) if pooled.overrides.capacity() >= estimated_capacity => {
                pooled.reset_for_reuse();
                pooled
            },
            Some(stale) => {
                drop(stale);
                let mut env = Environment::with_base(std::sync::Arc::clone(&self.env_base));
                env.overrides.reserve(estimated_capacity);
                env
            },
            None => {
                let mut env = Environment::with_base(std::sync::Arc::clone(&self.env_base));
                env.overrides.reserve(estimated_capacity);
                env
            },
        };
        let env_is_pooled = self.env_pool.borrow().is_none();
        env.inherit_frame_metadata_from(&self.env);
        env.set_frame_phase();
        if let Some(values) = runtime_inputs.and_then(|inputs| inputs.values.clone()) {
            env.set_runtime_inputs(Some(values));
        }
        env.set_frame_time_seconds(time_ms as f64 / 1000.0);
        env.set("t", Value::Num(time_ms as f64 / 1000.0));
        env.set("scene_width", Value::Num(scene_dimensions.width as f64));
        env.set("scene_height", Value::Num(scene_dimensions.height as f64));
        env.set_canvas_defaults(scene_dimensions.width, scene_dimensions.height);
        // Remove stale variable keys when seeking before their first keyframe.
        for (name, track) in &self.variable_tracks {
            if self.env.numeric_closures.as_ref().is_some_and(|plans| plans.contains_key(name)) {
                // Immutable closure tracks live in the base; remove stale override shadows.
                env.overrides.remove(name);
                continue;
            }
            match track.evaluate(time_ms) {
                Some(value) => env.set(name, value),
                None => {
                    if env_is_pooled {
                        env.overrides.remove(name);
                    }
                },
            }
        }
        // Skip built-in property sampling without modifiers or procedural plots;
        // extension properties still enter the environment.
        // Memoizing `needs_frame_env` keeps the plot scan off the per-frame path.
        if !has_runtime_injection {
            // Share key scratch to avoid allocating once per track.
            let mut key = String::with_capacity(96);
            for (label, id) in self.world.tracks.iter() {
                crate::timeline::property_engine::inject_extension_properties_into_env(
                    &mut env,
                    &mut key,
                    label,
                    self.world.property_plan(id),
                    time_ms,
                    self.extensions.as_deref(),
                    None,
                    false,
                );
            }
            return env;
        }
        self.inject_runtime_lookup_values(
            &mut env,
            time_ms,
            Some(scene_dimensions),
            Some(overrides),
            Some(&plan),
            None,
        );
        env
    }

    /// Build the evaluation environment for a single frame.
    ///
    /// The returned [`Environment`] contains:
    /// - `t` — elapsed time in seconds.
    /// - `scene_width`, `scene_height` — pixel dimensions.
    /// - `scene.background_color` — resolved background color.
    /// - `scene.{top_left,top,…}` — anchor point vectors.
    /// - All actor properties sampled from tracks at `time_ms`.
    /// - Any per-frame overrides applied by modifiers.
    pub fn build_frame_env(
        &self,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: &std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
    ) -> Environment {
        self.build_frame_env_internal(time_ms, scene_dimensions, overrides)
    }

    fn inject_scene_lookup_values(
        &self,
        env: &mut Environment,
        time_ms: u64,
        scene_dimensions: Option<SceneDimensions>,
        overrides: Option<
            &std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
        >,
        key: &mut String,
    ) {
        let background_color = overrides
            .and_then(|map| map.get("scene"))
            .and_then(|props| props.get("background_color"))
            .and_then(|value| match value {
                Value::Color(c) => Some(*c),
                Value::Vec4(c) => Some(*c),
                _ => None,
            })
            .unwrap_or_else(|| {
                let [r, g, b, a] = self.background_color.evaluate_copy(time_ms);
                [r as f64, g as f64, b as f64, a as f64]
            });
        key.clear();
        key.push_str("scene.background_color");
        set_lookup_color_into(env, key, background_color);

        if let Some(dimensions) = scene_dimensions {
            for (suffix, anchor) in [
                ("top_left", SceneAnchor::TopLeft),
                ("top", SceneAnchor::Top),
                ("top_right", SceneAnchor::TopRight),
                ("left", SceneAnchor::Left),
                ("center", SceneAnchor::Center),
                ("right", SceneAnchor::Right),
                ("bottom_left", SceneAnchor::BottomLeft),
                ("bottom", SceneAnchor::Bottom),
                ("bottom_right", SceneAnchor::BottomRight),
            ] {
                let point = scene_anchor_point(anchor, dimensions);
                key.clear();
                key.push_str("scene.");
                key.push_str(suffix);
                set_lookup_vec2_into(env, key, [point.x, point.y]);
            }
        }
    }

    pub(super) fn inject_runtime_lookup_values(
        &self,
        env: &mut Environment,
        time_ms: u64,
        scene_dimensions: Option<SceneDimensions>,
        overrides: Option<
            &std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
        >,
        plan: Option<&crate::timeline::timeline_impl::EnvInjectionPlan>,
        build_selection: Option<&[EntityId]>,
    ) {
        let mut key = String::with_capacity(96);
        self.inject_scene_lookup_values(env, time_ms, scene_dimensions, overrides, &mut key);
        let build_ids = if build_selection.is_none()
            && !env.is_frame_phase()
            && plan.is_none()
            && overrides.is_none()
        {
            self.build_lookup_ids()
        } else {
            None
        };
        let build_ids = build_selection.or(build_ids.as_deref());
        let tracks = &self.world.tracks;
        let count = build_ids.map_or(tracks.len(), <[EntityId]>::len);
        for slot in 0..count {
            let id = build_ids.map_or(EntityId(slot as u32), |ids| ids[slot]);
            let label = tracks.get_label(id).expect("live entity slot");
            if !env.is_frame_phase()
                && self.world.geometry(id).projection.as_ref().is_some_and(|g| g.has_faces())
            {
                self.inject_build_face_members(id, label, time_ms, env);
            }
            // Index the build-fixed injection plan rather than format and hash keys per actor.
            // Filtering only skips unused work; over-injection is safe.
            let decision = plan.and_then(|plan| plan.decision(id)).unwrap_or_else(|| {
                if env.is_frame_phase() {
                    self.frame_env_inject_decision(label)
                } else {
                    self.env_inject_decision(label)
                }
            });
            let (allowed_props, builtin_schemas, inject_animating_flags) = match decision {
                crate::timeline::timeline_impl::EnvInjectDecision::Skip => continue,
                crate::timeline::timeline_impl::EnvInjectDecision::NoProps => {
                    // For unread actors, inject only explicit overrides.
                    let node_overrides = overrides.and_then(|map| map.get(label));
                    if let Some(overrides) = node_overrides {
                        for (okey, val) in overrides {
                            crate::timeline::env_keys::property_into(label, okey, &mut key);
                            env.set(&key, val.clone());
                            match val {
                                Value::Vec3(v) => inject_vec3_channels(env, &mut key, *v),
                                Value::Vec2([x, y]) => {
                                    let base_len = key.len();
                                    key.push_str(".x");
                                    env.set(&key, Value::Num(*x));
                                    key.truncate(base_len);
                                    key.push_str(".y");
                                    env.set(&key, Value::Num(*y));
                                },
                                Value::Color([r, g, b, a]) => {
                                    let base_len = key.len();
                                    key.push_str(".r");
                                    env.set(&key, Value::Num(*r));
                                    key.truncate(base_len);
                                    key.push_str(".g");
                                    env.set(&key, Value::Num(*g));
                                    key.truncate(base_len);
                                    key.push_str(".b");
                                    env.set(&key, Value::Num(*b));
                                    key.truncate(base_len);
                                    key.push_str(".a");
                                    env.set(&key, Value::Num(*a));
                                },
                                _ => {}, // Non-composite values have no sub-channel suffixes to expose.
                            }
                        }
                    }
                    continue;
                },
                crate::timeline::timeline_impl::EnvInjectDecision::Wildcard(animating) => {
                    // Only a proved direct declaration can omit other property
                    // keys. Opaque calls and diagnostic suggestions see the full receiver.
                    let allowed =
                        build_selection.and_then(|_| self.referenced_properties.get(label));
                    (allowed, None, animating)
                },
                crate::timeline::timeline_impl::EnvInjectDecision::Props {
                    allowed,
                    builtins,
                    animating,
                } => (Some(allowed), builtins, animating),
            };

            crate::timeline::property_engine::inject_property_into_env(
                env,
                &mut key,
                label,
                id,
                &self.world,
                time_ms,
                allowed_props,
                builtin_schemas,
                inject_animating_flags,
            );
            crate::timeline::property_engine::inject_extension_properties_into_env(
                env,
                &mut key,
                label,
                self.world.property_plan(id),
                time_ms,
                self.extensions.as_deref(),
                allowed_props,
                inject_animating_flags,
            );

            let node_overrides = overrides.and_then(|map| map.get(label));
            if let Some(overrides) = node_overrides {
                for (okey, val) in overrides {
                    crate::timeline::env_keys::property_into(label, okey, &mut key);
                    env.set(&key, val.clone());
                    match val {
                        Value::Vec3(v) => inject_vec3_channels(env, &mut key, *v),
                        Value::Vec2([x, y]) => {
                            let base_len = key.len();
                            key.push_str(".x");
                            env.set(&key, Value::Num(*x));
                            key.truncate(base_len);
                            key.push_str(".y");
                            env.set(&key, Value::Num(*y));
                        },
                        Value::Color([r, g, b, a]) => {
                            let base_len = key.len();
                            key.push_str(".r");
                            env.set(&key, Value::Num(*r));
                            key.truncate(base_len);
                            key.push_str(".g");
                            env.set(&key, Value::Num(*g));
                            key.truncate(base_len);
                            key.push_str(".b");
                            env.set(&key, Value::Num(*b));
                            key.truncate(base_len);
                            key.push_str(".a");
                            env.set(&key, Value::Num(*a));
                        },
                        _ => {}, // Non-composite values have no sub-channel suffixes to expose.
                    }
                }
            }

            // Derive radius from new size unless radius was explicitly overridden.
            if node_overrides.is_some_and(|o| o.contains_key("size")) {
                crate::timeline::env_keys::property_into(label, "radius", &mut key);
                if env.get_ref(&key).is_none() {
                    crate::timeline::env_keys::property_into(label, "size", &mut key);
                    let size_val = env.get(&key);
                    if let Some(Value::Vec2([w, h])) = size_val {
                        crate::timeline::env_keys::property_into(label, "radius", &mut key);
                        env.set(&key, Value::Num(w.min(h) / 2.0));
                    }
                }
                crate::timeline::env_keys::property_into(label, "size", &mut key);
                let size_val = env.get(&key);
                if let Some(Value::Vec2([w, h])) = size_val {
                    crate::timeline::env_keys::property_into(label, "radius_x", &mut key);
                    env.set(&key, Value::Num(w / 2.0));
                    crate::timeline::env_keys::property_into(label, "radius_y", &mut key);
                    env.set(&key, Value::Num(h / 2.0));
                }
            }

            // Resolve anchors lazily so they see `always` position overrides
            // (`env_anchor_point` in callout_geometry.rs).
        }
    }
}

/// Families whose authored declaration properties can be evaluated against a
/// direct-read selection instead of a full build environment.
const DIRECT_DECL_FAMILIES: &[&str] = &[
    "Rect",
    "Circle",
    "Ellipse",
    "Triangle",
    "Line",
    "Polygon",
    "Poly",
    "Star",
    "Arc",
    "Wedge",
    "Path",
    "Arrow",
    "RoundedRect",
    "Text",
    "Math",
    "Code",
    "Image",
    "Row",
    "Col",
    "Stack",
    "Grid",
    "Group",
];

#[cfg(test)]
mod build_lookup_tests {
    use super::*;

    #[test]
    fn declaration_scope_does_not_inject_other_referenced_actors() {
        use crate::ast::{BinaryOp, Expr, Property};
        use crate::timeline::plan_value::ActorRef;

        let mut timeline = Timeline::new();
        timeline.eval_caches.build_lookup_index.replace(Some(Default::default()));
        timeline.referenced_roots = Some(["first".into(), "second".into()].into());
        for label in ["first", "second"] {
            timeline.world.spawn(label, "Rect");
            timeline.env.set(label, Value::ActorRef(ActorRef::caller(label)));
            timeline.referenced_properties.insert(label.into(), ["rotation".into()].into());
        }

        let field =
            |label: &str| Expr::Field(Box::new(Expr::Ident(label.into())), "rotation".into());
        let mut props = [Property::new(
            "rotation",
            Expr::Binary(Box::new(field("first")), BinaryOp::Add, Box::new(Expr::Num(0.1))),
        )];
        let all = timeline.build_eval_env(0);
        let scoped = timeline.build_declaration_eval_env("Rect", &props, 0);
        assert!(all.get("first.rotation").is_some());
        assert!(all.get("second.rotation").is_some());
        assert_eq!(scoped.get("first.rotation"), all.get("first.rotation"));
        assert!(scoped.get("second.rotation").is_none());

        // Alias and potentially effectful expressions still get the full
        // scene lookup, even if the spelling collides with an entity.
        timeline.env.set("first", Value::ActorRef(ActorRef::caller("second")));
        let aliased = timeline.build_declaration_eval_env("Rect", &props, 0);
        assert!(aliased.get("second.rotation").is_some());
        timeline.env.set("first", Value::ActorRef(ActorRef::caller("first")));
        props[0].value = Expr::Call(Box::new(Expr::Ident("pick".into())), vec![]);
        let called = timeline.build_declaration_eval_env("Rect", &props, 0);
        assert!(called.get("second.rotation").is_some());
    }

    #[test]
    fn declaration_reads_two_actors_at_its_own_time() {
        let (stmts, errors) = animatix_syntax::parser::parse_source(
            r#"
config { duration: 3 }
#0s
first: Rect, rotation: 0.125
second: Rect, rotation: 0.25
#1s
first.rotation = 0.5
#2s
third: Rect, rotation: first.rotation + second.rotation
"#,
        );
        assert!(errors.is_empty(), "{errors:?}");
        let report = Timeline::build_with_diagnostics(&stmts.unwrap(), &Default::default());
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let timeline = report.output;
        let id = timeline.get_entity_id("third").unwrap();
        let field = super::super::property_registry::lookup_property("rotation").unwrap();
        assert_eq!(
            timeline.world().read_property_value_or_default(id, field, 2000),
            super::super::PropertyValue::F32(0.75)
        );
    }

    #[test]
    fn unrestricted_world_edit_invalidates_cached_build_slots() {
        let mut timeline = Timeline::new();
        timeline.referenced_roots = Some(["target".into()].into());
        timeline.wildcard_actors.insert("target".into());
        timeline.eval_caches.build_lookup_index.replace(Some(Default::default()));
        timeline.world.spawn("old", "Rect");
        assert!(timeline.build_lookup_ids().unwrap().is_empty());
        let world = timeline.world_mut();
        world.clear();
        world.spawn("target", "Rect");
        assert!(timeline.build_eval_env(0).get("target.rotation").is_some());
    }

    #[test]
    fn sparse_build_index_extends_only_new_matching_slots() {
        let mut timeline = Timeline::new();
        timeline.referenced_roots = Some(["later".into()].into());
        timeline.eval_caches.build_lookup_index.replace(Some(Default::default()));
        timeline.world.tracks.insert("earlier".into());
        assert!(timeline.build_lookup_ids().unwrap().is_empty());
        let later = timeline.world.tracks.insert("later".into());
        assert_eq!(&*timeline.build_lookup_ids().unwrap(), &[later]);

        let _unread = timeline.world.tracks.insert("unread".into());
        assert_eq!(&*timeline.build_lookup_ids().unwrap(), &[later]);

        let (ast, errors) = animatix_syntax::parser::parse_source("let angle = earlier.rotation");
        assert!(errors.is_empty());
        timeline.merge_reference_scan(crate::timeline::build::referenced_roots::scan_references(
            &ast.unwrap(),
        ));
        assert_eq!(&*timeline.build_lookup_ids().unwrap(), &[EntityId(0), later]);
    }

    #[test]
    fn declaration_scope_handles_canvas_builtins_shadowing_and_nested_fields() {
        use crate::ast::{BinaryOp, Expr, Property};
        use crate::timeline::plan_value::ActorRef;

        let mut timeline = Timeline::new();
        timeline.eval_caches.build_lookup_index.replace(Some(Default::default()));
        timeline.referenced_roots = Some(["first".into(), "second".into()].into());
        timeline.env.set_canvas_defaults(1280, 720);
        for label in ["first", "second"] {
            timeline.world.spawn(label, "Rect");
            timeline.env.set(label, Value::ActorRef(ActorRef::caller(label)));
            timeline.referenced_properties.insert(label.into(), ["size".into()].into());
        }

        // `scene.center` and `w` + `pi` avoid injecting unrelated actors.
        let canvas_props = [
            Property::new(
                "at",
                Expr::Field(Box::new(Expr::Ident("scene".into())), "center".into()),
            ),
            Property::new(
                "opacity",
                Expr::Binary(
                    Box::new(Expr::Ident("w".into())),
                    BinaryOp::Add,
                    Box::new(Expr::Ident("pi".into())),
                ),
            ),
        ];
        let fast = timeline.build_declaration_eval_env("Circle", &canvas_props, 0);
        assert!(fast.get("first.size").is_none());
        assert_eq!(fast.get("w"), Some(Value::Num(1280.0)));
        assert_eq!(fast.get("scene.center"), Some(Value::Vec2([640.0, 360.0])));

        // Shadowed `w` or `scene`, or `scene.background_color`, falls back safely.
        timeline.env.set("w", Value::Num(100.0));
        let shadowed_w = timeline.build_declaration_eval_env("Circle", &canvas_props, 0);
        assert!(shadowed_w.get("first.size").is_some());
        timeline.env.overrides.remove("w");

        let bg_props = [Property::new(
            "color",
            Expr::Field(Box::new(Expr::Ident("scene".into())), "background_color".into()),
        )];
        let bg_env = timeline.build_declaration_eval_env("Circle", &bg_props, 0);
        assert!(bg_env.get("scene.background_color").is_some());
        assert!(bg_env.get("first.size").is_some());

        // 2-level nested field `first.size.x` injects only `first`, omitting `second`.
        let nested_props = [Property::new(
            "width",
            Expr::Field(
                Box::new(Expr::Field(Box::new(Expr::Ident("first".into())), "size".into())),
                "x".into(),
            ),
        )];
        let nested = timeline.build_declaration_eval_env("Rect", &nested_props, 0);
        assert!(nested.get("first.size").is_some());
        assert!(nested.get("second.size").is_none());
    }
}
