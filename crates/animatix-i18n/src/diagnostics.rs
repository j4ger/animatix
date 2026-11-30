//! Presentation shared by Studio and web editors.
use std::borrow::Cow;

use animatix_syntax::diagnostics::{Diagnostic, DiagnosticPresentation};

use crate::{FluentArgs, Language};

mod parse;

/// Localize a structured diagnostic, preserving its canonical message on fallback.
pub fn diagnostic_message(language: Language, diagnostic: &Diagnostic) -> Cow<'_, str> {
    use DiagnosticPresentation as P;

    let canonical = || Cow::Borrowed(diagnostic.message.as_str());
    let Some(presentation) = &diagnostic.presentation else {
        return canonical();
    };
    let mut args = FluentArgs::new();
    if let Some(subject) = &diagnostic.location.subject {
        args.set("subject", subject.as_str());
    }
    let id = match presentation {
        P::Parse { problem, context } => {
            return parse::message(language, problem, context).map_or_else(canonical, Cow::Owned);
        },
        P::DuplicateLabelParent { previous, parent } => {
            args.set("parent", parent.as_str());
            if let Some(previous) = previous {
                args.set("previous", previous.as_str());
                "diagnostic-duplicate-label-parent"
            } else {
                "diagnostic-duplicate-label-root"
            }
        },
        P::InvalidCanvasSize => "diagnostic-invalid-canvas-size",
        P::DuplicateCanvasSize => "diagnostic-duplicate-canvas-size",
        P::RemovedResolution => "diagnostic-removed-resolution",
        P::SceneCanvasSize => "diagnostic-scene-canvas-size",
        P::UndefinedLabel => "diagnostic-undefined-label",
        P::UnknownType(actor_type) => {
            args.set("type", actor_type.as_str());
            "diagnostic-unknown-type"
        },
        P::UnknownDeclarationProperty {
            actor,
            actor_type,
            property,
        } => {
            args.set("actor", actor.as_str());
            args.set("type", actor_type.as_str());
            args.set("property", property.as_str());
            "diagnostic-unknown-declaration-property"
        },
        P::UnknownEffectParameter { effect, parameter } => {
            args.set("effect", effect.as_str());
            args.set("parameter", parameter.as_str());
            "diagnostic-unknown-effect-parameter"
        },
        P::UncommonProperty {
            actor_type,
            property,
        } => {
            args.set("type", actor_type.as_str());
            args.set("property", property.as_str());
            "diagnostic-uncommon-property"
        },
        P::PropertyTypeMismatch {
            owner,
            property,
            expected,
            actual,
        } => {
            args.set("owner", owner.as_str());
            args.set("property", property.as_str());
            args.set("expected", expected.as_str());
            args.set("actual", actual.as_str());
            "diagnostic-property-type-mismatch"
        },
        P::EffectParameterTypeMismatch {
            parameter,
            expected,
            actual,
        } => {
            args.set("parameter", parameter.as_str());
            args.set("expected", expected.as_str());
            args.set("actual", actual.as_str());
            "diagnostic-effect-parameter-type-mismatch"
        },
        P::UnusedActor => "diagnostic-unused-actor",
        P::UnusedBinding => "diagnostic-unused-binding",
        P::UnusedComponent => "diagnostic-unused-component",
        P::UnusedLabel => "diagnostic-unused-label",
        P::NeverRevealed => "diagnostic-never-revealed",
        P::UnregisteredActorType(actor_type) => {
            args.set("type", actor_type.as_str());
            "diagnostic-unregistered-actor-type"
        },
    };
    language.format(id, Some(&args)).map_or_else(canonical, Cow::Owned)
}
