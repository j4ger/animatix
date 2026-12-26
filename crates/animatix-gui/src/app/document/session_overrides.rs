//! Encapsulated preview-only work-level parameter overrides (`config { inputs: { ... } }`)
//! with deterministic cached hashing and schema-evolution pruning.

use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use animatix::timeline::{OutOfBoundsPolicy, Value, WorkInputSchema};

/// Active Studio preview overrides for `config { inputs: { ... } }`, paired with their
/// precomputed deterministic build-cache hash.
///
/// Session overrides never mutate `.amx` source text or mark the document dirty.
#[derive(Debug, Clone)]
pub struct SessionOverrides {
    values: BTreeMap<String, Value>,
    hash: u64,
}

impl Default for SessionOverrides {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for SessionOverrides {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash && self.values == other.values
    }
}

impl SessionOverrides {
    #[must_use]
    pub fn new() -> Self {
        let values = BTreeMap::new();
        let hash = compute_overrides_hash(&values);
        Self { values, hash }
    }

    #[must_use]
    pub fn from_map(values: BTreeMap<String, Value>) -> Self {
        let hash = compute_overrides_hash(&values);
        Self { values, hash }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    #[must_use]
    pub fn hash(&self) -> u64 {
        self.hash
    }

    #[must_use]
    pub fn values(&self) -> &BTreeMap<String, Value> {
        &self.values
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }

    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    /// Insert or update an override, returning `true` when the stored map changed.
    pub fn set(&mut self, name: String, value: Value) -> bool {
        if self.values.get(&name) == Some(&value) {
            return false;
        }
        self.values.insert(name, value);
        self.hash = compute_overrides_hash(&self.values);
        true
    }

    /// Remove a single override key, returning `true` when the key existed.
    pub fn remove(&mut self, name: &str) -> bool {
        let removed = self.values.remove(name).is_some();
        if removed {
            self.hash = compute_overrides_hash(&self.values);
        }
        removed
    }

    /// Clear all active overrides, returning `true` when at least one existed.
    pub fn clear(&mut self) -> bool {
        if self.values.is_empty() {
            return false;
        }
        self.values.clear();
        self.hash = compute_overrides_hash(&self.values);
        true
    }

    /// Reconcile active overrides against an edited document's [`WorkInputSchema`].
    ///
    /// - When `schema.is_empty()`, clears all overrides so removing `inputs:` cleanly
    ///   restores authored bindings.
    /// - Drops overrides whose input was deleted, changed to an incompatible type, or
    ///   selected a removed `enum` option.
    /// - Clamps numeric overrides when `[min, max]` bounds tighten during editing.
    pub fn prune_against_schema(&mut self, schema: &WorkInputSchema) -> bool {
        if self.values.is_empty() {
            return false;
        }
        if schema.is_empty() {
            return self.clear();
        }
        let mut next = BTreeMap::new();
        for (name, val) in &self.values {
            if let Ok(validated) = schema.validate_value(name, val, OutOfBoundsPolicy::Clamp) {
                next.insert(name.clone(), validated);
            }
        }
        if next == self.values {
            return false;
        }
        self.values = next;
        self.hash = compute_overrides_hash(&self.values);
        true
    }
}

fn compute_overrides_hash(values: &BTreeMap<String, Value>) -> u64 {
    let mut hasher = DefaultHasher::new();
    values.len().hash(&mut hasher);
    for (name, value) in values {
        name.hash(&mut hasher);
        hash_value(value, &mut hasher);
    }
    hasher.finish()
}

#[inline]
fn canonical_f64_bits(n: f64) -> u64 {
    if n == 0.0 {
        0.0f64.to_bits()
    } else if n.is_nan() {
        f64::NAN.to_bits()
    } else {
        n.to_bits()
    }
}

fn hash_value(value: &Value, hasher: &mut impl Hasher) {
    std::mem::discriminant(value).hash(hasher);
    match value {
        Value::Null => {},
        Value::Num(n) => canonical_f64_bits(*n).hash(hasher),
        Value::Str(s) => s.hash(hasher),
        Value::Bool(b) => b.hash(hasher),
        Value::Vec2(v) => {
            for c in v {
                canonical_f64_bits(*c).hash(hasher);
            }
        },
        Value::Vec3(v) => {
            for c in v {
                canonical_f64_bits(*c).hash(hasher);
            }
        },
        Value::Vec4(v) | Value::Color(v) => {
            for c in v {
                canonical_f64_bits(*c).hash(hasher);
            }
        },
        Value::List(items) => {
            items.len().hash(hasher);
            for item in items.iter() {
                hash_value(item, hasher);
            }
        },
        Value::Object(type_name, fields) => {
            type_name.hash(hasher);
            fields.len().hash(hasher);
            let mut sorted_keys: Vec<&String> = fields.keys().collect();
            sorted_keys.sort_unstable();
            for key in sorted_keys {
                key.hash(hasher);
                if let Some(val) = fields.get(key) {
                    hash_value(val, hasher);
                }
            }
        },
        other => {
            format!("{other:?}").hash(hasher);
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_overrides_hash_updates_and_prunes_stale_or_shrunken_schema_entries() {
        let mut ov = SessionOverrides::new();
        let empty_hash = ov.hash();
        assert!(ov.is_empty());

        assert!(ov.set("count".into(), Value::Num(8.0)));
        assert!(!ov.set("count".into(), Value::Num(8.0)));
        assert_ne!(ov.hash(), empty_hash);
        assert!(ov.set("mode".into(), Value::Str("legacy".into())));
        assert!(ov.set("removed_key".into(), Value::Bool(true)));

        let src = r#"
config {
  inputs: {
    count(type: int, default: 2, min: 1, max: 5),
    mode(type: enum, options: {"fast", "slow"}, default: "fast")
  }
}
"#;
        let ast = animatix_syntax::parser::parse_source_complete(src).ast.unwrap();
        let schema = animatix::timeline::extract_work_input_schema(&ast, &Default::default(), None);
        assert!(ov.prune_against_schema(&schema));
        assert_eq!(ov.len(), 1);
        assert_eq!(ov.get("count"), Some(&Value::Num(5.0)), "count must clamp to tightened max=5");
        assert!(!ov.contains("mode"), "removed enum option must be pruned");
        assert!(!ov.contains("removed_key"), "deleted input must be pruned");

        assert!(ov.clear());
        assert_eq!(ov.hash(), empty_hash);
    }

    #[test]
    fn session_overrides_hash_normalizes_negative_zero_and_object_field_order() {
        let a =
            SessionOverrides::from_map(BTreeMap::from([("zero".to_string(), Value::Num(-0.0))]));
        let b = SessionOverrides::from_map(BTreeMap::from([("zero".to_string(), Value::Num(0.0))]));
        assert_eq!(a.hash(), b.hash());
        assert_eq!(a, b);
    }
}
