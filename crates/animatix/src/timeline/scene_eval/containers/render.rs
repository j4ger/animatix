//! Region and subtree-bounds helpers shared by the container sub-pipelines.
//!
//! These stay on [`Timeline`] because every effect scope resolves its region
//! from timeline state (tagged `filter_bounds`, camera and parallax metadata,
//! and the bounds recorded by the sub-scene evaluation).

use crate::timeline::{EntityId, SceneDimensions, Timeline};

impl Timeline {
    /// Compute the region of interest for an effect scope from an authored
    /// `bounds: (x, y, w, h)` (tagged `filter_bounds` storage).
    /// Outer `None` means absent/invalid bounds: derive the content region.
    /// `Some(None)` means valid authored bounds cover the whole scene: use
    /// the full-scene backend, NEVER fall back to a content-derived region.
    /// `Some(Some(region))` is a bounded authored region.
    ///
    /// The authored rect is in scene coordinates but the sub-scene is rendered
    /// with the camera applied and the result blits back in that same space, so
    /// the bounds have to be carried through the same affine — otherwise a camera
    /// move leaves the scope filtering the rectangle the author pointed at
    /// before the move. The derived-bounds branch at the call site needs no such
    /// mapping: the subtree bounds it reads were recorded by that same
    /// transformed evaluation.
    pub(crate) fn effect_scope_region(
        &self,
        id: EntityId,
        scene_dimensions: SceneDimensions,
        time_ms: u64,
        overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> Option<Option<crate::timeline::effects::EffectRegion>> {
        let value = self.world.read_property_value(
            id,
            crate::timeline::property_registry::ActorField::Tagged("filter_bounds"),
            time_ms,
        );
        let Some(crate::timeline::PropertyValue::Vec4([x, y, w, h])) = value else {
            return None;
        };
        if ![x, y, w, h, x + w, y + h].iter().all(|value| value.is_finite()) || w <= 0.0 || h <= 0.0
        {
            return None;
        }
        let rect = kurbo::Rect::new(x as f64, y as f64, (x + w) as f64, (y + h) as f64);
        let camera = if self.is_camera_used() {
            let sample = self.camera.sample(time_ms, scene_dimensions, overrides);
            self.root_camera_affine(id, sample)
        } else {
            kurbo::Affine::IDENTITY
        };
        Some(Self::region_from_rect(
            camera.transform_rect_bbox(rect),
            self.world
                .effects(id)
                .map(|effects| effects.worst_case_support())
                .unwrap_or(0.0),
            scene_dimensions,
        ))
    }

    /// Union the recorded world bounds of `label`'s content subtree into `out`.
    ///
    /// Bounds are recorded by the sub-scene evaluation that just ran, so they
    /// reflect exactly what this frame drew. Nodes without recorded ink (pure
    /// containers, disabled effects) contribute nothing themselves; their
    /// subtrees are still walked.
    pub(crate) fn subtree_bounds_union(
        &self,
        label: &str,
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        out: &mut Option<kurbo::Rect>,
    ) {
        self.subtree_bounds_union_scaled(label, time_ms, overrides, 1.0, out);
    }

    fn subtree_bounds_union_scaled(
        &self,
        label: &str,
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        parent_scale: f64,
        out: &mut Option<kurbo::Rect>,
    ) {
        let id = self.world.get_id(label);
        let node_overrides = overrides.get(&self.world, label);
        let read_scale = |entity_id: EntityId,
                          name: &'static str,
                          field: crate::timeline::property_registry::ActorField|
         -> f64 {
            node_overrides
                .and_then(|values| match values.get(name) {
                    Some(crate::timeline::Value::Num(s)) if s.is_finite() => Some(s.abs()),
                    _ => None,
                })
                .or_else(|| match self.world.read_property_value(entity_id, field, time_ms) {
                    Some(crate::timeline::PropertyValue::F32(s)) if s.is_finite() => {
                        Some(f64::from(s.abs()))
                    },
                    _ => None,
                })
                .unwrap_or(1.0)
        };
        let local_scale = id.map_or(1.0, |entity_id| {
            let from_override = node_overrides.and_then(|ov| match ov.get("scale") {
                Some(crate::timeline::Value::Num(s)) if s.is_finite() => Some(s.abs()),
                Some(crate::timeline::Value::Vec2(v)) if v[0].is_finite() && v[1].is_finite() => {
                    Some(v[0].abs().max(v[1].abs()))
                },
                Some(crate::timeline::Value::Vec3(v)) if v[0].is_finite() && v[1].is_finite() => {
                    Some(v[0].abs().max(v[1].abs()))
                },
                _ => None,
            });
            from_override.unwrap_or_else(|| {
                let _ = &read_scale;
                let (px, py) = self.world.sample_plan_scale_xy(entity_id, time_ms);
                let plan_max = px.abs().max(py.abs());
                let scalar = match self.world.read_property_value(
                    entity_id,
                    crate::timeline::property_registry::ActorField::Scale,
                    time_ms,
                ) {
                    Some(crate::timeline::PropertyValue::F32(s)) if s.is_finite() => {
                        f64::from(s.abs())
                    },
                    Some(crate::timeline::PropertyValue::Vec2(v))
                        if v[0].is_finite() && v[1].is_finite() =>
                    {
                        f64::from(v[0].abs().max(v[1].abs()))
                    },
                    Some(crate::timeline::PropertyValue::Vec3(v))
                        if v[0].is_finite() && v[1].is_finite() =>
                    {
                        f64::from(v[0].abs().max(v[1].abs()))
                    },
                    _ => 1.0,
                };
                scalar * plan_max
            })
        });
        let effective_scale = parent_scale * local_scale;

        if let Some(mut rect) = self.precise_bounds_for(label) {
            if let Some(entity_id) = id {
                let stroke_width = node_overrides
                    .and_then(|values| match values.get("stroke_width") {
                        Some(crate::timeline::Value::Num(w)) => Some(*w as f32),
                        _ => None,
                    })
                    .or_else(|| {
                        match self.world.read_property_value(
                            entity_id,
                            crate::timeline::property_registry::ActorField::StrokeWidth,
                            time_ms,
                        ) {
                            Some(crate::timeline::PropertyValue::F32(w)) => Some(w),
                            _ => None,
                        }
                    })
                    .unwrap_or(0.0);
                let stroke_alpha = node_overrides
                    .and_then(|values| {
                        values.get("stroke").or_else(|| values.get("stroke_color")).and_then(|v| {
                            match v {
                                crate::timeline::Value::Color(c) => Some(c[3]),
                                _ => None,
                            }
                        })
                    })
                    .or_else(|| {
                        match self.world.read_property_value(
                            entity_id,
                            crate::timeline::property_registry::ActorField::StrokeColor,
                            time_ms,
                        ) {
                            Some(
                                crate::timeline::PropertyValue::Color(c)
                                | crate::timeline::PropertyValue::Vec4(c),
                            ) => Some(f64::from(c[3])),
                            _ => None,
                        }
                    })
                    .unwrap_or(1.0);
                if stroke_width.is_finite()
                    && stroke_width > 0.0
                    && stroke_alpha.is_finite()
                    && stroke_alpha > 0.0
                {
                    let pad = f64::from(stroke_width) * 0.5 * effective_scale.max(1.0) + 1.0;
                    if pad.is_finite() {
                        rect = rect.inflate(pad, pad);
                    }
                }
            }
            *out = Some(match out.take() {
                Some(accumulated) => accumulated.union(rect),
                None => rect,
            });
        }
        // `Space3D` already records the projected 2D canvas bounds of its entire
        // 3D subtree; nested 2D Plane children record unprojected plane-local bounds
        // and must not be unioned into canvas-space Filter regions.
        if let Some(entity_id) = id
            && self.world.spatial_role(entity_id) != animatix_core::spatial::SpatialRole::Space
        {
            for child in self.world.child_labels(entity_id) {
                self.subtree_bounds_union_scaled(child, time_ms, overrides, effective_scale, out);
            }
        }
    }

    /// Turn a content-bounds rectangle into an [`EffectRegion`], padding by
    /// `support` and clamping to the scene. Returns `None` when the padded
    /// region covers the whole scene (fall back to the full-scene path) or is
    /// degenerate.
    pub(super) fn region_from_rect(
        rect: kurbo::Rect,
        support: f32,
        scene_dimensions: SceneDimensions,
    ) -> Option<crate::timeline::effects::EffectRegion> {
        let x0 = (rect.x0 as f32 - support).max(0.0);
        let y0 = (rect.y0 as f32 - support).max(0.0);
        let x1 = (rect.x1 as f32 + support).min(scene_dimensions.width as f32);
        let y1 = (rect.y1 as f32 + support).min(scene_dimensions.height as f32);
        let width = (x1 - x0).floor().max(1.0) as u32;
        let height = (y1 - y0).floor().max(1.0) as u32;
        if width >= scene_dimensions.width && height >= scene_dimensions.height {
            return None;
        }
        Some(crate::timeline::effects::EffectRegion {
            origin: [x0, y0],
            size: SceneDimensions { width, height },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::parse;

    fn eval_subtree_bounds(source: &str, container: &str) -> kurbo::Rect {
        let ast = parse(source);
        let report = Timeline::build_with_diagnostics(&ast, &Default::default());
        assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
        let timeline = report.output;
        let dims = SceneDimensions {
            width: 640,
            height: 360,
        };
        let _ = timeline.evaluate(0.0, dims);
        let mut out = None;
        timeline.subtree_bounds_union(
            container,
            0,
            crate::timeline::modifiers::FrameOverridesRef::Empty,
            &mut out,
        );
        out.expect("expected recorded subtree bounds")
    }

    #[test]
    fn subtree_bounds_ignore_transparent_stroke_and_factor_non_uniform_scale() {
        let transparent_stroke = eval_subtree_bounds(
            r#"
#0s
group: Group {
    box: Rect, size:(100, 60), at:(320, 180), color:blue, stroke:with_alpha(white, 0), stroke_width:40
}
"#,
            "group",
        );
        let no_stroke = eval_subtree_bounds(
            r#"
#0s
group: Group {
    box: Rect, size:(100, 60), at:(320, 180), color:blue, stroke_width:0
}
"#,
            "group",
        );
        assert!(
            (transparent_stroke.width() - no_stroke.width()).abs() < 1e-3,
            "transparent stroke must not inflate bounds: {transparent_stroke:?} vs {no_stroke:?}"
        );

        let scaled_stroke = eval_subtree_bounds(
            r#"
#0s
group: Group {
    box: Rect, size:(100, 60), at:(320, 180), scale:(3, 1), color:blue, stroke:white, stroke_width:10
}
"#,
            "group",
        );
        let unscaled_stroke = eval_subtree_bounds(
            r#"
#0s
group: Group {
    box: Rect, size:(100, 60), at:(320, 180), color:blue, stroke:white, stroke_width:10
}
"#,
            "group",
        );
        // Box bottom is 180+30=210 in both cases; scale_x:3 widens stroke padding from 5+1=6 to 15+1=16 (+10 on y1).
        assert!(
            scaled_stroke.y1 >= unscaled_stroke.y1 + 9.5,
            "non-uniform scale_x should scale stroke padding: {scaled_stroke:?} vs {unscaled_stroke:?}"
        );
    }
}
