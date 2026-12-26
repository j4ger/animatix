//! Unified schema and validation contract for typed work-level inputs
//! (`config { inputs: { ... } }`) and bounded numeric `runtime_inputs`
//! across CLI, GUI, and Web.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub use animatix_syntax::work_inputs::WorkInputType;

use crate::timeline::Value;

/// Policy applied when a numeric (`num` or `int`) override falls outside `[min, max]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutOfBoundsPolicy {
    /// Reject out-of-bounds values with [`WorkInputValidationError::OutOfBounds`].
    #[default]
    Reject,
    /// Clamp numeric values into `[min, max]` (for interactive UI sliders).
    Clamp,
}

/// Resolved runtime specification for a single work-level or runtime input.
#[derive(Clone, Debug)]
pub struct InputSpec {
    /// Identifier exposed in the scene / composition environment.
    pub name: String,
    /// Declared or inferred value type.
    pub ty: WorkInputType,
    /// Optional evaluated default value.
    pub default: Option<Value>,
    /// Optional inclusive numeric lower bound (`num` / `int`).
    pub min: Option<f64>,
    /// Optional inclusive numeric upper bound (`num` / `int`).
    pub max: Option<f64>,
    /// Allowed variants when `ty == WorkInputType::Enum`.
    pub options: Vec<String>,
    /// Optional human-readable description.
    pub description: Option<String>,
}

impl InputSpec {
    /// Serialize the default [`Value`] into a JSON representation, if present.
    pub fn default_json(&self) -> Option<serde_json::Value> {
        self.default.as_ref().and_then(value_to_json)
    }

    /// Compact human-readable representation of the default value for UI display.
    pub fn format_default_summary(&self) -> String {
        match self.default_json() {
            Some(serde_json::Value::String(s)) => format!("{s:?}"),
            Some(other) => other.to_string(),
            None => "required".to_string(),
        }
    }
}

/// Structured validation error shared across CLI, GUI, and Web input ingestion.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkInputValidationError {
    /// Override key is not declared in `config.inputs`.
    UnknownName(String),
    /// Declared required input (`default: None`) was omitted.
    MissingRequired {
        /// Declared parameter name.
        name: String,
        /// Declared parameter type.
        expected: WorkInputType,
    },
    /// Supplied value cannot convert to the declared [`WorkInputType`].
    TypeMismatch {
        /// Declared parameter name.
        name: String,
        /// Declared parameter type.
        expected: WorkInputType,
        /// Reason for rejection.
        detail: String,
    },
    /// Numeric value violates `[min, max]`.
    OutOfBounds {
        /// Declared parameter name.
        name: String,
        /// Supplied value.
        value: f64,
        /// Declared inclusive lower bound.
        min: Option<f64>,
        /// Declared inclusive upper bound.
        max: Option<f64>,
    },
    /// Enum value is not in `options`.
    InvalidEnumOption {
        /// Declared parameter name.
        name: String,
        /// Supplied string value.
        value: String,
        /// Allowed options.
        options: Vec<String>,
    },
    /// Color string is neither valid `#RGB`/`#RGBA`/`#RRGGBB`/`#RRGGBBAA` hex nor a named color.
    InvalidColor {
        /// Declared parameter name.
        name: String,
        /// Supplied string value.
        value: String,
    },
}

impl fmt::Display for WorkInputValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownName(name) => {
                write!(f, "work input '{name}' is not declared in config.inputs")
            },
            Self::MissingRequired { name, expected } => {
                write!(
                    f,
                    "required work input '{name}' (type '{}') has no default and was not supplied",
                    expected.as_str()
                )
            },
            Self::TypeMismatch {
                name,
                expected,
                detail,
            } => {
                write!(f, "work input '{name}' expects type '{}', {detail}", expected.as_str())
            },
            Self::OutOfBounds {
                name,
                value,
                min,
                max,
            } => match (min, max) {
                (Some(lo), Some(hi)) => {
                    write!(f, "work input '{name}' value {value} is outside [{lo}, {hi}]")
                },
                (Some(lo), None) => {
                    write!(f, "work input '{name}' value {value} is less than min {lo}")
                },
                (None, Some(hi)) => {
                    write!(f, "work input '{name}' value {value} exceeds max {hi}")
                },
                (None, None) => write!(f, "work input '{name}' value {value} is out of bounds"),
            },
            Self::InvalidEnumOption {
                name,
                value,
                options,
            } => {
                write!(f, "work input '{name}' value {value:?} is not one of {:?}", options)
            },
            Self::InvalidColor { name, value } => {
                write!(
                    f,
                    "work input '{name}' value {value:?} is not a valid hex color (#RRGGBB/#RRGGBBAA) or named color"
                )
            },
        }
    }
}

impl std::error::Error for WorkInputValidationError {}

/// Validated override map paired with complete effective values (defaults merged).
#[derive(Clone, Debug, Default)]
pub struct ValidatedWorkInputs {
    /// Explicitly supplied overrides, ready for [`crate::timeline::BuildOptions::with_input_values`].
    pub overrides: BTreeMap<String, Value>,
    /// Complete effective input map (defaults merged with `overrides`) for provenance and UI inspection.
    pub effective: BTreeMap<String, Value>,
}

impl ValidatedWorkInputs {
    /// Serialize `effective` into a deterministic `serde_json::Map` for provenance manifests.
    pub fn effective_json_map(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        for (name, val) in &self.effective {
            if let Some(j) = value_to_json(val) {
                map.insert(name.clone(), j);
            }
        }
        map
    }
}

/// Ordered schema of work-level inputs declared by `config { inputs: { ... } }`.
#[derive(Clone, Debug, Default)]
pub struct WorkInputSchema {
    specs: Vec<InputSpec>,
    index_by_name: BTreeMap<String, usize>,
}

impl WorkInputSchema {
    /// Build an indexed [`WorkInputSchema`] preserving declaration order.
    pub fn new(specs: Vec<InputSpec>) -> Self {
        let mut index_by_name = BTreeMap::new();
        for (idx, spec) in specs.iter().enumerate() {
            index_by_name.insert(spec.name.clone(), idx);
        }
        Self {
            specs,
            index_by_name,
        }
    }

    /// True when no work-level inputs were declared.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    /// Number of declared work-level inputs.
    #[inline]
    pub fn len(&self) -> usize {
        self.specs.len()
    }

    /// Declared input specs in source order.
    #[inline]
    pub fn specs(&self) -> &[InputSpec] {
        &self.specs
    }

    /// Look up a declared [`InputSpec`] by name.
    #[inline]
    pub fn get(&self, name: &str) -> Option<&InputSpec> {
        self.index_by_name.get(name).map(|&idx| &self.specs[idx])
    }

    /// True when `name` is declared in this schema.
    #[inline]
    pub fn contains(&self, name: &str) -> bool {
        self.index_by_name.contains_key(name)
    }

    /// Validate and normalize an Animatix [`Value`] against `name`'s [`InputSpec`].
    pub fn validate_value(
        &self,
        name: &str,
        value: &Value,
        policy: OutOfBoundsPolicy,
    ) -> Result<Value, WorkInputValidationError> {
        let Some(spec) = self.get(name) else {
            return Err(WorkInputValidationError::UnknownName(name.to_string()));
        };
        validate_spec_value(spec, value, policy)
    }

    /// Validate and coerce a single `serde_json::Value` against `name`'s [`InputSpec`].
    pub fn validate_json_value(
        &self,
        name: &str,
        raw: &serde_json::Value,
        policy: OutOfBoundsPolicy,
    ) -> Result<Value, WorkInputValidationError> {
        let Some(spec) = self.get(name) else {
            return Err(WorkInputValidationError::UnknownName(name.to_string()));
        };
        let coerced = json_to_typed_value(spec, raw)?;
        validate_spec_value(spec, &coerced, policy)
    }

    /// Validate a JSON object against this schema.
    ///
    /// When `require_complete` is `true`, every declared input without an authored
    /// `default` must be present in `raw`.
    pub fn validate_json_map(
        &self,
        raw: &serde_json::Map<String, serde_json::Value>,
        policy: OutOfBoundsPolicy,
        require_complete: bool,
    ) -> Result<ValidatedWorkInputs, Vec<WorkInputValidationError>> {
        let mut errors = Vec::new();
        let mut overrides = BTreeMap::new();

        for (key, val) in raw {
            match self.validate_json_value(key, val, policy) {
                Ok(validated) => {
                    overrides.insert(key.clone(), validated);
                },
                Err(err) => errors.push(err),
            }
        }

        let mut effective = BTreeMap::new();
        for spec in &self.specs {
            if let Some(val) = overrides.get(&spec.name) {
                effective.insert(spec.name.clone(), val.clone());
            } else if let Some(default_val) = &spec.default {
                effective.insert(spec.name.clone(), default_val.clone());
            } else if require_complete {
                errors.push(WorkInputValidationError::MissingRequired {
                    name: spec.name.clone(),
                    expected: spec.ty,
                });
            }
        }

        if errors.is_empty() {
            Ok(ValidatedWorkInputs {
                overrides,
                effective,
            })
        } else {
            Err(errors)
        }
    }

    /// Coerce a single CSV cell `(name, text, quoted)` guided by `name`'s [`InputSpec`].
    ///
    /// An unquoted empty cell (`text.is_empty() && !quoted`) yields `Ok(None)` so
    /// optional columns fall back cleanly to the input's declared `default`.
    pub fn coerce_csv_cell(
        &self,
        name: &str,
        text: &str,
        quoted: bool,
        policy: OutOfBoundsPolicy,
    ) -> Result<Option<Value>, WorkInputValidationError> {
        let Some(spec) = self.get(name) else {
            return Err(WorkInputValidationError::UnknownName(name.to_string()));
        };
        if text.is_empty() && !quoted {
            return Ok(None);
        }
        let val = match spec.ty {
            WorkInputType::Str | WorkInputType::Enum => Value::Str(text.to_string()),
            WorkInputType::Color => {
                parse_color_string(text).map(Value::Color).ok_or_else(|| {
                    WorkInputValidationError::InvalidColor {
                        name: spec.name.clone(),
                        value: text.to_string(),
                    }
                })?
            },
            WorkInputType::Num => {
                let n =
                    text.trim().parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| {
                        WorkInputValidationError::TypeMismatch {
                            name: spec.name.clone(),
                            expected: spec.ty,
                            detail: format!("got non-numeric CSV cell {text:?}"),
                        }
                    })?;
                Value::Num(n)
            },
            WorkInputType::Int => {
                let i = text.trim().parse::<i64>().map_err(|_| {
                    WorkInputValidationError::TypeMismatch {
                        name: spec.name.clone(),
                        expected: spec.ty,
                        detail: format!("got non-integer CSV cell {text:?}"),
                    }
                })?;
                Value::Num(i as f64)
            },
            WorkInputType::Bool => match text.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Value::Bool(true),
                "false" | "0" | "no" => Value::Bool(false),
                _ => {
                    return Err(WorkInputValidationError::TypeMismatch {
                        name: spec.name.clone(),
                        expected: spec.ty,
                        detail: format!("got non-boolean CSV cell {text:?}"),
                    });
                },
            },
            WorkInputType::Vec2 => parse_vec_csv_cell(&spec.name, spec.ty, text, 2)
                .map(|v| Value::Vec2([v[0], v[1]]))?,
            WorkInputType::Vec3 => parse_vec_csv_cell(&spec.name, spec.ty, text, 3)
                .map(|v| Value::Vec3([v[0], v[1], v[2]]))?,
            WorkInputType::List => {
                let json: serde_json::Value = serde_json::from_str(text.trim()).map_err(|err| {
                    WorkInputValidationError::TypeMismatch {
                        name: spec.name.clone(),
                        expected: spec.ty,
                        detail: format!("expected JSON array in CSV cell, got {text:?} ({err})"),
                    }
                })?;
                json_to_typed_value(spec, &json)?
            },
            WorkInputType::Object => {
                let json: serde_json::Value = serde_json::from_str(text.trim()).map_err(|err| {
                    WorkInputValidationError::TypeMismatch {
                        name: spec.name.clone(),
                        expected: spec.ty,
                        detail: format!("expected JSON object in CSV cell, got {text:?} ({err})"),
                    }
                })?;
                json_to_typed_value(spec, &json)?
            },
        };
        validate_spec_value(spec, &val, policy).map(Some)
    }

    /// Validate an entire CSV row of `(column_name, text, quoted)` cells.
    pub fn validate_csv_row(
        &self,
        cells: &[(String, String, bool)],
        policy: OutOfBoundsPolicy,
        require_complete: bool,
    ) -> Result<ValidatedWorkInputs, Vec<WorkInputValidationError>> {
        let mut errors = Vec::new();
        let mut overrides = BTreeMap::new();

        for (col, text, quoted) in cells {
            match self.coerce_csv_cell(col, text, *quoted, policy) {
                Ok(Some(val)) => {
                    overrides.insert(col.clone(), val);
                },
                Ok(None) => {},
                Err(err) => errors.push(err),
            }
        }

        let mut effective = BTreeMap::new();
        for spec in &self.specs {
            if let Some(val) = overrides.get(&spec.name) {
                effective.insert(spec.name.clone(), val.clone());
            } else if let Some(default_val) = &spec.default {
                effective.insert(spec.name.clone(), default_val.clone());
            } else if require_complete {
                errors.push(WorkInputValidationError::MissingRequired {
                    name: spec.name.clone(),
                    expected: spec.ty,
                });
            }
        }

        if errors.is_empty() {
            Ok(ValidatedWorkInputs {
                overrides,
                effective,
            })
        } else {
            Err(errors)
        }
    }
}

pub(crate) fn validate_spec_value(
    spec: &InputSpec,
    value: &Value,
    policy: OutOfBoundsPolicy,
) -> Result<Value, WorkInputValidationError> {
    match spec.ty {
        WorkInputType::Num => {
            let Value::Num(mut n) = *value else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: "got a non-numeric value".to_string(),
                });
            };
            if !n.is_finite() {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: "number must be finite".to_string(),
                });
            }
            n = apply_numeric_bounds(&spec.name, n, spec.min, spec.max, policy)?;
            Ok(Value::Num(n))
        },
        WorkInputType::Int => {
            let Value::Num(mut n) = *value else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: "got a non-integer value".to_string(),
                });
            };
            if !n.is_finite() {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: "integer must be finite".to_string(),
                });
            }
            if n.fract() != 0.0 {
                match policy {
                    OutOfBoundsPolicy::Reject => {
                        return Err(WorkInputValidationError::TypeMismatch {
                            name: spec.name.clone(),
                            expected: spec.ty,
                            detail: format!("got fractional number {n}"),
                        });
                    },
                    OutOfBoundsPolicy::Clamp => {
                        n = n.round();
                    },
                }
            }
            const MAX_SAFE_INT: f64 = 9_007_199_254_740_992.0;
            if !(-MAX_SAFE_INT..=MAX_SAFE_INT).contains(&n) {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("integer {n} exceeds exact 53-bit integer precision"),
                });
            }
            n = apply_numeric_bounds(&spec.name, n, spec.min, spec.max, policy)?;
            Ok(Value::Num(n))
        },
        WorkInputType::Bool => match value {
            Value::Bool(b) => Ok(Value::Bool(*b)),
            _ => Err(WorkInputValidationError::TypeMismatch {
                name: spec.name.clone(),
                expected: spec.ty,
                detail: "got a non-boolean value".to_string(),
            }),
        },
        WorkInputType::Str => match value {
            Value::Str(s) => Ok(Value::Str(s.clone())),
            _ => Err(WorkInputValidationError::TypeMismatch {
                name: spec.name.clone(),
                expected: spec.ty,
                detail: "got a non-string value".to_string(),
            }),
        },
        WorkInputType::Enum => {
            let Value::Str(s) = value else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: "got a non-string value".to_string(),
                });
            };
            if !spec.options.iter().any(|opt| opt == s) {
                return Err(WorkInputValidationError::InvalidEnumOption {
                    name: spec.name.clone(),
                    value: s.clone(),
                    options: spec.options.clone(),
                });
            }
            Ok(Value::Str(s.clone()))
        },
        WorkInputType::Color => match value {
            Value::Color(rgba) if rgba.iter().all(|c| c.is_finite()) => {
                Ok(Value::Color(rgba.map(|c| c.clamp(0.0, 1.0))))
            },
            Value::Str(s) => parse_color_string(s).map(Value::Color).ok_or_else(|| {
                WorkInputValidationError::InvalidColor {
                    name: spec.name.clone(),
                    value: s.clone(),
                }
            }),
            _ => Err(WorkInputValidationError::TypeMismatch {
                name: spec.name.clone(),
                expected: spec.ty,
                detail: "expected a color literal or hex color string".to_string(),
            }),
        },
        WorkInputType::Vec2 => match value {
            Value::Vec2(v) if v.iter().all(|c| c.is_finite()) => Ok(Value::Vec2(*v)),
            Value::List(items) if items.len() == 2 => match (&items[0], &items[1]) {
                (Value::Num(x), Value::Num(y)) if x.is_finite() && y.is_finite() => {
                    Ok(Value::Vec2([*x, *y]))
                },
                _ => Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: "expected 2 finite numbers".to_string(),
                }),
            },
            _ => Err(WorkInputValidationError::TypeMismatch {
                name: spec.name.clone(),
                expected: spec.ty,
                detail: "expected a 2D vector (x, y)".to_string(),
            }),
        },
        WorkInputType::Vec3 => match value {
            Value::Vec3(v) if v.iter().all(|c| c.is_finite()) => Ok(Value::Vec3(*v)),
            Value::List(items) if items.len() == 3 => match (&items[0], &items[1], &items[2]) {
                (Value::Num(x), Value::Num(y), Value::Num(z))
                    if x.is_finite() && y.is_finite() && z.is_finite() =>
                {
                    Ok(Value::Vec3([*x, *y, *z]))
                },
                _ => Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: "expected 3 finite numbers".to_string(),
                }),
            },
            _ => Err(WorkInputValidationError::TypeMismatch {
                name: spec.name.clone(),
                expected: spec.ty,
                detail: "expected a 3D vector (x, y, z)".to_string(),
            }),
        },
        WorkInputType::List => match value {
            Value::List(items) if items.iter().all(value_is_data_safe) => {
                Ok(Value::List(Arc::clone(items)))
            },
            _ => Err(WorkInputValidationError::TypeMismatch {
                name: spec.name.clone(),
                expected: spec.ty,
                detail: "expected a list of finite data values".to_string(),
            }),
        },
        WorkInputType::Object => match value {
            Value::Object(tag, fields) if fields.values().all(value_is_data_safe) => {
                Ok(Value::Object(tag.clone(), Arc::clone(fields)))
            },
            _ => Err(WorkInputValidationError::TypeMismatch {
                name: spec.name.clone(),
                expected: spec.ty,
                detail: "expected a structured object of finite data values".to_string(),
            }),
        },
    }
}

fn apply_numeric_bounds(
    name: &str,
    mut value: f64,
    min: Option<f64>,
    max: Option<f64>,
    policy: OutOfBoundsPolicy,
) -> Result<f64, WorkInputValidationError> {
    let below = min.is_some_and(|lo| value < lo);
    let above = max.is_some_and(|hi| value > hi);
    if below || above {
        match policy {
            OutOfBoundsPolicy::Reject => {
                return Err(WorkInputValidationError::OutOfBounds {
                    name: name.to_string(),
                    value,
                    min,
                    max,
                });
            },
            OutOfBoundsPolicy::Clamp => {
                if let Some(lo) = min {
                    value = value.max(lo);
                }
                if let Some(hi) = max {
                    value = value.min(hi);
                }
            },
        }
    }
    Ok(value)
}

fn parse_vec_csv_cell(
    name: &str,
    expected: WorkInputType,
    raw: &str,
    arity: usize,
) -> Result<Vec<f64>, WorkInputValidationError> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .or_else(|| trimmed.strip_prefix('(').and_then(|s| s.strip_suffix(')')))
        .ok_or_else(|| WorkInputValidationError::TypeMismatch {
            name: name.to_string(),
            expected,
            detail: format!("expected `(...)` or `[...]` of length {arity}, got {raw:?}"),
        })?;
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.len() != arity {
        return Err(WorkInputValidationError::TypeMismatch {
            name: name.to_string(),
            expected,
            detail: format!("expected {arity} coordinates, got {}", parts.len()),
        });
    }
    let mut coords = Vec::with_capacity(arity);
    for p in parts {
        let v = p.trim().parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| {
            WorkInputValidationError::TypeMismatch {
                name: name.to_string(),
                expected,
                detail: format!("non-numeric coordinate {p:?} in {raw:?}"),
            }
        })?;
        coords.push(v);
    }
    Ok(coords)
}

/// Parse a hex color (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`) or built-in named color into `[f64; 4]`.
pub fn parse_color_string(raw: &str) -> Option<[f64; 4]> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        if !hex.is_ascii() {
            return None;
        }
        let bytes = match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                [r * 17, g * 17, b * 17, 255]
            },
            4 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                let a = u8::from_str_radix(&hex[3..4], 16).ok()?;
                [r * 17, g * 17, b * 17, a * 17]
            },
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                [r, g, b, 255]
            },
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                [r, g, b, a]
            },
            _ => return None,
        };
        return Some(bytes.map(|b| f64::from(b) / 255.0));
    }
    animatix_syntax::typing::named_color_rgba(trimmed)
}

fn json_to_typed_value(
    spec: &InputSpec,
    raw: &serde_json::Value,
) -> Result<Value, WorkInputValidationError> {
    match spec.ty {
        WorkInputType::Num => {
            let Some(n) = raw.as_f64().filter(|n| n.is_finite()) else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("got JSON {raw}"),
                });
            };
            Ok(Value::Num(n))
        },
        WorkInputType::Int => {
            const MAX_SAFE_I64: i64 = 9_007_199_254_740_992;
            let serde_json::Value::Number(num) = raw else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("got JSON {raw}"),
                });
            };
            if let Some(i) = num.as_i64() {
                if !(-MAX_SAFE_I64..=MAX_SAFE_I64).contains(&i) {
                    return Err(WorkInputValidationError::TypeMismatch {
                        name: spec.name.clone(),
                        expected: spec.ty,
                        detail: format!(
                            "integer {i} exceeds exact 53-bit range [-9007199254740992, 9007199254740992]"
                        ),
                    });
                }
                return Ok(Value::Num(i as f64));
            }
            if let Some(u) = num.as_u64() {
                if u > MAX_SAFE_I64 as u64 {
                    return Err(WorkInputValidationError::TypeMismatch {
                        name: spec.name.clone(),
                        expected: spec.ty,
                        detail: format!(
                            "integer {u} exceeds exact 53-bit range [-9007199254740992, 9007199254740992]"
                        ),
                    });
                }
                return Ok(Value::Num(u as f64));
            }
            let Some(n) = num.as_f64().filter(|n| n.is_finite()) else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("got JSON {raw}"),
                });
            };
            Ok(Value::Num(n))
        },
        WorkInputType::Bool => {
            raw.as_bool()
                .map(Value::Bool)
                .ok_or_else(|| WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("got JSON {raw}"),
                })
        },
        WorkInputType::Str | WorkInputType::Enum => raw
            .as_str()
            .map(|s| Value::Str(s.to_string()))
            .ok_or_else(|| WorkInputValidationError::TypeMismatch {
                name: spec.name.clone(),
                expected: spec.ty,
                detail: format!("got JSON {raw}"),
            }),
        WorkInputType::Color => match raw {
            serde_json::Value::String(s) => {
                parse_color_string(s).map(Value::Color).ok_or_else(|| {
                    WorkInputValidationError::InvalidColor {
                        name: spec.name.clone(),
                        value: s.clone(),
                    }
                })
            },
            serde_json::Value::Array(arr) if (arr.len() == 3 || arr.len() == 4) => {
                let mut rgba = [1.0_f64; 4];
                for (i, item) in arr.iter().enumerate() {
                    rgba[i] = item.as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
                        WorkInputValidationError::TypeMismatch {
                            name: spec.name.clone(),
                            expected: spec.ty,
                            detail: format!("non-numeric color channel in {raw}"),
                        }
                    })?;
                }
                Ok(Value::Color(rgba))
            },
            _ => Err(WorkInputValidationError::TypeMismatch {
                name: spec.name.clone(),
                expected: spec.ty,
                detail: format!("expected hex string or [r,g,b(,a)], got {raw}"),
            }),
        },
        WorkInputType::Vec2 => {
            let serde_json::Value::Array(arr) = raw else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("expected 2-element array, got {raw}"),
                });
            };
            if arr.len() != 2 {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("expected 2 elements, got {}", arr.len()),
                });
            }
            let x = arr[0].as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
                WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("invalid x coordinate in {raw}"),
                }
            })?;
            let y = arr[1].as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
                WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("invalid y coordinate in {raw}"),
                }
            })?;
            Ok(Value::Vec2([x, y]))
        },
        WorkInputType::Vec3 => {
            let serde_json::Value::Array(arr) = raw else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("expected 3-element array, got {raw}"),
                });
            };
            if arr.len() != 3 {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("expected 3 elements, got {}", arr.len()),
                });
            }
            let mut v = [0.0; 3];
            for (i, item) in arr.iter().enumerate() {
                v[i] = item.as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
                    WorkInputValidationError::TypeMismatch {
                        name: spec.name.clone(),
                        expected: spec.ty,
                        detail: format!("invalid coordinate in {raw}"),
                    }
                })?;
            }
            Ok(Value::Vec3(v))
        },
        WorkInputType::List => {
            let serde_json::Value::Array(items) = raw else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("expected JSON array, got {raw}"),
                });
            };
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_untyped_value(item).map_err(|detail| {
                    WorkInputValidationError::TypeMismatch {
                        name: spec.name.clone(),
                        expected: spec.ty,
                        detail,
                    }
                })?);
            }
            Ok(Value::List(out.into()))
        },
        WorkInputType::Object => {
            let serde_json::Value::Object(map) = raw else {
                return Err(WorkInputValidationError::TypeMismatch {
                    name: spec.name.clone(),
                    expected: spec.ty,
                    detail: format!("expected JSON object, got {raw}"),
                });
            };
            let mut fields = HashMap::with_capacity(map.len());
            for (k, v) in map {
                fields.insert(
                    k.clone(),
                    json_to_untyped_value(v).map_err(|detail| {
                        WorkInputValidationError::TypeMismatch {
                            name: spec.name.clone(),
                            expected: spec.ty,
                            detail,
                        }
                    })?,
                );
            }
            Ok(Value::Object("Object".to_string(), Arc::new(fields)))
        },
    }
}

/// Convert an arbitrary data-only JSON value into an Animatix [`Value`].
pub fn json_to_untyped_value(raw: &serde_json::Value) -> Result<Value, String> {
    match raw {
        serde_json::Value::Null => Ok(Value::Null),
        serde_json::Value::Bool(b) => Ok(Value::Bool(*b)),
        serde_json::Value::Number(n) => n
            .as_f64()
            .filter(|v| v.is_finite())
            .map(Value::Num)
            .ok_or_else(|| format!("non-finite number {n}")),
        serde_json::Value::String(s) => Ok(Value::Str(s.clone())),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_untyped_value(item)?);
            }
            Ok(Value::List(out.into()))
        },
        serde_json::Value::Object(map) => {
            let mut fields = HashMap::with_capacity(map.len());
            for (k, v) in map {
                fields.insert(k.clone(), json_to_untyped_value(v)?);
            }
            Ok(Value::Object("Object".to_string(), Arc::new(fields)))
        },
    }
}

/// Serialize a data-safe Animatix [`Value`] into [`serde_json::Value`].
pub fn value_to_json(value: &Value) -> Option<serde_json::Value> {
    match value {
        Value::Null => Some(serde_json::Value::Null),
        Value::Bool(b) => Some(serde_json::Value::Bool(*b)),
        Value::Num(n) => {
            if !n.is_finite() {
                return None;
            }
            const MAX_SAFE_F64: f64 = 9_007_199_254_740_992.0;
            if n.fract() == 0.0 && (-MAX_SAFE_F64..=MAX_SAFE_F64).contains(n) {
                Some(serde_json::Value::Number((*n as i64).into()))
            } else {
                serde_json::Number::from_f64(*n).map(serde_json::Value::Number)
            }
        },
        Value::Str(s) => Some(serde_json::Value::String(s.clone())),
        Value::Vec2([x, y]) => Some(serde_json::json!([x, y])),
        Value::Vec3([x, y, z]) => Some(serde_json::json!([x, y, z])),
        Value::Vec4([x, y, z, w]) => Some(serde_json::json!([x, y, z, w])),
        Value::Color([r, g, b, a]) => {
            let to_u8 = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            let (rb, gb, bb, ab) = (to_u8(*r), to_u8(*g), to_u8(*b), to_u8(*a));
            if ab == 255 {
                Some(serde_json::Value::String(format!("#{rb:02x}{gb:02x}{bb:02x}")))
            } else {
                Some(serde_json::Value::String(format!("#{rb:02x}{gb:02x}{bb:02x}{ab:02x}")))
            }
        },
        Value::List(items) => {
            let mut arr = Vec::with_capacity(items.len());
            for item in items.iter() {
                arr.push(value_to_json(item)?);
            }
            Some(serde_json::Value::Array(arr))
        },
        Value::Object(_, fields) => {
            let mut sorted: Vec<(&String, &Value)> = fields.iter().collect();
            sorted.sort_by_key(|(a, _)| *a);
            let mut obj = serde_json::Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                obj.insert(k.clone(), value_to_json(v)?);
            }
            Some(serde_json::Value::Object(obj))
        },
        _ => None,
    }
}

fn value_is_data_safe(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(_) | Value::Str(_) => true,
        Value::Num(n) => n.is_finite(),
        Value::Vec2(v) => v.iter().all(|c| c.is_finite()),
        Value::Vec3(v) => v.iter().all(|c| c.is_finite()),
        Value::Vec4(v) | Value::Color(v) => v.iter().all(|c| c.is_finite()),
        Value::List(items) => items.iter().all(value_is_data_safe),
        Value::Object(_, fields) => fields.values().all(value_is_data_safe),
        _ => false,
    }
}

/// Deterministic content hash for any runtime/work input [`Value`] variant.
pub(crate) fn hash_runtime_value(value: &Value, hasher: &mut impl Hasher) {
    match value {
        Value::Null => 0u8.hash(hasher),
        Value::Num(n) => {
            1u8.hash(hasher);
            n.to_bits().hash(hasher);
        },
        Value::Str(s) => {
            2u8.hash(hasher);
            s.hash(hasher);
        },
        Value::Bool(b) => {
            3u8.hash(hasher);
            b.hash(hasher);
        },
        Value::Vec2(v) => {
            4u8.hash(hasher);
            for c in v {
                c.to_bits().hash(hasher);
            }
        },
        Value::Vec3(v) => {
            5u8.hash(hasher);
            for c in v {
                c.to_bits().hash(hasher);
            }
        },
        Value::Vec4(v) => {
            6u8.hash(hasher);
            for c in v {
                c.to_bits().hash(hasher);
            }
        },
        Value::Color(v) => {
            7u8.hash(hasher);
            for c in v {
                c.to_bits().hash(hasher);
            }
        },
        Value::List(items) => {
            8u8.hash(hasher);
            items.len().hash(hasher);
            for item in items.iter() {
                hash_runtime_value(item, hasher);
            }
        },
        Value::Object(tag, fields) => {
            9u8.hash(hasher);
            tag.hash(hasher);
            let mut sorted: Vec<(&String, &Value)> = fields.iter().collect();
            sorted.sort_by_key(|(a, _)| *a);
            sorted.len().hash(hasher);
            for (k, v) in sorted {
                k.hash(hasher);
                hash_runtime_value(v, hasher);
            }
        },
        _ => 255u8.hash(hasher),
    }
}
