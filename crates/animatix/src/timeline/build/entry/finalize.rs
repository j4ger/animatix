//! Freeze and derive scene-wide state after validation.

use super::*;

/// Freeze the environment before read-only audits; collect legend entries
/// before idle-generated actors and link carry-injected hierarchy last.
pub(super) fn finalize_assets_legend(timeline: &mut Timeline, diagnostics: &mut Vec<Diagnostic>) {
    super::bar_captions::prepare(timeline, diagnostics);
    timeline.env.materialize_seeded_actors();
    timeline.eval_caches.build_lookup_index.replace(None);
    timeline
        .env
        .bind_world_actor_refs(&timeline.world, !timeline.modifier_programs.is_empty());
    actor_captures::rebind_plot_actor_captures(timeline);
    // Share the frozen base with frame environments rather than copying entries.
    let mut frozen_base = timeline.env.base.as_deref().cloned().unwrap_or_default();
    frozen_base.extend(std::mem::take(&mut timeline.env.overrides));
    if !timeline.modifier_programs.is_empty() {
        timeline.env.numeric_closures =
            crate::timeline::modifier_runtime::ir::numeric_closure::compile_frozen(
                &timeline.env,
                &mut frozen_base,
                &timeline.variable_tracks,
            );
    }
    timeline.env_base = std::sync::Arc::new(frozen_base);
    timeline.env.base = Some(std::sync::Arc::clone(&timeline.env_base));

    timeline.resolve_focus_cues(diagnostics);
    super::validate::validate_duration_and_seam(timeline, diagnostics);

    // Resolve Callout targets after forward declarations are available.
    for (label, id) in timeline.world.tracks.iter() {
        if timeline.world.caps(id).callout {
            use crate::timeline::TrackAccessor;
            let target = timeline
                .world
                .geometry(id)
                .extras()
                .map(|e| e.callout_target.get(0, String::new()))
                .unwrap_or_default();
            let target_exists = if target.is_empty() || timeline.world.tracks.contains_key(&target)
            {
                true
            } else if target.contains('.') {
                let segments: Vec<&str> = target.split('.').collect();
                timeline.world.resolve_path(&segments).is_some()
            } else {
                false
            };
            if !target_exists {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::CalloutTargetNotFound,
                        DiagnosticPhase::Build,
                        format!(
                            "Callout '{}' has target '{}', but no actor with that label exists.",
                            label, target
                        ),
                    )
                    .with_subject(label),
                );
            }
        }
    }

    // The camera applies once per root. Diagnose ineffective `camera_follow`
    // on nested actors instead of letting their intended HUDs move.
    for (label, id) in timeline.world.tracks.iter() {
        let meta = timeline.world.meta(id);
        let camera_follow = meta.camera_follow;
        let parallax = meta.parallax;
        if !camera_follow && !timeline.world.is_root(id) {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InapplicableProperty,
                    DiagnosticPhase::Build,
                    format!(
                        "'{label}' declares `camera_follow: false` but is not a root actor, so \
                         the scene camera still moves it with its parent; move it to the top \
                         level of the scene to pin it to the viewport."
                    ),
                )
                .with_subject(label),
            );
        } else if parallax != 1.0 && !timeline.world.is_root(id) {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InapplicableProperty,
                    DiagnosticPhase::Build,
                    format!(
                        "'{label}' declares `parallax: {}` but is not a root actor, so \
                         the scene camera moves it with its parent; move it to the top \
                         level of the scene to apply parallax.",
                        parallax
                    ),
                )
                .with_subject(label),
            );
        }
    }

    // Scan after forward declarations, generated actors, and carry injection.
    // Legend entries are derived per scene and never carried.
    let legend_ids = timeline
        .world
        .tracks
        .iter()
        .filter(|&(_, id)| timeline.world.caps(id).legend_host)
        .map(|(_, id)| id)
        .collect::<Vec<_>>();
    if !legend_ids.is_empty() {
        let entries = crate::timeline::legend::scan_legend_entries(&timeline.world);
        for id in legend_ids {
            timeline.world.ensure_legend(id).entries = entries.clone();
        }
    }

    let referenced: std::collections::HashSet<String> =
        timeline.asset_cache.asset_usage().map(|(path, _)| path.clone()).collect();
    std::sync::Arc::make_mut(&mut timeline.asset_cache).prune_unreferenced(&referenced);

    // Bake seamless tracks for the `float` and `breath` idle presets.
    synthesize_idle_tracks(timeline);

    timeline.pause_points.sort_unstable();
    timeline.pause_points.dedup();

    // Precompute modifier camera targeting and prime the first-frame capability scans.
    timeline.modifiers_address_camera = Timeline::stmts_address_camera(&timeline.modifiers);
    timeline.modifiers_write_solo = Timeline::stmts_write_solo(&timeline.modifiers);
    timeline.needs_filter_backend();
    timeline.is_blend_used();
    timeline.is_camera_used();
    timeline.is_camera_exempt_present();
    // The lowered IR is the only frame-time consumer of `always` bodies. Drop
    // the raw statements once every build-time reader (validation, handoff
    // baking, capability scans) has run, so the compiled timeline does not keep
    // the source AST alive.
    if !timeline.modifiers.is_empty() && !timeline.modifier_programs.is_empty() {
        timeline.modifiers.clear();
        timeline.modifiers.shrink_to_fit();
    }
    // Resolve children inserted outside `World::spawn`, including carried actors.
    timeline.world.finish_hierarchy();
    timeline.finalize_shared_graph_color_scales();
    // Validate Colorbar target actors after full hierarchy resolution.
    for (label, id) in timeline.world.tracks.iter() {
        if timeline.world.actor_types.get(id).as_ref() == "Colorbar" {
            use crate::timeline::TrackAccessor;
            let target = timeline
                .world
                .geometry(id)
                .extras()
                .map(|e| e.callout_target.get(0, String::new()))
                .unwrap_or_default();
            if !target.is_empty() && timeline.resolve_actor_id(&target).is_none() {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Colorbar '{label}' has target '{target}', but no actor with that label exists."
                        ),
                    )
                    .with_subject(format!("{label}.target")),
                );
            }
        }
    }
    timeline.validate_snapshot_sources(diagnostics);
    timeline.index_contact_shadows(diagnostics);
    super::super::actor::bind_mask_clips(timeline, diagnostics);
    super::validate::validate_opacity_isolation(timeline, diagnostics);
    timeline.finalize_relative_bindings(diagnostics);
    bind_actor_points(timeline, diagnostics);
    if let Some(source) = timeline.modifier_programs.first().cloned() {
        timeline.prepared_modifiers =
            crate::timeline::modifier_runtime::ir::prepared::prepare(timeline, source);
    }
    timeline.resolve_audio_volume_envelopes();
}

fn bind_actor_points(timeline: &mut Timeline, diagnostics: &mut Vec<Diagnostic>) {
    use crate::timeline::actor_points::track::bind_track;
    let world = &mut timeline.world;
    let tracks = &world.tracks;
    let hierarchy = &world.hierarchy;
    let find_label = |label: &str| {
        if let Some(id) = tracks.get_id(label) {
            return Some(id);
        }
        let (root, rest) = label.split_once('.')?;
        rest.split('.').try_fold(tracks.get_id(root)?, |parent, name| {
            hierarchy.get(parent).children.iter().copied().find(|id| {
                tracks
                    .get_label(*id)
                    .is_some_and(|label| label.rsplit('.').next() == Some(name))
            })
        })
    };
    let mut point_refs = std::collections::HashSet::new();
    let mut find = |label: &str, point| {
        let id = find_label(label)?;
        point_refs.insert((id, point));
        Some(id)
    };
    for (scope, id) in tracks.iter() {
        let geometry = world.geometry.get_mut(id);
        for track in geometry
            .extras
            .as_deref_mut()
            .into_iter()
            .flat_map(|e| [&mut e.connector_from, &mut e.connector_to].into_iter().flatten())
        {
            bind_connector_point(&mut track.default_value, &mut find);
            for key in track.keyframes.as_mut_slice() {
                bind_connector_point(&mut key.payload.0, &mut find);
            }
        }
        if let Some(shape) = world.shape.get_mut(id) {
            for (name, track) in [
                ("from", &mut shape.from_anchor),
                ("to", &mut shape.to_anchor),
            ] {
                if let Some(track) = track {
                    bind_track(track, &mut |label, point| {
                        find(label, point).or_else(|| {
                            diagnostics.push(
                                Diagnostic::error(
                                    DiagnosticCode::UnknownTargetPath,
                                    DiagnosticPhase::Build,
                                    format!("Point refers to unknown actor '{label}'"),
                                )
                                .with_subject(format!("{scope}.{name}")),
                            );
                            None
                        })
                    });
                }
            }
        }
        let Some(effects) = world.effects.get_mut(id) else {
            continue;
        };
        for stage in &mut effects.stages {
            let Some(center) = &mut stage.center else {
                continue;
            };
            let mut missing = std::collections::BTreeSet::new();
            let mut resolve = |label: &str, point| {
                let id = find(label, point);
                if id.is_none() {
                    missing.insert(label.to_owned());
                }
                id
            };
            bind_track(center, &mut resolve);
            for label in missing {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::UnknownTargetPath,
                        DiagnosticPhase::Build,
                        format!("Vignette center refers to unknown actor '{label}'"),
                    )
                    .with_subject(format!("{scope}.{}.center", stage.label)),
                );
            }
        }
    }
    timeline.prime_actor_points(point_refs);
}

fn bind_connector_point(
    endpoint: &mut crate::timeline::ConnectorEndpoint,
    find: &mut impl FnMut(&str, crate::timeline::ActorPoint) -> Option<crate::timeline::EntityId>,
) {
    use crate::timeline::{ActorPoint, ConnectorEndpoint};
    match endpoint {
        ConnectorEndpoint::Target {
            actor,
            anchor: Some(anchor),
            offset,
        } => {
            let point = ActorPoint::Bounds(*anchor);
            *endpoint = ConnectorEndpoint::BoundActor {
                id: find(actor, point),
                actor: std::mem::take(actor),
                point,
                offset: *offset,
            };
        },
        ConnectorEndpoint::BoundActor {
            actor, id, point, ..
        } => *id = find(actor, *point),
        _ => {},
    }
}
