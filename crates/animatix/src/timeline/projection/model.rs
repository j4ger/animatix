use std::sync::Arc;

use super::{
    Diagnostic, DiagnosticCode, DiagnosticPhase, Environment, ProjectedGeometry, Property,
    Timeline, Value, error,
};
use crate::{scene::SpatialTexture, timeline::model_asset::ModelAsset};

#[derive(Clone, Debug)]
pub(super) struct MeshInstance {
    source: String,
    texture_source: Option<String>,
    pub asset: Arc<ModelAsset>,
    pub replacement: Option<SpatialTexture>,
    pub scale: f64,
}

impl MeshInstance {
    pub fn scaled_bounds(&self) -> [[f64; 3]; 2] {
        let mut lower = [f64::INFINITY; 3];
        let mut upper = [f64::NEG_INFINITY; 3];
        for part in &self.asset.parts {
            for axis in 0..3 {
                lower[axis] = lower[axis].min(part.mesh.bounds[0][axis] * self.scale);
                upper[axis] = upper[axis].max(part.mesh.bounds[1][axis] * self.scale);
            }
        }
        [lower, upper]
    }
}

pub(super) fn declaration_property(name: &str) -> bool {
    matches!(name, "source" | "texture" | "unit_scale")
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
        let mut scale = old.map_or(1., |mesh| mesh.scale);
        let first_diagnostic = diagnostics.len();
        for prop in props.iter().filter(|p| declaration_property(&p.name)) {
            match (prop.name.as_str(), super::super::evaluate_expr(&prop.value, env)) {
                ("source", Ok(Value::Str(path))) if !path.is_empty() => source = Some(path),
                ("texture", Ok(Value::Str(path))) if !path.is_empty() => texture = Some(path),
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
                    let expected = if name == "unit_scale" {
                        "a finite positive number"
                    } else {
                        "a nonempty path"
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
            if old.source != source || old.texture_source != texture || old.scale != scale {
                diagnostics.push(error(
                    label,
                    "Mesh3D source, texture and unit_scale are fixed at declaration",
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
        let replacement = if let Some(path) = &texture {
            if asset.parts.iter().any(|part| part.mesh.uv.is_none()) {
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
            asset,
            replacement,
            scale,
        }));
    }
}
