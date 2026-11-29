//! Transparent model layers require painter's order. Detect transitions whose
//! fully opaque/hidden endpoints still pass through intermediate alpha values.
use super::{Diagnostic, Interpolate, Kind, PropertyTrack, Timeline, error};

fn has_translucency<T: Interpolate>(track: &PropertyTrack<T>, alpha: impl Fn(&T) -> f32) -> bool {
    let partial = |a: f32| a > 0. && a < 1.;
    let keys = track.keyframes.as_slice();
    if keys.is_empty() {
        return partial(alpha(track.default_value()));
    }
    keys.iter().any(|k| partial(alpha(&k.payload.0)))
        || keys.windows(2).any(|pair| {
            let [start, end] = [pair[0].time_ms, pair[1].time_ms];
            end - start > 1
                && alpha(&pair[0].payload.0) != alpha(&pair[1].payload.0)
                && partial(alpha(&track.evaluate(start + (end - start) / 2)))
        })
}

impl Timeline {
    pub(in crate::timeline) fn validate_depth_materials(&self, diagnostics: &mut Vec<Diagnostic>) {
        for (label, id) in self.world.tracks.iter() {
            let Some(g) = &self.world.geometry(id).projection else {
                continue;
            };
            if matches!(g.kind, Kind::Space | Kind::Plane) {
                continue;
            }
            let style = self.world.style(id);
            let opacity =
                style.opacity.as_ref().is_some_and(|track| has_translucency(track, |v| *v));
            let paint = if g.path.is_some() {
                &style.stroke_color
            } else {
                &style.color
            };
            let ink = g.kind != Kind::Group
                && paint.as_ref().is_some_and(|track| has_translucency(track, |v| v[3]));
            if (opacity || ink)
                && let Some((root, _)) = self.enclosing_model(id)
                && self.world.geometry(root).projection.as_ref().is_some_and(|g| !g.authored)
            {
                diagnostics.push(error(label, "Set order:\"authored\" on Space3D for translucent geometry or an independently fading model Group")
                    .with_ast_span(self.world.decl_span(id).copied()));
            }
        }
    }
}
