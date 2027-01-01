//! Render rich `@label` content slot children at the computed annotation label anchor.

use super::*;
use crate::timeline::behavior::builtin::annotation::{
    resolve_brace_label_anchor, resolve_callout_label_anchor,
};
use crate::timeline::callout_geometry::{FrameTargetResolver, derive_callout_geometry};
use crate::timeline::property_engine::PropertyValue;

impl Timeline {
    /// Compute the local anchor point `[x, y]` for a `Callout` or `Brace` `@label` slot.
    pub(crate) fn annotation_label_anchor(
        &self,
        node_id: EntityId,
        frame: &crate::primitives::RenderFrame<'_>,
    ) -> Option<[f64; 2]> {
        if !self.world.exists(node_id) {
            return None;
        }
        let time_ms = frame.time_ms;
        let scene_dimensions = frame.scene_dimensions;
        let overrides = frame.overrides;
        let geometry = self.world.geometry(node_id);
        let shape = self.world.shape(node_id)?;
        let node_ov = overrides.get_by_id(&self.world, node_id);
        if self.world.caps(node_id).callout {
            let resolver = FrameTargetResolver {
                timeline: self,
                frame,
            };
            let geom = derive_callout_geometry(
                geometry,
                shape,
                time_ms,
                Some(&resolver),
                scene_dimensions,
            );
            let mut from = geom.from;
            let mut to = geom.to;
            if let Some(ov) = node_ov {
                if let Some(Value::Vec2(f)) = ov.get("from") {
                    from = [f[0] as f32, f[1] as f32];
                }
                if let Some(Value::Vec2(t)) = ov.get("to") {
                    to = [t[0] as f32, t[1] as f32];
                }
            }
            let explicit_label_at = node_ov
                .and_then(|ov| match ov.get("label_at") {
                    Some(Value::Vec2(la)) => Some([la[0] as f32, la[1] as f32]),
                    _ => None,
                })
                .or_else(|| {
                    geometry
                        .extras()
                        .and_then(|e| e.label_at.as_ref())
                        .map(|track| track.evaluate(time_ms))
                });
            Some(resolve_callout_label_anchor(explicit_label_at, &geom, from, to, [0.0, 12.0]))
        } else {
            let mut from = shape.line_from.get(time_ms, [0.0, 0.0]);
            let mut to = shape.line_to.get(time_ms, [120.0, 0.0]);
            let mut standoff =
                geometry.extras().map_or(18.0, |e| e.callout_standoff.get(time_ms, 18.0));
            let plan = self.world.property_plan(node_id);
            let mut sharpness =
                crate::timeline::property_registry::plan_slot_id_for_tagged("sharpness")
                    .and_then(|slot| {
                        crate::timeline::property_engine::read_property_plan_slot(
                            plan, slot, time_ms,
                        )
                    })
                    .and_then(|pv| match pv {
                        PropertyValue::F32(s) if s.is_finite() => Some(s),
                        _ => None,
                    })
                    .unwrap_or(0.5);
            let mut direction =
                crate::timeline::property_registry::plan_slot_id_for_tagged("direction")
                    .and_then(|slot| {
                        crate::timeline::property_engine::read_property_plan_slot(
                            plan, slot, time_ms,
                        )
                    })
                    .and_then(|pv| match pv {
                        PropertyValue::String(d) if !d.is_empty() => Some(d),
                        _ => None,
                    })
                    .unwrap_or_else(|| String::from("auto"));
            if let Some(ov) = node_ov {
                if let Some(Value::Vec2(f)) = ov.get("from")
                    && f[0].is_finite()
                    && f[1].is_finite()
                {
                    from = [f[0] as f32, f[1] as f32];
                }
                if let Some(Value::Vec2(t)) = ov.get("to")
                    && t[0].is_finite()
                    && t[1].is_finite()
                {
                    to = [t[0] as f32, t[1] as f32];
                }
                if let Some(Value::Num(s)) = ov.get("sharpness")
                    && s.is_finite()
                {
                    sharpness = *s as f32;
                }
                if let Some(Value::Num(st)) = ov.get("standoff")
                    && st.is_finite()
                {
                    standoff = *st as f32;
                }
                if let Some(Value::Str(d)) = ov.get("direction") {
                    direction = d.clone();
                }
            }
            let (_, tip, normal) =
                crate::primitives::brace::build_brace_path(from, to, &direction, sharpness);
            Some(resolve_brace_label_anchor(tip, normal, standoff))
        }
    }

    pub(super) fn render_label_slot_children(
        &self,
        node_id: EntityId,
        global_transform: kurbo::Affine,
        global_opacity: f32,
        allow_pending_composites: bool,
        frame: &crate::primitives::RenderFrame<'_>,
        out: &mut crate::primitives::RenderOutputs<'_, '_>,
    ) {
        let Some(anchor) = self.annotation_label_anchor(node_id, frame) else {
            return;
        };
        let label_transform = global_transform * kurbo::Affine::translate((anchor[0], anchor[1]));
        let empty = crate::timeline::layout::empty_layout_positions();
        let ordered = self.ordered_siblings(
            &self.world.hierarchy(node_id).children,
            frame.time_ms,
            frame.overrides,
        );
        for &child_id in ordered.iter() {
            self.evaluate_node_by_id(
                child_id,
                label_transform,
                global_opacity,
                &empty,
                allow_pending_composites,
                frame,
                out,
            );
        }
    }
}
