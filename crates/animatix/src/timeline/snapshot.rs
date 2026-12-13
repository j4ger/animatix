//! A scene-local photograph and its authored exposure schedule.
use super::actions::{BuiltinInvocation, resolve_action_target};
use super::{EntityId, SceneDimensions, Timeline, Value, evaluate_expr};
use crate::ast::{Expr, InlineItem, Modifier, Property};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::primitives::{EvaluateCtx, Primitive, RenderCommand, TextCompileCtx};
use crate::renderer::error::RenderError;
use crate::scene::VectorArtwork;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::Mutex;

pub(crate) struct SnapshotPrimitive;
impl Primitive for SnapshotPrimitive {
    fn type_name(&self) -> &str {
        "Snapshot"
    }
    fn evaluate(
        &self,
        ctx: &EvaluateCtx,
        text: Option<&mut TextCompileCtx>,
    ) -> Result<Option<Vec<RenderCommand>>, RenderError> {
        evaluate(ctx, text)
    }
}

pub(super) struct ExposureSampler {
    pub context: (SceneDimensions, u64),
    pub timeline: Box<Timeline>,
}

pub(super) type Exposure = Result<Option<Arc<VectorArtwork>>, String>;

#[derive(Debug, Default)]
pub(super) struct ExposureCache {
    pub context: Option<(u64, SceneDimensions, u64)>,
    pub images: HashMap<u64, Exposure>,
}

impl Clone for ExposureCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[derive(Debug, Default)]
pub(super) struct SyncExposureCache(Mutex<ExposureCache>);

impl SyncExposureCache {
    #[inline]
    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, ExposureCache> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Clone for SyncExposureCache {
    fn clone(&self) -> Self {
        Self(Mutex::new(self.lock().clone()))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Snapshot {
    pub(super) source: EntityId,
    pub(super) relative_to: Option<EntityId>,
    pub(super) times: BTreeSet<u64>,
    pub(super) cache: SyncExposureCache,
}

impl Snapshot {
    pub(super) fn exposure_at(&self, ms: u64) -> Option<u64> {
        self.times.range(..=ms).next_back().copied()
    }
}

fn issue(subject: &str, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(DiagnosticCode::InvalidPropertyValue, DiagnosticPhase::Build, message.into())
        .with_subject(subject)
}

pub(crate) fn build(
    timeline: &mut Timeline,
    label: &str,
    ty: &'static str,
    props: &[Property],
    modifiers: &[Modifier],
    children: &[InlineItem],
    time_ms: f64,
    parent: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), Vec<Diagnostic>> {
    if !children.is_empty() || timeline.world.get_id(label).is_some() {
        return Err(vec![issue(
            label,
            "Declare a Snapshot once as a leaf; use capture() for another exposure",
        )]);
    }
    let env = timeline.build_eval_env(time_ms as u64);
    let resolve = |prop: &Property| {
        let path = match evaluate_expr(&prop.value, &env) {
            Ok(Value::ActorRef(reference)) => Some(reference.label().to_owned()),
            Err(_) if !matches!(prop.value, Expr::Str(_)) => {
                super::lookup::parse_actor_ref_literal(&prop.value)
            },
            _ => None,
        };
        path.and_then(|path| resolve_action_target(timeline, &path))
            .and_then(|resolved| timeline.world.get_id(&resolved))
            .ok_or_else(|| {
                vec![
                    issue(
                        label,
                        format!(
                            "Snapshot {} requires a previously declared actor in this scene",
                            prop.name
                        ),
                    )
                    .with_byte_span(prop.value_span),
                ]
            })
    };
    let source = props
        .iter()
        .rev()
        .find(|p| p.name == "source")
        .ok_or_else(|| vec![issue(label, "Snapshot requires source: actor")])
        .and_then(resolve)?;
    let relative_to =
        props.iter().rev().find(|p| p.name == "relative_to").map(resolve).transpose()?;
    let visual = props
        .iter()
        .filter(|p| !matches!(p.name.as_str(), "source" | "relative_to"))
        .cloned()
        .collect::<Vec<_>>();
    let timing = super::timing::parse_timing_modifiers(
        modifiers,
        super::timing::ModifierHost::ActorDeclaration,
        Some(label),
        diagnostics,
    );
    let shutter_ms = time_ms + timing.delay_ms;
    timeline.process_media_actor_decl(ty, label, &visual, &[], shutter_ms, parent, diagnostics);
    let id = timeline
        .world
        .get_id(label)
        .ok_or_else(|| vec![issue(label, "could not create Snapshot")])?;
    timeline.world.snapshots.insert(
        id,
        Box::new(Snapshot {
            source,
            relative_to,
            times: BTreeSet::from([shutter_ms as u64]),
            cache: SyncExposureCache::default(),
        }),
    );
    timeline.snapshot_ids.push(id);
    Ok(())
}

pub(crate) fn capture(
    action: &BuiltinInvocation,
    ms: f64,
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for label in &action.targets {
        let target =
            resolve_action_target(timeline, label).and_then(|name| timeline.world.get_id(&name));
        if let Some(photo) = target.and_then(|id| timeline.world.snapshots.get_mut(id)) {
            photo.times.insert(ms as u64);
        } else {
            diagnostics.push(
                issue(label, "capture() requires a Snapshot").with_byte_span(action.byte_span),
            );
        }
    }
}

impl Timeline {
    pub(crate) fn validate_snapshot_sources(&self, diagnostics: &mut Vec<Diagnostic>) {
        for (id, photo) in self.world.snapshots.iter_by_id() {
            let label = self.world.label(id).unwrap_or("Snapshot");
            if self.world.placement_domain(photo.source)
                != Some(animatix_core::spatial::Domain::Canvas)
            {
                diagnostics.push(issue(label, "Snapshot source must be in the 2D canvas"));
                continue;
            }
            let ancestors =
                std::iter::successors(self.world.hierarchy(photo.source).parent, |id| {
                    self.world.hierarchy(*id).parent
                });
            if let Some(reference) = photo.relative_to
                && !ancestors.clone().any(|id| id == reference)
            {
                diagnostics
                    .push(issue(label, "Snapshot relative_to must be an ancestor of source"));
            }
            let mut remaining = vec![photo.source];
            while let Some(node) = remaining.pop() {
                let ty = self.world.actor_type(node);
                if !matches!(
                    ty,
                    "Group"
                        | "Row"
                        | "Col"
                        | "Grid"
                        | "Stack"
                        | "Rect"
                        | "Ellipse"
                        | "Line"
                        | "Arrow"
                        | "Polygon"
                        | "Path"
                ) || self.world.effects.contains(node)
                    || self.world.geometry(node).projection.is_some()
                {
                    diagnostics.push(issue(label, format!("Snapshot source contains unsupported {ty} or effects at '{}'; use 2D vector shapes and groups", self.world.label(node).unwrap_or("?"))));
                    break;
                }
                remaining.extend(&self.world.hierarchy(node).children);
            }
        }
    }
}

pub(crate) fn evaluate(
    ctx: &EvaluateCtx,
    _: Option<&mut TextCompileCtx>,
) -> Result<Option<Vec<RenderCommand>>, RenderError> {
    let Some(photo) = ctx.world.and_then(|w| w.snapshots.get(ctx.id)) else {
        return Ok(None);
    };
    let cache = photo.cache.lock();
    let Some(exposure) = photo.exposure_at(ctx.time_ms).and_then(|t| cache.images.get(&t)) else {
        return Ok(None);
    };
    let ink = exposure.clone().map_err(RenderError::FrameRender)?;
    Ok(ink.map(|artwork| {
        vec![RenderCommand::VectorInstances {
            artwork,
            transforms: vec![kurbo::Affine::IDENTITY],
        }]
    }))
}

#[cfg(test)]
mod tests;
