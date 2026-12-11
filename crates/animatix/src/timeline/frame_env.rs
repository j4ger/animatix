//! Build frame environments for rendering and modifier execution.

use super::{
    EntityId, Environment, RuntimeInputs, SceneAnchor, SceneDimensions, Timeline, Value,
    scene_anchor_point, set_lookup_color_into, set_lookup_vec2_into,
};

thread_local! {
    /// Reuse keys for allocation-free pooled writes; `env.set` does not re-enter here.
    static OVERRIDE_KEY: std::cell::RefCell<String> =
        std::cell::RefCell::new(String::with_capacity(96));
    /// Reuse key scratch for lookup injection and direct-read checks.
    static LOOKUP_KEY: std::cell::RefCell<String> =
        std::cell::RefCell::new(String::with_capacity(96));
}

fn with_lookup_key<R>(f: impl FnOnce(&mut String) -> R) -> R {
    LOOKUP_KEY.with(|cell| {
        if let Ok(mut key) = cell.try_borrow_mut() {
            key.clear();
            f(&mut key)
        } else {
            let mut key = String::with_capacity(96);
            f(&mut key)
        }
    })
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
        inject_override_subchannels(env, key, &value);

        // Size changes derive radius only when no radius override exists.
        if property == "size"
            && let Value::Vec2([w, h]) = value
        {
            derive_radius_from_size(env, key, label, w, h);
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

fn derive_radius_from_size(env: &mut Environment, key: &mut String, label: &str, w: f64, h: f64) {
    crate::timeline::env_keys::property_into(label, "radius", key);
    if env.get_ref(key).is_none() {
        env.set(key, Value::Num(w.min(h) / 2.0));
    }
    crate::timeline::env_keys::property_into(label, "radius_x", key);
    env.set(key, Value::Num(w / 2.0));
    crate::timeline::env_keys::property_into(label, "radius_y", key);
    env.set(key, Value::Num(h / 2.0));
}

fn inject_channels(env: &mut Environment, key: &mut String, pairs: &[(&str, f64)]) {
    let base = key.len();
    for &(suffix, value) in pairs {
        key.truncate(base);
        key.push_str(suffix);
        env.set(key, Value::Num(value));
    }
    key.truncate(base);
}

fn inject_override_subchannels(env: &mut Environment, key: &mut String, val: &Value) {
    match val {
        Value::Vec3([x, y, z]) => inject_channels(env, key, &[(".x", *x), (".y", *y), (".z", *z)]),
        Value::Vec2([x, y]) => inject_channels(env, key, &[(".x", *x), (".y", *y)]),
        Value::Color([r, g, b, a]) => {
            inject_channels(env, key, &[(".r", *r), (".g", *g), (".b", *b), (".a", *a)])
        },
        _ => {}, // Non-composite values have no sub-channel suffixes to expose.
    }
}

fn inject_node_overrides(
    env: &mut Environment,
    key: &mut String,
    label: &str,
    node_overrides: &std::collections::HashMap<String, Value>,
) {
    for (okey, val) in node_overrides {
        crate::timeline::env_keys::property_into(label, okey, key);
        env.set(key, val.clone());
        inject_override_subchannels(env, key, val);
    }
}

#[derive(Default)]
struct DirectEnvPlan<'a> {
    actor_ids: Vec<EntityId>,
    local_vars: Vec<&'a str>,
}

const PURE_DECL_BUILTINS: &[&str] = &[
    "abs",
    "acos",
    "asin",
    "atan",
    "atan2",
    "ceil",
    "clamp",
    "cos",
    "floor",
    "fract",
    "hsl",
    "hsla",
    "hypot",
    "lerp",
    "max",
    "min",
    "mix",
    "oklch",
    "pow",
    "rgb",
    "rgba",
    "round",
    "sign",
    "sin",
    "smoothstep",
    "sqrt",
    "tan",
];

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

    const DIRECT_DECL_FAMILIES: &[&str] = &[
        "Arc",
        "Arrow",
        "Circle",
        "Code",
        "Ellipse",
        "Image",
        "Line",
        "Math",
        "Path",
        "Poly",
        "Polygon",
        "Rect",
        "RoundedRect",
        "Star",
        "Text",
        "Triangle",
        "Wedge",
    ];

    const SCENE_ANCHOR_KEYS: &[(&str, SceneAnchor)] = &[
        ("top_left", SceneAnchor::TopLeft),
        ("top", SceneAnchor::Top),
        ("top_right", SceneAnchor::TopRight),
        ("left", SceneAnchor::Left),
        ("center", SceneAnchor::Center),
        ("right", SceneAnchor::Right),
        ("bottom_left", SceneAnchor::BottomLeft),
        ("bottom", SceneAnchor::Bottom),
        ("bottom_right", SceneAnchor::BottomRight),
    ];

    pub(super) fn build_declaration_eval_env(
        &self,
        ty: &str,
        props: &[crate::ast::Property],
        time_ms: u64,
    ) -> Environment {
        // Pure 2D shapes, text/math/code, and image declarations evaluate authored values
        // directly; other families can have implicit or deferred reads.
        if Self::DIRECT_DECL_FAMILIES.binary_search(&ty).is_err()
            || self.eval_caches.build_lookup_index.borrow().is_none()
            || !self.env.let_scopes.borrow().is_empty()
        {
            return self.build_eval_env(time_ms);
        }
        let mut plan = DirectEnvPlan::default();
        if !props.iter().all(|prop| self.collect_direct_env_plan(&prop.value, &mut plan)) {
            return self.build_eval_env(time_ms);
        }
        plan.actor_ids.sort_unstable_by_key(|id| id.0);
        plan.actor_ids.dedup();
        if !plan.actor_ids.is_empty() {
            return self.build_eval_env_with_selection(time_ms, Some(plan.actor_ids));
        }
        let mut env = self.env.clone_without_overrides();
        if plan.local_vars.is_empty() {
            return env;
        }
        plan.local_vars.sort_unstable();
        plan.local_vars.dedup();
        env.reserve_overrides(plan.local_vars.len());
        for var in plan.local_vars {
            let shadowed = self.block_scope.iter().any(|s| s.contains_key(var))
                || self.build_loop_scopes.iter().any(|s| s.iter().any(|k| k == var));
            let resolved = (!shadowed)
                .then(|| self.variable_tracks.get(var)?.evaluate(time_ms))
                .flatten()
                .or_else(|| self.env.overrides.get(var).cloned());
            if let Some(value) = resolved {
                if matches!(value, Value::ActorRef(_)) {
                    return self.build_eval_env(time_ms);
                }
                env.set(var, value);
            }
        }
        env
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

    fn is_semantic_key_shadowed(&self, key: &str) -> bool {
        self.variable_tracks.contains_key(key)
            || self.env.bindings.iter().flatten().any(|b| b.0 == key)
            || self.env.let_scopes.borrow().iter().any(|s| s.iter().any(|(k, _)| k == key))
            || matches!(self.env.overrides.get(key), Some(Value::Closure(..) | Value::ActorRef(_)))
    }

    fn is_root_shadowed(&self, root: &str) -> bool {
        self.world.get_id(root).is_some()
            || self.variable_tracks.contains_key(root)
            || self.env.is_locally_bound(root)
    }

    fn check_direct_ident<'a>(&self, name: &'a str, local_vars: &mut Vec<&'a str>) -> bool {
        if name.contains('.') {
            return false;
        }
        if matches!(name, "w" | "h" | "center" | "pi" | "e" | "tau" | "deg" | "rad") {
            return !self.is_root_shadowed(name);
        }
        if self.world.get_id(name).is_some()
            || matches!(self.env.get_ref_excluding_canvas(name), Some(Value::ActorRef(_)))
        {
            return false;
        }
        let has_track = self.variable_tracks.contains_key(name);
        let has_ov = self.env.overrides.contains_key(name);
        if !has_track && !has_ov && self.env.get_ref(name).is_none() {
            return false;
        }
        if has_track || has_ov {
            local_vars.push(name);
        }
        true
    }

    fn check_direct_dotted(
        &self,
        root: &str,
        mid: &str,
        tail: Option<&str>,
        actor_ids: &mut Vec<EntityId>,
    ) -> bool {
        if root.contains('.') || mid.contains('.') || tail.is_some_and(|p| p.contains('.')) {
            return false;
        }
        if root == "scene" {
            if self.is_root_shadowed("scene") || tail.is_some() {
                return false;
            }
            return Self::SCENE_ANCHOR_KEYS.iter().any(|(k, _)| *k == mid)
                || (mid == "background"
                    && !self.is_semantic_key_shadowed("scene.background")
                    && self.env.has_host_global("scene.background"));
        }
        if matches!(root, "accent" | "text" | "surface" | "stroke" | "theme" | "roles")
            && !self.is_root_shadowed(root)
        {
            let present = with_lookup_key(|key| {
                key.push_str(root);
                key.push('.');
                key.push_str(mid);
                if let Some(tail) = tail {
                    key.push('.');
                    key.push_str(tail);
                }
                !self.is_semantic_key_shadowed(key) && self.env.has_host_global(key)
            });
            if present {
                return true;
            }
        }
        if !super::property_registry::lookup_property(mid).is_some_and(|schema| {
            schema.name == mid && schema.flags.contains(super::PropertyFlags::INJECTABLE)
        }) {
            return false;
        }
        // Aliased or shadowed bindings can resolve to another entity.
        if self.variable_tracks.contains_key(root)
            || !matches!(self.env.get(root), Some(Value::ActorRef(a)) if a.label() == root)
            || !self.referenced_properties.get(root).is_some_and(|n| n.contains(mid))
        {
            return false;
        }
        let Some(id) = self.world.get_id(root) else {
            return false;
        };
        actor_ids.push(id);
        true
    }

    /// Collect direct reads and validate actor/local/semantic lookup scopes in one pass.
    fn collect_direct_env_plan<'a>(
        &self,
        expr: &'a crate::ast::Expr,
        plan: &mut DirectEnvPlan<'a>,
    ) -> bool {
        use crate::ast::{Expr, UnaryOp};

        match expr {
            Expr::Num(_)
            | Expr::Duration(_)
            | Expr::Unit
            | Expr::Percent(_)
            | Expr::Str(_)
            | Expr::Color(_)
            | Expr::Bool(_)
            | Expr::Null => true,
            Expr::Tuple(items) | Expr::List(items) => {
                items.iter().all(|e| self.collect_direct_env_plan(e, plan))
            },
            Expr::Binary(a, _, b) => {
                self.collect_direct_env_plan(a, plan) && self.collect_direct_env_plan(b, plan)
            },
            Expr::Unary(UnaryOp::Neg | UnaryOp::Not, e) => self.collect_direct_env_plan(e, plan),
            Expr::Conditional(c, t, e) => {
                self.collect_direct_env_plan(c, plan)
                    && self.collect_direct_env_plan(t, plan)
                    && self.collect_direct_env_plan(e, plan)
            },
            Expr::Call(callee, args) => {
                let Expr::Ident(name) = callee.as_ref() else {
                    return false;
                };
                PURE_DECL_BUILTINS.binary_search(&name.as_str()).is_ok()
                    && self.world.get_id(name).is_none()
                    && !self.variable_tracks.contains_key(name.as_str())
                    && !self.env.overrides.contains_key(name.as_str())
                    && !self.env.bindings.iter().flatten().any(|b| b.0 == *name)
                    && matches!(self.env.get_ref_excluding_canvas(name), Some(Value::NativeFn(_)))
                    && args.iter().all(|arg| self.collect_direct_env_plan(&arg.value, plan))
            },
            Expr::Ident(name) => self.check_direct_ident(name, &mut plan.local_vars),
            Expr::QualifiedPath(parts) if parts.len() >= 2 => {
                if self.is_root_shadowed(&parts[0]) {
                    return false;
                }
                with_lookup_key(|key| {
                    for (i, part) in parts.iter().enumerate() {
                        if i > 0 {
                            key.push_str("::");
                        }
                        key.push_str(part);
                    }
                    !self.is_semantic_key_shadowed(key) && self.env.has_host_global(key)
                })
            },
            Expr::Field(receiver, field) => match receiver.as_ref() {
                Expr::Ident(root) => {
                    self.check_direct_dotted(root, field, None, &mut plan.actor_ids)
                },
                Expr::Field(inner, mid) => match inner.as_ref() {
                    Expr::Ident(root) => {
                        self.check_direct_dotted(root, mid, Some(field), &mut plan.actor_ids)
                    },
                    _ => false,
                },
                _ => false,
            },
            Expr::Path(parts) => match parts.as_slice() {
                [name] => self.check_direct_ident(name, &mut plan.local_vars),
                [root, mid] => self.check_direct_dotted(root, mid, None, &mut plan.actor_ids),
                [root, mid, tail] => {
                    self.check_direct_dotted(root, mid, Some(tail), &mut plan.actor_ids)
                },
                _ => false,
            },
            // Bare handles, indexed paths, closures, and unknown calls can read
            // properties other than those spelled at this call site.
            _ => false,
        }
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
            if self.extensions.is_some() {
                with_lookup_key(|key| {
                    for (label, id) in self.world.tracks.iter() {
                        crate::timeline::property_engine::inject_extension_properties_into_env(
                            &mut env,
                            key,
                            label,
                            self.world.property_plan(id),
                            time_ms,
                            self.extensions.as_deref(),
                            None,
                            false,
                        );
                    }
                });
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

        let canvas_handles_anchors =
            env.canvas_defaults.is_some() && !self.is_root_shadowed("scene");
        let need_all_anchor_xy = !canvas_handles_anchors
            || self.has_opaque_frame_calls
            || self.frame_wildcard_actors.contains("scene")
            || self.wildcard_actors.contains("scene")
            || self.referenced_roots.is_none();
        if let Some(dimensions) = scene_dimensions {
            for &(suffix, anchor) in Self::SCENE_ANCHOR_KEYS {
                key.clear();
                key.push_str("scene.");
                key.push_str(suffix);
                if !need_all_anchor_xy
                    && !self.referenced_roots.as_ref().is_some_and(|r| r.contains(key.as_str()))
                {
                    continue;
                }
                let point = scene_anchor_point(anchor, dimensions);
                if canvas_handles_anchors {
                    // `CanvasBuiltinValues` already serves `scene.<anchor>`; inject only `.x`/`.y`.
                    let base_len = key.len();
                    for (sub, coord) in [(".x", point.x), (".y", point.y)] {
                        key.truncate(base_len);
                        key.push_str(sub);
                        env.set(key, Value::Num(coord));
                    }
                    key.truncate(base_len);
                } else {
                    set_lookup_vec2_into(env, key, [point.x, point.y]);
                }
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
        with_lookup_key(|key| {
            self.inject_scene_lookup_values(env, time_ms, scene_dimensions, overrides, key);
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
                        if let Some(node_overrides) = overrides.and_then(|map| map.get(label)) {
                            inject_node_overrides(env, key, label, node_overrides);
                        }
                        continue;
                    },
                    crate::timeline::timeline_impl::EnvInjectDecision::Wildcard(animating) => (
                        build_selection.and_then(|_| self.referenced_properties.get(label)),
                        None,
                        animating,
                    ),
                    crate::timeline::timeline_impl::EnvInjectDecision::Props {
                        allowed,
                        builtins,
                        animating,
                    } => (Some(allowed), builtins, animating),
                };

                crate::timeline::property_engine::inject_property_into_env(
                    env,
                    key,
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
                    key,
                    label,
                    self.world.property_plan(id),
                    time_ms,
                    self.extensions.as_deref(),
                    allowed_props,
                    inject_animating_flags,
                );

                let node_overrides = overrides.and_then(|map| map.get(label));
                if let Some(node_overrides) = node_overrides {
                    inject_node_overrides(env, key, label, node_overrides);
                }
                // Derive radius from new size unless radius was explicitly overridden.
                if node_overrides.is_some_and(|o| o.contains_key("size")) {
                    crate::timeline::env_keys::property_into(label, "size", key);
                    if let Some(Value::Vec2([w, h])) = env.get(key) {
                        derive_radius_from_size(env, key, label, w, h);
                    }
                }
            }
        });
    }
}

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

    #[test]
    fn declaration_scope_fast_paths_semantic_tokens_and_local_vars() {
        use crate::ast::{Expr, Property};
        use crate::timeline::plan_value::ActorRef;

        let mut tl = Timeline::new();
        tl.eval_caches.build_lookup_index.replace(Some(Default::default()));
        tl.referenced_roots = Some(["first".into()].into());
        tl.world.spawn("first", "Rect");
        tl.env.set("first", Value::ActorRef(ActorRef::caller("first")));
        tl.referenced_properties.insert("first".into(), ["size".into()].into());
        tl.env.set_host_global("accent.primary", Value::Color([0.38, 0.78, 1.0, 1.0]));
        tl.env.set_host_global("text.primary", Value::Color([0.9, 0.9, 0.9, 1.0]));
        tl.env.set_host_global("theme.text_md", Value::Num(24.0));
        tl.env.set_host_global("roles::note", Value::Str("note".into()));
        tl.env.set("x", Value::Num(120.0));
        tl.env.set("y", Value::Num(80.0));
        tl.env.set("unrelated", Value::Num(999.0));

        let field = |r: &str, f: &str| Expr::Field(Box::new(Expr::Ident(r.into())), f.into());
        let props = [
            Property::new("color", field("accent", "primary")),
            Property::new("text_color", Expr::Path(vec!["text".into(), "primary".into()])),
            Property::new("font_size", field("theme", "text_md")),
            Property::new("role", Expr::QualifiedPath(vec!["roles".into(), "note".into()])),
            Property::new(
                "at",
                Expr::Tuple(vec![Expr::Ident("x".into()), Expr::Ident("y".into())]),
            ),
        ];

        let scoped = tl.build_declaration_eval_env("Text", &props, 0);
        assert!(scoped.get("first.size").is_none() && scoped.get("unrelated").is_none());
        assert_eq!(
            (scoped.get("x"), scoped.get("y")),
            (Some(Value::Num(120.0)), Some(Value::Num(80.0)))
        );
        assert_eq!(scoped.get("accent.primary"), Some(Value::Color([0.38, 0.78, 1.0, 1.0])));
        assert_eq!(scoped.get("text.primary"), Some(Value::Color([0.9, 0.9, 0.9, 1.0])));
        assert_eq!(scoped.get("theme.text_md"), Some(Value::Num(24.0)));
        assert_eq!(scoped.get("roles::note"), Some(Value::Str("note".into())));

        tl.env.set("text", Value::Num(1.0));
        let shadowed = tl.build_declaration_eval_env("Text", &props, 0);
        assert!(shadowed.get("first.size").is_some() && shadowed.get("unrelated").is_some());
    }
}
