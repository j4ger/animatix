//! Validated numeric inputs supplied by an interactive runtime.

use std::collections::BTreeMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::timeline::input_schema::{
    InputSpec, OutOfBoundsPolicy, WorkInputValidationError, hash_runtime_value, validate_spec_value,
};
use crate::timeline::{Timeline, Value};

/// A validated, immutable snapshot of runtime inputs.
///
/// Create snapshots with [`Timeline::validate_runtime_inputs`], which checks
/// the scene's `config { runtime_inputs: { ... } }` allow-list and optional
/// `[min, max]` bounds. An empty snapshot exposes no values and lets frame-time
/// drivers such as `always` assignments and keyframe variable tracks provide
/// their normal values.
#[derive(Clone, Debug, Default)]
pub struct RuntimeInputs {
    pub(crate) values: Option<Arc<BTreeMap<String, Value>>>,
    pub(crate) cache_key: u64,
    pub(crate) schema_key: u64,
    pub(crate) schema_names: Option<Arc<Vec<String>>>,
}

impl RuntimeInputs {
    /// Whether this snapshot has any active external values.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.values.is_none()
    }

    /// A content signature for caches and caller-side frame deduplication.
    #[inline]
    pub fn cache_key(&self) -> u64 {
        self.cache_key
    }
}

/// Error returned when runtime input values do not match the declared input
/// contract.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeInputError {
    /// The provided name is not listed in `config.runtime_inputs`.
    UnknownName(String),
    /// Runtime inputs accept finite numeric values only.
    NonFiniteValue(String),
    /// Value falls outside the input's declared `[min, max]` bounds.
    OutOfBounds {
        /// Declared input name.
        name: String,
        /// Supplied numeric value.
        value: f64,
        /// Optional inclusive lower bound.
        min: Option<f64>,
        /// Optional inclusive upper bound.
        max: Option<f64>,
    },
    /// A snapshot validated for another input whitelist cannot be reused here.
    IncompatibleTimeline,
}

impl fmt::Display for RuntimeInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownName(name) => {
                write!(f, "runtime input '{name}' is not declared in config.runtime_inputs")
            },
            Self::NonFiniteValue(name) => {
                write!(f, "runtime input '{name}' must be a finite number")
            },
            Self::OutOfBounds {
                name,
                value,
                min,
                max,
            } => match (min, max) {
                (Some(lo), Some(hi)) => {
                    write!(f, "runtime input '{name}' value {value} is outside [{lo}, {hi}]")
                },
                (Some(lo), None) => {
                    write!(f, "runtime input '{name}' value {value} is less than min {lo}")
                },
                (None, Some(hi)) => {
                    write!(f, "runtime input '{name}' value {value} exceeds max {hi}")
                },
                (None, None) => write!(f, "runtime input '{name}' value {value} is out of bounds"),
            },
            Self::IncompatibleTimeline => write!(
                f,
                "runtime input snapshot was validated for a different runtime_inputs whitelist"
            ),
        }
    }
}

impl std::error::Error for RuntimeInputError {}

impl Timeline {
    /// Names accepted by [`Self::validate_runtime_inputs`], in sorted order.
    #[inline]
    pub fn runtime_input_names(&self) -> &[String] {
        &self.runtime_input_names
    }

    /// Typed metadata (`default`, `min`, `max`, `description`) declared in `config.runtime_inputs`.
    #[inline]
    pub fn runtime_input_specs(&self) -> &BTreeMap<String, InputSpec> {
        &self.runtime_input_specs
    }

    /// Work-level parameter schema declared in `config.inputs`.
    #[inline]
    pub fn work_input_schema(&self) -> &crate::timeline::WorkInputSchema {
        &self.work_input_schema
    }

    /// Resolved effective work-level parameter values (`defaults` merged with build overrides).
    #[inline]
    pub fn effective_work_inputs(&self) -> &BTreeMap<String, Value> {
        &self.effective_work_inputs
    }

    /// Validate a complete input snapshot against this timeline's declared
    /// whitelist and bounds (`OutOfBoundsPolicy::Reject`).
    pub fn validate_runtime_inputs(
        &self,
        values: &BTreeMap<String, f64>,
    ) -> Result<RuntimeInputs, RuntimeInputError> {
        self.validate_runtime_inputs_with_policy(values, OutOfBoundsPolicy::Reject)
    }

    /// Validate a runtime input snapshot using an explicit [`OutOfBoundsPolicy`].
    pub fn validate_runtime_inputs_with_policy(
        &self,
        values: &BTreeMap<String, f64>,
        policy: OutOfBoundsPolicy,
    ) -> Result<RuntimeInputs, RuntimeInputError> {
        let mut env_values = BTreeMap::new();
        for (name, value) in values {
            if self.runtime_input_names.binary_search(name).is_err() {
                return Err(RuntimeInputError::UnknownName(name.clone()));
            }
            if !value.is_finite() {
                return Err(RuntimeInputError::NonFiniteValue(name.clone()));
            }
            let validated = if let Some(spec) = self.runtime_input_specs.get(name) {
                validate_spec_value(spec, &Value::Num(*value), policy).map_err(|err| match err {
                    WorkInputValidationError::OutOfBounds {
                        name,
                        value,
                        min,
                        max,
                    } => RuntimeInputError::OutOfBounds {
                        name,
                        value,
                        min,
                        max,
                    },
                    _ => RuntimeInputError::NonFiniteValue(name.clone()),
                })?
            } else {
                Value::Num(*value)
            };
            env_values.insert(name.clone(), validated);
        }

        if env_values.is_empty() {
            return Ok(RuntimeInputs::default());
        }

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for (name, value) in &env_values {
            name.hash(&mut hasher);
            hash_runtime_value(value, &mut hasher);
        }
        let cache_key = hasher.finish();
        let schema_key = runtime_input_schema_key(&self.runtime_input_names);
        Ok(RuntimeInputs {
            values: Some(Arc::new(env_values)),
            cache_key,
            schema_key,
            schema_names: Some(Arc::new(self.runtime_input_names.clone())),
        })
    }

    /// Verify that this non-empty snapshot was created for the same declared
    /// input schema. The empty snapshot is a universal clear operation.
    pub(crate) fn validate_runtime_input_snapshot(
        &self,
        inputs: &RuntimeInputs,
    ) -> Result<(), RuntimeInputError> {
        if inputs.is_empty() {
            return Ok(());
        }
        if inputs.schema_key != runtime_input_schema_key(&self.runtime_input_names)
            || inputs.schema_names.as_deref() != Some(&self.runtime_input_names)
        {
            return Err(RuntimeInputError::IncompatibleTimeline);
        }
        Ok(())
    }
}

fn runtime_input_schema_key(names: &[String]) -> u64 {
    if names.is_empty() {
        return 0;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    names.hash(&mut hasher);
    hasher.finish()
}
