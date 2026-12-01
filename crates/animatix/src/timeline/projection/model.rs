use std::sync::Arc;

use super::{
    Diagnostic, DiagnosticCode, DiagnosticPhase, Environment, ProjectedGeometry, Property,
    Timeline, Value, error,
};
use crate::{
    scene::{SpatialMesh, SpatialTexture},
    timeline::model_asset::{ModelAsset, ModelNodePose, ModelPart},
};

#[derive(Clone, Debug)]
pub(super) struct MeshInstance {
    source: String,
    texture_source: Option<String>,
    pub(super) node: Option<String>,
    pub asset: Arc<ModelAsset>,
    pub replacement: Option<SpatialTexture>,
    pub scale: f64,
    pub node_pose: Option<ModelNodePose>,
}

impl MeshInstance {
    pub fn draw_parts(&self) -> impl Iterator<Item = (&ModelPart, &std::sync::Arc<SpatialMesh>)> {
        self.asset.parts.iter().filter_map(move |part| match &self.node {
            Some(node) if part.node_name.as_deref() == Some(node.as_str()) => {
                Some((part, &part.mesh))
            },
            Some(_) => None,
            None => Some((part, &part.mesh)),
        })
    }

    pub fn scaled_bounds(&self) -> [[f64; 3]; 2] {
        if self.node.is_none() {
            return self.asset.bounds.map(|axis| axis.map(|value| value * self.scale));
        }
        let mut lower = [f64::INFINITY; 3];
        let mut upper = [f64::NEG_INFINITY; 3];
        for (_, mesh) in self.draw_parts() {
            for axis in 0..3 {
                lower[axis] = lower[axis].min(mesh.bounds[0][axis] * self.scale);
                upper[axis] = upper[axis].max(mesh.bounds[1][axis] * self.scale);
            }
        }
        [lower, upper]
    }
}

pub(super) fn declaration_property(name: &str) -> bool {
    matches!(name, "source" | "texture" | "unit_scale" | "node")
}

impl Timeline {
    pub(super) fn declare_mesh(
        &mut self,
        geometry: &mut ProjectedGeometry,
        label: &str,
        props: &[Property],
        env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let old = geometry.mesh.as_deref();
        let mut source = old.map(|mesh| mesh.source.clone());
        let mut texture = old.and_then(|mesh| mesh.texture_source.clone());
        let mut node = old.and_then(|mesh| mesh.node.clone());
        let mut scale = old.map_or(1., |mesh| mesh.scale);
        let first_diagnostic = diagnostics.len();
        for prop in props.iter().filter(|p| declaration_property(&p.name)) {
            match (prop.name.as_str(), super::super::evaluate_expr(&prop.value, env)) {
                ("source", Ok(Value::Str(path))) if !path.is_empty() => source = Some(path),
                ("texture", Ok(Value::Str(path))) if !path.is_empty() => texture = Some(path),
                ("node", Ok(Value::Str(name))) if !name.is_empty() => node = Some(name),
                ("unit_scale", Ok(Value::Num(value)))
                    if (value as f32).is_finite() && value > 0. =>
                {
                    scale = value;
                },
                (_, Err(message)) => {
                    diagnostics
                        .push(error(label, message.to_string()).with_byte_span(prop.value_span));
                },
                (name, _) => {
                    let expected = match name {
                        "unit_scale" => "a finite positive number",
                        "node" => "a nonempty, case-sensitive GLB node name",
                        _ => "a nonempty path",
                    };
                    diagnostics.push(
                        error(label, format!("Mesh3D {name} expects {expected}"))
                            .with_byte_span(prop.value_span),
                    );
                },
            }
        }
        if diagnostics.len() != first_diagnostic {
            return;
        }
        let Some(source) = source else {
            diagnostics.push(error(label, "Mesh3D requires source"));
            return;
        };
        if let Some(old) = old {
            if old.source != source
                || old.texture_source != texture
                || old.node != node
                || old.scale != scale
            {
                diagnostics.push(error(
                    label,
                    "Mesh3D source, texture, node and unit_scale are fixed at declaration",
                ));
            }
            return;
        }
        let cache = Arc::make_mut(&mut self.asset_cache);
        let report = |path: &str, message: String| {
            Diagnostic::error(DiagnosticCode::MediaLoadFailure, DiagnosticPhase::Build, message)
                .with_subject(label)
                .with_path(path)
        };
        let asset = match cache.load_model_for(&source, label) {
            Ok(asset) => asset,
            Err(message) => {
                diagnostics.push(report(&source, message));
                return;
            },
        };
        let node_pose = if let Some(name) = node.as_deref() {
            if asset.parts.iter().all(|part| part.node_index.is_none()) {
                diagnostics.push(error(label, "Mesh3D node selectors require a GLB source"));
                return;
            }
            let matching: Vec<_> = asset
                .parts
                .iter()
                .filter(|part| part.node_name.as_deref() == Some(name))
                .collect();
            let node_ids = matching
                .iter()
                .filter_map(|part| part.node_index)
                .collect::<std::collections::BTreeSet<_>>();
            if matching.is_empty() {
                diagnostics.push(error(
                    label,
                    format!("Mesh3D node {name:?} was not found in the GLB source"),
                ));
                return;
            }
            if node_ids.len() > 1 {
                diagnostics.push(error(
                    label,
                    format!(
                        "Mesh3D node name {name:?} is ambiguous; rename it to be unique in the GLB"
                    ),
                ));
                return;
            }
            matching.first().and_then(|part| part.node_pose)
        } else {
            None
        };
        if node.is_some() && node_pose.is_none() {
            diagnostics.push(error(label, "Mesh3D selected GLB node has no usable transform"));
            return;
        }
        let replacement = if let Some(path) = &texture {
            if asset.parts.iter().any(|part| {
                node.as_ref().is_none_or(|node| part.node_name.as_ref() == Some(node))
                    && part.mesh.uv.is_none()
            }) {
                diagnostics.push(error(
                    label,
                    "Mesh3D texture overrides require UV coordinates on every primitive",
                ));
                return;
            }
            match cache.load_image_for(path, label) {
                Ok(image) => Some(SpatialTexture::replacement(image)),
                Err(message) => {
                    diagnostics.push(report(path, message));
                    return;
                },
            }
        } else {
            None
        };
        geometry.mesh = Some(Box::new(MeshInstance {
            source,
            texture_source: texture,
            node,
            asset,
            replacement,
            scale,
            node_pose,
        }));
    }
}
