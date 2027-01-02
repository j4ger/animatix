use super::*;

/// A single positional argument in an actor declaration (e.g. `Text("Hello")`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct PositionalArg {
    /// Positional argument expression.
    pub value: Expr,
    /// Optional byte span for diagnostics and source indexing.
    #[cfg_attr(feature = "serde", serde(default))]
    pub span: Option<ByteSpan>,
}

/// Item declared inside a container (Row, Col, Grid): anonymous or labeled.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum InlineItem {
    /// Anonymous item existing only within its container (e.g. `Button, text: "OK"`).
    Anonymous {
        /// Actor type name.
        ty: String,
        /// Positional constructor arguments (`Type(a, b)`).
        #[cfg_attr(feature = "serde", serde(default))]
        positional_args: Vec<PositionalArg>,
        /// Properties for actor configuration.
        props: Vec<Property>,
        /// Modifiers applied to the item.
        modifiers: Vec<Modifier>,
        /// Nested child items.
        children: Vec<InlineItem>,
    },
    /// Labeled item added to the scene graph (e.g. `btn: Button, text: "OK"`).
    Labeled {
        /// Item label.
        label: String,
        /// Authored label location, if the item came from source.
        span: Option<Span>,
        /// Array index expression for programmatic generation; `None` for normal items.
        array_index: Option<Expr>,
        /// Actor type name.
        ty: String,
        /// Positional constructor arguments (`label: Type(a, b)`).
        #[cfg_attr(feature = "serde", serde(default))]
        positional_args: Vec<PositionalArg>,
        /// Properties for actor configuration.
        props: Vec<Property>,
        /// Modifiers applied to the item.
        modifiers: Vec<Modifier>,
        /// Nested child items.
        children: Vec<InlineItem>,
    },
    /// For loop inside a container's children block (e.g. `for item, i in items { ... }`).
    ForLoop {
        /// Loop variable pattern (single or tuple destructuring).
        var: LoopPattern,
        /// Optional index variable name.
        index_var: Option<String>,
        /// Iterable expression.
        iterable: Expr,
        /// Body inline items to repeat.
        body: Vec<InlineItem>,
        /// Authored loop location, when parsed from source.
        #[cfg_attr(feature = "serde", serde(default))]
        span: Option<Span>,
    },
    /// Expanded component statements executed in this container's placement context.
    /// The surface parser never emits this variant.
    ComponentBody(Vec<Stmt>),
    /// `@slot` marker inside a container's children block, with optional scoped motion modifiers.
    SlotMarker {
        /// Optional default motion/timing modifiers inherited by slotted children.
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
    },
    /// `@slot` fill item: maps to a container label inside the component body.
    SlotFill {
        /// Slot name.
        slot: String,
        /// Optional caller-side motion/timing modifiers overriding component slot defaults.
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
        /// Items filling this slot.
        items: Vec<InlineItem>,
    },
    /// A function call or timeline value placed directly in a container body.
    /// Its content inherits the surrounding container's parent/time context.
    Expr(Expr, Option<Span>),
    /// Local variable binding inside a container block or inline `for` loop (`let a = expr`).
    LetDecl {
        /// Variable name.
        name: String,
        /// Variable value expression.
        value: Expr,
        /// Source span of the `let` declaration, if parsed from source.
        #[cfg_attr(feature = "serde", serde(default))]
        span: Option<Span>,
    },
}

// ── Statements ───────────────────────────────────────────────────────────────

/// A single segment of an assignment/reactive-binding target path: `Static(label)`
/// for a pre-resolved label, `Indexed { base, index }` for a runtime index,
/// `Wildcard { base }` for `arr[*]`, and `Slice { base, start, end }` for
/// `arr[start..=end]` broadcast over declared array elements.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum TargetSegment {
    /// A static label segment (e.g. `"container"`, `"bars__0"`).
    Static(String),
    /// A runtime-indexed segment (e.g. `"bars[i]"` where `i` is frame-time).
    Indexed {
        /// The base actor label.
        base: String,
        /// The runtime index expression.
        index: Box<Expr>,
    },
    /// Every declared element of an actor array (e.g. `"bars[*]"`).
    Wildcard {
        /// The base actor label.
        base: String,
    },
    /// An inclusive range of declared actor-array elements (`bars[0..=2]`).
    Slice {
        /// The base actor label.
        base: String,
        /// First index of the inclusive range.
        start: Box<Expr>,
        /// Last index of the inclusive range.
        end: Box<Expr>,
    },
}

impl TargetSegment {
    /// If this is a Static segment, return the label string; otherwise `None`.
    pub fn as_static_str(&self) -> Option<&str> {
        match self {
            TargetSegment::Static(s) => Some(s.as_str()),
            TargetSegment::Indexed { .. }
            | TargetSegment::Wildcard { .. }
            | TargetSegment::Slice { .. } => None,
        }
    }

    /// Return the static string, panicking on a dynamic segment. Build-time only.
    pub fn expect_static(&self) -> &str {
        match self {
            TargetSegment::Static(s) => s.as_str(),
            TargetSegment::Indexed { base, .. }
            | TargetSegment::Wildcard { base }
            | TargetSegment::Slice { base, .. } => {
                panic!("expected static target segment, got dynamic segment on \"{}\"", base)
            },
        }
    }

    /// Extract the label string for diagnostics: `Static(s)` or the base label of
    /// a dynamic segment.
    pub fn label_str(&self) -> &str {
        match self {
            TargetSegment::Static(s) => s.as_str(),
            TargetSegment::Indexed { base, .. }
            | TargetSegment::Wildcard { base }
            | TargetSegment::Slice { base, .. } => base.as_str(),
        }
    }

    /// Whether this segment addresses an actor array rather than a static label.
    pub fn is_dynamic(&self) -> bool {
        !matches!(self, TargetSegment::Static(_))
    }

    /// Whether this segment broadcasts over declared elements (`[*]` / `[a..=b]`).
    pub fn is_broadcast(&self) -> bool {
        matches!(self, TargetSegment::Wildcard { .. } | TargetSegment::Slice { .. })
    }
}

impl std::fmt::Display for TargetSegment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TargetSegment::Static(s) => write!(f, "{}", s),
            TargetSegment::Indexed { base, .. } => write!(f, "{}[<index>]", base),
            TargetSegment::Wildcard { base } => write!(f, "{}[*]", base),
            TargetSegment::Slice { base, start, end } => write!(
                f,
                "{}[{}..={}]",
                base,
                crate::diag_format::format_expr(start),
                crate::diag_format::format_expr(end)
            ),
        }
    }
}

/// Build an array-indexed actor label (e.g. `bars[0]` → `"bars__0"`).
pub fn array_actor_label(base: &str, n: usize) -> String {
    format!("{}__{}", base, n)
}

/// If `s` matches `^(.+)__\d+$`, return the prefix before `__`.
pub fn is_array_member_label(s: &str) -> Option<&str> {
    let (prefix, suffix) = s.rsplit_once("__")?;
    if suffix.chars().all(|c| c.is_ascii_digit()) && !suffix.is_empty() {
        Some(prefix)
    } else {
        None
    }
}

/// One authored time header inside a [`CueGroup`].
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum CueHeader {
    /// Absolute time header (`#2s`, `#2s [1s]`).
    Absolute {
        /// Keyframe time.
        time: Time,
        /// Optional block modifiers attached to this header.
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
    },
    /// Relative-to-previous-start header (`#+1s`, `#+1s [1s]`).
    Relative {
        /// Time offset from the previous keyframe start.
        offset: Time,
        /// Optional block modifiers attached to this header.
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
    },
    /// Relative-to-previous-end header (`#>`, `#>0.4s`, `#>-0.2s`, `#> [1s]`).
    RelativeEnd {
        /// Optional time offset from the previous block's max end.
        offset: Option<Time>,
        /// Whether `offset` is negative (e.g. `#>-0.2s`, `#>-200ms`).
        #[cfg_attr(feature = "serde", serde(default))]
        negative: bool,
        /// Optional block modifiers attached to this header.
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
    },
}

/// Authored time headers superseded by the last header of a named keyframe.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct CueGroup {
    /// Preceding headers in source order, kept for formatting.
    pub preceding: Vec<CueHeader>,
    /// Names assigned to the effective header.
    pub names: Vec<String>,
}

/// The operator of an assignment statement.
///
/// `Set` (`=`) replaces the target value; the compound variants read the
/// current value and apply the matching binary operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AssignOp {
    /// `=`
    #[default]
    Set,
    /// `+=`
    AddAssign,
    /// `-=`
    SubAssign,
    /// `*=`
    MulAssign,
}

impl AssignOp {
    /// The surface spelling of this assignment operator.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Set => "=",
            Self::AddAssign => "+=",
            Self::SubAssign => "-=",
            Self::MulAssign => "*=",
        }
    }

    /// Whether this is a read-modify-write compound assignment.
    pub fn is_compound(self) -> bool {
        !matches!(self, Self::Set)
    }
}

impl std::fmt::Display for AssignOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Statement types for the Animatix language.
///
/// Traversal is centralized in [`crate::visit`]: implement
/// [`AstVisitor`](crate::visit::AstVisitor) for read-only walks and
/// [`AstFolder`](crate::visit::AstFolder) for rewrites instead of matching every
/// variant by hand. [`crate::walk::recurse_stmt_bodies`] enumerates the
/// body-bearing variants for non-visitor callers.
/// Integrator scheme for a scoped `rk4 { ... }` or `verlet (q: v, ...) { ... }`
/// block inside `evolve`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum IntegratorKind {
    /// Classical 4th-order Runge-Kutta (`rk4 { ... }`).
    Rk4,
    /// Symplectic Velocity Verlet (`verlet (q: v, ...) { ... }`).
    Verlet,
}

/// Position/velocity state pair bound in a `verlet (q: v, ...)` header.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct VerletPair {
    /// Position state variable name (`q`).
    pub position: String,
    /// Velocity state variable name (`v`).
    pub velocity: String,
    /// Source span covering `q: v`.
    pub span: Option<Span>,
}

/// Statement allowed inside a scoped `rk4 { ... }` or `verlet (...) { ... }` block.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum IntegrateStmt {
    /// Stage-local immutable binding: `let delta = a1 - a2`
    LetDecl {
        /// Variable name.
        name: String,
        /// Initializer expression.
        value: Expr,
        /// Source span for this declaration.
        span: Option<Span>,
    },
    /// Derivative assignment: `d(x) = expr`
    DerivAssign {
        /// Target state variable name.
        target: String,
        /// Derivative / acceleration expression.
        value: Expr,
        /// Source span for this derivative assignment.
        span: Option<Span>,
    },
    /// Piecewise conditional inside an integrator stage: `if cond { ... } else { ... }`
    Conditional {
        /// Branch condition expression.
        condition: Expr,
        /// Statements executed when condition is true.
        then_branch: Vec<IntegrateStmt>,
        /// Optional else branch.
        else_branch: Option<Vec<IntegrateStmt>>,
        /// Source span for this conditional.
        span: Option<Span>,
    },
}

/// A single named variant inside a `pose` declaration.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct PoseVariant {
    /// Variant name (e.g. `idle`, `active`, `hovered`).
    pub name: String,
    /// Statements describing property overrides for this variant.
    pub body: Vec<Stmt>,
    /// Optional source span for this variant.
    pub span: Option<Span>,
}

/// Interactive event kind for contextual `on <event>(target) { ... }` handlers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum OnEventKind {
    /// Pointer click/tap on the target actor.
    Click,
    /// Pointer entered the target actor's hit region.
    PointerEnter,
    /// Pointer left the target actor's hit region.
    PointerLeave,
}

impl OnEventKind {
    /// Surface DSL spelling of this event kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::PointerEnter => "pointer_enter",
            Self::PointerLeave => "pointer_leave",
        }
    }

    /// Parse a contextual event name into an [`OnEventKind`].
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "click" => Some(Self::Click),
            "pointer_enter" => Some(Self::PointerEnter),
            "pointer_leave" => Some(Self::PointerLeave),
            _ => None,
        }
    }
}

/// Top-level or nested statement in the Animatix DSL.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Stmt {
    /// Variable declaration: `let x = 0`
    LetDecl {
        /// Whether the variable is exported (`pub`).
        is_pub: bool,
        /// Variable name.
        name: String,
        /// Initial value expression.
        value: Expr,
        /// Source span for this declaration.
        span: Option<Span>,
    },

    /// Persistent state variable declaration inside an `evolve` block:
    /// `state x = 0` or `pub state x = 0`
    StateDecl {
        /// Whether the state variable is exported (`pub state`) into the enclosing scope.
        is_pub: bool,
        /// State variable name.
        name: String,
        /// Initial value expression evaluated at the start of the `evolve` block.
        value: Expr,
        /// Source span for this declaration.
        span: Option<Span>,
    },

    /// Pure-state simulation block: `evolve [dt: 1/120, from: 0s, to: 4s] { ... }`
    Evolve {
        /// Optional simulation modifiers (`dt`, `from`, `to`, `duration`, `sample_rate`).
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
        /// Body statements (leading `StateDecl`s followed by per-step updates).
        body: Vec<Stmt>,
        /// Source span for this evolve block.
        span: Option<Span>,
    },

    /// Scoped higher-order integration block inside `evolve`:
    /// `rk4 { d(x) = v; ... }` or `verlet (q: v) { d(v) = -k * q }`
    Integrate {
        /// Integration scheme (`rk4` or `verlet`).
        kind: IntegratorKind,
        /// Explicit `(position: velocity)` pairs for `verlet` (empty for `rk4`).
        #[cfg_attr(feature = "serde", serde(default))]
        pairs: Vec<VerletPair>,
        /// Scoped integrator body statements (`let`, `d(x) = expr`, `if/else`).
        body: Vec<IntegrateStmt>,
        /// Source span for this integrator block.
        span: Option<Span>,
    },

    /// Contextual finite-state pose declaration:
    /// `pose mode = idle { idle { ... } active { ... } }`
    PoseDecl {
        /// Pose state machine variable name.
        name: String,
        /// Initial variant name.
        initial: String,
        /// Named pose variants and their property-override bodies.
        variants: Vec<PoseVariant>,
        /// Source span for this declaration.
        span: Option<Span>,
    },

    /// Contextual interaction event handler:
    /// `on click(card) { ... }`, `on pointer_enter(card) { ... }`, `on pointer_leave(card) { ... }`
    OnEvent {
        /// Event kind (`click`, `pointer_enter`, `pointer_leave`).
        event: OnEventKind,
        /// Target actor label path.
        target: Vec<TargetSegment>,
        /// Handler body statements executed when the event fires.
        body: Vec<Stmt>,
        /// Source span for this handler.
        span: Option<Span>,
    },

    /// Actor declaration: `btn: Button, text: "OK"` (also Text, Math, Code, Svg,
    /// Image); re-declaring a label triggers morphing.
    ActorDecl {
        /// Whether the actor is exported (`pub`).
        is_pub: bool,
        /// Whether the actor is anonymous (no label).
        is_anonymous: bool,
        /// Actor label.
        label: String,
        /// Array index expression for programmatic generation (e.g. `i` in
        /// `bars[i]: Rect`); `None` for normal declarations.
        array_index: Option<Expr>,
        /// Actor type name.
        ty: String,
        /// Positional constructor arguments (`label: Type(a, b)`).
        #[cfg_attr(feature = "serde", serde(default))]
        positional_args: Vec<PositionalArg>,
        /// Properties for actor configuration.
        props: Vec<Property>,
        /// Modifiers applied to the actor.
        modifiers: Vec<Modifier>,
        /// Nested child items (for containers: `Row { A, B }`).
        children: Vec<InlineItem>,
        /// Source span for this declaration.
        span: Option<Span>,
    },

    /// Type alias declaration: `type LegendMode = Bool | Str`
    TypeAlias {
        /// Whether the alias is exported.
        is_pub: bool,
        /// Alias name.
        name: String,
        /// Aliased type annotation.
        annotation: TypeAnnotation,
        /// Source span for this declaration.
        span: Option<Span>,
    },

    /// Import declaration: `import "path"`
    Import {
        /// Import path.
        path: String,
        /// Optional import alias.
        alias: Option<String>,
        /// Source span for this declaration.
        span: Option<Span>,
    },

    /// Absolute keyframe: `#2s { ... }` or `#2s [1s, in_out]`
    Keyframe {
        /// Keyframe time.
        time: Time,
        /// Optional block modifiers (default duration/easing for body statements).
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
        /// Optional named anchors on this header.
        #[cfg_attr(
            feature = "serde",
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        cue_group: Option<Box<CueGroup>>,
        /// Body statements at this keyframe.
        body: Vec<Stmt>,
        /// Source span for this keyframe.
        span: Option<Span>,
    },

    /// Relative keyframe: `#+1s { ... }` or `#+1s [1s, in_out]`
    RelativeKeyframe {
        /// Time offset from the previous keyframe.
        offset: Time,
        /// Optional block modifiers (default duration/easing for body statements).
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
        /// Optional named anchors on this header.
        #[cfg_attr(
            feature = "serde",
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        cue_group: Option<Box<CueGroup>>,
        /// Body statements at this keyframe.
        body: Vec<Stmt>,
        /// Source span for this keyframe.
        span: Option<Span>,
    },

    /// Relative-to-previous-end keyframe: `#>`, `#>0.4s`, `#>-0.2s`, `#> [1s]`
    RelativeEndKeyframe {
        /// Optional time offset from the previous block's max end (`None` for bare `#>`).
        offset: Option<Time>,
        /// Whether `offset` is negative (e.g. `#>-0.2s`, `#>-200ms`, `#>-1b`).
        #[cfg_attr(feature = "serde", serde(default))]
        negative: bool,
        /// Optional block modifiers (default duration/easing for body statements).
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
        /// Optional named anchors on this header.
        #[cfg_attr(
            feature = "serde",
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        cue_group: Option<Box<CueGroup>>,
        /// Body statements at this keyframe.
        body: Vec<Stmt>,
        /// Source span for this keyframe.
        span: Option<Span>,
    },

    /// Property assignment: `btn.color = red`
    Assignment {
        /// Label path segments; a runtime index uses `Indexed { base, index }`.
        target: Vec<TargetSegment>,
        /// Property name.
        property: String,
        /// Assignment operator (`=`, `+=`, `-=`, `*=`).
        #[cfg_attr(feature = "serde", serde(default))]
        op: AssignOp,
        /// Assigned value expression.
        value: Expr,
        /// Modifiers applied to the assignment.
        modifiers: Vec<Modifier>,
        /// Optional easing curve for animated assignments.
        easing: Option<crate::easing::Easing>,
        /// Byte-offset span of the value expression, used for surgical source edits.
        value_span: Option<ByteSpan>,
        /// Source span for this assignment.
        span: Option<Span>,
    },

    /// Sequence composition block: `sequence { ... }`
    Sequence {
        /// Body statements in the sequence.
        body: Vec<Stmt>,
        /// Source span for this sequence.
        span: Option<Span>,
    },

    /// Stagger composition block: `stagger [150ms] { ... }`
    Stagger {
        /// Stagger modifiers (e.g. interval duration).
        modifiers: Vec<Modifier>,
        /// Body statements to stagger.
        body: Vec<Stmt>,
        /// Source span for this stagger.
        span: Option<Span>,
    },

    /// Always block: `always { ... }`
    Always {
        /// Body statements in the always block.
        body: Vec<Stmt>,
        /// Source span for this block.
        span: Option<Span>,
    },

    /// Reactive binding: `actor.prop := expr`, desugared to an always-assignment.
    ReactiveBinding {
        /// Label path segments.
        target: Vec<TargetSegment>,
        /// Property name.
        property: String,
        /// Bound value expression.
        value: Expr,
        /// Byte-offset span of the value expression.
        value_span: Option<ByteSpan>,
        /// Source span for this binding.
        span: Option<Span>,
    },

    /// Alias export inside a component body: `pub self.legend.text` or
    /// `pub self.digits.value as reading`. It names a part property under a
    /// public name that callers can assign (`meter.reading = 70 [1s]`).
    /// The part stays reachable by its own path; this adds an alias only.
    PublicProp {
        /// Whether this export is marked as the component's default property
        /// (`pub default self.<child>.<prop> [as <alias>]`) for direct assignment.
        #[cfg_attr(feature = "serde", serde(default))]
        is_default: bool,
        /// Path to the part followed by nothing else: `self.digits` in source;
        /// expansion rewrites it to start with the instance path.
        target: Vec<TargetSegment>,
        /// Property of the part that the alias names.
        property: String,
        /// Public name chosen with `as`; `None` publishes under `property`.
        alias: Option<String>,
        /// Instance path owning the alias. Empty in source; component
        /// expansion fills it so the engine knows which actor carries the alias.
        owner: Vec<TargetSegment>,
        /// Source span for this export.
        span: Option<Span>,
    },

    /// Conditional block: `if x > 0 { ... }`
    Conditional {
        /// Condition expression.
        condition: Expr,
        /// Then-branch statements.
        then_branch: Vec<Stmt>,
        /// Optional else-branch statements.
        else_branch: Option<Vec<Stmt>>,
        /// Source span for this conditional.
        span: Option<Span>,
    },

    /// Match block: `match e { (0, i, j) => { swap a, b }, _ => {} }`. The
    /// scrutinee runs at build time (or frame time inside `always`); `_` is required.
    Match {
        /// Scrutinee expression.
        scrutinee: Expr,
        /// List of (pattern, body_statements) arms.
        arms: Vec<(MatchPattern, Vec<Stmt>)>,
        /// Source span for this match.
        span: Option<Span>,
    },

    /// For loop: `for item in items { ... }` or `for item, i in items { ... }`
    ForLoop {
        /// Loop variable pattern (single or tuple destructuring).
        var: LoopPattern,
        /// Optional index variable name (e.g. `i` in `for item, i in items`).
        index_var: Option<String>,
        /// Iterable expression.
        iterable: Expr,
        /// Body statements in the loop.
        body: Vec<Stmt>,
        /// Timing modifiers, currently `step`: advance the build-time clock per iteration.
        modifiers: Vec<Modifier>,
        /// Source span for this loop.
        span: Option<Span>,
    },

    /// Component definition: `Button(text: "Click") { ... }`
    ComponentDef(ComponentDef, Option<Span>),

    /// Function declaration: `fn name(params) -> Type? { body }`.
    ///
    /// A `return_type` makes it pure (callable from expressions); without one it
    /// is a timeline function that may emit events and receives `self`.
    FnDecl {
        /// Whether the function is exported (`pub fn`) for cross-file import.
        is_pub: bool,
        /// Function name.
        name: String,
        /// Parameter definitions.
        params: Vec<ParamDef>,
        /// Return type annotation; `Some` marks a pure function.
        return_type: Option<TypeAnnotation>,
        /// Body statements.
        body: Vec<Stmt>,
        /// Source span for this function.
        span: Option<Span>,
    },

    /// A scoped statement block from timeline-function expansion; local `let`
    /// bindings stay local and shadowed caller bindings are restored on exit.
    Block {
        /// Body statements.
        body: Vec<Stmt>,
        /// Build-time specialization metadata for an indexed component method.
        instance_scope: Option<InstanceScope>,
        /// Source span for this block.
        span: Option<Span>,
    },

    /// `return expr` inside a pure function body; unwinds to the caller.
    Return {
        /// Optional value expression; `return` alone returns nothing.
        value: Option<Expr>,
        /// Source span for this return statement.
        span: Option<Span>,
    },

    /// An expression statement (action/method call or timeline plan), with
    /// optional trailing `[...]` timing modifiers on call statements.
    Expr {
        /// Call or timeline-plan expression.
        expr: Expr,
        /// Optional trailing `[...]` timing modifiers (`fade_in(a) [1s, out]`).
        #[cfg_attr(feature = "serde", serde(default))]
        modifiers: Vec<Modifier>,
        /// Source span for this expression statement.
        span: Option<Span>,
    },

    /// Config block: `config { canvas_size: (1920, 1080) }`
    Config {
        /// Configuration settings as properties.
        settings: Vec<Property>,
        /// Source span for this config block.
        span: Option<Span>,
    },

    /// Scene declaration: `# SceneName`
    Scene {
        /// Scene name.
        name: String,
        /// Scene configuration properties.
        config: Vec<Property>,
        /// Body statements in the scene.
        body: Vec<Stmt>,
        /// Source span for this scene.
        span: Option<Span>,
    },

    /// Play statement: `play SceneName [transition, duration]`
    Play {
        /// Scene name to play.
        scene_name: String,
        /// Optional scene transition.
        transition: Option<Transition>,
        /// Source span for this play statement.
        span: Option<Span>,
    },

    /// Step or pause marker: `#step 1` or `pause`
    Step {
        /// Optional step index.
        index: Option<u64>,
        /// Source span for this step marker.
        span: Option<Span>,
    },

    /// Standalone comment statement.
    Comment(String, Option<Span>),
}

impl Stmt {
    /// Whether a time header only names a point and leaves the build clock untouched.
    pub fn is_cue_only_keyframe(&self) -> bool {
        matches!(
            self,
            Self::Keyframe {
                cue_group: Some(_),
                body,
                ..
            } | Self::RelativeKeyframe {
                cue_group: Some(_),
                body,
                ..
            } | Self::RelativeEndKeyframe {
                cue_group: Some(_),
                body,
                ..
            } if body.is_empty()
        )
    }
}

/// Build-time context attached to an indexed component-method call block.
/// The engine evaluates `index` after the leading `prologue_len` statements,
/// then specializes source-root property reads in the remaining body.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct InstanceScope {
    /// Source component path used by method-body property reads.
    pub label: String,
    /// Invocation index expression, evaluated in the block's build scope.
    pub index: Expr,
    /// Path segment position that receives the array index.
    pub index_position: usize,
    /// Number of leading statements to build before resolving `index`.
    pub prologue_len: usize,
}
