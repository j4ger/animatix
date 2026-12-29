use std::ops::Range;
use std::path::PathBuf;

/// Severity level of a diagnostic message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    /// A non-fatal issue that should be reported but does not stop processing.
    Warning,
    /// A fatal issue that prevents successful completion of the current phase.
    Error,
    /// Informational feedback that is not a problem by itself.
    Info,
    /// A helpful suggestion or hint.
    Hint,
}

/// Phase of the pipeline that produced a diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticPhase {
    /// The parsing phase.
    Parse,
    /// The build (compilation) phase.
    Build,
    /// The render phase.
    Render,
}

/// Unique code identifying the kind of diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiagnosticCode {
    /// Component expansion exceeded its active invocation budget.
    ComponentExpansionDepthExceeded,
    /// An imported scene has no defining lexical module scope.
    MissingExpansionScope,
    /// Failed to load a source file.
    SourceLoadFailure,
    /// A syntax or parse error was encountered.
    ParseError,
    /// The render step failed.
    RenderFailure,
    /// A local video clip could not be prepared or decoded.
    VideoClipFailure,
    /// A modifier key is not supported in the current context.
    UnsupportedModifierKey,
    /// An assignment property is not supported.
    UnsupportedAssignmentProperty,
    /// The target of an assignment is invalid.
    InvalidAssignmentTarget,
    /// A compound assignment (`+=`, `-=`, `*=`) is used where it is not allowed
    /// (inside `always`) or on a value whose type cannot be combined.
    InvalidCompoundAssignment,
    /// A modifier value is invalid.
    InvalidModifierValue,
    /// An `always` block writes a property that is not animatable; the
    /// per-frame write is ignored.
    AlwaysWriteNotAnimatable,
    /// A configuration value is invalid.
    InvalidConfigValue,
    /// An explicit paragraph or phrase binding has no usable speech timing.
    NarrationBindingUnresolved,
    /// Two modifier keys conflict with each other.
    ConflictingModifierKey,
    /// The referenced action is unknown.
    UnknownAction,
    /// The referenced color is unknown.
    UnknownColorReference,
    /// The target of an action is not supported.
    UnsupportedActionTarget,
    /// A statement inside a sequence is not supported.
    UnsupportedSequenceStatement,
    /// The target path could not be resolved.
    UnknownTargetPath,
    /// The lookup path could not be resolved.
    UnknownLookupPath,
    /// A statement inside a stagger is not supported.
    UnsupportedStaggerStatement,
    /// Failed to load a media asset.
    MediaLoadFailure,
    /// Layout size had to fall back to a default.
    LayoutSizeFallback,
    /// A media assignment is not supported.
    UnsupportedMediaAssignment,
    /// Evaluation of a module export failed.
    ModuleExportEvalError,
    /// A callable could not be resolved, bound, or evaluated.
    CallableEvaluationError,
    /// A modifier failed to compile.
    ModifierCompilationError,
    /// Coordinate system friction: two position bindings conflict.
    ConflictingPositionBinding,
    /// Coordinate system friction: an offset was ignored.
    IgnoredOffset,
    /// A Stack container declared `gap`, which it does not use.
    IgnoredStackGap,
    /// Multi-scene composition: a scene name was used more than once.
    DuplicateSceneName,
    /// Multi-scene composition: the play target was not found.
    PlayTargetNotFound,
    /// Multi-scene composition: a play cycle was detected.
    PlayCycleDetected,
    /// Multi-scene composition: a scene has multiple `play` statements (only the first is used).
    MultiplePlayTargets,
    /// A `play` statement sits inside a keyframe body where the composition
    /// builder never sees it.
    PlayInsideKeyframe,
    /// A standalone marker before a scene edge differs from the resolved scene end.
    PlayMarkerOutsideSceneEnd,
    /// An actor is seeded hidden (pre-keyframe) and no entrance action ever
    /// lifted it — it will never be visible.
    NeverRevealed,
    /// A permanently opaque full-canvas backdrop is declared after earlier
    /// foreground or pre-`#0s` actors, permanently covering them in paint order.
    OccludedByBackdrop,
    /// `config { duration: N }` is shorter than the last keyframe, so the
    /// timeline ends before that animation is reached.
    DurationShorterThanContent,
    /// A scene declared `config { seamless_loop: true }` but at least one
    /// keyframed value differs between the first and last frame, so every
    /// replay jumps at the seam.
    LoopNotSeamless,
    /// A `config` block names a key the build does not recognise, so it is
    /// dropped: almost always a typo that silently does nothing.
    UnknownConfigKey,
    /// A Grid lacks an explicit `cols` and will lay out in a single column.
    MissingGridCols,
    /// Multi-scene composition: a scene is unreachable (no `play` edge leads to it).
    OrphanScene,
    /// Scene persistence: `persist` was given a duration argument, which is ignored.
    PersistIgnoresDuration,
    /// Scene persistence: `persist` targets a layout-managed leaf child directly.
    PersistLayoutManagedChild,
    /// Scene persistence: `persist` is used in a single-scene file or the last scene (no
    /// successor).
    PersistTargetNotCarried,
    /// Scene persistence: a scene has multiple predecessors in the play graph.
    CarryAmbiguousPredecessor,
    /// Scene persistence: `persist` follows `remove` in the same scene.
    PersistAfterRemove,
    /// The plot function is invalid.
    InvalidPlotFunc,
    /// A timeline value produced inside a function was discarded.
    DiscardedTimelineValue,
    /// Timeline statements in a normal function must be inside a plan value.
    InvalidFunctionBodyStatement,
    /// A recursive function cycle lacks an explicit return type.
    RecursiveFunctionNeedsAnnotation,
    /// The actor type is unknown.
    UnknownActorType,
    /// A type mismatch was detected during type checking.
    TypeMismatch,
    /// A modifier failed at runtime during frame evaluation.
    ModifierRuntimeError,
    /// A component instance property does not match any defined parameter.
    UnknownComponentProperty,
    /// An unknown or repeated component slot fill.
    InvalidComponentSlot,
    /// An `always` block writes to a property that also has keyframes.
    AlwaysOverridesKeyframes,
    /// An `at` or `position` property was set on a layout-managed child.
    AbsolutePositionOnLayoutManagedChild,
    /// A property value is invalid for the expected type or shape.
    InvalidPropertyValue,
    /// Actor label uses reserved `__` prefix.
    ReservedLabelPrefix,
    /// A `component` definition shadows a built-in actor or built-in actor alias.
    ComponentShadowsBuiltin,
    /// A property was placed inside braces without a preceding actor, so it was dropped.
    BracedPropertySilentDrop,
    /// A Callout `target` references an actor that does not exist in the timeline.
    CalloutTargetNotFound,
    /// A `match` expression or block is missing a required `_` wildcard arm.
    MissingWildcardArm,
    /// A type alias references an alias that is not defined, or forms a cycle.
    UnknownTypeAlias,
    /// The same actor/binding label is declared more than once.
    DuplicateLabel,
    /// A declared actor/binding is never referenced.
    UnusedLabel,
    /// An action or assignment target references a label that is not declared.
    UndefinedLabel,
    /// A property is not part of the known surface for its actor type.
    UnknownProperty,
    /// A property name the build knows, but which this actor's primitive never
    /// reads, so the authored value is dropped.
    InapplicableProperty,
    /// A property the build accepts and stores, but whose effect is not
    /// implemented yet, so authoring it does nothing. Distinct from
    /// `InapplicableProperty` (wrong actor for the property) and
    /// `UnknownProperty` (typo): the value is understood, it just has no
    /// consumer.
    UnimplementedProperty,
    /// An actor type name is not recognized.
    UnknownType,
    /// Text content contains characters the shaping path has no glyph for; they
    /// will render blank or as tofu boxes.
    MissingGlyph,
    /// A `format()` template uses a placeholder specifier the evaluator does
    /// not understand; the value falls back to default formatting so brace
    /// syntax never reaches the render.
    UnsupportedFormatSpecifier,
    /// An `evolve` block attempted to write an actor property or define scene/timeline constructs.
    EvolveCannotWriteActorProperty,
    /// An `evolve` block was nested inside another `evolve` block.
    EvolveNestedNotAllowed,
    /// A `state` or `pub state` declaration appeared outside an `evolve` block.
    EvolveStateDeclOutsideEvolve,
    /// A `state` or `pub state` declaration appeared after non-state statements or inside a control-flow block in `evolve`.
    EvolveStateDeclNotAtTop,
    /// A duplicate `state` name was declared in the same `evolve` block, or a `pub state` collided with an existing outer binding.
    EvolveDuplicateState,
    /// An `evolve` block attempted to mutate a variable declared outside the `evolve` block.
    EvolveCannotMutateOuterVar,
    /// `prev(...)` was called outside `evolve`, or its argument is not a declared `state` of the current `evolve` block.
    EvolvePrevInvalidArg,
    /// An unsupported compound assignment operator was used inside `evolve`.
    EvolveUnsupportedCompoundOp,
    /// An `evolve` block has an unknown or invalid modifier (`dt`, `from`, `to`, `duration`, `sample_rate`).
    EvolveInvalidModifier,
    /// A `state` variable initializer does not have a supported pure-state type (`Number`, `Vec2`, `Vec3`, or `Bool`).
    EvolveUnsupportedStateType,
    /// Invalid `rk4` or `verlet` scoped integrator block usage inside `evolve`.
    EvolveInvalidIntegrate,
    /// A `verlet (q: v)` acceleration expression depends on a paired velocity state, degrading symplecticity.
    EvolveVerletVelocityDep,
}

mod code;
mod display;
mod format;
mod model;
mod presentation;
#[cfg(test)]
mod tests;

pub use code::PARSE_ERROR_CODE;
pub use format::*;
pub use model::*;
pub use presentation::{
    DiagnosticPresentation, ParseExpectation, ParsePresentation, ParseRuleKind,
};
