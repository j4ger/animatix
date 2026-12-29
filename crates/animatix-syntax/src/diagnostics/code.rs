//! Human-readable rendering of [`DiagnosticCode`].
//!
//! Kept beside `mod.rs` rather than inside it so the diagnostics module stays
//! within the structure gate's mod.rs line budget as new codes are added.

use std::fmt;

use super::DiagnosticCode;

/// Canonical kebab-case diagnostic code for syntax parse errors.
pub const PARSE_ERROR_CODE: &str = "parse-error";

impl DiagnosticCode {
    /// Canonical kebab-case diagnostic code string.
    pub const fn as_str(self) -> &'static str {
        match self {
            DiagnosticCode::ComponentExpansionDepthExceeded => "component-expansion-depth-exceeded",
            DiagnosticCode::MissingExpansionScope => "missing-expansion-scope",
            DiagnosticCode::SourceLoadFailure => "source-load-failure",
            DiagnosticCode::ParseError => PARSE_ERROR_CODE,
            DiagnosticCode::RenderFailure => "render-failure",
            DiagnosticCode::VideoClipFailure => "video-clip-failure",
            DiagnosticCode::UnsupportedModifierKey => "unsupported-modifier-key",
            DiagnosticCode::UnsupportedAssignmentProperty => "unsupported-assignment-property",
            DiagnosticCode::InvalidAssignmentTarget => "invalid-assignment-target",
            DiagnosticCode::InvalidCompoundAssignment => "invalid-compound-assignment",
            DiagnosticCode::InvalidModifierValue => "invalid-modifier-value",
            DiagnosticCode::AlwaysWriteNotAnimatable => "always-write-not-animatable",
            DiagnosticCode::InvalidConfigValue => "invalid-config-value",
            DiagnosticCode::NarrationBindingUnresolved => "narration-binding-unresolved",
            DiagnosticCode::ConflictingModifierKey => "conflicting-modifier-key",
            DiagnosticCode::UnknownAction => "unknown-action",
            DiagnosticCode::UnknownColorReference => "unknown-color-reference",
            DiagnosticCode::UnsupportedActionTarget => "unsupported-action-target",
            DiagnosticCode::UnsupportedSequenceStatement => "unsupported-sequence-statement",
            DiagnosticCode::UnknownTargetPath => "unknown-target-path",
            DiagnosticCode::UnknownLookupPath => "unknown-lookup-path",
            DiagnosticCode::UnsupportedStaggerStatement => "unsupported-stagger-statement",
            DiagnosticCode::MediaLoadFailure => "media-load-failure",
            DiagnosticCode::LayoutSizeFallback => "layout-size-fallback",
            DiagnosticCode::UnsupportedMediaAssignment => "unsupported-media-assignment",
            DiagnosticCode::ModuleExportEvalError => "module-export-eval-error",
            DiagnosticCode::CallableEvaluationError => "callable-evaluation-error",
            DiagnosticCode::ModifierCompilationError => "modifier-compilation-error",
            DiagnosticCode::ConflictingPositionBinding => "conflicting-position-binding",
            DiagnosticCode::IgnoredOffset => "ignored-offset",
            DiagnosticCode::IgnoredStackGap => "ignored-stack-gap",
            DiagnosticCode::DuplicateSceneName => "duplicate-scene-name",
            DiagnosticCode::PlayTargetNotFound => "play-target-not-found",
            DiagnosticCode::PlayCycleDetected => "play-cycle-detected",
            DiagnosticCode::MultiplePlayTargets => "multiple-play-targets",
            DiagnosticCode::PlayInsideKeyframe => "play-inside-keyframe",
            DiagnosticCode::PlayMarkerOutsideSceneEnd => "play-marker-outside-scene-end",
            DiagnosticCode::NeverRevealed => "never-revealed",
            DiagnosticCode::OccludedByBackdrop => "occluded-by-backdrop",
            DiagnosticCode::DurationShorterThanContent => "duration-shorter-than-content",
            DiagnosticCode::LoopNotSeamless => "loop-not-seamless",
            DiagnosticCode::UnknownConfigKey => "unknown-config-key",
            DiagnosticCode::MissingGridCols => "missing-grid-cols",
            DiagnosticCode::OrphanScene => "orphan-scene",
            DiagnosticCode::PersistIgnoresDuration => "persist-ignores-duration",
            DiagnosticCode::PersistLayoutManagedChild => "persist-layout-managed-child",
            DiagnosticCode::PersistTargetNotCarried => "persist-target-not-carried",
            DiagnosticCode::CarryAmbiguousPredecessor => "carry-ambiguous-predecessor",
            DiagnosticCode::PersistAfterRemove => "persist-after-remove",
            DiagnosticCode::InvalidPlotFunc => "invalid-plot-func",
            DiagnosticCode::DiscardedTimelineValue => "discarded-timeline-value",
            DiagnosticCode::InvalidFunctionBodyStatement => "invalid-function-body-statement",
            DiagnosticCode::RecursiveFunctionNeedsAnnotation => {
                "recursive-function-needs-annotation"
            },
            DiagnosticCode::UnknownActorType => "unknown-actor-type",
            DiagnosticCode::TypeMismatch => "type-mismatch",
            DiagnosticCode::ModifierRuntimeError => "modifier-runtime-error",
            DiagnosticCode::UnknownComponentProperty => "unknown-component-property",
            DiagnosticCode::InvalidComponentSlot => "invalid-component-slot",
            DiagnosticCode::AlwaysOverridesKeyframes => "always-overrides-keyframes",
            DiagnosticCode::AbsolutePositionOnLayoutManagedChild => {
                "absolute-position-on-layout-managed-child"
            },
            DiagnosticCode::InvalidPropertyValue => "invalid-property-value",
            DiagnosticCode::ReservedLabelPrefix => "reserved-label-prefix",
            DiagnosticCode::ComponentShadowsBuiltin => "component-shadows-builtin",
            DiagnosticCode::BracedPropertySilentDrop => "braced-property-silent-drop",
            DiagnosticCode::CalloutTargetNotFound => "callout-target-not-found",
            DiagnosticCode::MissingWildcardArm => "missing-wildcard-arm",
            DiagnosticCode::UnknownTypeAlias => "unknown-type-alias",
            DiagnosticCode::DuplicateLabel => "duplicate-label",
            DiagnosticCode::UnusedLabel => "unused-label",
            DiagnosticCode::UndefinedLabel => "undefined-label",
            DiagnosticCode::UnknownProperty => "unknown-property",
            DiagnosticCode::InapplicableProperty => "inapplicable-property",
            DiagnosticCode::UnimplementedProperty => "unimplemented-property",
            DiagnosticCode::MissingGlyph => "missing-glyph",
            DiagnosticCode::UnsupportedFormatSpecifier => "unsupported-format-specifier",
            DiagnosticCode::UnknownType => "unknown-type",
            DiagnosticCode::EvolveCannotWriteActorProperty => "evolve-cannot-write-actor-property",
            DiagnosticCode::EvolveNestedNotAllowed => "evolve-nested-not-allowed",
            DiagnosticCode::EvolveStateDeclOutsideEvolve => "evolve-state-decl-outside-evolve",
            DiagnosticCode::EvolveStateDeclNotAtTop => "evolve-state-decl-not-at-top",
            DiagnosticCode::EvolveDuplicateState => "evolve-duplicate-state",
            DiagnosticCode::EvolveCannotMutateOuterVar => "evolve-cannot-mutate-outer-var",
            DiagnosticCode::EvolvePrevInvalidArg => "evolve-prev-invalid-arg",
            DiagnosticCode::EvolveUnsupportedCompoundOp => "evolve-unsupported-compound-op",
            DiagnosticCode::EvolveInvalidModifier => "evolve-invalid-modifier",
            DiagnosticCode::EvolveUnsupportedStateType => "evolve-unsupported-state-type",
            DiagnosticCode::EvolveInvalidIntegrate => "evolve-invalid-integrate",
            DiagnosticCode::EvolveVerletVelocityDep => "evolve-verlet-velocity-dep",
        }
    }
}

impl fmt::Display for DiagnosticCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
