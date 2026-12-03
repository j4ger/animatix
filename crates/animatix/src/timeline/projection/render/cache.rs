//! Reuse the CPU depth result independently of scene time or mounted art.
use super::*;

const MAX_SPACES: usize = 4;
// Bound persistent CPU images and scan-converted masks. Authored order can
// produce one image per primitive, so account for each isolated layer.
const MAX_LAYER_PIXELS: f64 = 512. * 1024.;
const MAX_SOLIDS: usize = 32768;
const MAX_CLIP_ELEMENTS: usize = 32768;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct RasterSpace {
    pub(super) camera: Camera,
    pub(super) world: Affine,
    pub(super) bounds: Rect,
    pub(super) scale: f64,
}

#[derive(Clone, PartialEq)]
struct PlaneDepth {
    order: usize,
    normal: V3,
    constant: f64,
    front: f64,
    bounds: Rect,
    sections: Option<std::sync::Arc<[SectionPlane]>>,
}

fn plane_depth(&(order, ref plane): &(usize, Surface)) -> PlaneDepth {
    PlaneDepth {
        order,
        normal: plane.normal,
        constant: plane.constant,
        front: plane.front,
        bounds: plane.bounds,
        sections: plane.sections.clone(),
    }
}

pub(super) fn cacheable(items: &Contents, bounds: Rect, scale: f64) -> bool {
    // Hidden strokes depend on sampled camera-space path pieces as well as the
    // occluder set; keep this opt-in overlay out of the ordinary raster cache.
    if !items.hidden_strokes.is_empty() {
        return false;
    }
    if items.solids.len() > MAX_SOLIDS {
        return false;
    }
    let pixels = |rect: Rect| Affine::scale(scale).transform_rect_bbox(rect).expand().area();
    if items.authored {
        items
            .paint
            .iter()
            .map(|op| match op {
                Paint::Solid { bounds: area, .. } => pixels(area.expand().intersect(bounds)),
                _ => 0.,
            })
            .sum::<f64>()
            <= MAX_LAYER_PIXELS
    } else {
        let samples = if blend::sample_artwork(items) { 4. } else { 1. };
        pixels(bounds) * samples * blend::interval_budget(items) <= MAX_LAYER_PIXELS
    }
}

#[derive(Default)]
pub(super) struct RasterChunk {
    pub(super) layers: Vec<RasterLayer>,
    pub(super) samples: Option<(Rect, [u32; 2])>,
    pub(super) without_scope: Option<Vec<RasterLayer>>,
}

pub(super) enum RasterLayer {
    Image(Scene),
    Artwork(usize, BezPath),
}

#[derive(Default)]
pub(super) struct ModelRaster {
    pub(super) chunks: Vec<RasterChunk>,
    pub(super) authored: Vec<Scene>,
}

impl ModelRaster {
    pub(super) fn paint(&self, items: &Contents, bounds: Rect, scene: &mut Scene) {
        if items.authored {
            let mut layers = self.authored.iter();
            for &op in &items.paint {
                match op {
                    Paint::Surface(i) => scene.append(&items.planes[i].1.scene, None),
                    Paint::Solid { .. } => {
                        scene.append(layers.next().expect("isolated solid layer"), None)
                    },
                    Paint::Isolate(alpha) => scene.push_layer(
                        peniko::Fill::NonZero,
                        peniko::BlendMode::default(),
                        alpha,
                        Affine::IDENTITY,
                        &bounds,
                    ),
                    Paint::EndIsolation => scene.pop_layer(),
                }
            }
            return;
        }
        for chunk in &self.chunks {
            if let Some((rect, extent)) = chunk.samples {
                let mut sampled = Scene::new();
                paint_layers(&chunk.layers, items, &mut sampled);
                // Group opacity is coverage of the complete group. Blend the
                // sample with its members at depth and the sample without them.
                let absent =
                    items.art_opacity.zip(chunk.without_scope.as_ref()).map(|(scope, layers)| {
                        let mut without = Scene::new();
                        paint_layers(layers, items, &mut without);
                        (without, 1. - scope.opacity)
                    });
                scene.sampled_layer(sampled, rect, extent, absent);
            } else {
                paint_layers(&chunk.layers, items, scene);
            }
        }
    }
}

fn paint_layers(layers: &[RasterLayer], items: &Contents, scene: &mut Scene) {
    for layer in layers {
        match layer {
            RasterLayer::Image(image) => scene.append(image, None),
            RasterLayer::Artwork(i, path) => {
                scene.push_clip(peniko::Fill::NonZero, Affine::IDENTITY, path);
                scene.append(&items.planes[*i].1.scene, None);
                scene.pop_layer();
            },
        }
    }
}

struct Entry {
    root: EntityId,
    space: RasterSpace,
    light: V3,
    authored: bool,
    solids: Vec<(usize, Solid)>,
    planes: Vec<PlaneDepth>,
    paint: Vec<Paint>,
    opacity_scopes: Vec<blend::OpacityScope>,
    art_scope: Option<(usize, usize)>,
    sample_artwork: bool,
    raster: ModelRaster,
}

#[derive(Default)]
pub(in crate::timeline) struct SpatialRasterCache {
    entries: Vec<Entry>,
}

impl SpatialRasterCache {
    pub(in crate::timeline) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(super) fn paint(
        &self,
        root: EntityId,
        space: RasterSpace,
        items: &Contents,
        scene: &mut Scene,
    ) -> bool {
        let Some(entry) = self.entries.iter().find(|entry| entry.root == root) else {
            return false;
        };
        if entry.space != space
            || entry.light != items.light
            || entry.authored != items.authored
            || entry.solids != items.solids
            || entry.opacity_scopes != items.opacity_scopes
            || entry.art_scope != items.art_opacity.map(|scope| (scope.first, scope.last))
            || entry.sample_artwork != blend::sample_artwork(items)
            || (items.authored && entry.paint != items.paint)
            || (!items.authored
                && !entry.planes.iter().cloned().eq(items.planes.iter().map(plane_depth)))
        {
            return false;
        }
        entry.raster.paint(items, space.bounds, scene);
        true
    }

    pub(super) fn insert(
        &mut self,
        root: EntityId,
        space: RasterSpace,
        items: &Contents,
        raster: ModelRaster,
    ) {
        if raster
            .chunks
            .iter()
            .flat_map(|chunk| chunk.layers.iter().chain(chunk.without_scope.iter().flatten()))
            .filter_map(|layer| match layer {
                RasterLayer::Image(_) => None,
                RasterLayer::Artwork(_, path) => Some(path.elements().len()),
            })
            .sum::<usize>()
            > MAX_CLIP_ELEMENTS
        {
            return;
        }
        if let Some(index) = self.entries.iter().position(|entry| entry.root == root) {
            self.entries.remove(index);
        } else if self.entries.len() == MAX_SPACES {
            self.entries.remove(0);
        }
        self.entries.push(Entry {
            root,
            space,
            light: items.light,
            authored: items.authored,
            solids: items.solids.clone(),
            planes: if items.authored {
                Vec::new()
            } else {
                items.planes.iter().map(plane_depth).collect()
            },
            paint: if items.authored {
                items.paint.clone()
            } else {
                Vec::new()
            },
            opacity_scopes: items.opacity_scopes.clone(),
            art_scope: items.art_opacity.map(|scope| (scope.first, scope.last)),
            sample_artwork: blend::sample_artwork(items),
            raster,
        });
    }
}
