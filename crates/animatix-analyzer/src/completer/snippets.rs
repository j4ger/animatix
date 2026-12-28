use std::sync::LazyLock;

use super::*;

static SNIPPET_COMPLETIONS: LazyLock<Vec<CompletionItem>> = LazyLock::new(|| {
    vec![
        CompletionItem {
            label: "actor".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Actor declaration".to_string()),
            detail_message: Some(CompletionDetail::ActorDeclaration),
            documentation: Some("Declare a new actor with type and properties".to_string()),
            insert_text: Some("${1:label}: ${2:Text}, ${3:content}: \"${4:}\"".to_string()),
        },
        CompletionItem {
            label: "keyframe".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Keyframe block".to_string()),
            detail_message: Some(CompletionDetail::KeyframeBlock),
            documentation: Some("Create a keyframe at a specific time".to_string()),
            insert_text: Some("# ${1:0s}\n${2:}".to_string()),
        },
        CompletionItem {
            label: "relkeyframe".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Relative keyframe".to_string()),
            detail_message: Some(CompletionDetail::RelativeKeyframe),
            documentation: Some("Create a relative keyframe offset".to_string()),
            insert_text: Some("#+ ${1:1s}\n${2:}".to_string()),
        },
        CompletionItem {
            label: "cue".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Named time anchor".to_string()),
            detail_message: Some(CompletionDetail::NamedTimeAnchor),
            documentation: Some("Name the time header above for page-driven playback".to_string()),
            insert_text: Some("#cue:${1:name}".to_string()),
        },
        CompletionItem {
            label: "component".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Component definition".to_string()),
            detail_message: Some(CompletionDetail::ComponentDefinition),
            documentation: Some("Define a reusable component".to_string()),
            insert_text: Some("component ${1:Name}(${2:params}) {\n    ${3:}\n}".to_string()),
        },
        CompletionItem {
            label: "if".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Conditional block".to_string()),
            detail_message: Some(CompletionDetail::ConditionalBlock),
            documentation: Some("Conditional statement".to_string()),
            insert_text: Some("if ${1:condition} {\n    ${2:}\n}".to_string()),
        },
        CompletionItem {
            label: "for".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Loop block".to_string()),
            detail_message: Some(CompletionDetail::LoopBlock),
            documentation: Some("Iterate over items".to_string()),
            insert_text: Some("for ${1:item} in ${2:items} {\n    ${3:}\n}".to_string()),
        },
        CompletionItem {
            label: "always".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Always block".to_string()),
            detail_message: Some(CompletionDetail::AlwaysBlock),
            documentation: Some("Reactive block that runs continuously".to_string()),
            insert_text: Some("always {\n    ${1:}\n}".to_string()),
        },
        CompletionItem {
            label: "evolve".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Evolve block".to_string()),
            detail_message: None,
            documentation: Some(
                "Pure-state simulation block stepped deterministically over time".to_string(),
            ),
            insert_text: Some(
                "evolve [dt: ${1:1/120}, from: ${2:0s}, to: ${3:4s}] {\n    pub state ${4:x} = ${5:0}\n    ${6:}\n}"
                    .to_string(),
            ),
        },
        CompletionItem {
            label: "sequence".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Sequence block".to_string()),
            detail_message: Some(CompletionDetail::SequenceBlock),
            documentation: Some("Compose calls and assignments in sequence".to_string()),
            insert_text: Some("sequence {\n    ${1:}\n}".to_string()),
        },
        CompletionItem {
            label: "stagger".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Stagger block".to_string()),
            detail_message: Some(CompletionDetail::StaggerBlock),
            documentation: Some("Offset child plans by a shared interval".to_string()),
            insert_text: Some("stagger [${1:150ms}] {\n    ${2:}\n}".to_string()),
        },
    ]
});

static KEYWORD_COMPLETIONS: LazyLock<Vec<CompletionItem>> = LazyLock::new(|| {
    SymbolTable::build_from_ast(&[])
        .all_keywords()
        .map(|kw| {
            let doc = animatix_syntax::builtins::keyword_documentation(kw);
            CompletionItem {
                label: kw.to_string(),
                kind: CompletionKind::Keyword,
                detail: Some("Keyword".to_string()),
                detail_message: Some(CompletionDetail::Keyword),
                documentation: Some(doc.to_string()),
                insert_text: None,
            }
        })
        .collect()
});

pub(super) fn snippet_completions() -> Vec<CompletionItem> {
    SNIPPET_COMPLETIONS.clone()
}

/// Expose all snippet completions for external consumers (e.g. insertion palette).
pub fn all_snippets() -> Vec<CompletionItem> {
    snippet_completions()
}

/// Keyword completions with documentation.
pub(super) fn keyword_completions(symbols: &SymbolTable) -> Vec<CompletionItem> {
    if symbols.all_keywords().next().is_none() {
        return Vec::new();
    }
    KEYWORD_COMPLETIONS.clone()
}

/// Type completions with documentation.
pub(super) fn type_completions(
    symbols: &SymbolTable,
    manifest: &ExtensionManifest,
    parent: Option<&str>,
    slot: animatix_core::actor_query::Slot,
) -> Vec<CompletionItem> {
    let parent_is_captions = parent
        .and_then(animatix_core::builtins::caps_for_type)
        .is_some_and(|caps| caps.is_captions());
    symbols
        .all_types()
        .filter(|ty| {
            !animatix_core::builtins::caps_for_type(ty).is_some_and(|caps| caps.caption_cue)
                || parent_is_captions
        })
        .filter(|ty| {
            if manifest.effects.iter().any(|effect| effect.name == *ty) {
                !slot.accepts_effect().is_denied()
            } else {
                !slot.accepts(ty).is_denied()
            }
        })
        .map(|ty| {
            let (detail, doc, detail_message) = manifest
                .primitives
                .iter()
                .find(|primitive| primitive.type_name == ty)
                .map(|primitive| {
                    (
                        primitive.category.label().to_string(),
                        format!("{} ({})", primitive.display_name, primitive.category.label()),
                        None,
                    )
                })
                .unwrap_or_else(|| {
                    (
                        "Type".to_string(),
                        symbols.doc_of(ty).unwrap_or("Unknown type.").to_string(),
                        Some(CompletionDetail::Type),
                    )
                });
            CompletionItem {
                label: ty.to_string(),
                kind: CompletionKind::Type,
                detail: Some(detail),
                detail_message,
                documentation: Some(doc),
                insert_text: None,
            }
        })
        .collect()
}

/// Label completions (actor names, let bindings).
pub(super) fn label_completions(symbols: &SymbolTable) -> Vec<CompletionItem> {
    symbols
        .labels
        .iter()
        .map(|(name, info)| {
            let (detail, detail_message) = match info.kind {
                LabelKind::Actor => (
                    info.ty.as_ref().map(|t| format!("Actor: {}", t)),
                    info.ty.clone().map(CompletionDetail::Actor),
                ),
                LabelKind::Let => (Some("Variable".to_string()), Some(CompletionDetail::Variable)),
                LabelKind::For => {
                    (Some("Loop variable".to_string()), Some(CompletionDetail::LoopVariable))
                },
                LabelKind::Always => {
                    (Some("Always block".to_string()), Some(CompletionDetail::AlwaysBlock))
                },
                LabelKind::Component => {
                    (Some("Component".to_string()), Some(CompletionDetail::Component))
                },
                LabelKind::State => {
                    (Some("State variable".to_string()), Some(CompletionDetail::Variable))
                },
            };
            CompletionItem {
                label: name.clone(),
                kind: CompletionKind::Label,
                detail,
                detail_message,
                documentation: None,
                insert_text: None,
            }
        })
        .collect()
}

static EVOLVE_MODIFIER_COMPLETIONS: LazyLock<Vec<CompletionItem>> = LazyLock::new(|| {
    [
        (
            "dt",
            "Fixed simulation integration step size in seconds (e.g. `1/120` or `0.01`).",
            "dt: ",
        ),
        ("from", "Simulation start time on the timeline (e.g. `0s`).", "from: "),
        (
            "to",
            "Simulation end time on the timeline (mutually exclusive with `duration`).",
            "to: ",
        ),
        (
            "duration",
            "Simulation duration from `from` (mutually exclusive with `to`).",
            "duration: ",
        ),
        (
            "sample_rate",
            "Output sampling rate in Hz for baked simulation tracks.",
            "sample_rate: ",
        ),
    ]
    .into_iter()
    .map(|(name, help, insert)| CompletionItem {
        label: name.to_string(),
        kind: CompletionKind::Parameter,
        detail: Some("Evolve modifier".to_string()),
        detail_message: Some(CompletionDetail::Modifier),
        documentation: Some(help.to_string()),
        insert_text: Some(insert.to_string()),
    })
    .collect()
});

static EVOLVE_BODY_COMPLETIONS: LazyLock<Vec<CompletionItem>> = LazyLock::new(|| {
    vec![
        CompletionItem {
            label: "state".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("State variable".to_string()),
            detail_message: None,
            documentation: Some(
                "Declare a private persistent state variable at the top of an `evolve` block."
                    .to_string(),
            ),
            insert_text: Some("state ${1:name} = ${2:0}".to_string()),
        },
        CompletionItem {
            label: "pub state".to_string(),
            kind: CompletionKind::Snippet,
            detail: Some("Exported state variable".to_string()),
            detail_message: None,
            documentation: Some(
                "Declare an exported read-only state variable at the top of an `evolve` block, readable from `always` and `:=`."
                    .to_string(),
            ),
            insert_text: Some("pub state ${1:name} = ${2:0}".to_string()),
        },
        CompletionItem {
            label: "prev".to_string(),
            kind: CompletionKind::Callable,
            detail: Some("fn prev(state) -> T".to_string()),
            detail_message: None,
            documentation: Some(
                "Read a declared `state` variable's value from the previous simulation step."
                    .to_string(),
            ),
            insert_text: Some("prev(".to_string()),
        },
        CompletionItem {
            label: "dt".to_string(),
            kind: CompletionKind::Label,
            detail: Some("Num · simulation step".to_string()),
            detail_message: None,
            documentation: Some(
                "Fixed integration time step size in seconds for this `evolve` block.".to_string(),
            ),
            insert_text: None,
        },
        CompletionItem {
            label: "elapsed".to_string(),
            kind: CompletionKind::Label,
            detail: Some("Num · elapsed time".to_string()),
            detail_message: None,
            documentation: Some(
                "Seconds elapsed since the start (`from`) of this `evolve` block.".to_string(),
            ),
            insert_text: None,
        },
        CompletionItem {
            label: "t".to_string(),
            kind: CompletionKind::Label,
            detail: Some("Num · timeline time".to_string()),
            detail_message: None,
            documentation: Some(
                "Current absolute timeline time in seconds (`from + elapsed`).".to_string(),
            ),
            insert_text: None,
        },
    ]
});

/// Modifier completions inside `evolve [...]`.
pub(super) fn evolve_modifier_completions() -> Vec<CompletionItem> {
    EVOLVE_MODIFIER_COMPLETIONS.clone()
}

/// Contextual completions inside an `evolve { ... }` block body.
pub(super) fn evolve_body_completions() -> Vec<CompletionItem> {
    EVOLVE_BODY_COMPLETIONS.clone()
}

/// Documentation for an `evolve [...]` modifier key.
pub(crate) fn evolve_modifier_documentation(name: &str) -> Option<&'static str> {
    match name {
        "dt" => Some("Fixed simulation integration step size in seconds (e.g. `1/120` or `0.01`)."),
        "from" => Some("Simulation start time on the timeline (e.g. `0s`)."),
        "to" => Some("Simulation end time on the timeline (mutually exclusive with `duration`)."),
        "duration" => Some("Simulation duration from `from` (mutually exclusive with `to`)."),
        "sample_rate" => Some("Output sampling rate in Hz for baked simulation tracks."),
        _ => None,
    }
}

/// Hover documentation for built-in inputs and helpers inside an `evolve { ... }` block.
pub(crate) fn evolve_builtin_hover(name: &str) -> Option<&'static str> {
    match name {
        "prev" => Some(
            "**Callable** `prev(state) -> T`

Read a declared `state` variable's value from the previous simulation step.",
        ),
        "dt" => Some(
            "**Simulation input** `dt`

Type: Num

Fixed integration time step size in seconds for this `evolve` block.",
        ),
        "elapsed" => Some(
            "**Simulation input** `elapsed`

Type: Num

Seconds elapsed since the start (`from`) of this `evolve` block.",
        ),
        "t" => Some(
            "**Simulation input** `t`

Type: Num

Current absolute timeline time in seconds (`from + elapsed`).",
        ),
        _ => None,
    }
}
