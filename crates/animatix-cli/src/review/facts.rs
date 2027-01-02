//! Collects CPU-only `SceneProgram` facts so rules can cite measurements
//! independently of GPU rendering.

use std::collections::BTreeMap;

use animatix::composition::BuildTarget;
use animatix::primitives::RenderCommand;
use animatix::timeline::{
    ActionCategory, ActorCategory, PropertyValue, SceneDimensions, ShapeKind, SpatialActorBox,
    SpatialRenderPathInfo, TextKind, TrackAccessor,
};
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticSeverity};

use crate::diagnostics::build_diagnostic_actor;
use crate::frame_source::{BOUNDS_PAD, Box2, evaluate_program_frame};

use super::facts_content::{ActorContentFact, extract_actor_content};
use super::types::{RenderFacts, SamplingCaps, Severity, SiteRestFacts, TargetKind};

/// Static identity and structure of one actor.
#[derive(Clone, Debug)]
pub(crate) struct ActorFact {
    /// Scene owning the actor (`main` for single-scene files).
    pub scene: String,
    pub label: String,
    /// Stable scene-scoped identifier (`<scene>:<label>`).
    pub actor_id: String,
    /// Stable world entity index (`EntityId.0`).
    pub entity_index: u32,
    /// Primitive / container type name (e.g. `"Rect"`, `"Row"`, `"Stack"`).
    pub actor_type: String,
    /// Shared-element transition identifier when authored.
    pub shared_id: Option<String>,
    /// Generator primitive name for synthesized helpers (`Some("Graph")`, `Some("BarChart")`).
    pub generated_by: Option<String>,
    /// True when the actor is expanded from a `for` loop (provenance or array-member label segment).
    pub is_loop_instance: bool,
    /// True when the engine synthesized this actor without an authored user label.
    pub is_synthesized: bool,
    /// 1-based declaration line, when available.
    pub source_line: Option<usize>,
    pub parent: Option<String>,
    /// Labels of every ancestor, nearest first.
    pub ancestors: Vec<String>,
    /// `(label, actor_type)` for every ancestor, nearest first (used for LCA classification).
    pub ancestor_types: Vec<(String, String)>,
    pub group_ancestors: Vec<String>,
    pub stack_ancestors: Vec<String>,
    pub effect_scope_ancestors: Vec<String>,
    pub parent_is_stack: bool,
    /// Maximum effective opacity over every keyframe time in the scene.
    pub max_effective_opacity: f32,
    /// Directly renders visual ink.
    pub visual: bool,
    /// Container that lays out or groups children rather than drawing itself.
    pub is_group_like: bool,
    pub category: ActorCategory,
    pub is_text: bool,
    /// Plain `Text` actor (`TextKind::Text`, excludes `Math`/`Code`/`TextPath`).
    pub is_plain_text: bool,
    /// Speech-synced captions container (`Captions`).
    pub is_captions: bool,
    /// Procedural particle emitter (`Emitter`).
    pub is_particle_emitter: bool,
    /// Non-empty literal text strings authored on plain `Text` actors (excludes `Math`/`Code`).
    pub plain_text_strings: Vec<String>,
    pub is_plot: bool,
    /// Actor is an `Arrow` or `Connector` primitive.
    pub is_connector: bool,
    /// Actor lives beneath a `Graph` or other plot container.
    pub in_plot_host: bool,
    /// Filter effect scope.
    pub is_effect_scope: bool,
    pub is_callout: bool,
    pub is_legend: bool,
    /// Actor is non-content or hidden.
    pub is_non_content: bool,
    /// Actor is a full-viewport background.
    pub is_background: bool,
    pub in_stack: bool,
    /// Actor is a `Space3D` or lives anywhere beneath one.
    pub in_space3d: bool,
    /// True when the actor explicitly opted out of birth entrance via `[none]`.
    pub explicit_no_entrance: bool,
    /// First declared timestamp in seconds, when known.
    pub first_seen_s: Option<f64>,
    /// True when opacity, stroke_progress, clip_progress, or scale animates smoothly at birth.
    pub has_smooth_entrance_ramp: bool,
}

impl ActorFact {
    /// True when this actor is a compiler/engine-generated fragment (loop instance or synthesized helper).
    pub(crate) fn is_internal_fragment(&self) -> bool {
        self.is_loop_instance || self.is_synthesized
    }
}

/// Per-actor measurements at one sample.
#[derive(Clone, Debug, Default)]
pub(crate) struct ActorFrameFact {
    pub scene: String,
    pub label: String,
    pub actor_id: String,
    pub entity_index: Option<u32>,
    pub actor_type: String,
    pub shared_id: Option<String>,
    pub generated_by: Option<String>,
    pub is_loop_instance: bool,
    pub is_synthesized: bool,
    /// Sampled machine-readable text/numeric content.
    pub content: Option<ActorContentFact>,
    /// Effective inherited opacity, when evaluated.
    pub opacity: Option<f32>,
    /// World-space bounds, when the actor recorded them.
    pub bounds: Option<Box2>,
    /// Fraction of the actor's bounds that lies inside the canvas.
    pub on_frame_fraction: f64,
    /// On-canvas fraction after padding zero-area stroke bounds.
    pub padded_on_frame_fraction: f64,
    /// Number of `SceneItem`s this actor emitted at this sample, when known.
    pub draw_items: Option<u32>,
    /// Number of `RenderCommand`s those items emitted, when known.
    pub draw_commands: Option<u32>,
    /// Segments in emitted path commands, before clipping and rasterization.
    pub path_segments: Option<usize>,
    /// Evaluated `text_max_width` (0 = no wrap).
    pub text_max_width: Option<f32>,
    pub text_overflow: Option<String>,
    pub measured_text_width: Option<f32>,
    pub text_at_display: Option<DisplayTextFact>,
    /// Model-space and camera-depth extents for solid spatial actors.
    pub spatial: Option<SpatialActorBox>,
    /// Effective render path (`"gpu"` vs `"reference"`) for `Space3D` containers.
    pub spatial_render: Option<SpatialRenderPathInfo>,
    /// Maximum fill alpha emitted by shape/surface commands, when known.
    pub fill_alpha: Option<f32>,
    /// World-space path segments for connector actors (empty for non-connectors).
    pub connector_segments: Vec<([f64; 2], [f64; 2])>,
}

impl ActorFrameFact {
    /// True when this actor frame belongs to a compiler/engine-generated fragment.
    pub(crate) fn is_internal_fragment(&self) -> bool {
        self.is_loop_instance || self.is_synthesized
    }
}

/// Structured ownership of a sampled frame: either one scene or a two-scene transition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FrameScope {
    Scene(String),
    Transition {
        from_scene: String,
        to_scene: String,
    },
}

impl Default for FrameScope {
    fn default() -> Self {
        Self::Scene(String::new())
    }
}

impl FrameScope {
    pub(crate) fn is_transition(&self) -> bool {
        matches!(self, Self::Transition { .. })
    }

    pub(crate) fn as_scene(&self) -> Option<&str> {
        match self {
            Self::Scene(scene) => Some(scene.as_str()),
            Self::Transition { .. } => None,
        }
    }

    pub(crate) fn as_transition(&self) -> Option<(&str, &str)> {
        match self {
            Self::Transition {
                from_scene,
                to_scene,
            } => Some((from_scene.as_str(), to_scene.as_str())),
            Self::Scene(_) => None,
        }
    }

    pub(crate) fn display_label(&self) -> String {
        match self {
            Self::Scene(scene) => scene.clone(),
            Self::Transition {
                from_scene,
                to_scene,
            } => format!("{from_scene} -> {to_scene}"),
        }
    }
}

/// Visible text bounds projected to a specific display width.
#[derive(Clone, Debug)]
pub(crate) struct DisplayTextFact {
    pub width_px: u32,
    pub bounds_height_px: f64,
    pub text_bounds: Box2,
    pub role: Option<String>,
}

/// Measurements at one sample time.
#[derive(Clone, Debug, Default)]
pub(crate) struct FrameFact {
    /// Screen-space anchor and tracked point when a single scene owns the frame.
    pub camera_follow_points: Option<animatix::timeline::CameraFollowPoints>,
    pub camera_follow_aim: Option<[f64; 2]>,
    /// Sample time in seconds.
    pub time_s: f64,
    /// Structured scene/transition ownership of this sample.
    pub scope: FrameScope,
    /// Active scene label (`a -> b` during a transition).
    pub scene: String,
    /// Visual actors with positive opacity and on-frame bounds.
    pub cast: usize,
    /// Whole-frame ink fraction when the render tier measured this sample.
    pub ink_fraction: Option<f32>,
    /// Structural state digest used by `beat.static` without a renderer.
    pub state_digest: Option<u64>,
    pub actors: Vec<ActorFrameFact>,
    /// Deduplicated `(scene, label)` pairs in `SceneProgram.items` order.
    pub draw_order: Vec<(String, String)>,
}

/// One build/action event retained for the entrance rule.
#[derive(Clone, Debug)]
pub(crate) struct ActionFact {
    pub scene: String,
    /// Action verb (`fade-in`, `wipe-in`, ...).
    pub verb: String,
    pub targets: Vec<String>,
    /// Start time in seconds (global for multi-scene files).
    pub start_s: f64,
    pub duration_s: f64,
    pub category: ActionCategory,
}

/// One build diagnostic retained for `build.never-revealed`.
#[derive(Clone, Debug)]
pub(crate) struct BuildDiagnosticFact {
    pub code: String,
    pub severity: Severity,
    pub message: String,
    /// Scene whose build emitted the diagnostic, when known.
    pub scene: Option<String>,
    /// Actor label quoted by the diagnostic, when present.
    pub actor: Option<String>,
    /// 1-based line, when the diagnostic carried one.
    pub source_line: Option<usize>,
}

/// A consecutive keyframe pair whose sampled value never changes.
#[derive(Clone, Debug)]
pub(crate) struct RedundantKeyframeFact {
    pub scene: String,
    pub label: String,
    pub property: String,
    pub previous_time_s: f64,
    pub time_s: f64,
}

/// A scene-local shot placed on the document's global playback clock.
#[derive(Clone, Debug)]
pub(crate) struct ReviewCameraShot {
    pub scene: String,
    pub offset_ms: u64,
    pub scene_end_ms: u64,
    pub info: animatix::timeline::CameraShotInfo,
}

pub(crate) fn collect_camera_shots(target: &BuildTarget) -> Vec<ReviewCameraShot> {
    use animatix::timeline::Timeline;
    let mut shots = Vec::new();
    let mut append = |name: &str, timeline: &Timeline, start_s: f64, length_s: f64| {
        let offset_ms = (start_s * 1000.).round() as u64;
        let duration_ms = (length_s * 1000.).round() as u64;
        shots.extend(timeline.camera_shots().into_iter().filter(|s| s.start_ms < duration_ms).map(
            |info| ReviewCameraShot {
                scene: name.to_owned(),
                offset_ms,
                scene_end_ms: offset_ms + duration_ms,
                info,
            },
        ));
    };
    match target {
        BuildTarget::SingleScene(timeline) => {
            append("main", timeline, 0., timeline.playback_duration_seconds())
        },
        BuildTarget::MultiScene(composition) => {
            for (name, start_s) in &composition.scene_start_times {
                let scene = &composition.scenes[name];
                append(name, &scene.timeline, *start_s, scene.duration_s);
            }
            shots.sort_by_key(|s| s.offset_ms + s.info.start_ms);
        },
    }
    shots
}

/// Target-level identity.
#[derive(Clone, Debug)]
pub(crate) struct TargetFacts {
    pub camera_shots: Vec<ReviewCameraShot>,
    pub kind: TargetKind,
    pub duration_s: f64,
    pub width: u32,
    pub height: u32,
    /// Scene timing used by facts-only and timeline consumers.
    pub scenes: Vec<TargetSceneFacts>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneCueFact {
    pub name: String,
    pub local_time_s: f64,
    pub global_time_s: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct TargetSceneFacts {
    pub name: String,
    pub start_s: f64,
    pub duration_s: f64,
    pub transition: Option<TargetTransitionFacts>,
    pub cues: Vec<SceneCueFact>,
    /// Latest end timestamp (seconds) of any non-looped audio segment in this scene.
    pub audio_max_end_s: Option<f64>,
}

#[derive(Clone, Debug)]
pub(crate) struct TargetTransitionFacts {
    pub id: String,
    pub duration_ms: u64,
}

/// Complete structural fact set handed to the rule engine.
#[derive(Clone, Debug)]
pub(crate) struct ReviewFacts {
    pub target: TargetFacts,
    pub display_width: Option<u32>,
    /// Structural samples (reported in `frames`).
    pub frames: Vec<FrameFact>,
    /// Extra rule probes (e.g. entrance end times) that are not report frames.
    pub probe_frames: Vec<FrameFact>,
    pub actors: Vec<ActorFact>,
    pub actions: Vec<ActionFact>,
    pub build_diagnostics: Vec<BuildDiagnosticFact>,
    pub redundant_keyframes: Vec<RedundantKeyframeFact>,
    /// Whether any timeline carries `always` modifier programs.
    pub has_modifier_programs: bool,
    /// Render-tier facts, filled after the render pass.
    pub render: Option<RenderFacts>,
    /// Site-policy resting measurements, filled after the render pass.
    pub site_rest: Option<SiteRestFacts>,
    /// Base and supplemental probe sampling caps.
    pub sampling_caps: SamplingCaps,
}

impl ReviewFacts {
    pub(crate) fn actor(&self, scene: &str, label: &str) -> Option<&ActorFact> {
        self.actors.iter().find(|actor| actor.scene == scene && actor.label == label)
    }

    /// True when `(scene, label)` resolves to a loop instance or synthesized helper actor.
    pub(crate) fn is_internal_fragment(&self, scene: &str, label: &str) -> bool {
        self.actor(scene, label).is_some_and(ActorFact::is_internal_fragment)
            || label
                .split('.')
                .any(|seg| animatix_syntax::ast::is_array_member_label(seg).is_some())
    }

    /// All measured frames: reported samples first, then extra rule probes.
    pub(crate) fn all_frames(&self) -> impl Iterator<Item = &FrameFact> {
        self.frames.iter().chain(self.probe_frames.iter())
    }

    pub(crate) fn actor_frame<'a>(
        &self,
        frame: &'a FrameFact,
        scene: &str,
        label: &str,
    ) -> Option<&'a ActorFrameFact> {
        frame.actors.iter().find(|actor| actor.scene == scene && actor.label == label)
    }

    pub(crate) fn frame_at(&self, time_s: f64) -> Option<&FrameFact> {
        self.all_frames().find(|frame| frame.time_s == time_s)
    }
}

/// Collect structural facts for every sample.
pub(crate) fn collect_facts(
    target: &BuildTarget,
    dimensions: SceneDimensions,
    base_times: Vec<f64>,
    build_diagnostics: &[Diagnostic],
    display_width: Option<u32>,
) -> Result<ReviewFacts, String> {
    let mut actors = Vec::new();
    let mut actions = Vec::new();
    let mut has_modifier_programs = false;
    match target {
        BuildTarget::SingleScene(timeline) => {
            collect_actors_from_timeline("main", timeline, &mut actors);
            collect_actions("main", timeline, 0.0, &mut actions);
            has_modifier_programs |= !timeline.modifier_programs.is_empty();
        },
        BuildTarget::MultiScene(composition) => {
            for (name, scene) in &composition.scenes {
                let start_s = composition.scene_start_times.get(name).copied().unwrap_or(0.0);
                collect_actors_from_timeline(name, &scene.timeline, &mut actors);
                collect_actions(name, &scene.timeline, start_s, &mut actions);
                has_modifier_programs |= !scene.timeline.modifier_programs.is_empty();
            }
        },
    }

    let mut frames = Vec::with_capacity(base_times.len());
    for &time_s in &base_times {
        frames.push(evaluate_frame(target, dimensions, time_s, &actors, display_width)?);
    }

    let duration_s = super::samples::target_duration_s(target);
    let mut probe_times = Vec::new();
    for action in &actions {
        if matches!(action.category, ActionCategory::Reorder) {
            continue;
        }
        let probe = (action.start_s + action.duration_s + 0.05).max(0.0).min(duration_s);
        if !base_times.iter().any(|sample| (*sample - probe).abs() < 0.001) {
            probe_times.push(probe);
        }
    }
    if let BuildTarget::MultiScene(composition) = target {
        for edge in composition.edges.values() {
            if edge.transition.duration_ms == 0 {
                continue;
            }
            let Some(start_s) = composition.scene_start_times.get(&edge.to_scene) else {
                continue;
            };
            let probe =
                animatix::time::add_seconds(*start_s, edge.transition.duration_ms as f64 / 2000.0)
                    .clamp(0.0, duration_s);
            if !base_times.iter().any(|sample| (*sample - probe).abs() < 0.001) {
                probe_times.push(probe);
            }
        }
    }
    let (probe_times, requested_probe_frames, probe_frames_capped) =
        super::samples::cap_probe_times(probe_times, super::samples::MAX_PROBE_FRAMES);
    let mut probe_frames = Vec::with_capacity(probe_times.len());
    for &time_s in &probe_times {
        probe_frames.push(evaluate_frame(target, dimensions, time_s, &actors, None)?);
    }
    let sampling_caps = SamplingCaps {
        max_frames: base_times.len(),
        requested_base_samples: base_times.len(),
        emitted_base_samples: frames.len(),
        base_samples_capped: false,
        max_probe_frames: super::samples::MAX_PROBE_FRAMES,
        requested_probe_frames,
        emitted_probe_frames: probe_frames.len(),
        probe_frames_capped,
    };

    let redundant_keyframes = collect_redundant_keyframes(target);
    let build_diagnostics = build_diagnostics
        .iter()
        .map(|diagnostic| BuildDiagnosticFact {
            code: diagnostic.code.to_string(),
            severity: match diagnostic.severity {
                DiagnosticSeverity::Error => Severity::Error,
                DiagnosticSeverity::Warning => Severity::Warning,
                DiagnosticSeverity::Info | DiagnosticSeverity::Hint => Severity::Info,
            },
            message: diagnostic.message.clone(),
            scene: diagnostic.scene.clone(),
            actor: build_diagnostic_actor(diagnostic).map(std::borrow::Cow::into_owned),
            source_line: diagnostic.location.line,
        })
        .collect();

    let target_kind = match target {
        BuildTarget::SingleScene(_) => TargetKind::SingleScene,
        BuildTarget::MultiScene(_) => TargetKind::MultiScene,
    };
    Ok(ReviewFacts {
        display_width,
        target: TargetFacts {
            camera_shots: collect_camera_shots(target),
            kind: target_kind,
            duration_s: super::samples::target_duration_s(target),
            width: dimensions.width,
            height: dimensions.height,
            scenes: collect_target_scenes(target),
        },
        frames,
        probe_frames,
        actors,
        actions,
        build_diagnostics,
        redundant_keyframes,
        has_modifier_programs,
        render: None,
        site_rest: None,
        sampling_caps,
    })
}

fn collect_scene_cues(
    timeline: &animatix::timeline::Timeline,
    scene_start_s: f64,
    scene_duration_s: f64,
) -> Vec<SceneCueFact> {
    let mut cues: Vec<SceneCueFact> = timeline
        .named_cues()
        .filter(|(_, local_s)| *local_s <= scene_duration_s + 1e-6)
        .map(|(name, local_s)| SceneCueFact {
            name: name.to_string(),
            local_time_s: local_s,
            global_time_s: animatix::time::add_seconds(scene_start_s, local_s),
        })
        .collect();
    cues.sort_by(|a, b| {
        a.local_time_s.total_cmp(&b.local_time_s).then_with(|| a.name.cmp(&b.name))
    });
    cues
}

fn collect_audio_max_end_s(timeline: &animatix::timeline::Timeline) -> Option<f64> {
    timeline
        .audio_segments()
        .iter()
        .filter(|seg| !seg.looped)
        .filter_map(|seg| seg.duration_s.map(|d| seg.start_time_s + d))
        .max_by(|a, b| a.total_cmp(b))
}

pub(crate) fn collect_target_scenes(target: &BuildTarget) -> Vec<TargetSceneFacts> {
    match target {
        BuildTarget::SingleScene(timeline) => {
            let duration_s = timeline.playback_duration_seconds();
            vec![TargetSceneFacts {
                name: "main".to_string(),
                start_s: 0.0,
                duration_s,
                transition: None,
                cues: collect_scene_cues(timeline, 0.0, duration_s),
                audio_max_end_s: collect_audio_max_end_s(timeline),
            }]
        },
        BuildTarget::MultiScene(composition) => {
            let mut scenes: Vec<_> = composition
                .scenes
                .keys()
                .filter_map(|name| {
                    let start_s = *composition.scene_start_times.get(name)?;
                    let scene = composition.scenes.get(name)?;
                    Some(TargetSceneFacts {
                        name: name.clone(),
                        start_s,
                        duration_s: scene.duration_s,
                        transition: composition.edges.get(name).map(|edge| TargetTransitionFacts {
                            id: edge.transition.id.clone(),
                            duration_ms: edge.transition.duration_ms,
                        }),
                        cues: collect_scene_cues(&scene.timeline, start_s, scene.duration_s),
                        audio_max_end_s: collect_audio_max_end_s(&scene.timeline),
                    })
                })
                .collect();
            scenes
                .sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then_with(|| a.name.cmp(&b.name)));
            scenes
        },
    }
}

fn collect_actors_from_timeline(
    scene: &str,
    timeline: &animatix::timeline::Timeline,
    out: &mut Vec<ActorFact>,
) {
    let world = timeline.world();
    let mut opacity_times: Vec<u64> = timeline
        .keyframe_times_s()
        .into_iter()
        .map(animatix::time::sample_tick_millis)
        .collect();
    opacity_times.push(0);
    for label in timeline.actor_labels() {
        let Some(id) = world.get_id(label) else {
            continue;
        };
        let caps = world.caps(id);
        let mut ancestors = Vec::new();
        let mut ancestor_types = Vec::new();
        let mut group_ancestors = Vec::new();
        let mut stack_ancestors = Vec::new();
        let mut effect_scope_ancestors = Vec::new();
        let mut parent = None;
        let mut in_plot_host = false;
        let mut cursor = world.hierarchy(id).parent;
        while let Some(parent_id) = cursor {
            let parent_caps = world.caps(parent_id);
            if parent_caps.plot_host || parent_caps.category == ActorCategory::Plot {
                in_plot_host = true;
            }
            if let Some(parent_label) = world.label(parent_id) {
                let parent_type = world.actor_type(parent_id).to_string();
                ancestors.push(parent_label.to_string());
                ancestor_types.push((parent_label.to_string(), parent_type));
                if parent_caps.is_group_like() {
                    group_ancestors.push(parent_label.to_string());
                }
                if parent_caps.is_stack_container() {
                    stack_ancestors.push(parent_label.to_string());
                }
                if parent_caps.is_effect_scope() {
                    effect_scope_ancestors.push(parent_label.to_string());
                }
                if parent.is_none() {
                    parent = Some(parent_label.to_string());
                }
            }
            cursor = world.hierarchy(parent_id).parent;
        }
        let parent_is_stack = world
            .hierarchy(id)
            .parent
            .is_some_and(|parent_id| world.caps(parent_id).is_stack_container());
        let max_effective_opacity = opacity_times
            .iter()
            .map(|time_ms| track_product(timeline, id, *time_ms))
            .fold(0.0f32, f32::max);
        let plain_text_strings = if caps.text == Some(TextKind::Text) {
            let mut texts = Vec::new();
            if let Some(track) = world.text(id).and_then(|t| t.text_content.as_ref()) {
                let default_val = track.default_value().trim();
                if !default_val.is_empty() {
                    texts.push(default_val.to_string());
                }
                for (_, (raw, _)) in track.keyframes() {
                    let value = raw.trim();
                    if !value.is_empty() && !texts.iter().any(|existing| existing == value) {
                        texts.push(value.to_string());
                    }
                }
            }
            texts
        } else {
            Vec::new()
        };
        let source_line = world.decl_span(id).map(|span| span.start_line);
        let shared_id = read_shared_id(world, id);
        let provenance = timeline.actor_provenance(id);
        let generated_by = infer_generated_by(provenance, source_line, &ancestor_types);
        let is_loop_instance = provenance.is_some_and(|p| !p.loops.is_empty())
            || label
                .split('.')
                .any(|seg| animatix_syntax::ast::is_array_member_label(seg).is_some());
        let is_synthesized =
            provenance.is_some_and(|p| p.synthesized.is_some()) || generated_by.is_some();
        // Light declares `has_visual_content` so drawable properties (`color`,
        // `opacity`) remain valid on it, but it emits no geometry or ink of its own
        // and must not trigger visual-ink rules like `actor.opacity-never-positive`
        // when hosted under a transient pulse group.
        let is_spatial_light = matches!(
            animatix_core::spatial::role_for_type(world.actor_type(id)),
            animatix_core::spatial::SpatialRole::Light
        );
        out.push(ActorFact {
            scene: scene.to_string(),
            label: label.to_string(),
            actor_id: format!("{scene}:{label}"),
            entity_index: id.0,
            actor_type: world.actor_type(id).to_string(),
            shared_id,
            generated_by,
            is_loop_instance,
            is_synthesized,
            source_line,
            parent,
            ancestors,
            ancestor_types,
            max_effective_opacity,
            group_ancestors,
            stack_ancestors: stack_ancestors.clone(),
            effect_scope_ancestors,
            parent_is_stack,
            visual: caps.renders_visual_content() && !is_spatial_light,
            is_group_like: caps.is_group_like(),
            category: caps.category,
            is_text: caps.text.is_some() || caps.text_paths,
            is_plain_text: caps.text == Some(TextKind::Text),
            is_captions: caps.is_captions(),
            is_particle_emitter: caps.is_particle_emitter(),
            plain_text_strings,
            is_plot: caps.category == ActorCategory::Plot,
            is_connector: caps.connector || matches!(caps.shape, Some(ShapeKind::Arrow)),
            in_plot_host,
            is_effect_scope: caps.is_effect_scope(),
            is_callout: caps.callout,
            is_legend: caps.legend_host,
            is_non_content: animatix::timeline::legend::legend_mode_for_track(
                id,
                world.meta(id).first_seen_ms,
                world,
            ) == animatix::timeline::legend::LegendMode::Hidden,
            is_background: animatix::timeline::legend::is_full_viewport_background(
                world.geometry(id),
            ),
            in_stack: !stack_ancestors.is_empty(),
            in_space3d: timeline.is_in_space3d(label),
            explicit_no_entrance: world.explicit_no_entrance(id),
            first_seen_s: (world.meta(id).first_seen_ms < u64::MAX)
                .then(|| world.meta(id).first_seen_ms as f64 / 1000.0),
            has_smooth_entrance_ramp: {
                let style = world.style(id);
                let has_opacity_ramp = style.opacity.as_ref().is_some_and(|track| {
                    let kfs: Vec<_> = track.keyframes().iter().collect();
                    kfs.windows(2).any(|w| {
                        let (&t0, &(v0, _)) = w[0];
                        let (&t1, &(v1, _)) = w[1];
                        t1 >= t0 + 40 && v0 <= 0.05 && v1 >= 0.5
                    })
                });
                let has_stroke_ramp = style
                    .stroke_progress
                    .as_ref()
                    .is_some_and(|t| t.keyframes().len() >= 2);
                has_opacity_ramp || has_stroke_ramp
            },
        });
    }
}

fn read_shared_id(
    world: &animatix::timeline::World,
    id: animatix::timeline::EntityId,
) -> Option<String> {
    let sample_ms = match world.meta(id).first_seen_ms {
        u64::MAX => 0,
        ms => ms,
    };
    match world.read_property_value(
        id,
        animatix::timeline::ActorField::Tagged("shared_id"),
        sample_ms,
    ) {
        Some(PropertyValue::String(value)) if !value.is_empty() => Some(value),
        _ => None,
    }
}

fn infer_generated_by(
    provenance: Option<&animatix::timeline::ActorProvenance>,
    source_line: Option<usize>,
    ancestor_types: &[(String, String)],
) -> Option<String> {
    if let Some(animatix::timeline::SynthesizedOrigin::PlotHelper { generator }) =
        provenance.and_then(|p| p.synthesized.as_ref())
    {
        return Some((*generator).to_string());
    }
    if source_line.is_none()
        && ancestor_types.iter().any(|(_, ty)| {
            animatix_core::builtins::catalog::catalog_lookup(ty).is_some_and(|info| {
                info.archetype.plot_kind() == Some(animatix_core::caps::PlotKind::BarChart)
            })
        })
    {
        return Some("BarChart".to_string());
    }
    if source_line.is_none()
        && ancestor_types.iter().any(|(_, ty)| {
            animatix_core::builtins::catalog::caps_for_type(ty).is_some_and(|c| c.plot_host)
        })
    {
        return Some("Graph".to_string());
    }
    None
}

fn collect_actions(
    scene: &str,
    timeline: &animatix::timeline::Timeline,
    scene_start_s: f64,
    out: &mut Vec<ActionFact>,
) {
    for event in &timeline.action_events {
        out.push(ActionFact {
            scene: scene.to_string(),
            verb: event.verb.clone(),
            targets: event.targets.clone(),
            start_s: animatix::time::add_seconds(
                scene_start_s,
                event.start_time_ms as f64 / 1000.0,
            ),
            duration_s: event.duration_ms as f64 / 1000.0,
            category: event.category,
        });
    }
}

pub(super) fn evaluate_frame(
    target: &BuildTarget,
    dimensions: SceneDimensions,
    time_s: f64,
    actors: &[ActorFact],
    display_width: Option<u32>,
) -> Result<FrameFact, String> {
    let program_frame = evaluate_program_frame(target, dimensions, time_s)?;
    let mut by_actor: BTreeMap<(String, String), ActorFrameFact> = BTreeMap::new();
    let mut draw_order = Vec::new();
    let mut draw_order_set = std::collections::HashSet::new();

    for part in &program_frame.parts {
        let time_ms = animatix::time::sample_tick_millis(part.local_time_s);
        let mut draw_counts: BTreeMap<&str, (u32, u32, Option<usize>, f32)> = BTreeMap::new();
        type Segment2D = ([f64; 2], [f64; 2]);
        let mut connector_segments_by_label: BTreeMap<&str, Vec<Segment2D>> = BTreeMap::new();
        for item in &part.program.items {
            let entry = draw_counts.entry(item.label.as_str()).or_default();
            entry.0 += 1;
            entry.1 += item.draw_count() as u32;
            let is_connector = actors
                .iter()
                .any(|a| a.scene == part.scene && a.label == item.label && a.is_connector);
            for command in &item.commands {
                if let Some(count) = command.path_segment_count() {
                    *entry.2.get_or_insert(0) += count;
                }
                entry.3 = entry.3.max(command_fill_alpha(command));
                if is_connector {
                    let segs = command.world_path_segments(item.transform);
                    if !segs.is_empty() {
                        connector_segments_by_label
                            .entry(item.label.as_str())
                            .or_default()
                            .extend(segs);
                    }
                }
            }

            let key = (part.scene.clone(), item.label.clone());
            if draw_order_set.insert(key.clone()) {
                draw_order.push(key);
            }
        }
        for item in &part.program.items {
            let bounds = part
                .program
                .precise_bounds
                .get(&item.label)
                .map(|rect| Box2::new(rect.x0, rect.y0, rect.x1, rect.y1));
            let effective_opacity = item.opacity
                * space3d_ancestor_opacity(
                    part.timeline,
                    &part.scene,
                    &by_actor,
                    &item.label,
                    time_ms,
                );
            let (text_max_width, text_overflow) =
                text_measurements(part.timeline, &item.label, time_ms);
            let measured_text_width = bounds.map(|b| (b.x1 - b.x0).max(0.0) as f32);
            let raw_on_frame_fraction = bounds.map_or(0.0, |b| on_frame_fraction(b, dimensions));
            let padded_on_frame_fraction =
                bounds.map_or(0.0, |b| on_frame_fraction(b.padded(BOUNDS_PAD), dimensions));
            let (draw_items, draw_commands, path_segments, fill_alpha) = draw_counts
                .get(item.label.as_str())
                .copied()
                .map_or((None, None, None, None), |(items, commands, segments, alpha)| {
                    (Some(items), Some(commands), segments, Some(alpha))
                });
            let entity_id = part.timeline.world().get_id(&item.label);
            let static_actor =
                actors.iter().find(|a| a.scene == part.scene && a.label == item.label);
            let provenance = entity_id.and_then(|id| part.timeline.actor_provenance(id));
            let is_loop_instance = static_actor.map(|a| a.is_loop_instance).unwrap_or_else(|| {
                provenance.is_some_and(|p| !p.loops.is_empty())
                    || item
                        .label
                        .split('.')
                        .any(|seg| animatix_syntax::ast::is_array_member_label(seg).is_some())
            });
            let is_synthesized = static_actor
                .map(|a| a.is_synthesized)
                .unwrap_or_else(|| provenance.is_some_and(|p| p.synthesized.is_some()));
            let content =
                entity_id.and_then(|id| extract_actor_content(part.timeline, id, time_ms));
            by_actor.insert(
                (part.scene.clone(), item.label.clone()),
                ActorFrameFact {
                    scene: part.scene.clone(),
                    label: item.label.clone(),
                    actor_id: format!("{}:{}", part.scene, item.label),
                    entity_index: entity_id.map(|id| id.0),
                    actor_type: entity_id
                        .map(|id| part.timeline.world().actor_type(id).to_string())
                        .or_else(|| static_actor.map(|a| a.actor_type.clone()))
                        .unwrap_or_default(),
                    shared_id: static_actor.and_then(|a| a.shared_id.clone()),
                    generated_by: static_actor.and_then(|a| a.generated_by.clone()),
                    is_loop_instance,
                    is_synthesized,
                    content,
                    opacity: Some(effective_opacity),
                    bounds,
                    on_frame_fraction: raw_on_frame_fraction,
                    padded_on_frame_fraction,
                    draw_items,
                    draw_commands,
                    path_segments,
                    text_max_width,
                    text_overflow,
                    measured_text_width,
                    text_at_display: (effective_opacity > 0.01)
                        .then(|| {
                            display_width.and_then(|width| {
                                measure_display_text(part, item, bounds, width, dimensions.width)
                            })
                        })
                        .flatten(),
                    spatial: part.timeline.spatial_actor_box(&item.label, time_ms),
                    spatial_render: part.timeline.spatial_render_path(&item.label, time_ms),
                    fill_alpha,
                    connector_segments: connector_segments_by_label
                        .get(item.label.as_str())
                        .cloned()
                        .unwrap_or_default(),
                },
            );
        }

        for actor in actors.iter().filter(|actor| actor.scene == part.scene) {
            let key = (part.scene.clone(), actor.label.clone());
            if by_actor.contains_key(&key) {
                continue;
            }
            let Some(id) = part.timeline.world().get_id(&actor.label) else {
                continue;
            };
            let opacity = track_product(part.timeline, id, time_ms);
            let (text_max_width, text_overflow) =
                text_measurements(part.timeline, &actor.label, time_ms);
            let content = extract_actor_content(part.timeline, id, time_ms);
            by_actor.insert(
                key,
                ActorFrameFact {
                    scene: part.scene.clone(),
                    label: actor.label.clone(),
                    actor_id: actor.actor_id.clone(),
                    entity_index: Some(actor.entity_index),
                    actor_type: actor.actor_type.clone(),
                    shared_id: actor.shared_id.clone(),
                    generated_by: actor.generated_by.clone(),
                    is_loop_instance: actor.is_loop_instance,
                    is_synthesized: actor.is_synthesized,
                    content,
                    opacity: Some(opacity),
                    bounds: None,
                    on_frame_fraction: 0.0,
                    padded_on_frame_fraction: 0.0,
                    draw_items: None,
                    draw_commands: None,
                    path_segments: None,
                    text_max_width,
                    text_overflow,
                    measured_text_width: None,
                    text_at_display: None,
                    spatial: part.timeline.spatial_actor_box(&actor.label, time_ms),
                    spatial_render: part.timeline.spatial_render_path(&actor.label, time_ms),
                    fill_alpha: None,
                    connector_segments: Vec::new(),
                },
            );
        }
    }

    let actor_frames: Vec<ActorFrameFact> = by_actor.into_values().collect();
    let cast = actor_frames
        .iter()
        .filter(|frame_actor| {
            let visual = actors.iter().any(|actor| {
                actor.scene == frame_actor.scene && actor.label == frame_actor.label && actor.visual
            });
            visual
                && frame_actor.opacity.unwrap_or(0.0) > 0.01
                && frame_actor.bounds.is_some()
                && frame_actor.padded_on_frame_fraction > 0.0
        })
        .count();
    let state_digest = frame_state_digest(&actor_frames);
    let (camera_follow_aim, camera_follow_points) = match program_frame.parts.as_slice() {
        [part] => (part.program.camera_follow_aim, part.program.camera_follow_points),
        _ => (None, None),
    };
    let scope = match program_frame.parts.as_slice() {
        [from, to] => FrameScope::Transition {
            from_scene: from.scene.clone(),
            to_scene: to.scene.clone(),
        },
        [only] => FrameScope::Scene(only.scene.clone()),
        _ => FrameScope::Scene(program_frame.scene.clone()),
    };
    let scene = scope.display_label();
    Ok(FrameFact {
        camera_follow_points,
        camera_follow_aim,
        time_s,
        scope,
        scene,
        cast,
        ink_fraction: None,
        state_digest: Some(state_digest),
        actors: actor_frames,
        draw_order,
    })
}

fn command_fill_alpha(command: &RenderCommand) -> f32 {
    match command {
        RenderCommand::RoundedSurface { fill, .. } => f32::from(fill[3]) / 255.0,
        RenderCommand::Paths { paths } => paths
            .iter()
            .map(|path| {
                if let Some(gradient) = &path.fill_gradient {
                    if gradient.stops.is_empty() {
                        0.0
                    } else {
                        gradient.stops.iter().map(|stop| stop.color[3]).fold(1.0_f32, f32::min)
                    }
                } else if let Some(color) = path.fill {
                    color.components[3]
                } else {
                    0.0
                }
            })
            .fold(0.0_f32, f32::max),
        _ => 0.0,
    }
}

/// Stable within a run; used only to compare consecutive structural samples.
fn frame_state_digest(actors: &[ActorFrameFact]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut write = |value: u64| {
        hash ^= value;
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    };
    for actor in actors {
        for byte in actor.scene.as_bytes().iter().chain(actor.label.as_bytes()) {
            write(u64::from(*byte));
        }
        write((actor.opacity.unwrap_or(0.0) * 1000.0) as u64);
        for value in actor.bounds.map_or([0.0; 4], Box2::coordinates) {
            write((value * 1000.0) as i64 as u64);
        }
        write(u64::from(actor.draw_items.unwrap_or(0)));
        write(u64::from(actor.draw_commands.unwrap_or(0)));
    }
    hash
}

fn measure_display_text(
    part: &crate::frame_source::ProgramPart<'_>,
    item: &animatix::timeline::scene_program::SceneItem,
    bounds: Option<Box2>,
    display_width: u32,
    canvas_width: u32,
) -> Option<DisplayTextFact> {
    use animatix::timeline::{ActorField, PropertyValue};

    if item.opacity <= 0.01 {
        return None;
    }
    let is_text = |command: &RenderCommand| matches!(command, RenderCommand::Text { .. });
    let text_bounds = item
        .commands
        .iter()
        .filter(|command| is_text(command))
        .filter_map(|command| command.local_bounds(None))
        .map(|rect| item.transform.transform_rect_bbox(rect))
        .reduce(|left, right| left.union(right))
        .map(|rect| Box2::new(rect.x0, rect.y0, rect.x1, rect.y1))
        .or_else(|| {
            (!item.commands.is_empty() && item.commands.iter().all(is_text))
                .then_some(bounds)
                .flatten()
        })?;
    if text_bounds.y1 <= text_bounds.y0 {
        return None;
    }
    let world = part.timeline.world();
    let role = world.get_id(&item.label).and_then(|id| {
        match world.read_property_value(
            id,
            ActorField::Tagged("role"),
            animatix::time::sample_tick_millis(part.local_time_s),
        ) {
            Some(PropertyValue::String(role)) if !role.is_empty() => Some(role),
            _ => None, // Some generated and most legacy actors have no role.
        }
    });
    Some(DisplayTextFact {
        width_px: display_width,
        bounds_height_px: (text_bounds.y1 - text_bounds.y0) * f64::from(display_width)
            / f64::from(canvas_width),
        text_bounds,
        role,
    })
}

fn text_measurements(
    timeline: &animatix::timeline::Timeline,
    label: &str,
    time_ms: u64,
) -> (Option<f32>, Option<String>) {
    let Some(id) = timeline.world().get_id(label) else {
        return (None, None);
    };
    let Some(text) = timeline.world().text(id) else {
        return (None, None);
    };
    let max_width = text.text_max_width.as_ref().map(|track| track.evaluate(time_ms));
    let overflow = text.overflow.as_ref().map(|track| track.evaluate(time_ms));
    (max_width, overflow)
}

fn track_product(
    timeline: &animatix::timeline::Timeline,
    id: animatix::timeline::EntityId,
    time_ms: u64,
) -> f32 {
    let world = timeline.world();
    let mut opacity = 1.0f32;
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        opacity *= world.style(current).opacity.get(time_ms, 1.0);
        cursor = world.hierarchy(current).parent;
    }
    opacity
}

fn space3d_ancestor_opacity(
    timeline: &animatix::timeline::Timeline,
    scene: &str,
    by_actor: &BTreeMap<(String, String), ActorFrameFact>,
    label: &str,
    time_ms: u64,
) -> f32 {
    let world = timeline.world();
    let Some(id) = world.get_id(label) else {
        return 1.0;
    };
    let mut cursor = world.hierarchy(id).parent;
    while let Some(ancestor_id) = cursor {
        if animatix_core::spatial::role_for_type(world.actor_type(ancestor_id))
            == animatix_core::spatial::SpatialRole::Space
        {
            let Some(root_label) = world.label(ancestor_id) else {
                return 1.0;
            };
            return by_actor
                .get(&(scene.to_string(), root_label.to_string()))
                .and_then(|frame| frame.opacity)
                .unwrap_or_else(|| track_product(timeline, ancestor_id, time_ms));
        }
        cursor = world.hierarchy(ancestor_id).parent;
    }
    1.0
}

/// Fraction of `bounds` that lies inside the canvas (0 when bounds has no
/// area; 1 when fully on frame).
pub(crate) fn on_frame_fraction(bounds: Box2, dimensions: SceneDimensions) -> f64 {
    let width = (bounds.x1 - bounds.x0).max(0.0);
    let height = (bounds.y1 - bounds.y0).max(0.0);
    let area = width * height;
    if area <= f64::EPSILON {
        return 0.0;
    }
    let x_overlap = (bounds.x1.min(dimensions.width as f64) - bounds.x0.max(0.0)).max(0.0);
    let y_overlap = (bounds.y1.min(dimensions.height as f64) - bounds.y0.max(0.0)).max(0.0);
    (x_overlap * y_overlap / area).clamp(0.0, 1.0)
}

#[path = "facts_redundant.rs"]
mod facts_redundant;
use facts_redundant::collect_redundant_keyframes;
