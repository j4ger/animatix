use super::*;
use crate::ast::Expr;
use crate::timeline::EntityId;
use crate::timeline::projection::SpaceSource;

fn resolve_actor_label(expr: &Expr, env: &crate::timeline::Environment) -> Option<String> {
    match crate::timeline::evaluate_expr(expr, env) {
        Ok(Value::ActorRef(actor)) => Some(actor.label().to_owned()),
        Err(_) if !matches!(expr, Expr::Str(_)) => {
            crate::timeline::lookup::parse_actor_ref_literal(expr)
                .filter(|label| env.get_path(label).is_none())
        },
        _ => None,
    }
}

fn resolve_entity(world: &crate::timeline::World, label: &str) -> Option<EntityId> {
    world.get_id(label).or_else(|| {
        let parts: Vec<_> = label.split('.').collect();
        world.resolve_path(&parts).and_then(|resolved| world.get_id(&resolved))
    })
}

fn enclosing_space(world: &crate::timeline::World, mut id: EntityId) -> Option<EntityId> {
    loop {
        if world.geometry(id).projection.as_deref().is_some_and(|p| p.is_space()) {
            return Some(id);
        }
        id = world.hierarchy(id).parent?;
    }
}

fn is_strict_descendant(
    world: &crate::timeline::World,
    mut candidate: EntityId,
    ancestor: EntityId,
) -> bool {
    while let Some(parent) = world.hierarchy(candidate).parent {
        if parent == ancestor {
            return true;
        }
        candidate = parent;
    }
    false
}

impl Timeline {
    pub(super) fn set_space_source(
        &mut self,
        id: EntityId,
        props: &[Property],
        env: &crate::timeline::Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let source_prop = props.iter().rev().find(|prop| prop.name == "source");
        let hide_prop = props.iter().rev().find(|prop| prop.name == "hide");
        if source_prop.is_none() && hide_prop.is_none() {
            return;
        }
        let subject_root = self.world.label(id).unwrap_or_default().to_string();
        let Some(source_prop) = source_prop else {
            if let Some(hide_prop) = hide_prop {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        "Space3D hide requires source",
                    )
                    .with_subject(format!("{subject_root}.hide"))
                    .with_byte_span(hide_prop.value_span),
                );
            }
            return;
        };

        let Some(source_label) = resolve_actor_label(&source_prop.value, env) else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    "Space3D source must reference a Space3D or a 3D actor inside a Space3D",
                )
                .with_subject(format!("{subject_root}.source"))
                .with_byte_span(source_prop.value_span),
            );
            return;
        };

        let mut hide_labels = Vec::new();
        if let Some(hide_prop) = hide_prop {
            match &hide_prop.value {
                Expr::List(items) => {
                    for item in items {
                        if let Some(lbl) = resolve_actor_label(item, env) {
                            hide_labels.push(lbl);
                        } else {
                            diagnostics.push(
                                Diagnostic::error(
                                    DiagnosticCode::InvalidPropertyValue,
                                    DiagnosticPhase::Build,
                                    "Space3D hide entries must be actor references",
                                )
                                .with_subject(format!("{subject_root}.hide"))
                                .with_byte_span(hide_prop.value_span),
                            );
                        }
                    }
                },
                _ => {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidPropertyValue,
                            DiagnosticPhase::Build,
                            "Space3D hide expects a list of actor references like {a, b}",
                        )
                        .with_subject(format!("{subject_root}.hide"))
                        .with_byte_span(hide_prop.value_span),
                    );
                },
            }
        }

        if let Some(proj) = std::sync::Arc::make_mut(&mut self.world)
            .geometry_mut(id)
            .projection
            .as_deref_mut()
        {
            proj.space_source = Some(Box::new(SpaceSource {
                source_label,
                hide_labels,
                owner_space: None,
                source_target: None,
                hide_ids: Vec::new(),
            }));
        }
    }
}

pub(in crate::timeline::build) fn bind_space_sources(
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let world = std::sync::Arc::make_mut(&mut timeline.world);
    let spaces: Vec<EntityId> = world
        .tracks
        .iter()
        .filter_map(|(_, id)| {
            world
                .geometry(id)
                .projection
                .as_deref()
                .filter(|p| p.is_space() && p.space_source.is_some())
                .map(|_| id)
        })
        .collect();

    for space_id in spaces {
        let space_label = world.label(space_id).unwrap_or_default().to_string();
        if !world.hierarchy(space_id).children.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    "Space3D with source cannot declare 3D child actors",
                )
                .with_subject(format!("{space_label}.source")),
            );
        }

        let (source_label, hide_labels) = {
            let src = world
                .geometry(space_id)
                .projection
                .as_deref()
                .and_then(|p| p.space_source.as_deref())
                .expect("collected derived spaces");
            (src.source_label.clone(), src.hide_labels.clone())
        };

        let Some(target_id) = resolve_entity(world, &source_label) else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Space3D source '{source_label}' was not found"),
                )
                .with_subject(format!("{space_label}.source")),
            );
            continue;
        };

        if target_id == space_id {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    "Space3D source cannot reference itself",
                )
                .with_subject(format!("{space_label}.source")),
            );
            continue;
        }

        let target_proj = world.geometry(target_id).projection.as_deref();
        let Some(target_proj) = target_proj else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Space3D source '{source_label}' must be a Space3D or 3D actor"),
                )
                .with_subject(format!("{space_label}.source")),
            );
            continue;
        };

        if target_proj.is_light() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Space3D source '{source_label}' cannot be a light actor"),
                )
                .with_subject(format!("{space_label}.source")),
            );
            continue;
        }

        let Some(owner_space) = enclosing_space(world, target_id) else {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Space3D source '{source_label}' is not inside a Space3D"),
                )
                .with_subject(format!("{space_label}.source")),
            );
            continue;
        };

        if owner_space == space_id {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    "Space3D source cannot reference a descendant of itself",
                )
                .with_subject(format!("{space_label}.source")),
            );
            continue;
        }

        if world
            .geometry(owner_space)
            .projection
            .as_deref()
            .is_some_and(|p| p.space_source.is_some())
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Space3D source '{source_label}' cannot chain from another derived Space3D"
                    ),
                )
                .with_subject(format!("{space_label}.source")),
            );
            continue;
        }

        let mut hide_ids = Vec::with_capacity(hide_labels.len());
        for h_label in &hide_labels {
            let Some(hid) = resolve_entity(world, h_label) else {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("Space3D hide target '{h_label}' was not found"),
                    )
                    .with_subject(format!("{space_label}.hide")),
                );
                continue;
            };
            if hid == target_id {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!("Space3D hide target '{h_label}' cannot be the source itself"),
                    )
                    .with_subject(format!("{space_label}.hide")),
                );
                continue;
            }
            if !is_strict_descendant(world, hid, target_id) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Space3D hide target '{h_label}' must be a descendant of '{source_label}'"
                        ),
                    )
                    .with_subject(format!("{space_label}.hide")),
                );
                continue;
            }
            if !hide_ids.contains(&hid) {
                hide_ids.push(hid);
            }
        }

        if let Some(src) = world
            .geometry_mut(space_id)
            .projection
            .as_deref_mut()
            .and_then(|p| p.space_source.as_deref_mut())
        {
            src.owner_space = Some(owner_space);
            src.source_target = Some(target_id);
            src.hide_ids = hide_ids;
        }
    }
}
