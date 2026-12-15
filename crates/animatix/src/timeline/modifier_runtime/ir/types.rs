use std::collections::HashMap;
use std::fmt;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::ast::{BinaryOp, LoopPattern, UnaryOp};
use crate::timeline::Value;

/// Built-in mathematical and utility functions available in modifier expressions.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum BuiltinFn {
    /// Sine function.
    Sin,
    /// Cosine function.
    Cos,
    /// Linear interpolation between two values.
    Lerp,
    /// String formatting function.
    Format,
    /// Tangent function.
    Tan,
    /// Square root.
    Sqrt,
    /// Exponential function.
    Exp,
    /// Logarithm.
    Log,
    /// Two-argument arctangent.
    Atan2,
    /// Clamp a value between bounds.
    Clamp,
    /// Absolute value.
    Abs,
    /// Minimum of values.
    Min,
    /// Maximum of values.
    Max,
    /// Floor function.
    Floor,
    /// Ceiling function.
    Ceil,
    /// Convert degrees to radians.
    Deg,
    /// Convert radians to degrees.
    Rad,
    /// Swap two elements in a list (returns new list).
    ListSwap,
    /// Set an element in a list (returns new list).
    ListSet,
    /// Signum function.
    Signum,
    /// Fractional part function.
    Fract,
    /// Euclidean distance between two points.
    Hypot,
    /// Exponentiation.
    Pow,
    /// Floating-point remainder.
    Rem,
    /// Step function (`x < edge ? 0 : 1`).
    Step,
    /// Round to nearest integer.
    Round,
    /// Factorial of a non-negative integer.
    Factorial,
    /// Sum of a list of numbers.
    SumList,
    /// Sample a piecewise-linear curve at time t.
    CurveAt,
    /// Analytically smooth a curve with exponential filter kernel tau.
    CurveSmooth,
    /// Seeded deterministic pseudo-random float in [0, 1).
    SeededRand,
    /// Arctangent function.
    Atan,
    /// Seeded 1D value noise in [-1, 1].
    SeededNoise,
}

/// A compiled expression in the modifier IR.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum CompiledExpr {
    /// A constant value.
    Const(Value),
    /// Load a value from the environment by name.
    LoadEnv(String),
    /// Read a field from a runtime object.
    Field(Box<CompiledExpr>, String),
    /// Construct a vector of expressions (from paren tuples): coerces 2-4
    /// numeric elements to Vec2/3/4.
    MakeVec(Vec<CompiledExpr>),
    /// Construct a value list (from brace literals): elements are preserved
    /// as-is, mirroring the tree-walker's `Value::List`.
    MakeList(Vec<CompiledExpr>),
    /// Unary operation.
    Unary(UnaryOp, Box<CompiledExpr>),
    /// Binary operation.
    Binary(Box<CompiledExpr>, BinaryOp, Box<CompiledExpr>),
    /// Ternary conditional selection.
    Select(Box<CompiledExpr>, Box<CompiledExpr>, Box<CompiledExpr>),
    /// Call a built-in function.
    CallBuiltin(BuiltinFn, Vec<CompiledExpr>),
    /// Call a named function with positional and named arguments.
    CallNamed(String, Vec<(Option<String>, CompiledExpr)>),
    /// Call a method on an evaluated receiver with named arguments preserved.
    CallMember(Box<CompiledExpr>, String, Vec<(Option<String>, CompiledExpr)>),
    /// Call a value returned by another expression.
    CallValue(Box<CompiledExpr>, Vec<(Option<String>, CompiledExpr)>),
    /// Build an inert plan from source statements at evaluation time.
    Timeline(crate::ast::PlanBody),
    /// Build a sequential plan from source statements at evaluation time.
    SequencePlan(crate::ast::PlanBody),
    /// Build a staggered plan from source statements at evaluation time.
    StaggerPlan(Vec<crate::ast::Modifier>, crate::ast::PlanBody),
    /// Index into a collection.
    Index(Box<CompiledExpr>, Box<CompiledExpr>),
    /// Create a closure value (parameter names, compiled body expression).
    /// The environment is captured at evaluation time.
    Closure(Vec<String>, Box<CompiledExpr>),
    /// A property-slot reference (`&label.prop`). Evaluates to
    /// `Value::PropRef` for query functions (`is_animating`).
    PropRef {
        /// The actor label owning the property.
        label: String,
        /// The property name.
        prop: String,
    },
    /// Block-bodied closure body: sequential `let` bindings and a tail
    /// expression, evaluated with lexical shadowing in a restored-after scope.
    LetChain(Vec<(String, CompiledExpr)>, Box<CompiledExpr>),
    /// Construct an object value (type name, compiled field expressions).
    Construct(String, Vec<(String, CompiledExpr)>),
    /// Lazily resolve an actor anchor point from the frame environment.
    /// `{actor}.{anchor}` → reads `{actor}.at` + `{actor}.size` from env.
    AnchorLookup {
        /// Actor label whose anchor point to resolve.
        actor: String,
        /// Which anchor point (top, right, center, etc.).
        anchor: crate::timeline::ActorPoint,
    },
    /// Read a slot in a scene-bound modifier plan, falling back to the frame binding.
    #[doc(hidden)]
    #[cfg_attr(feature = "serde", serde(skip))]
    ModifierLocal(usize, String),
}

impl CompiledExpr {
    /// Collect every property-slot reference (`&label.prop`) reachable from
    /// this expression, as `(label, prop)` pairs.
    pub fn collect_prop_refs(&self, out: &mut Vec<(String, String)>) {
        match self {
            CompiledExpr::Const(_) | CompiledExpr::LoadEnv(_) | CompiledExpr::ModifierLocal(..) => {
            },
            CompiledExpr::Field(base, _) => base.collect_prop_refs(out),
            CompiledExpr::PropRef { label, prop } => out.push((label.clone(), prop.clone())),
            CompiledExpr::MakeList(items) => {
                for item in items {
                    item.collect_prop_refs(out);
                }
            },
            CompiledExpr::MakeVec(items) => {
                for item in items {
                    item.collect_prop_refs(out);
                }
            },
            CompiledExpr::Unary(_, expr) => expr.collect_prop_refs(out),
            CompiledExpr::Binary(left, _, right) => {
                left.collect_prop_refs(out);
                right.collect_prop_refs(out);
            },
            CompiledExpr::Select(cond, then_expr, else_expr) => {
                cond.collect_prop_refs(out);
                then_expr.collect_prop_refs(out);
                else_expr.collect_prop_refs(out);
            },
            CompiledExpr::CallBuiltin(_, args) => {
                for arg in args {
                    arg.collect_prop_refs(out);
                }
            },
            CompiledExpr::CallNamed(_, args) => {
                for (_, arg) in args {
                    arg.collect_prop_refs(out);
                }
            },
            CompiledExpr::CallMember(receiver, _, args) => {
                receiver.collect_prop_refs(out);
                for (_, arg) in args {
                    arg.collect_prop_refs(out);
                }
            },
            CompiledExpr::CallValue(callee, args) => {
                callee.collect_prop_refs(out);
                for (_, arg) in args {
                    arg.collect_prop_refs(out);
                }
            },
            CompiledExpr::Timeline(_)
            | CompiledExpr::SequencePlan(_)
            | CompiledExpr::StaggerPlan(..) => {},
            CompiledExpr::Index(base, index) => {
                base.collect_prop_refs(out);
                index.collect_prop_refs(out);
            },
            CompiledExpr::Construct(_, fields) => {
                for (_, field) in fields {
                    field.collect_prop_refs(out);
                }
            },
            CompiledExpr::AnchorLookup { .. } => {},
            CompiledExpr::Closure(_, body) => body.collect_prop_refs(out),
            CompiledExpr::LetChain(bindings, tail) => {
                for (_, value) in bindings {
                    value.collect_prop_refs(out);
                }
                tail.collect_prop_refs(out);
            },
        }
    }

    /// Returns `true` if this compiled expression references the given identifier.
    pub fn references_ident(&self, name: &str) -> bool {
        match self {
            CompiledExpr::LoadEnv(id) | CompiledExpr::ModifierLocal(_, id) => id == name,
            CompiledExpr::Field(base, _) => base.references_ident(name),
            CompiledExpr::MakeVec(items) => items.iter().any(|item| item.references_ident(name)),
            CompiledExpr::MakeList(items) => items.iter().any(|item| item.references_ident(name)),
            CompiledExpr::Unary(_, expr) => expr.references_ident(name),
            CompiledExpr::Binary(left, _, right) => {
                left.references_ident(name) || right.references_ident(name)
            },
            CompiledExpr::Select(cond, then_expr, else_expr) => {
                cond.references_ident(name)
                    || then_expr.references_ident(name)
                    || else_expr.references_ident(name)
            },
            CompiledExpr::CallBuiltin(_, args) => args.iter().any(|arg| arg.references_ident(name)),
            CompiledExpr::CallNamed(callee, args) => {
                callee == name || args.iter().any(|(_, arg)| arg.references_ident(name))
            },
            CompiledExpr::CallMember(receiver, _, args) => {
                receiver.references_ident(name)
                    || args.iter().any(|(_, arg)| arg.references_ident(name))
            },
            CompiledExpr::CallValue(callee, args) => {
                callee.references_ident(name)
                    || args.iter().any(|(_, arg)| arg.references_ident(name))
            },
            CompiledExpr::Index(container, index) => {
                container.references_ident(name) || index.references_ident(name)
            },
            CompiledExpr::Closure(_, body) => body.references_ident(name),
            CompiledExpr::PropRef { label, .. } => label == name,
            CompiledExpr::LetChain(bindings, tail) => {
                bindings.iter().any(|(_, expr)| expr.references_ident(name))
                    || tail.references_ident(name)
            },
            CompiledExpr::Construct(_, fields) => {
                fields.iter().any(|(_, value)| value.references_ident(name))
            },
            CompiledExpr::Const(_)
            | CompiledExpr::Timeline(_)
            | CompiledExpr::SequencePlan(_)
            | CompiledExpr::StaggerPlan(..)
            | CompiledExpr::AnchorLookup { .. } => false,
        }
    }
}

/// A statement in the modifier IR.
#[derive(Clone, Debug, PartialEq)]
pub enum ModifierIrStmt {
    /// Assign a value to a target object's property (all-static target path).
    Assign {
        /// Object path segments.
        target: Vec<String>,
        /// Precomputed joined target path (`target.join(".")`).
        target_key: String,
        /// Property name to assign.
        property: String,
        /// Value expression.
        value: CompiledExpr,
    },
    /// Assign a value to a runtime-indexed target (e.g. `bars[i].color = red`).
    /// `base` is the complete actor path with the indexed segment kept at
    /// `index_position`; index is compiled to a frame-time expression, property
    /// is the actor's property, and value is the RHS.
    AssignIndexed {
        /// Complete actor path without a concrete array index.
        base: String,
        /// Segment position receiving the evaluated index.
        index_position: usize,
        /// Frame-time index expression.
        index: CompiledExpr,
        /// Property name to assign.
        property: String,
        /// Value expression.
        value: CompiledExpr,
    },
    /// Bind a local variable.
    Let {
        /// Variable name.
        name: String,
        /// Bound expression.
        value: CompiledExpr,
    },
    /// Conditional statement.
    If {
        /// Condition expression.
        condition: CompiledExpr,
        /// Statements if true.
        then_branch: Vec<ModifierIrStmt>,
        /// Statements if false.
        else_branch: Vec<ModifierIrStmt>,
    },
    /// Loop over an iterable.
    For {
        /// Loop variable pattern (single or tuple destructuring).
        var: LoopPattern,
        /// Optional index variable name (e.g. `i` in `for item, i in items`).
        index_var: Option<String>,
        /// Iterable expression.
        iterable: CompiledExpr,
        /// Loop body statements.
        body: Vec<ModifierIrStmt>,
    },
    /// No-op statement (used as a placeholder during lowering).
    Noop,
}

/// A program in the modifier IR.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModifierIrProgram {
    /// Top-level statements.
    pub statements: Vec<ModifierIrStmt>,
    /// Specialized fast program for numeric and Vec2 assignments, if available.
    pub fast: Option<super::fast_program::FastModifierProgram>,
}

impl ModifierIrProgram {
    /// Create a new modifier IR program, compiling a specialized fast program if possible.
    pub fn new(statements: Vec<ModifierIrStmt>) -> Self {
        let fast = Some(super::fast_program::FastModifierProgram::compile(&statements));
        Self { statements, fast }
    }

    /// Create a modifier IR program without fast specialization (for fallback or testing).
    pub fn without_fast(statements: Vec<ModifierIrStmt>) -> Self {
        Self {
            statements,
            fast: None,
        }
    }

    /// Collect every property-slot reference (`&label.prop`) reachable from
    /// all statements (used by the build-time reference validation pass).
    pub fn collect_prop_refs(&self, out: &mut Vec<(String, String)>) {
        fn walk_stmts(stmts: &[ModifierIrStmt], out: &mut Vec<(String, String)>) {
            for stmt in stmts {
                match stmt {
                    ModifierIrStmt::Assign { value, .. }
                    | ModifierIrStmt::AssignIndexed { value, .. }
                    | ModifierIrStmt::Let { value, .. } => value.collect_prop_refs(out),
                    ModifierIrStmt::If {
                        condition,
                        then_branch,
                        else_branch,
                    } => {
                        condition.collect_prop_refs(out);
                        walk_stmts(then_branch, out);
                        walk_stmts(else_branch, out);
                    },
                    ModifierIrStmt::For { iterable, body, .. } => {
                        iterable.collect_prop_refs(out);
                        walk_stmts(body, out);
                    },
                    ModifierIrStmt::Noop => {},
                }
            }
        }
        walk_stmts(&self.statements, out);
    }

    /// Collect every target actor path (e.g. `"bg.wash"` or `"hero"`) written to
    /// by any assignment statement.
    pub fn collect_written_targets(&self, out: &mut std::collections::HashSet<String>) {
        fn walk_stmts(stmts: &[ModifierIrStmt], out: &mut std::collections::HashSet<String>) {
            for stmt in stmts {
                match stmt {
                    ModifierIrStmt::Assign {
                        target, target_key, ..
                    } => {
                        out.insert(target_key.clone());
                        if let Some(first) = target.first() {
                            out.insert(first.clone());
                        }
                    },
                    ModifierIrStmt::AssignIndexed {
                        base,
                        index_position,
                        ..
                    } => {
                        out.insert(base.clone());
                        let indexed_target =
                            base.split('.').take(index_position + 1).collect::<Vec<_>>().join(".");
                        out.insert(indexed_target.clone());
                        if let Some(root) = indexed_target.split('.').next() {
                            out.insert(root.to_string());
                        }
                    },
                    ModifierIrStmt::If {
                        then_branch,
                        else_branch,
                        ..
                    } => {
                        walk_stmts(then_branch, out);
                        walk_stmts(else_branch, out);
                    },
                    ModifierIrStmt::For { body, .. } => {
                        walk_stmts(body, out);
                    },
                    _ => {},
                }
            }
        }
        walk_stmts(&self.statements, out);
    }

    /// Collect target actors that must be excluded from build-time scene statistics:
    /// Any actor whose spatial geometry or presence (`at`, `position`, `size`,
    /// `opacity`, `from`, `to`, `width`, `height`, `radius`, `x`, `y`) is overwritten by
    /// a modifier program (since build-time tracks lack those runtime values, or to break
    /// feedback loops when driven by `scene.stats.*`).
    pub fn collect_stats_excluded_targets(&self, out: &mut std::collections::HashSet<String>) {
        fn is_spatial_or_presence_property(prop: &str) -> bool {
            crate::timeline::property_registry::property_affects_scene_statistics(prop)
        }

        fn record_target(target: &[String], out: &mut std::collections::HashSet<String>) {
            out.insert(target.join("."));
            if let Some(first) = target.first() {
                out.insert(first.clone());
            }
        }

        fn walk_stmts(stmts: &[ModifierIrStmt], out: &mut std::collections::HashSet<String>) {
            for stmt in stmts {
                match stmt {
                    ModifierIrStmt::Assign {
                        target, property, ..
                    } if is_spatial_or_presence_property(property) => {
                        record_target(target, out);
                    },
                    ModifierIrStmt::AssignIndexed {
                        base,
                        index_position,
                        property,
                        ..
                    } if is_spatial_or_presence_property(property) => {
                        out.insert(base.clone());
                        let indexed_target =
                            base.split('.').take(index_position + 1).collect::<Vec<_>>().join(".");
                        out.insert(indexed_target);
                    },
                    ModifierIrStmt::If {
                        then_branch,
                        else_branch,
                        ..
                    } => {
                        walk_stmts(then_branch, out);
                        walk_stmts(else_branch, out);
                    },
                    ModifierIrStmt::For { body, .. } => {
                        walk_stmts(body, out);
                    },
                    _ => {},
                }
            }
        }

        walk_stmts(&self.statements, out);
    }
}

/// Overrides for modifier properties, keyed by object and property name.
pub type ModifierOverrides = HashMap<String, HashMap<String, Value>>;

/// Errors during lowering to modifier IR.
#[derive(Clone, Debug, PartialEq)]
pub enum IrLowerError {
    /// A statement kind that is not supported.
    UnsupportedStatement(&'static str),
    /// A read-modify-write assignment inside an `always` block.
    CompoundAssignment,
    /// A broadcast array target (`[*]` / `[start..=end]`) inside an `always`
    /// block, which addresses a single dynamic index instead.
    BroadcastTarget,
}

impl fmt::Display for IrLowerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrLowerError::UnsupportedStatement(kind) => {
                write!(f, "Unsupported IR statement: {kind}")
            },
            IrLowerError::CompoundAssignment => write!(
                f,
                "Compound assignments (`+=`, `-=`, `*=`) are not allowed inside `always` blocks; use a pure expression of `t` instead."
            ),
            IrLowerError::BroadcastTarget => write!(
                f,
                "`always` blocks address one dynamic index; `[*]` and `[start..=end]` broadcast targets belong in a keyframe assignment."
            ),
        }
    }
}

impl std::error::Error for IrLowerError {}
