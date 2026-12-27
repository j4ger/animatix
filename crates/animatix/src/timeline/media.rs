use super::property_engine::{PropertyValue, parse_property_value};
use super::property_registry::{ActorField, lookup_property};
use super::{
    AudioSegment, DEFAULT_LAYOUT_HALF_SIZE, Diagnostic, Easing, EntityId, Environment, Timeline,
    TrackAccessor, World, apply_explicit_position_binding, evaluate_expr_with_lookup_diagnostic,
};
use crate::ast::Property;
use crate::diagnostics::{DiagnosticCode, DiagnosticPhase};
use crate::timeline::Value;

fn push_media_load_failure_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
    url: &str,
    message: String,
) {
    diagnostics.push(
        Diagnostic::error(DiagnosticCode::MediaLoadFailure, DiagnosticPhase::Build, message)
            .with_subject(subject)
            .with_path(url),
    );
}

#[allow(clippy::too_many_arguments)]
fn seed_svg_track(
    world: &mut World,
    id: EntityId,
    asset_cache: &mut crate::timeline::assets::AssetCache,
    diagnostics: &mut Vec<Diagnostic>,
    subject_label: &str,
    url: &str,
    node_id: Option<&str>,
    scale: f32,
    time_ms: u64,
) {
    if url.is_empty() {
        return;
    }

    let first_svg_seed = world.svg_payload(id).is_none_or(|s| s.svg_paths.is_empty());

    let loaded = match node_id.filter(|s| !s.is_empty()) {
        Some(node) => {
            #[cfg(feature = "svg")]
            {
                asset_cache
                    .load_svg_node_for(url, node, subject_label)
                    .map(|n| (n.paths, Some(n.part_offset)))
            }
            #[cfg(not(feature = "svg"))]
            {
                let _ = node;
                Err("SVG assets require the 'svg' feature (disabled in this build)".to_string())
            }
        },
        None => asset_cache.load_svg_for(url, subject_label).map(|p| (p, None::<[f32; 2]>)),
    };

    match loaded {
        Ok((mut parsed_paths, part_offset)) => {
            if scale != 1.0 {
                let affine = kurbo::Affine::scale(scale as f64);
                for path in &mut parsed_paths {
                    std::sync::Arc::make_mut(&mut path.path).apply_affine(affine);
                }
            }
            #[cfg(feature = "svg")]
            let measured_half_size = crate::timeline::svg::measure_svg_paths(&parsed_paths);
            #[cfg(not(feature = "svg"))]
            let measured_half_size = DEFAULT_LAYOUT_HALF_SIZE;
            {
                let geometry = world.geometry.get_mut(id);
                geometry.size.ensure(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
                    time_ms,
                    measured_half_size,
                    Easing::Linear,
                );
                geometry.ensure_layout_size(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
                    time_ms,
                    measured_half_size,
                    Easing::Linear,
                );
                if first_svg_seed
                    && let Some(off) = part_offset
                    && (off[0] != 0.0 || off[1] != 0.0)
                {
                    let base = geometry.position.get(time_ms, [0.0, 0.0]);
                    let shifted = [base[0] + off[0] * scale, base[1] + off[1] * scale];
                    geometry.position.ensure([0.0, 0.0]).add_keyframe(
                        time_ms,
                        shifted,
                        Easing::Linear,
                    );
                }
            }
            world.ensure_svg_payload(id).svg_paths = parsed_paths;
        },
        Err(error) => push_media_load_failure_diagnostic(
            diagnostics,
            &format!("{}.url", subject_label),
            url,
            format!("Failed to parse SVG file '{url}': {error}"),
        ),
    }
}

fn seed_image_track(
    world: &mut World,
    id: EntityId,
    asset_cache: &mut crate::timeline::assets::AssetCache,
    diagnostics: &mut Vec<Diagnostic>,
    subject_label: &str,
    url: &str,
    authored_half_size: Option<[f32; 2]>,
    time_ms: u64,
) {
    if url.is_empty() {
        return;
    }

    match asset_cache.load_image_for(url, subject_label) {
        Ok(image) => {
            let display_size = authored_half_size
                .unwrap_or([image.natural_size[0] / 2.0, image.natural_size[1] / 2.0]);
            {
                let geometry = world.geometry.get_mut(id);
                geometry.size.ensure(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
                    time_ms,
                    display_size,
                    Easing::Linear,
                );
                geometry.ensure_layout_size(DEFAULT_LAYOUT_HALF_SIZE).add_keyframe(
                    time_ms,
                    display_size,
                    Easing::Linear,
                );
            }
            world.ensure_image_payload(id).image.ensure(None).add_keyframe(
                time_ms,
                Some(image),
                Easing::Linear,
            );
            if world.geometry(id).size.as_ref().is_none_or(|t| t.keyframes().len() <= 1) {
                let bounds = kurbo::Rect::new(
                    -display_size[0] as f64,
                    -display_size[1] as f64,
                    display_size[0] as f64,
                    display_size[1] as f64,
                );
                world.set_local_bounds(id, bounds);
            }
        },
        Err(error) => push_media_load_failure_diagnostic(
            diagnostics,
            &format!("{}.url", subject_label),
            url,
            format!("Failed to load image file '{url}': {error}"),
        ),
    }
}

struct ParsedAudioDeclProps {
    source: String,
    volume: f32,
    in_point_s: f64,
    looped: bool,
    fade_in_s: f64,
    fade_out_s: f64,
    playback_rate: f32,
    duck_under: Option<String>,
    duck_gain: f32,
    transcript_path: Option<String>,
    language: Option<String>,
}

impl Default for ParsedAudioDeclProps {
    fn default() -> Self {
        Self {
            source: String::new(),
            volume: 1.0,
            in_point_s: 0.0,
            looped: false,
            fade_in_s: 0.0,
            fade_out_s: 0.0,
            playback_rate: 1.0,
            duck_under: None,
            duck_gain: 0.22,
            transcript_path: None,
            language: None,
        }
    }
}

fn eval_nonnegative_seconds(
    prop: &Property,
    eval_env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    prop_subject: &str,
) -> Option<f64> {
    let val =
        evaluate_expr_with_lookup_diagnostic(&prop.value, eval_env, diagnostics, prop_subject)?;
    let s = match val {
        Value::Duration(d) => d,
        other => other.as_num(),
    };
    (s.is_finite() && s >= 0.0).then_some(s)
}

fn parse_audio_decl_props(
    label: &str,
    props: &[Property],
    eval_env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
) -> ParsedAudioDeclProps {
    let mut parsed = ParsedAudioDeclProps::default();
    for prop in props {
        let prop_subject = format!("{label}.{}", prop.name);
        match prop.name.as_str() {
            "source" => {
                parsed.source = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                )
                .map(|v| v.as_str())
                .unwrap_or_default();
            },
            "volume" => {
                parsed.volume = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                )
                .unwrap_or(Value::Num(1.0))
                .as_num() as f32;
            },
            "in_point" => {
                if let Some(s) =
                    eval_nonnegative_seconds(prop, eval_env, diagnostics, &prop_subject)
                {
                    parsed.in_point_s = s;
                }
            },
            "loop" => {
                if let Some(Value::Bool(b)) = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    parsed.looped = b;
                }
            },
            "fade_in" => {
                if let Some(s) =
                    eval_nonnegative_seconds(prop, eval_env, diagnostics, &prop_subject)
                {
                    parsed.fade_in_s = s;
                }
            },
            "fade_out" => {
                if let Some(s) =
                    eval_nonnegative_seconds(prop, eval_env, diagnostics, &prop_subject)
                {
                    parsed.fade_out_s = s;
                }
            },
            "playback_rate" => {
                if let Some(val) = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    let r = val.as_num();
                    if r.is_finite() && r > 0.0 {
                        parsed.playback_rate = r as f32;
                    } else {
                        diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::InvalidPropertyValue,
                                DiagnosticPhase::Build,
                                format!(
                                    "Audio '{label}' playback_rate must be a finite positive number; using 1.0."
                                ),
                            )
                            .with_subject(&prop_subject),
                        );
                    }
                }
            },
            "duck_under" => {
                if let Some(val) = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    let target = match val {
                        Value::Str(s) => s,
                        Value::ActorRef(actor) => actor.label().to_string(),
                        other => other.as_str(),
                    };
                    if !target.is_empty() {
                        parsed.duck_under = Some(target);
                    }
                }
            },
            "duck_gain" => {
                if let Some(val) = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    let g = val.as_num();
                    if g.is_finite() {
                        parsed.duck_gain = g.clamp(0.0, 1.0) as f32;
                    }
                }
            },
            "transcript" => {
                let path = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                )
                .map(|v| v.as_str())
                .unwrap_or_default();
                if !path.is_empty() {
                    parsed.transcript_path = Some(path);
                }
            },
            "language" => {
                let raw = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                )
                .map(|v| v.as_str())
                .unwrap_or_default();
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    parsed.language = Some(trimmed.to_string());
                }
            },
            _ => {}, // Unknown Audio properties are warned by warn_unknown_declaration_properties.
        }
    }
    parsed
}

impl Timeline {
    /// Process a media actor declaration (Image, Audio, Video) and add it to the timeline.
    pub fn process_media_actor_decl(
        &mut self,
        actor_type: &str,
        label: &str,
        props: &[Property],
        modifiers: &[crate::ast::Modifier],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let eval_env = self.build_eval_env(time_ms as u64);
        self.add_node(label.to_string(), parent_label);
        // Parse timing modifiers for Image/Svg declarations (timed re-declarations).
        use crate::timeline::timing::{
            ModifierHost, ParsedTimingModifiers, parse_timing_modifiers,
        };
        let ParsedTimingModifiers { delay_ms, .. } = parse_timing_modifiers(
            modifiers,
            ModifierHost::ActorDeclaration,
            Some(label),
            diagnostics,
        );
        // Pre-seed opacity for pre-keyframe first declarations without explicit opacity.
        let has_explicit_opacity = props.iter().any(|p| p.name == "opacity");
        let is_first_decl = !self.world.tracks.contains_key(label);

        // Before the track borrow: purely a name-level check, so placement
        // ahead of the mutation below is purely for the borrow checker.
        self.warn_unknown_declaration_properties(label, actor_type, props, diagnostics);

        let track_id = std::sync::Arc::make_mut(&mut self.world).spawn(label, actor_type);

        // Ensure the track identity matches the declaration type (single funnel,
        // so `kind` cannot drift from `actor_type`). The World form also clears
        // any capability override so caps re-derive from the new type.
        std::sync::Arc::make_mut(&mut self.world).set_identity(track_id, actor_type);

        // Media-specific decode below distinguishes vector graphics from raster images.
        let caps = self.world.caps(track_id);
        let is_svg = caps.vector_paths;
        let is_image = caps.image_payload;

        // Record first declaration time so scene evaluation can hide
        // actors before they are declared
        let meta = std::sync::Arc::make_mut(&mut self.world).meta_mut(track_id);
        if meta.first_seen_ms == u64::MAX {
            meta.first_seen_ms = time_ms as u64;
        }

        if is_first_decl && !has_explicit_opacity && self.default_opacity != 1.0 {
            std::sync::Arc::make_mut(&mut self.world).meta_mut(track_id).hidden_by_default = true;
            std::sync::Arc::make_mut(&mut self.world)
                .style
                .get_mut(track_id)
                .opacity
                .ensure(1.0)
                .add_keyframe(0, self.default_opacity, Easing::Linear);
        }

        let mut url = String::new();
        let mut node_id: Option<String> = None;
        let mut scale = 1.0f32;
        let mut authored_size: Option<[f32; 2]> = None;

        for prop in props {
            let prop_subject = format!("{}.{}", label, prop.name);
            match prop.name.as_str() {
                "url" => {
                    url = evaluate_expr_with_lookup_diagnostic(
                        &prop.value,
                        &eval_env,
                        diagnostics,
                        &prop_subject,
                    )
                    .map(|v| v.as_str())
                    .unwrap_or_default();
                },
                "node" if is_svg => {
                    let s = evaluate_expr_with_lookup_diagnostic(
                        &prop.value,
                        &eval_env,
                        diagnostics,
                        &prop_subject,
                    )
                    .map(|v| v.as_str())
                    .unwrap_or_default();
                    if !s.is_empty() {
                        node_id = Some(s);
                    }
                },
                "scale" => {
                    scale = evaluate_expr_with_lookup_diagnostic(
                        &prop.value,
                        &eval_env,
                        diagnostics,
                        &prop_subject,
                    )
                    .unwrap_or(Value::Num(1.0))
                    .as_num() as f32;
                },
                "size" => {
                    if let Value::Vec2([width, height]) = evaluate_expr_with_lookup_diagnostic(
                        &prop.value,
                        &eval_env,
                        diagnostics,
                        &prop_subject,
                    )
                    .unwrap_or(Value::Num(0.0))
                    {
                        authored_size = Some([width as f32 / 2.0, height as f32 / 2.0]);
                    }
                },
                _ => {}, // Position and remaining properties are handled below.
            }
        }

        if let Some((binding, position)) = self.resolve_declaration_position_binding(
            label,
            props,
            &eval_env,
            time_ms as u64,
            diagnostics,
        ) {
            apply_explicit_position_binding(
                std::sync::Arc::make_mut(&mut self.world).geometry_mut(track_id),
                time_ms as u64,
                binding,
                position,
            );
        }

        let mut pending_writes: Vec<(ActorField, PropertyValue)> = Vec::new();
        let has_relative = crate::timeline::relative_layout::has_relative_placement_prop(props);
        // Dispatch remaining (unhandled) properties through the generic engine so
        // universal properties like rotation and opacity work on media actors.
        for prop in props {
            let already_handled = match prop.name.as_str() {
                "url" | "size" => true,
                "node" if is_svg => true,
                "scale" if is_svg => true, // Pre-parse scale, not transform scale
                "at" | "anchor" | "offset" | "above" | "below" | "left_of" | "right_of" => true,
                "gap" if has_relative => true,
                _ => false,
            };
            if already_handled {
                continue;
            }
            let prop_subject = format!("{}.{}", label, prop.name);
            if let Some(schema) = lookup_property(&prop.name)
                && let Some(pv) = parse_property_value(
                    schema.value_type,
                    &prop.value,
                    &eval_env,
                    diagnostics,
                    &prop_subject,
                )
            {
                pending_writes.push((schema.field_for_actor(&caps, actor_type), pv));
            }
        }

        for (field, pv) in pending_writes {
            std::sync::Arc::make_mut(&mut self.world).write_property_field(
                track_id,
                field,
                pv,
                time_ms as u64,
                time_ms as u64,
                Easing::Linear,
                diagnostics,
            );
        }

        let seed_time_ms = (time_ms as u64).saturating_add(delay_ms as u64);

        match (is_svg, is_image) {
            (true, _) => seed_svg_track(
                std::sync::Arc::make_mut(&mut self.world),
                track_id,
                std::sync::Arc::make_mut(&mut self.asset_cache),
                diagnostics,
                label,
                &url,
                node_id.as_deref(),
                scale,
                seed_time_ms,
            ),
            (_, true) => seed_image_track(
                std::sync::Arc::make_mut(&mut self.world),
                track_id,
                std::sync::Arc::make_mut(&mut self.asset_cache),
                diagnostics,
                label,
                &url,
                authored_size,
                seed_time_ms,
            ),
            _ => {}, // Non-visual media types (e.g. Audio) are dispatched separately.
        }
    }

    /// Process an Audio actor declaration. Audio is non-visual — it stores
    /// metadata on `Timeline::audio_segments` for muxing during export.
    pub fn process_audio_actor_decl(
        &mut self,
        label: &str,
        props: &[Property],
        modifiers: &[crate::ast::Modifier],
        time_ms: f64,
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        self.add_node(label.to_string(), parent_label);
        let track_id = std::sync::Arc::make_mut(&mut self.world).spawn(label, "Audio");
        std::sync::Arc::make_mut(&mut self.world).set_first_seen(track_id, time_ms as u64);

        let eval_env = self.build_eval_env(time_ms as u64);
        let parsed = parse_audio_decl_props(label, props, &eval_env, diagnostics);

        if let Some(ref path) = parsed.transcript_path
            && let Some(t) = crate::timeline::build::speech::load_transcript_path(
                label,
                path,
                std::sync::Arc::make_mut(&mut self.asset_cache),
                diagnostics,
            )
        {
            self.set_transcript(label, t);
        }
        if let Some(ref lang) = parsed.language {
            std::sync::Arc::make_mut(&mut self.world).write_property_field(
                track_id,
                ActorField::Tagged("language"),
                PropertyValue::String(lang.clone()),
                time_ms as u64,
                time_ms as u64,
                Easing::Linear,
                diagnostics,
            );
        }

        if parsed.source.is_empty() {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Audio actor '{label}' has no 'source' property; no audio will be played."
                    ),
                )
                .with_subject(label),
            );
            return;
        }

        use crate::timeline::timing::{
            ModifierHost, ParsedTimingModifiers, parse_timing_modifiers,
        };
        let ParsedTimingModifiers {
            duration_ms,
            delay_ms,
            ..
        } = parse_timing_modifiers(
            modifiers,
            ModifierHost::ActorDeclaration,
            Some(label),
            diagnostics,
        );

        let start_time_s = (time_ms + delay_ms) / 1000.0;
        let duration_s = (duration_ms > 0.0).then_some(duration_ms / 1000.0);

        let normalized_source = self.asset_cache.normalize_asset_url(&parsed.source);
        let assets = std::sync::Arc::make_mut(&mut self.asset_cache);
        assets.observe_disk_read(&normalized_source, false);
        assets.record_usage(&normalized_source, label);
        if !normalized_source.is_empty()
            && let Ok(spectrum) = assets.load_audio_spectrum_for(&normalized_source, label)
        {
            self.env.insert_audio_spectrum(label.to_string(), start_time_s, spectrum);
        }
        self.warn_unknown_declaration_properties(label, "Audio", props, diagnostics);
        let volume = parsed.volume.clamp(0.0, 1.0);
        std::sync::Arc::make_mut(&mut self.world)
            .geometry_mut(track_id)
            .extras_mut()
            .volume
            .get_or_insert_with(|| Box::new(crate::timeline::PropertyTrack::new(volume)));
        self.audio_segments.push(AudioSegment {
            actor_id: Some(track_id),
            source: normalized_source,
            start_time_s,
            source_offset_s: parsed.in_point_s,
            duration_s,
            volume,
            volume_envelope: None,
            looped: parsed.looped,
            playback_rate: parsed.playback_rate,
            fade_in_s: parsed.fade_in_s,
            fade_out_s: parsed.fade_out_s,
            duck_under: parsed.duck_under,
            duck_gain: parsed.duck_gain,
            language: parsed.language,
        });
    }
}
