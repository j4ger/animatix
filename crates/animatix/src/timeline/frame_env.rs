//! Build frame environments for rendering and modifier execution.

use super::{
    Environment, RuntimeInputs, SceneAnchor, SceneDimensions, Timeline, Value, scene_anchor_point,
    set_lookup_color_into, set_lookup_vec2_into,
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

impl Timeline {
    pub(super) fn build_eval_env(&self, time_ms: u64) -> Environment {
        let mut env = self.env.clone();
        // Reserve for all actor properties to avoid repeated build-time rehashing.
        env.reserve_overrides(self.variable_tracks.len() + self.world.tracks.len() * 40);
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
        // The build walk uses per-label injection until referenced-root analysis is final.
        self.inject_runtime_lookup_values(&mut env, time_ms, None, None, None);
        env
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

    pub(super) fn inject_runtime_lookup_values(
        &self,
        env: &mut Environment,
        time_ms: u64,
        scene_dimensions: Option<SceneDimensions>,
        overrides: Option<
            &std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
        >,
        plan: Option<&crate::timeline::timeline_impl::EnvInjectionPlan>,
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
        // Share scratch across anchors and tracks; pooled writes reuse existing keys.
        let mut key = String::with_capacity(96);
        set_lookup_color_into(env, &mut key, background_color);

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
                set_lookup_vec2_into(env, &mut key, [point.x, point.y]);
            }
        }

        for (label, id) in self.world.tracks.iter() {
            if !env.is_frame_phase()
                && self.world.geometry(id).projection.as_ref().is_some_and(|g| g.has_faces())
            {
                self.inject_build_face_members(id, label, time_ms, env);
            }
            // Index the build-fixed injection plan rather than format and hash keys per actor.
            // Filtering only skips unused work; over-injection is safe.
            let decision = plan
                .and_then(|plan| plan.decision(id))
                .unwrap_or_else(|| self.env_inject_decision(label));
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
                    (None, None, animating)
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
