//! Low-priority built-in canvas geometry globals (`w`, `h`, `center`, and
//! `scene.<anchor>`). Any `let`, parameter, actor, CLI override, or
//! `runtime_inputs` binding shadows these cleanly.

use std::cell::RefCell;
use std::sync::Arc;

use smallvec::SmallVec;

use super::{Environment, Value};

const CANVAS_CACHE_CAPACITY: usize = 4;

thread_local! {
    static CANVAS_DEFAULTS_CACHE: RefCell<SmallVec<[Arc<CanvasBuiltinValues>; CANVAS_CACHE_CAPACITY]>> =
        RefCell::new(SmallVec::new());
}

fn cached_canvas_defaults(width: u32, height: u32) -> Arc<CanvasBuiltinValues> {
    CANVAS_DEFAULTS_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(pos) =
            cache.iter().position(|entry| entry.width == width && entry.height == height)
        {
            if pos != 0 {
                cache[..=pos].rotate_right(1);
            }
            return Arc::clone(&cache[0]);
        }
        let created = Arc::new(CanvasBuiltinValues::new(width, height));
        if cache.len() >= CANVAS_CACHE_CAPACITY {
            cache.pop();
        }
        cache.insert(0, Arc::clone(&created));
        created
    })
}

/// Precomputed logical canvas values for a fixed `(width, height)`.
#[derive(Clone, Debug)]
pub(crate) struct CanvasBuiltinValues {
    pub(crate) width: u32,
    pub(crate) height: u32,
    w: Value,
    h: Value,
    center: Value,
    top_left: Value,
    top: Value,
    top_right: Value,
    left: Value,
    right: Value,
    bottom_left: Value,
    bottom: Value,
    bottom_right: Value,
}

impl CanvasBuiltinValues {
    /// Construct canvas geometry values for logical pixel dimensions `(width, height)`.
    pub(crate) fn new(width: u32, height: u32) -> Self {
        let w = f64::from(width);
        let h = f64::from(height);
        let cx = w / 2.0;
        let cy = h / 2.0;
        Self {
            width,
            height,
            w: Value::Num(w),
            h: Value::Num(h),
            center: Value::Vec2([cx, cy]),
            top_left: Value::Vec2([0.0, 0.0]),
            top: Value::Vec2([cx, 0.0]),
            top_right: Value::Vec2([w, 0.0]),
            left: Value::Vec2([0.0, cy]),
            right: Value::Vec2([w, cy]),
            bottom_left: Value::Vec2([0.0, h]),
            bottom: Value::Vec2([cx, h]),
            bottom_right: Value::Vec2([w, h]),
        }
    }

    /// Look up one built-in canvas geometry value by name.
    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        use crate::timeline::SceneAnchor;

        if let Some(anchor_name) = name.strip_prefix("scene.") {
            return Some(match SceneAnchor::from_str(anchor_name)? {
                SceneAnchor::TopLeft => &self.top_left,
                SceneAnchor::Top => &self.top,
                SceneAnchor::TopRight => &self.top_right,
                SceneAnchor::Left => &self.left,
                SceneAnchor::Center => &self.center,
                SceneAnchor::Right => &self.right,
                SceneAnchor::BottomLeft => &self.bottom_left,
                SceneAnchor::Bottom => &self.bottom,
                SceneAnchor::BottomRight => &self.bottom_right,
            });
        }
        Some(match name {
            "w" => &self.w,
            "h" => &self.h,
            "center" => &self.center,
            _ => return None,
        })
    }
}

impl Environment {
    /// Install default `w`, `h`, `center`, and `scene.*` geometry values for `(width, height)`.
    pub(crate) fn set_canvas_defaults(&mut self, width: u32, height: u32) {
        if self
            .canvas_defaults
            .as_ref()
            .is_some_and(|c| c.width == width && c.height == height)
        {
            return;
        }
        self.canvas_defaults = Some(cached_canvas_defaults(width, height));
        self.mark_mutated();
    }

    /// Look up a variable by name across authored/host layers, skipping low-priority canvas defaults.
    pub(crate) fn get_excluding_canvas(&self, name: &str) -> Option<Value> {
        {
            let scopes = self.let_scopes.borrow();
            for scope in scopes.iter().rev() {
                for (k, v) in scope.iter().rev() {
                    if k == name {
                        return Some(v.clone());
                    }
                }
            }
        }
        for binding in self.bindings.iter().flatten() {
            if binding.0 == name {
                return Some(binding.1.clone());
            }
        }
        if let Some(value) = self.runtime_inputs.as_ref().and_then(|inputs| inputs.get(name)) {
            return Some(value.clone());
        }
        self.overrides
            .get(name)
            .or_else(|| self.captured_base.as_ref().and_then(|c| c.get(name)))
            .or_else(|| self.seeded_actors.as_ref().and_then(|actors| actors.get(name)))
            .cloned()
            .or_else(|| {
                self.actor_ref_base
                    .as_ref()
                    .and_then(|base| base.get(name))
                    .filter(|value| matches!(value, Value::ActorRef(_)))
                    .cloned()
            })
            .or_else(|| {
                (!self.host_globals.is_empty())
                    .then(|| self.host_globals.get(name))
                    .flatten()
                    .cloned()
            })
            .or_else(|| self.base.as_ref().and_then(|base| base.get(name).cloned()))
    }

    /// Borrow a variable by name across authored/host layers, skipping low-priority canvas defaults.
    pub(crate) fn get_ref_excluding_canvas(&self, name: &str) -> Option<&Value> {
        debug_assert!(
            self.let_scopes.borrow().is_empty(),
            "get_ref called while a LetChain scope is active — scoped values are \
             invisible by reference; use get() instead (looking up '{name}')"
        );
        for binding in self.bindings.iter().flatten() {
            if binding.0 == name {
                return Some(&binding.1);
            }
        }
        if let Some(value) = self.runtime_inputs.as_ref().and_then(|inputs| inputs.get(name)) {
            return Some(value);
        }
        self.overrides
            .get(name)
            .or_else(|| self.captured_base.as_ref().and_then(|c| c.get(name)))
            .or_else(|| self.seeded_actors.as_ref().and_then(|actors| actors.get(name)))
            .or_else(|| {
                self.actor_ref_base
                    .as_ref()
                    .and_then(|base| base.get(name))
                    .filter(|value| matches!(value, Value::ActorRef(_)))
            })
            .or_else(|| {
                (!self.host_globals.is_empty()).then(|| self.host_globals.get(name)).flatten()
            })
            .or_else(|| self.base.as_ref().and_then(|b| b.get(name)))
    }

    /// Whether a built-in canvas variable name (`w`, `h`, `center`) is shadowed by an authored binding.
    pub(crate) fn is_canvas_builtin_shadowed(&self, name: &str) -> bool {
        self.get_excluding_canvas(name).is_some()
    }

    /// Whether `name` is bound in any dynamic/local/actor layer (excluding `base` and `canvas_defaults`).
    pub(crate) fn is_locally_bound(&self, name: &str) -> bool {
        if self
            .let_scopes
            .borrow()
            .iter()
            .any(|scope| scope.iter().any(|(k, _)| k == name))
        {
            return true;
        }
        if self.bindings.iter().flatten().any(|binding| binding.0 == name) {
            return true;
        }
        if self.runtime_inputs.as_ref().is_some_and(|inputs| inputs.contains_key(name)) {
            return true;
        }
        if self.overrides.contains_key(name)
            || self.captured_base.as_ref().is_some_and(|c| c.contains_key(name))
        {
            return true;
        }
        if self.seeded_actors.as_ref().is_some_and(|actors| actors.contains_key(name)) {
            return true;
        }
        if !self.host_globals.is_empty() && self.host_globals.contains_key(name) {
            return true;
        }
        self.actor_ref_base
            .as_ref()
            .is_some_and(|base| matches!(base.get(name), Some(Value::ActorRef(_))))
    }

    /// Whether `name` currently resolves to a `Value::Object` across authored/host layers.
    pub(crate) fn is_object_binding(&self, name: &str) -> bool {
        {
            let scopes = self.let_scopes.borrow();
            for scope in scopes.iter().rev() {
                for (k, v) in scope.iter().rev() {
                    if k == name {
                        return matches!(v, Value::Object(..));
                    }
                }
            }
        }
        for binding in self.bindings.iter().flatten() {
            if binding.0 == name {
                return matches!(binding.1, Value::Object(..));
            }
        }
        if let Some(value) = self.runtime_inputs.as_ref().and_then(|inputs| inputs.get(name)) {
            return matches!(value, Value::Object(..));
        }
        if !self.overrides.is_empty()
            && let Some(value) = self.overrides.get(name)
        {
            return matches!(value, Value::Object(..));
        }
        if let Some(value) = self.captured_base.as_ref().and_then(|c| c.get(name)) {
            return matches!(value, Value::Object(..));
        }
        if let Some(value) = self.seeded_actors.as_ref().and_then(|actors| actors.get(name)) {
            return matches!(value, Value::Object(..));
        }
        if let Some(value) = self.actor_ref_base.as_ref().and_then(|base| base.get(name))
            && matches!(value, Value::ActorRef(_))
        {
            return false;
        }
        if !self.host_globals.is_empty()
            && let Some(value) = self.host_globals.get(name)
        {
            return matches!(value, Value::Object(..));
        }
        self.base
            .as_ref()
            .and_then(|b| b.get(name))
            .is_some_and(|value| matches!(value, Value::Object(..)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_canvas_defaults_reuses_arc_when_dimensions_unchanged() {
        let mut env = Environment::new();
        env.set_canvas_defaults(1280, 720);
        let first = env.canvas_defaults.as_ref().expect("defaults installed").clone();
        env.set_canvas_defaults(1280, 720);
        let second = env.canvas_defaults.as_ref().expect("defaults kept");
        assert!(Arc::ptr_eq(&first, second));

        env.set_canvas_defaults(1920, 1080);
        let resized = env.canvas_defaults.as_ref().expect("defaults updated").clone();
        assert!(!Arc::ptr_eq(&first, &resized));
        assert_eq!(env.get("w"), Some(Value::Num(1920.0)));
        assert_eq!(env.get("h"), Some(Value::Num(1080.0)));

        // Switching back and forth between two dimensions reuses cached Arc instances.
        env.set_canvas_defaults(1280, 720);
        let back_to_first = env.canvas_defaults.as_ref().expect("restored first");
        assert!(Arc::ptr_eq(&first, back_to_first));

        env.reset_for_reuse();
        env.set_canvas_defaults(1920, 1080);
        let back_to_resized = env.canvas_defaults.as_ref().expect("restored resized");
        assert!(Arc::ptr_eq(&resized, back_to_resized));
    }

    #[test]
    fn is_object_binding_checks_layers_without_canvas_lookup() {
        let mut env = Environment::new();
        env.set_canvas_defaults(1280, 720);
        assert!(!env.is_object_binding("w"));
        env.set(
            "state",
            Value::Object(
                "State".into(),
                Arc::new(std::collections::HashMap::from([("flag".into(), Value::Bool(true))])),
            ),
        );
        assert!(env.is_object_binding("state"));
        env.set("actor", Value::ActorRef(crate::timeline::plan_value::ActorRef::caller("actor")));
        assert!(!env.is_object_binding("actor"));
    }
}
