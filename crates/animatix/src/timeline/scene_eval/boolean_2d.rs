//! 2D Boolean CSG container evaluation and memoization.

use super::*;

enum Boolean2dOperand {
    Single(kurbo::Affine, std::sync::Arc<kurbo::BezPath>),
    Group(smallvec::SmallVec<[(kurbo::Affine, std::sync::Arc<kurbo::BezPath>); 4]>),
}

impl Timeline {
    /// Sample the `Boolean` operation (`union`, `subtract`, `intersect`) for `id`.
    pub(crate) fn boolean_op_at(
        &self,
        id: EntityId,
        time_ms: u64,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> crate::scene::geom_kernel::BooleanOp {
        use crate::scene::geom_kernel::BooleanOp;
        let parse_op = |s: &str| match s {
            "subtract" => BooleanOp::Subtract,
            "intersect" => BooleanOp::Intersect,
            _ => BooleanOp::Union,
        };
        if let Some(node_ov) = overrides.get_by_id(&self.world, id)
            && let Some(crate::timeline::Value::Str(s)) = node_ov.get("op")
        {
            return parse_op(s);
        }
        let plan = self.world.property_plan(id);
        if let Some(slot_id) = crate::timeline::property_registry::plan_slot_id_for_tagged("op")
            && let Some(pv) =
                crate::timeline::property_engine::read_property_plan_slot(plan, slot_id, time_ms)
        {
            match pv {
                crate::timeline::property_engine::PropertyValue::Enum(s)
                | crate::timeline::property_engine::PropertyValue::String(s) => {
                    return parse_op(&s);
                },
                _ => {},
            }
        }
        BooleanOp::Union
    }

    fn collect_2d_boolean_group_operands(
        &self,
        group_id: EntityId,
        parent_affine: kurbo::Affine,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
        out: &mut smallvec::SmallVec<[(kurbo::Affine, std::sync::Arc<kurbo::BezPath>); 4]>,
    ) {
        let children: smallvec::SmallVec<[EntityId; 8]> =
            self.world.hierarchy(group_id).children.iter().copied().collect();
        for child_id in children {
            if !self.world.exists(child_id)
                || time_ms < self.world.first_seen(child_id)
                || !self.world.meta(child_id).visible
            {
                continue;
            }
            let node = self.evaluate_node_transform(
                child_id,
                time_ms,
                1.0,
                kurbo::Affine::IDENTITY,
                scene_dimensions,
                None,
                overrides,
            );
            let child_affine = parent_affine * node.local_transform;
            if let Some(path) =
                self.local_clip_path_arc(child_id, time_ms, scene_dimensions, overrides)
            {
                out.push((child_affine, path));
            } else if self.world.spatial_role(child_id)
                == animatix_core::spatial::SpatialRole::Group
            {
                self.collect_2d_boolean_group_operands(
                    child_id,
                    child_affine,
                    time_ms,
                    scene_dimensions,
                    overrides,
                    out,
                );
            }
        }
    }

    /// Evaluate a 2D `Boolean` container (Canvas or Surface domain) into a shared
    /// `Arc<kurbo::BezPath>`, memoizing the CSG result by operand transforms and path digests.
    pub(crate) fn evaluate_2d_boolean_path_arc(
        &self,
        node_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<std::sync::Arc<kurbo::BezPath>> {
        use crate::scene::geom_kernel::BooleanOp;
        use crate::timeline::caches::{DeterministicHasher, affine_bits_norm, hash_bez_path};
        use std::hash::Hasher;

        const BOOLEAN_2D_FLATTEN_TOL: f64 = 0.25;
        let op = self.boolean_op_at(node_id, time_ms, overrides);
        let children: smallvec::SmallVec<[EntityId; 8]> =
            self.world.hierarchy(node_id).children.iter().copied().collect();
        let mut operands: smallvec::SmallVec<[Boolean2dOperand; 8]> =
            smallvec::SmallVec::with_capacity(children.len());
        for child_id in children {
            if !self.world.exists(child_id)
                || time_ms < self.world.first_seen(child_id)
                || !self.world.meta(child_id).visible
            {
                continue;
            }
            if self.world.spatial_role(child_id)
                == animatix_core::spatial::SpatialRole::Group
            {
                let node = self.evaluate_node_transform(
                    child_id,
                    time_ms,
                    1.0,
                    kurbo::Affine::IDENTITY,
                    scene_dimensions,
                    None,
                    overrides,
                );
                let mut parts = smallvec::SmallVec::new();
                self.collect_2d_boolean_group_operands(
                    child_id,
                    node.local_transform,
                    time_ms,
                    scene_dimensions,
                    overrides,
                    &mut parts,
                );
                if !parts.is_empty() {
                    operands.push(Boolean2dOperand::Group(parts));
                }
            } else if let Some(path) =
                self.local_clip_path_arc(child_id, time_ms, scene_dimensions, overrides)
            {
                let node = self.evaluate_node_transform(
                    child_id,
                    time_ms,
                    1.0,
                    kurbo::Affine::IDENTITY,
                    scene_dimensions,
                    None,
                    overrides,
                );
                operands.push(Boolean2dOperand::Single(node.local_transform, path));
            }
        }
        if operands.is_empty() {
            return None;
        }

        let op_tag: u8 = match op {
            BooleanOp::Union => 0,
            BooleanOp::Subtract => 1,
            BooleanOp::Intersect => 2,
        };
        let mut hasher = DeterministicHasher::new();
        hasher.write_u8(op_tag);
        hasher.write_usize(operands.len());
        for operand in &operands {
            match operand {
                Boolean2dOperand::Single(affine, path) => {
                    hasher.write_u8(0);
                    for bits in affine_bits_norm(*affine) {
                        hasher.write_word(bits);
                    }
                    hasher.write_word(hash_bez_path(path));
                },
                Boolean2dOperand::Group(parts) => {
                    hasher.write_u8(1);
                    hasher.write_usize(parts.len());
                    for (affine, path) in parts {
                        for bits in affine_bits_norm(*affine) {
                            hasher.write_word(bits);
                        }
                        hasher.write_word(hash_bez_path(path));
                    }
                },
            }
        }
        let digest = hasher.finish();
        if let Some(cached) = self.eval_caches.get_boolean_2d_memo(node_id, digest) {
            return (!cached.elements().is_empty()).then_some(cached);
        }

        let materialize = |op_item: Boolean2dOperand| -> kurbo::BezPath {
            match op_item {
                Boolean2dOperand::Single(affine, path) => {
                    let mut p = (*path).clone();
                    p.apply_affine(affine);
                    p
                },
                Boolean2dOperand::Group(parts) => {
                    let mut grouped = kurbo::BezPath::new();
                    for (affine, path) in parts {
                        let mut p = (*path).clone();
                        p.apply_affine(affine);
                        grouped.extend(p.elements().iter().copied());
                    }
                    grouped
                },
            }
        };

        let mut iter = operands.into_iter().map(materialize);
        let mut acc = iter.next()?;
        for rhs in iter {
            acc = crate::scene::geom_kernel::boolean_2d(&acc, &rhs, op, BOOLEAN_2D_FLATTEN_TOL);
            if acc.elements().is_empty() {
                break;
            }
        }
        let arc = std::sync::Arc::new(acc);
        self.eval_caches
            .insert_boolean_2d_memo(node_id, digest, std::sync::Arc::clone(&arc));
        (!arc.elements().is_empty()).then_some(arc)
    }

    /// Evaluate a 2D `Boolean` container (Canvas or Surface domain) into an owned `kurbo::BezPath`.
    #[cfg(test)]
    pub(crate) fn evaluate_2d_boolean_path(
        &self,
        node_id: EntityId,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        overrides: crate::timeline::modifiers::FrameOverridesRef<'_>,
    ) -> Option<kurbo::BezPath> {
        self.evaluate_2d_boolean_path_arc(node_id, time_ms, scene_dimensions, overrides)
            .map(|path| (*path).clone())
    }

    pub(super) fn evaluate_2d_boolean_commands(
        &self,
        node_id: EntityId,
        frame: &crate::primitives::RenderFrame<'_>,
        node_overrides: Option<crate::timeline::modifiers::NodeOverrides<'_>>,
    ) -> Vec<crate::primitives::RenderCommand> {
        let Some(path) = self.evaluate_2d_boolean_path_arc(
            node_id,
            frame.time_ms,
            frame.scene_dimensions,
            frame.overrides,
        ) else {
            return Vec::new();
        };
        let style = crate::primitives::sample_shape_style(
            self.world.style(node_id),
            self.world.caps(node_id),
            frame.time_ms,
            node_overrides,
        );
        let fill = if style.fill_opacity > 0.0 && style.color[3] > 0.0 {
            Some(peniko::Color::from_rgba8(
                (style.color[0] * 255.0) as u8,
                (style.color[1] * 255.0) as u8,
                (style.color[2] * 255.0) as u8,
                (style.color[3] * 255.0 * style.fill_opacity) as u8,
            ))
        } else {
            None
        };
        let stroke = crate::timeline::shapes::shape_stroke(style.stroke_color, style.stroke_width);
        let vp = VelloPath {
            path,
            fill,
            stroke,
            line_cap: style.line_cap,
            line_join: style.line_join,
            ..Default::default()
        };
        vec![crate::primitives::RenderCommand::Paths { paths: vec![vp] }]
    }
}
