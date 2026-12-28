//! Top-level scenes, keyframes, configuration and transitions.

use chumsky::input::MapExtra;
use chumsky::prelude::*;

use super::common::{self, ModifiersParser, PropertyParser, TimeParser};
use super::token_parser::*;
use crate::ast::*;
use crate::occurrence::OccurrenceKind;
use crate::token::TokenKind;

/// Build the top-level parser combining all top-level constructs.
pub(crate) fn parser<'src>(
    stmt: common::StmtParser<'src>,
    property: PropertyParser<'src>,
    keyframe_modifiers: ModifiersParser<'src>,
    transitions: ModifiersParser<'src>,
    expr: common::ExprParser<'src>,
    time: TimeParser<'src>,
    source: common::SourceIndex<'src>,
) -> Boxed<'src, 'src, common::StrInput<'src>, Vec<Stmt>, common::ParserExtra<'src>> {
    let config_props = property
        .clone()
        .separated_by(comma())
        .allow_trailing()
        .collect::<Vec<_>>()
        .delimited_by(lbrace(), rbrace());

    let config_stmt = keyword("config")
        .ignore_then(config_props)
        .map(|settings| Stmt::Config {
            settings,
            span: None,
        })
        .labelled("config")
        .as_context();

    let scene_ref = common::ident_occ(OccurrenceKind::Scene)
        .clone()
        .separated_by(colon_colon())
        .collect::<Vec<_>>()
        .map(|parts: Vec<String>| parts.join("::"));

    let play_stmt = keyword("play")
        .ignore_then(scene_ref)
        .then(transitions)
        .map(|(scene_name, mut mods)| {
            let transition = parse_transition_from_modifiers(&mut mods);
            Stmt::Play {
                scene_name,
                transition,
                span: None,
            }
        })
        .labelled("play statement");

    let scene_source = source.clone();
    let scene_decl = hash()
        .ignore_then(common::ident_decl_occ(OccurrenceKind::Scene).clone())
        .map_with(move |name, extra| Stmt::Scene {
            name,
            config: vec![],
            body: vec![],
            span: common::source_span(&scene_source, extra.span()),
        })
        .labelled("scene declaration")
        .as_context();

    let keyframe_source = source.clone();
    let cue_name = hash()
        .ignore_then(select! { TokenKind::Ident(name) if name == "cue" => () })
        .ignore_then(colon())
        .ignore_then(ident().labelled("cue name"))
        .map_with(|name, extra| {
            crate::occurrence::record_header(extra.span(), crate::highlight::HeaderKind::Cue);
            name
        });
    let keyframe =
        common::keyframe_header(
            expr,
            time,
            keyframe_modifiers,
            crate::highlight::HeaderKind::Keyframe,
        )
        .then(cue_name.repeated().collect::<Vec<_>>())
        .then(common::scoped(stmt.clone().repeated().collect::<Vec<_>>()))
        .map_with(
            move |((header, names), body),
                  extra: &mut MapExtra<
                'src,
                '_,
                common::StrInput<'src>,
                common::ParserExtra<'src>,
            >| {
                let span = common::source_span(&keyframe_source, extra.span());
                let cue_group = (!names.is_empty()).then(|| {
                    Box::new(CueGroup {
                        preceding: Vec::new(),
                        names,
                    })
                });
                match header {
                    common::ParsedKeyframeHeader::Absolute { time, modifiers } => Stmt::Keyframe {
                        time,
                        modifiers,
                        cue_group,
                        body,
                        span,
                    },
                    common::ParsedKeyframeHeader::Relative { offset, modifiers } => {
                        Stmt::RelativeKeyframe {
                            offset,
                            modifiers,
                            cue_group,
                            body,
                            span,
                        }
                    },
                    common::ParsedKeyframeHeader::RelativeEnd {
                        offset,
                        negative,
                        modifiers,
                    } => Stmt::RelativeEndKeyframe {
                        offset,
                        negative,
                        modifiers,
                        cue_group,
                        body,
                        span,
                    },
                }
            },
        )
        .labelled("keyframe");

    let narration = select! { TokenKind::Comment(marker) => marker }
        .map_with(move |marker, extra| (marker, common::source_span(&source, extra.span())))
        .then(common::scoped(stmt.clone().repeated().collect::<Vec<_>>()))
        .map(|((marker, span), body)| Stmt::Keyframe {
            time: Time::SpeechMarker {
                track: crate::narration::TRACK.into(),
                marker,
                offset_ms: 0,
            },
            modifiers: Vec::new(),
            cue_group: None,
            body,
            span,
        });

    // Resume at a top-level statement start so one error doesn't hide the
    // rest of the file from the analyzer.
    let statement_start = select! {
        TokenKind::Hash | TokenKind::Comment(_) => (),
        TokenKind::Keyword(k) if matches!(k.as_str(), "config" | "play" | "component" | "pub") => (),
        TokenKind::Ident(_) => (),
        TokenKind::LBrace => (),
        TokenKind::RBrace => (),
    };

    choice((
        common::step_marker(),
        keyframe,
        narration,
        scene_decl,
        play_stmt,
        config_stmt,
        stmt.map(|s| match s {
            Stmt::Expr {
                expr: Expr::Call(..),
                ..
            }
            | Stmt::Sequence { .. }
            | Stmt::Stagger { .. } => Stmt::Keyframe {
                time: Time::Seconds(0.0),
                modifiers: Vec::new(),
                cue_group: None,
                body: vec![s],
                span: None,
            },
            other => other,
        }),
    ))
    // any() consumes at least one token so repeated recovery always advances.
    .recover_with(skip_then_retry_until(any().ignored(), statement_start))
    .repeated()
    .collect::<Vec<_>>()
    .map(|flat| group_scenes(group_cue_headers(prefer_explicit_keyframes(flat))))
    .boxed()
}

fn group_cue_headers(flat: Vec<Stmt>) -> Vec<Stmt> {
    let mut result = Vec::with_capacity(flat.len());
    for mut stmt in flat {
        if let Stmt::Keyframe {
            cue_group: Some(group),
            ..
        }
        | Stmt::RelativeKeyframe {
            cue_group: Some(group),
            ..
        }
        | Stmt::RelativeEndKeyframe {
            cue_group: Some(group),
            ..
        } = &mut stmt
        {
            while let Some(header) = result.last().and_then(empty_time_header) {
                group.preceding.push(header);
                result.pop();
            }
            group.preceding.reverse();
        }
        result.push(stmt);
    }
    result
}

fn empty_time_header(stmt: &Stmt) -> Option<CueHeader> {
    match stmt {
        Stmt::Keyframe {
            time,
            modifiers,
            body,
            cue_group: None,
            ..
        } if body.is_empty()
            && !matches!(time, Time::SpeechMarker { marker, .. } if crate::narration::is_implicit_anchor(marker)) =>
        {
            Some(CueHeader::Absolute {
                time: time.clone(),
                modifiers: modifiers.clone(),
            })
        },
        Stmt::RelativeKeyframe {
            offset,
            modifiers,
            body,
            cue_group: None,
            ..
        } if body.is_empty() => Some(CueHeader::Relative {
            offset: offset.clone(),
            modifiers: modifiers.clone(),
        }),
        Stmt::RelativeEndKeyframe {
            offset,
            negative,
            modifiers,
            body,
            cue_group: None,
            ..
        } if body.is_empty() => Some(CueHeader::RelativeEnd {
            offset: offset.clone(),
            negative: *negative,
            modifiers: modifiers.clone(),
        }),
        _ => None,
    }
}

fn prefer_explicit_keyframes(flat: Vec<Stmt>) -> Vec<Stmt> {
    let mut result = Vec::with_capacity(flat.len());
    for mut statement in flat {
        if let Stmt::Keyframe {
            time: Time::SpeechMarker { marker, .. },
            body,
            ..
        } = &mut statement
            && crate::narration::is_implicit_anchor(marker)
            && let Some(previous) = result.last_mut()
        {
            let previous_body = match previous {
                Stmt::Keyframe { time, body, .. } if !matches!(&*time, Time::SpeechMarker { marker, .. } if crate::narration::is_implicit_anchor(marker)) => {
                    Some(body)
                },
                Stmt::RelativeKeyframe { body, .. } | Stmt::RelativeEndKeyframe { body, .. } => {
                    Some(body)
                },
                _ => None,
            };
            if let Some(previous_body) = previous_body.filter(|body| body.is_empty()) {
                std::mem::swap(previous_body, body);
            }
        }
        result.push(statement);
    }
    result
}

/// After parsing, group flat statements into scenes.
pub fn group_scenes(flat: Vec<Stmt>) -> Vec<Stmt> {
    let has_scenes = flat.iter().any(|s| matches!(s, Stmt::Scene { .. }));
    if !has_scenes {
        return flat;
    }

    let mut result: Vec<Stmt> = Vec::new();
    let mut current_scene: Option<Stmt> = None;

    for stmt in flat {
        match stmt {
            Stmt::Scene {
                name,
                config: _,
                body: _,
                span,
            } => {
                if let Some(scene) = current_scene.take() {
                    result.push(scene);
                }
                current_scene = Some(Stmt::Scene {
                    name,
                    config: vec![],
                    body: vec![],
                    span,
                });
            },
            Stmt::Config { .. } => {
                // Scene config applies even after a leading import. Leaving
                // it in the body would make duration fall back to keyframes.
                if let Some(Stmt::Scene { ref mut config, .. }) = current_scene
                    && let Stmt::Config { settings, .. } = stmt
                {
                    config.extend(settings);
                    continue;
                }
                result.push(stmt);
            },
            other => {
                if let Some(Stmt::Scene { ref mut body, .. }) = current_scene {
                    body.push(other);
                } else {
                    result.push(other);
                }
            },
        }
    }

    if let Some(scene) = current_scene {
        result.push(scene);
    }

    result
}

/// Convert play statement modifiers into a `Transition` descriptor.
pub(crate) fn parse_transition_from_modifiers(
    modifiers: &mut Vec<Modifier>,
) -> Option<crate::ast::Transition> {
    let mut transition_id: Option<String> = None;
    let mut duration_ms: u64 = 0;

    // Extract named ease (including cubic-bezier) before the identifier-only
    // loop. Keep invalid values for build diagnostics.
    let easing = common::extract_easing(modifiers).unwrap_or(crate::easing::Easing::Linear);

    for m in modifiers.iter() {
        match (&m.name, &m.value) {
            (None, Expr::Ident(name))
                if transition_id.is_none() && crate::transition_registry::find(name).is_some() =>
            {
                transition_id = Some(name.clone());
            },
            (None, Expr::Duration(seconds)) if duration_ms == 0 => {
                duration_ms = (seconds * 1000.0).round() as u64;
            },
            _ => {},
        }
    }

    transition_id.map(|id| crate::ast::Transition {
        id,
        duration_ms,
        easing,
    })
}
