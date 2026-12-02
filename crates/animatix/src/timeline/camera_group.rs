//! Fit multiple live actor bounds in a single camera shot.
use super::camera::CameraFrame;
use super::{EntityId, Environment, Timeline, Value};
use crate::ast::{Expr, Modifier};
use crate::primitives::RenderFrame;
use kurbo::{Rect, Vec2};

#[derive(Clone, Debug)]
pub(super) struct GroupFraming {
    targets: Vec<EntityId>,
    padding: f64,
    max_zoom: f64,
}

impl GroupFraming {
    pub(super) fn bind(
        timeline: &Timeline,
        value: &Expr,
        modifiers: &[Modifier],
        env: &Environment,
    ) -> Result<Self, String> {
        let Expr::List(items) = value else {
            return Err("camera.frame expects a list of actors".into());
        };
        let mut targets = Vec::with_capacity(items.len());
        for item in items {
            let label = match super::evaluate_expr(item, env) {
                Ok(Value::ActorRef(actor)) => Some(actor.label().to_owned()),
                _ => super::lookup::parse_actor_ref_literal(item),
            }
            .ok_or("camera.frame expects actor names")?;
            let id = timeline
                .world
                .get_id(&label)
                .or_else(|| {
                    let path: Vec<_> = label.split('.').collect();
                    timeline
                        .world
                        .resolve_path(&path)
                        .and_then(|label| timeline.world.get_id(&label))
                })
                .ok_or_else(|| format!("unknown camera.frame actor '{label}'"))?;
            if timeline.camera_weight(id) != 1.0 {
                return Err(format!(
                    "camera.frame actor '{label}' must be on a full-speed camera layer"
                ));
            }
            if !targets.contains(&id) {
                targets.push(id);
            }
        }
        if targets.len() < 2 {
            return Err("camera.frame requires at least two distinct actors".into());
        }
        let mut padding = 40.0;
        let mut max_zoom = 2.0;
        let dims = timeline.canvas_dimensions();
        for modifier in modifiers {
            match modifier.name.as_deref() {
                Some("padding") => match super::evaluate_expr(&modifier.value, env) {
                    Ok(Value::Num(v))
                        if v >= 0. && v * 2. < f64::from(dims.width.min(dims.height)) =>
                    {
                        padding = v
                    },
                    _ => return Err("camera.frame padding must leave a positive viewport".into()),
                },
                Some("max_zoom") => match super::evaluate_expr(&modifier.value, env) {
                    Ok(Value::Num(v)) if v.is_finite() && v > 0. => max_zoom = v,
                    _ => return Err("camera.frame max_zoom must be finite and positive".into()),
                },
                _ => {},
            }
        }
        Ok(Self {
            targets,
            padding,
            max_zoom,
        })
    }

    pub(super) fn fit(
        &self,
        timeline: &Timeline,
        frame: &RenderFrame<'_>,
        camera: CameraFrame,
        strength: f64,
    ) -> Option<(Vec2, f64)> {
        let rotation = camera.rotation();
        let mut union: Option<Rect> = None;
        for &id in &self.targets {
            let (bounds, _) = timeline.actor_point_geometry(id, frame, false)?;
            let rotated = rotation.transform_rect_bbox(bounds);
            union = Some(union.map_or(rotated, |previous| previous.union(rotated)));
        }
        Some(camera.fit_group(
            union?,
            frame.scene_dimensions,
            self.padding,
            self.max_zoom,
            strength,
        ))
    }
}
