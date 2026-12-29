//! Typed declaration parser for `config { inputs: { ... } }` and
//! numeric-bounded `config { runtime_inputs: { ... } }`.

use std::collections::BTreeSet;

use crate::ast::{CallArgument, Expr, UnaryOp};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::typing::Type;

/// Declared parameter type in `config { inputs: { ... } }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum WorkInputType {
    /// Finite 64-bit floating-point number (`num`).
    Num,
    /// Exact integer within finite `i64` / integral `f64` range (`int`).
    Int,
    /// Boolean flag (`bool`).
    Bool,
    /// UTF-8 string (`str`).
    Str,
    /// RGBA color value (`color`, e.g. `#38bdf8` or `"#38bdf8"`).
    Color,
    /// Closed string enumeration (`enum` with `options: {"a", "b"}`).
    Enum,
    /// 2D numeric vector (`vec2`, e.g. `(x, y)` or `[x, y]`).
    Vec2,
    /// 3D numeric vector (`vec3`, e.g. `(x, y, z)` or `[x, y, z]`).
    Vec3,
    /// Ordered list of values (`list`, e.g. `{1, 2}` or JSON `[1, 2]`).
    List,
    /// Key-value structured object (`object`, e.g. `Object { k: "v" }` or JSON `{"k": "v"}`).
    Object,
}

impl WorkInputType {
    /// Canonical DSL type keyword.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Num => "num",
            Self::Int => "int",
            Self::Bool => "bool",
            Self::Str => "str",
            Self::Color => "color",
            Self::Enum => "enum",
            Self::Vec2 => "vec2",
            Self::Vec3 => "vec3",
            Self::List => "list",
            Self::Object => "object",
        }
    }

    /// Resolve a canonical DSL type keyword into [`WorkInputType`].
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "num" | "Num" => Some(Self::Num),
            "int" | "Int" => Some(Self::Int),
            "bool" | "Bool" => Some(Self::Bool),
            "str" | "Str" => Some(Self::Str),
            "color" | "Color" => Some(Self::Color),
            "enum" | "Enum" => Some(Self::Enum),
            "vec2" | "Vec2" => Some(Self::Vec2),
            "vec3" | "Vec3" => Some(Self::Vec3),
            "list" | "List" => Some(Self::List),
            "object" | "Object" => Some(Self::Object),
            _ => None,
        }
    }

    /// Corresponding static expression type used by [`crate::symbol_table`] and [`crate::typecheck`].
    pub fn to_static_type(self) -> Type {
        match self {
            Self::Num | Self::Int => Type::Num,
            Self::Bool => Type::Bool,
            Self::Str | Self::Enum => Type::Str,
            Self::Color => Type::Color,
            Self::Vec2 => Type::Vec2,
            Self::Vec3 => Type::Vec3,
            Self::List => Type::List(Box::new(Type::Any)),
            Self::Object => Type::Any,
        }
    }
}

/// Parsed AST-level declaration of a single work or runtime input.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedWorkInputDecl {
    /// Parameter identifier exposed in the Animatix environment.
    pub name: String,
    /// Declared or inferred value type.
    pub ty: WorkInputType,
    /// Optional authored default expression.
    pub default_expr: Option<Expr>,
    /// Optional inclusive numeric lower bound (`num` / `int`).
    pub min: Option<f64>,
    /// Optional inclusive numeric upper bound (`num` / `int`).
    pub max: Option<f64>,
    /// Allowed variants when `ty == WorkInputType::Enum`.
    pub options: Vec<String>,
    /// Optional human-readable description for CLI/GUI/Web tooling.
    pub description: Option<String>,
}

impl ParsedWorkInputDecl {
    /// Static expression type for this input, preserving declared enum variants.
    pub fn static_type(&self) -> Type {
        if self.ty == WorkInputType::Enum && !self.options.is_empty() {
            Type::Enum(self.options.clone())
        } else {
            self.ty.to_static_type()
        }
    }
}

/// Check whether `name` is an ASCII identifier `[A-Za-z_][A-Za-z0-9_]*`.
pub fn is_valid_work_input_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {},
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Parse a `config { inputs: { ... } }` or `config { runtime_inputs: { ... } }` brace-list.
///
/// When `allow_non_numeric` is `false` (`runtime_inputs`), non-`num` types are
/// rejected with [`DiagnosticCode::InvalidConfigValue`].
pub fn parse_work_input_decls(
    value: &Expr,
    allow_non_numeric: bool,
    key_name: &'static str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<ParsedWorkInputDecl> {
    let Expr::List(items) = value else {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!(
                    "Config key '{key_name}' expects a brace-list of input declarations, e.g. {{\"phase\", gain(min: 0, max: 2)}}."
                ),
            )
            .with_subject(key_name),
        );
        return Vec::new();
    };

    let mut seen_names = BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());

    for item in items {
        let (raw_name, call_args): (&str, Option<&[CallArgument]>) = match item {
            Expr::Str(name) | Expr::Ident(name) => (name.as_str(), None),
            Expr::Call(callee, args) => match callee.as_ref() {
                Expr::Ident(name) | Expr::Str(name) => (name.as_str(), Some(args.as_slice())),
                _ => {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Config key '{key_name}' expects identifiers, quoted strings, or `name(...)` specs, got {item:?}."
                            ),
                        )
                        .with_subject(key_name),
                    );
                    continue;
                },
            },
            _ => {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Config key '{key_name}' expects quoted strings, bare identifiers, or `name(...)` specs, got {item:?}."
                        ),
                    )
                    .with_subject(key_name),
                );
                continue;
            },
        };

        if !is_valid_work_input_identifier(raw_name) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!("Config key '{key_name}' contains invalid variable name '{raw_name}'."),
                )
                .with_subject(raw_name),
            );
            continue;
        }
        if matches!(raw_name, "t" | "scene_width" | "scene_height") {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!("'{raw_name}' is a built-in frame variable and cannot be declared in '{key_name}'."),
                )
                .with_subject(raw_name),
            );
            continue;
        }
        if !seen_names.insert(raw_name.to_string()) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!("Config key '{key_name}' repeats '{raw_name}'."),
                )
                .with_subject(raw_name),
            );
            continue;
        }

        let Some(args) = call_args else {
            out.push(ParsedWorkInputDecl {
                name: raw_name.to_string(),
                ty: WorkInputType::Num,
                default_expr: None,
                min: None,
                max: None,
                options: Vec::new(),
                description: None,
            });
            continue;
        };

        if let Some(decl) =
            parse_input_call_spec(raw_name, args, allow_non_numeric, key_name, diagnostics)
        {
            out.push(decl);
        }
    }

    out
}

fn parse_input_call_spec(
    name: &str,
    args: &[CallArgument],
    allow_non_numeric: bool,
    key_name: &'static str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ParsedWorkInputDecl> {
    let mut seen_keys = BTreeSet::new();
    let mut explicit_ty: Option<WorkInputType> = None;
    let mut default_expr: Option<Expr> = None;
    let mut min_val: Option<f64> = None;
    let mut max_val: Option<f64> = None;
    let mut options: Option<Vec<String>> = None;
    let mut description: Option<String> = None;
    let mut ok = true;

    for arg in args {
        let Some(arg_name) = arg.name.as_deref() else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Input '{name}' in '{key_name}' requires named arguments (`type`, `default`, `min`, `max`, `options`, `description`)."
                    ),
                )
                .with_subject(name),
            );
            ok = false;
            continue;
        };
        if !seen_keys.insert(arg_name.to_string()) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!("Input '{name}' in '{key_name}' repeats argument '{arg_name}'."),
                )
                .with_subject(name),
            );
            ok = false;
            continue;
        }
        match arg_name {
            "type" => {
                let raw_ty = match &arg.value {
                    Expr::Ident(s) | Expr::Str(s) => Some(s.as_str()),
                    _ => None,
                };
                match raw_ty.and_then(WorkInputType::from_name) {
                    Some(ty) => explicit_ty = Some(ty),
                    None => {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::InvalidConfigValue,
                                DiagnosticPhase::Build,
                                format!(
                                    "Input '{name}' in '{key_name}' specifies unknown type {:?}; expected one of num, int, bool, str, color, enum, vec2, vec3, list, object.",
                                    arg.value
                                ),
                            )
                            .with_subject(name),
                        );
                        ok = false;
                    },
                }
            },
            "default" => {
                default_expr = Some(arg.value.clone());
            },
            "min" => match eval_signed_finite_number(&arg.value) {
                Some(n) => min_val = Some(n),
                None => {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Input '{name}' in '{key_name}' expects a finite number for `min`, got {:?}.",
                                arg.value
                            ),
                        )
                        .with_subject(name),
                    );
                    ok = false;
                },
            },
            "max" => match eval_signed_finite_number(&arg.value) {
                Some(n) => max_val = Some(n),
                None => {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Input '{name}' in '{key_name}' expects a finite number for `max`, got {:?}.",
                                arg.value
                            ),
                        )
                        .with_subject(name),
                    );
                    ok = false;
                },
            },
            "options" => match parse_enum_options(name, key_name, &arg.value, diagnostics) {
                Some(opts) => options = Some(opts),
                None => ok = false,
            },
            "description" => match &arg.value {
                Expr::Str(s) => description = Some(s.clone()),
                other => {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidConfigValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Input '{name}' in '{key_name}' expects a quoted string for `description`, got {other:?}."
                            ),
                        )
                        .with_subject(name),
                    );
                    ok = false;
                },
            },
            other => {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Input '{name}' in '{key_name}' has unknown attribute '{other}'; expected `type`, `default`, `min`, `max`, `options`, or `description`."
                        ),
                    )
                    .with_subject(name),
                );
                ok = false;
            },
        }
    }

    if !ok {
        return None;
    }

    finalize_input_call_spec(
        name,
        explicit_ty,
        default_expr,
        min_val,
        max_val,
        options,
        description,
        allow_non_numeric,
        key_name,
        diagnostics,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_input_call_spec(
    name: &str,
    explicit_ty: Option<WorkInputType>,
    default_expr: Option<Expr>,
    min_val: Option<f64>,
    max_val: Option<f64>,
    options: Option<Vec<String>>,
    description: Option<String>,
    allow_non_numeric: bool,
    key_name: &'static str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ParsedWorkInputDecl> {
    let ty = explicit_ty.unwrap_or_else(|| {
        if options.is_some() {
            WorkInputType::Enum
        } else if let Some(expr) = &default_expr {
            infer_input_type_from_default(expr)
        } else {
            WorkInputType::Num
        }
    });

    if !allow_non_numeric && ty != WorkInputType::Num {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!(
                    "Config key '{key_name}' only accepts numeric (`num`) hot inputs, but '{name}' has type '{}'; declare it in `config {{ inputs: {{ ... }} }}` instead.",
                    ty.as_str()
                ),
            )
            .with_subject(name),
        );
        return None;
    }

    if (min_val.is_some() || max_val.is_some())
        && !matches!(ty, WorkInputType::Num | WorkInputType::Int)
    {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!(
                    "Input '{name}' of type '{}' cannot declare `min`/`max` numeric bounds.",
                    ty.as_str()
                ),
            )
            .with_subject(name),
        );
        return None;
    }
    if ty == WorkInputType::Int {
        for (bound_label, bound) in [("min", min_val), ("max", max_val)] {
            if let Some(v) = bound
                && v.fract() != 0.0
            {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Integer input '{name}' requires an integer `{bound_label}` bound, got {v}."
                        ),
                    )
                    .with_subject(name),
                );
                return None;
            }
        }
    }
    if let (Some(lo), Some(hi)) = (min_val, max_val)
        && lo > hi
    {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!("Input '{name}' has `min` ({lo}) greater than `max` ({hi})."),
            )
            .with_subject(name),
        );
        return None;
    }

    let resolved_options = match (ty, options) {
        (WorkInputType::Enum, Some(opts)) => opts,
        (WorkInputType::Enum, None) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Enum input '{name}' must specify non-empty `options: {{\"a\", \"b\"}}`."
                    ),
                )
                .with_subject(name),
            );
            return None;
        },
        (_, Some(_)) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Input '{name}' of type '{}' cannot specify `options`; use `type: enum`.",
                        ty.as_str()
                    ),
                )
                .with_subject(name),
            );
            return None;
        },
        (_, None) => Vec::new(),
    };

    Some(ParsedWorkInputDecl {
        name: name.to_string(),
        ty,
        default_expr,
        min: min_val,
        max: max_val,
        options: resolved_options,
        description,
    })
}

fn eval_signed_finite_number(expr: &Expr) -> Option<f64> {
    match expr {
        Expr::Num(n) if n.is_finite() => Some(*n),
        Expr::Unary(UnaryOp::Neg, inner) => eval_signed_finite_number(inner).map(|n| -n),
        _ => None,
    }
}

fn parse_enum_options(
    name: &str,
    key_name: &'static str,
    expr: &Expr,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Vec<String>> {
    let Expr::List(items) = expr else {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!(
                    "Input '{name}' in '{key_name}' expects a brace-list of strings for `options`, e.g. {{\"fast\", \"slow\"}}."
                ),
            )
            .with_subject(name),
        );
        return None;
    };
    if items.is_empty() {
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidConfigValue,
                DiagnosticPhase::Build,
                format!("Enum input '{name}' in '{key_name}' must declare at least one option."),
            )
            .with_subject(name),
        );
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(opt) = (match item {
            Expr::Str(s) | Expr::Ident(s) => Some(s.as_str()),
            _ => None,
        }) else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Enum input '{name}' in '{key_name}' expects string or identifier options, got {item:?}."
                    ),
                )
                .with_subject(name),
            );
            return None;
        };
        if opt.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!("Enum input '{name}' in '{key_name}' cannot contain an empty option."),
                )
                .with_subject(name),
            );
            return None;
        }
        if !seen.insert(opt.to_string()) {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!("Enum input '{name}' in '{key_name}' repeats option '{opt}'."),
                )
                .with_subject(name),
            );
            return None;
        }
        out.push(opt.to_string());
    }
    Some(out)
}

fn infer_input_type_from_default(expr: &Expr) -> WorkInputType {
    match expr {
        Expr::Bool(_) => WorkInputType::Bool,
        Expr::Str(_) => WorkInputType::Str,
        Expr::Color(_) => WorkInputType::Color,
        Expr::Tuple(items) if items.len() == 2 => WorkInputType::Vec2,
        Expr::Tuple(items) if items.len() == 3 => WorkInputType::Vec3,
        Expr::List(_) => WorkInputType::List,
        Expr::Construct(..) => WorkInputType::Object,
        _ => WorkInputType::Num,
    }
}
