use super::object_path::update_object_path;
use super::*;

impl Environment {
    /// Update one field on a frame-local `Value::Object` variable.
    ///
    /// Returns `false` when `name` does not resolve to an object, leaving the
    /// caller free to fall back to actor/property override semantics.
    pub fn set_object_field(&mut self, name: &str, field: &str, value: Value) -> bool {
        self.set_object_path(&[], name, field, value)
    }

    /// Update a field on a frame-local `Value::Object` reached through nested
    /// object fields. `path` excludes the root variable name.
    pub fn set_object_path(
        &mut self,
        path: &[String],
        root: &str,
        field: &str,
        value: Value,
    ) -> bool {
        let Some(current) = self.get(root) else {
            return false;
        };
        let field_path = path.iter().map(String::as_str).collect::<Vec<_>>();
        let Some(updated) = update_object_path(current, &field_path, field, value.clone()) else {
            return false;
        };
        self.set(root, updated);
        let mut key = root.to_string();
        for part in path {
            key.push('.');
            key.push_str(part);
        }
        key.push('.');
        key.push_str(field);
        self.set(&key, value);
        true
    }

    pub(crate) fn share_seeded_actors(&mut self, actors: EnvMap) {
        if actors.is_empty() {
            return;
        }
        for name in actors.keys() {
            self.overrides.remove(name);
        }
        self.seeded_actors = Some(Arc::new(actors));
        self.mark_mutated();
    }

    pub(crate) fn materialize_seeded_actors(&mut self) {
        if let Some(actors) = self.seeded_actors.take() {
            for (name, value) in actors.iter() {
                self.overrides.entry(name.clone()).or_insert_with(|| value.clone());
            }
            self.mark_mutated();
        }
    }

    pub(super) fn effective_overrides(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.seeded_actors
            .iter()
            .flat_map(|actors| actors.iter())
            .filter(|(name, _)| {
                !self.overrides.contains_key(*name)
                    && !self.captured_base.as_ref().is_some_and(|c| c.contains_key(*name))
            })
            .chain(
                self.captured_base
                    .iter()
                    .flat_map(|c| c.iter())
                    .filter(|(name, _)| !self.overrides.contains_key(*name)),
            )
            .chain(self.overrides.iter())
    }

    /// Extend this environment with all values from another.
    /// If other has a base, we adopt it (or merge if we already have one).
    pub fn extend_from(&mut self, other: &Environment) {
        self.mark_mutated();
        for (k, v) in other.effective_overrides() {
            self.overrides.insert(k.clone(), v.clone());
        }
        if let Some(ref other_base) = other.base {
            if self.base.is_none() {
                self.base = Some(Arc::clone(other_base));
            } else {
                // Merge other_base entries into our overrides (shadowing our base)
                for (k, v) in other_base.iter() {
                    if !self.overrides.contains_key(k)
                        && !self.seeded_actors.as_ref().is_some_and(|actors| actors.contains_key(k))
                    {
                        self.overrides.insert(k.clone(), v.clone());
                    }
                }
            }
        }
    }

    /// Look up a variable by name, returning a clone.
    /// Checks lexical scopes → bindings → runtime inputs → overrides →
    /// actor-only frozen base → general base → canvas geometry defaults, in that order.
    pub fn get(&self, name: &str) -> Option<Value> {
        self.get_excluding_canvas(name)
            .or_else(|| self.canvas_defaults.as_ref().and_then(|canvas| canvas.get(name)).cloned())
    }

    /// Look up a variable by name, returning a reference (zero-copy).
    /// Checks bindings → runtime inputs → overrides → actor-only frozen base
    /// → general base → canvas geometry defaults, in that order.
    ///
    /// NOTE: LetChain scopes (`push_let_scope`) are deliberately invisible
    /// here — this method cannot return a reference into the `RefCell`.
    pub fn get_ref(&self, name: &str) -> Option<&Value> {
        self.get_ref_excluding_canvas(name)
            .or_else(|| self.canvas_defaults.as_ref().and_then(|canvas| canvas.get(name)))
    }

    /// Look up a dotted path like `p.x`, first as an injected key and then by
    /// walking `Value::Object` fields.
    pub fn get_path(&self, path: &str) -> Option<Value> {
        self.get_path_with_actor_alias(path, 0)
    }

    fn get_path_with_actor_alias(&self, path: &str, depth: usize) -> Option<Value> {
        if depth > 16 {
            return None;
        }
        if let Some(value) = self.get(path) {
            return Some(value);
        }

        let (first, rest) = path.split_once('.')?;
        let mut current = self.get(first)?;
        if let Value::ActorRef(actor) = &current {
            let actor_path = actor.label();
            if actor_path != first {
                return self.get_path_with_actor_alias(&format!("{actor_path}.{rest}"), depth + 1);
            }
        }
        for field in rest.split('.') {
            current = current.read_field(field)?;
        }
        Some(current)
    }

    /// Set a variable binding overlay. Uses the first available slot, or
    /// replaces an existing binding with the same name.
    pub fn set_binding(&mut self, name: &str, value: Value) {
        self.mark_mutated();
        // Replace existing binding with same name, or fill first empty slot
        for slot in self.bindings.iter_mut() {
            match slot {
                Some((existing_name, slot_val)) if existing_name == name => {
                    *slot_val = value;
                    return;
                },
                None => {
                    *slot = Some((name.to_string(), value));
                    return;
                },
                _ => {},
            }
        }
        // Both slots occupied — replace the first one
        self.bindings[0] = Some((name.to_string(), value));
    }

    /// Clear all variable binding overlays.
    pub fn clear_bindings(&mut self) {
        self.mark_mutated();
        self.bindings = [None, None];
    }

    /// Return all variable names defined in this environment, sorted.
    pub fn all_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.effective_overrides().map(|(k, _)| k.clone()).collect();
        if let Some(inputs) = &self.runtime_inputs {
            keys.extend(inputs.keys().filter(|key| !self.overrides.contains_key(*key)).cloned());
        }
        if let Some(ref base) = self.base {
            for k in base.keys() {
                if !self.overrides.contains_key(k)
                    && !self.runtime_inputs.as_ref().is_some_and(|inputs| inputs.contains_key(k))
                {
                    keys.push(k.clone());
                }
            }
        }
        keys.sort();
        if self.seeded_actors.is_some() || self.captured_base.is_some() {
            keys.dedup();
        }
        keys
    }

    /// Total number of distinct variables (overrides + base, minus overlap).
    pub fn len(&self) -> usize {
        if self.seeded_actors.is_some() {
            return self.all_keys().len();
        }
        let base_count = self.base.as_ref().map(|b| b.len()).unwrap_or(0);
        let runtime_count = self.runtime_inputs.as_ref().map(|m| m.len()).unwrap_or(0);
        let runtime_overlap = self
            .runtime_inputs
            .as_ref()
            .map_or(0, |inputs| inputs.keys().filter(|k| self.overrides.contains_key(*k)).count());
        let base_overlap = self
            .base
            .as_ref()
            .map(|b| {
                self.overrides.keys().filter(|k| b.contains_key(*k)).count()
                    + inputs_overlap_with_base(self.runtime_inputs.as_deref(), b)
            })
            .unwrap_or(0);
        let triple_overlap = self.base.as_ref().map_or(0, |base| {
            self.runtime_inputs.as_ref().map_or(0, |inputs| {
                inputs
                    .keys()
                    .filter(|key| self.overrides.contains_key(*key) && base.contains_key(*key))
                    .count()
            })
        });
        self.overrides.len() + runtime_count + base_count - runtime_overlap - base_overlap
            + triple_overlap
    }

    /// Returns true if no variables are defined in either layer.
    pub fn is_empty(&self) -> bool {
        self.overrides.is_empty()
            && self.captured_base.as_ref().is_none_or(|c| c.is_empty())
            && self.seeded_actors.is_none()
            && self.runtime_inputs.as_ref().is_none_or(|inputs| inputs.is_empty())
            && self.base.as_ref().map(|b| b.is_empty()).unwrap_or(true)
    }
}

fn inputs_overlap_with_base(
    inputs: Option<&std::collections::BTreeMap<String, Value>>,
    base: &EnvMap,
) -> usize {
    inputs.map_or(0, |inputs| inputs.keys().filter(|key| base.contains_key(*key)).count())
}
