//! Reference depth composition for material alpha and model opacity.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct OpacityScope {
    pub(super) first: usize,
    pub(super) last: usize,
    pub(super) opacity: f32,
}

impl OpacityScope {
    pub(super) fn contains(self, order: usize) -> bool {
        (self.first..=self.last).contains(&order)
    }
}

pub(super) fn extract_outer_opacity(items: &mut Contents) -> f32 {
    let mut orders = items
        .solids
        .iter()
        .map(|(order, _)| *order)
        .chain(items.planes.iter().map(|(order, _)| *order))
        .chain(items.hidden_strokes.iter().map(|stroke| stroke.order));
    let Some(first) = orders.next() else {
        return 1.;
    };
    let (first, last) =
        orders.fold((first, first), |(lo, hi), order| (lo.min(order), hi.max(order)));
    let mut alpha = 1.;
    items.opacity_scopes.retain(|scope| {
        if scope.contains(first) && scope.contains(last) {
            alpha *= scope.opacity;
            false
        } else {
            true
        }
    });
    if items.hidden_strokes.is_empty() && artwork_is_sampleable(items) {
        let mut with_art = items
            .opacity_scopes
            .iter()
            .enumerate()
            .filter(|(_, scope)| items.planes.iter().any(|(order, _)| scope.contains(*order)));
        if let Some((index, _)) = with_art.next()
            && with_art.next().is_none()
        {
            items.art_opacity = Some(items.opacity_scopes.remove(index));
        }
    }
    // Vector ink in a remaining scope can still be clipped against the
    // surrounding model. Its own image is faded as a single layer.
    for (order, surface) in &mut items.planes {
        let opacity = items
            .opacity_scopes
            .iter()
            .filter(|scope| scope.contains(*order))
            .map(|scope| scope.opacity)
            .product::<f32>();
        if opacity < 1. {
            let mut faded = Scene::new();
            faded.push_layer(
                peniko::Fill::NonZero,
                peniko::BlendMode::default(),
                opacity,
                Affine::IDENTITY,
                &surface.bounds,
            );
            faded.append(&surface.scene, None);
            faded.pop_layer();
            surface.scene = faded;
        }
    }
    for stroke in &mut items.hidden_strokes {
        for scope in &items.opacity_scopes {
            if scope.contains(stroke.order) {
                stroke.color[3] *= scope.opacity;
            }
        }
    }
    alpha
}

#[derive(Clone, Copy)]
struct Fragment {
    depth: f64,
    tie: u8,
    order: usize,
    id: EntityId,
    rgba: [f64; 4],
}

impl Fragment {
    fn key(self) -> DepthKey {
        (self.depth, (self.tie, self.order))
    }
}

type DepthKey = (f64, (u8, usize));

#[derive(Default)]
struct RayFragments {
    transparent: Vec<Fragment>,
    opaque: Option<Fragment>,
    excluded: Option<OpacityScope>,
}

impl RayFragments {
    fn trace(
        &mut self,
        items: &Contents,
        candidates: impl Iterator<Item = usize>,
        canvas: Point,
        pt: Point,
        camera: Camera,
    ) {
        self.transparent.clear();
        self.opaque = None;
        for i in candidates {
            let (order, solid) = &items.solids[i];
            if !solid.bounds.contains(canvas) || self.excluded.is_some_and(|s| s.contains(*order)) {
                continue;
            }
            let sections = solid.sections.as_deref();
            let material_opaque = solid.paint.is_opaque();
            let hits = if material_opaque {
                [
                    solid.geometry.intersect_sectioned(pt, camera.inverse_distance, sections),
                    None,
                ]
            } else {
                solid.geometry.surfaces(pt, camera.inverse_distance, sections)
            };
            let opaque =
                material_opaque && !items.opacity_scopes.iter().any(|scope| scope.contains(*order));
            for (depth, face) in hits.into_iter().flatten() {
                let fragment = Fragment {
                    depth,
                    // An equal-depth coating lies over the opaque model.
                    tie: u8::from(!material_opaque),
                    order: *order,
                    id: solid.id,
                    rgba: solid.paint.rgba(face).map(|v| f64::from(v) / 255.),
                };
                if fragment.rgba[3] == 0. {
                    continue;
                }
                if opaque {
                    if self.opaque.is_none_or(|prior| compare(prior.key(), fragment.key()).is_le())
                    {
                        self.opaque = Some(fragment);
                    }
                } else {
                    self.transparent.push(fragment);
                }
            }
        }
        self.transparent.sort_unstable_by(|a, b| compare(a.key(), b.key()));
        // Tessellated meshes and strokes of one actor can hit the same shared
        // boundary twice. Use one contribution per actor at a given depth.
        let mut rest = self.transparent.as_mut_slice();
        while let Some(first) = rest.first() {
            let end = rest.partition_point(|f| f.depth <= first.depth + 1e-7);
            rest[..end].sort_by_key(|f| (f.tie, f.order));
            rest = &mut rest[end..];
        }
        self.transparent
            .dedup_by(|b, a| a.order == b.order && (a.depth - b.depth).abs() <= 1e-7);

        // If T is the accumulated transmittance inside a scope, opacity g
        // changes it to (1-g)+g*T. Apply the ratio at each surface, keeping
        // its original depth so unrelated geometry can still pass between it.
        // Inner scopes were recorded first.
        for scope in &items.opacity_scopes {
            let g = f64::from(scope.opacity);
            let mut transmission = 1.;
            for f in self.transparent.iter_mut().rev().filter(|f| scope.contains(f.order)) {
                let alpha = f.rgba[3];
                f.rgba[3] *= g * transmission / (1. - g + g * transmission);
                transmission *= 1. - alpha;
            }
        }
        if let Some(front) = self.opaque {
            self.transparent.retain(|f| in_front(f.key(), front.key()));
            self.transparent.insert(0, front);
        }
    }

    fn paint(&self) -> [f64; 4] {
        let mut pixel = [0.; 4];
        for fragment in &self.transparent {
            over(&mut pixel, fragment.rgba);
        }
        pixel
    }
}

fn compare(a: DepthKey, b: DepthKey) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
}

fn in_front(a: DepthKey, b: DepthKey) -> bool {
    a.0 > b.0 + 1e-7 || ((a.0 - b.0).abs() <= 1e-7 && a.1 >= b.1)
}

fn over(pixel: &mut [f64; 4], [r, g, b, alpha]: [f64; 4]) {
    for (dst, src) in pixel.iter_mut().zip([r, g, b, 1.]) {
        *dst = src * alpha + *dst * (1. - alpha);
    }
}

const SUBPIXELS: [(f64, f64); 4] = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];

pub(super) fn sample_artwork(items: &Contents) -> bool {
    (items.planes.len() > 1
        || (!items.planes.is_empty()
            && (items.translucent
                || !items.opacity_scopes.is_empty()
                || items.art_opacity.is_some())))
        && artwork_is_sampleable(items)
}

fn artwork_is_sampleable(items: &Contents) -> bool {
    items.planes.iter().all(|(_, surface)| {
        surface.scene.draws().iter().all(|draw| {
            // Backdrop effects need the parent destination, so leave them there.
            !matches!(
                draw,
                crate::scene::Draw::Filter { .. }
                    | crate::scene::Draw::Backdrop { .. }
                    | crate::scene::Draw::Mask(_)
            )
        })
    })
}

pub(super) fn interval_budget(items: &Contents) -> f64 {
    let variants = if items.art_opacity.is_some() { 2 } else { 1 };
    ((items.planes.len() + 1) * variants) as f64
}

fn solid_pixel(
    fragments: &mut RayFragments,
    items: &Contents,
    candidates: impl Iterator<Item = usize> + Clone,
    origin: Point,
    scale: f64,
    inverse: Affine,
    camera: Camera,
) -> [u8; 4] {
    let mut sum = [0.; 4];
    for (dx, dy) in SUBPIXELS {
        let p = origin + kurbo::Vec2::new(dx / scale, dy / scale);
        fragments.trace(items, candidates.clone(), p, inverse * p, camera);
        for (sum, value) in sum.iter_mut().zip(fragments.paint()) {
            *sum += value;
        }
    }
    sum.map(|v| (v * (255. / 4.)).round() as u8)
}

pub(super) fn raster_chunk(
    items: &Contents,
    hidden_bins: Option<&hidden_stroke::SolidBins>,
    camera: Camera,
    world: Affine,
    bounds: Rect,
    scale: f64,
    pick: bool,
    hit_only: bool,
    out: &mut RenderOutputs,
) -> cache::RasterChunk {
    if pick {
        pick_chunk(items, camera, world.inverse(), bounds, scale, out);
    }
    if hit_only {
        return cache::RasterChunk::default();
    }
    let sampled = sample_artwork(items);
    let (bounds, scale) = if sampled {
        (bounds.scale_from_origin(2.), scale * 2.)
    } else {
        (bounds, scale)
    };
    cache::RasterChunk {
        layers: paint_chunk(items, hidden_bins, camera, world, bounds, scale, sampled, None),
        samples: sampled.then(|| {
            (
                bounds.scale_from_origin(1. / scale),
                [bounds.width() as u32, bounds.height() as u32],
            )
        }),
        without_scope: items.art_opacity.map(|scope| {
            paint_chunk(items, None, camera, world, bounds, scale, sampled, Some(scope))
        }),
    }
}

fn pick_chunk(
    items: &Contents,
    camera: Camera,
    inverse: Affine,
    bounds: Rect,
    scale: f64,
    out: &mut RenderOutputs,
) {
    let tiles = Tiles::bounded(&items.solids, &items.planes, bounds, scale);
    let mut fragments = RayFragments::default();
    let mut planes = Vec::new();
    let mut hits: BTreeMap<EntityId, Runs> = BTreeMap::new();
    let (w, h) = (bounds.width() as usize, bounds.height() as usize);
    for y in 0..h {
        let mut start = 0;
        let mut last = None;
        for x in 0..=w {
            let mut hit = None;
            if x < w {
                let p = Point::new(
                    (bounds.x0 + x as f64 + 0.5) / scale,
                    (bounds.y0 + y as f64 + 0.5) / scale,
                );
                let tile = tiles.get(x, y);
                planes.clear();
                append_planes(items, tile, p, inverse, camera, &mut planes, None);
                fragments.trace(items, tiles.solid_candidates(tile), p, inverse * p, camera);
                hit = picked_actor(items, p, &fragments, &planes);
            }
            if hit != last {
                if let Some(id) = last {
                    hits.entry(id).or_default().add(start, x, y, bounds, scale);
                }
                start = x;
                last = hit;
            }
        }
    }
    for (id, regions) in hits {
        out.hit_regions.extend(regions.rects.into_iter().map(|r| HitRegion::new(id, r)));
    }
}

fn paint_chunk(
    items: &Contents,
    hidden_bins: Option<&hidden_stroke::SolidBins>,
    camera: Camera,
    world: Affine,
    bounds: Rect,
    scale: f64,
    sampled: bool,
    excluded: Option<OpacityScope>,
) -> Vec<cache::RasterLayer> {
    let w = bounds.width() as usize;
    let h = bounds.height() as usize;
    let inverse = world.inverse();
    let tiles = Tiles::bounded(&items.solids, &items.planes, bounds, scale);
    let mut fragments = RayFragments {
        excluded,
        ..Default::default()
    };
    let mut planes = Vec::new();
    let mut previous = Vec::new();
    let mut clips: BTreeMap<(usize, usize), Runs> = BTreeMap::new();
    let mut images = Vec::new();
    let mut colors = Vec::new();
    let mut sums = Vec::new();
    for y in 0..h {
        let sy = (bounds.y0 + y as f64) / scale;
        let mut run = 0;
        previous.clear();
        for x in 0..=w {
            planes.clear();
            if x < w {
                let origin = Point::new((bounds.x0 + x as f64) / scale, sy);
                let p = origin + kurbo::Vec2::new(0.5 / scale, 0.5 / scale);
                let tile = tiles.get(x, y);
                let candidates = tiles.solid_candidates(tile);
                if !tile.surfaces.is_empty() {
                    append_planes(items, tile, p, inverse, camera, &mut planes, excluded);
                }
                colors.clear();
                if candidates.clone().next().is_some() {
                    if sampled {
                        fragments.trace(items, candidates, p, inverse * p, camera);
                        sums.clear();
                        sums.resize(planes.len() + 1, [0.; 4]);
                        accumulate_intervals(&fragments, planes.iter().map(|p| p.key()), &mut sums);
                        colors.extend(sums.iter().map(|sum| sum.map(|v| (v * 255.).round() as u8)));
                    } else if planes.is_empty() {
                        colors.push(solid_pixel(
                            &mut fragments,
                            items,
                            candidates,
                            origin,
                            scale,
                            inverse,
                            camera,
                        ));
                    } else {
                        let depths = |p: Point, plane: &PlaneFragment| {
                            let depth = items.planes[plane.index]
                                .1
                                .sample_depth(p, camera)
                                .unwrap_or(plane.depth);
                            (depth, plane.key().1)
                        };
                        sums.clear();
                        sums.resize(planes.len() + 1, [0.; 4]);
                        for (dx, dy) in SUBPIXELS {
                            let p = origin + kurbo::Vec2::new(dx / scale, dy / scale);
                            let local = inverse * p;
                            fragments.trace(items, candidates.clone(), p, local, camera);
                            let samples = planes.iter().map(|plane| depths(local, plane));
                            accumulate_intervals(&fragments, samples, &mut sums);
                        }
                        colors.extend(
                            sums.iter().map(|sum| sum.map(|v| (v * (255. / 4.)).round() as u8)),
                        );
                    }
                }
                for (rank, rgba) in colors.iter().enumerate() {
                    if rgba[3] == 0 {
                        continue;
                    }
                    if rank >= images.len() {
                        images.resize_with(rank + 1, Vec::new);
                    }
                    let image = &mut images[rank];
                    if image.is_empty() {
                        image.resize(w * h * 4, 0);
                    }
                    let offset = (y * w + x) * 4;
                    image[offset..offset + 4].copy_from_slice(rgba);
                }
            }
            if x == w || !planes.iter().map(|p| p.index).eq(previous.iter().copied()) {
                for (rank, &id) in previous.iter().enumerate() {
                    clips.entry((rank, id)).or_default().add(run, x, y, bounds, scale);
                }
                previous.clear();
                previous.extend(planes.iter().map(|p| p.index));
                run = x;
            }
        }
    }
    let mut layers = BTreeMap::new();
    if images.is_empty() && hidden_bins.is_some() {
        images.push(Vec::new());
    }
    for (rank, pixels) in images.into_iter().enumerate() {
        let mut image = Scene::new();
        if !pixels.is_empty() {
            draw_pixels(&mut image, bounds, scale, pixels);
        }
        if rank == 0 {
            hidden_stroke::paint_chunk(
                items,
                hidden_bins,
                camera,
                world,
                bounds,
                scale,
                &mut image,
            );
        }
        if !image.draws().is_empty() {
            layers.insert((rank, 0), cache::RasterLayer::Image(image));
        }
    }
    for ((rank, index), runs) in clips {
        let mut path = BezPath::new();
        for rect in runs.rects {
            path.extend(rect.path_elements(0.1));
        }
        layers.insert((rank, index + 1), cache::RasterLayer::Artwork(index, path));
    }
    layers.into_values().collect()
}

#[derive(Clone, Copy)]
struct PlaneFragment {
    depth: f64,
    tie: u8,
    order: usize,
    index: usize,
}

impl PlaneFragment {
    fn key(self) -> DepthKey {
        (self.depth, (self.tie, self.order))
    }
}

fn append_planes(
    items: &Contents,
    tile: &Tile,
    canvas: Point,
    inverse: Affine,
    camera: Camera,
    planes: &mut Vec<PlaneFragment>,
    excluded: Option<OpacityScope>,
) {
    let point = inverse * canvas;
    for &index in &tile.surfaces {
        let (order, surface) = &items.planes[index];
        if !surface.bounds.contains(canvas) || excluded.is_some_and(|s| s.contains(*order)) {
            continue;
        }
        let Some(depth) = surface.sample_depth(point, camera) else {
            continue;
        };
        planes.push(PlaneFragment {
            depth,
            tie: if items.translucent { 2 } else { 0 },
            order: *order,
            index,
        });
    }
    planes.sort_by(|a, b| compare(a.key(), b.key()));
}

fn accumulate_intervals(
    fragments: &RayFragments,
    depths: impl Iterator<Item = DepthKey>,
    sums: &mut [[f64; 4]],
) {
    let mut solids = fragments.transparent.iter().peekable();
    for (plane, sum) in depths.chain([(f64::INFINITY, (u8::MAX, usize::MAX))]).zip(sums) {
        let mut pixel = [0.; 4];
        while let Some(solid) = solids.next_if(|solid| !in_front(solid.key(), plane)) {
            over(&mut pixel, solid.rgba);
        }
        for (sum, value) in sum.iter_mut().zip(pixel) {
            *sum += value;
        }
    }
}

fn picked_actor(
    items: &Contents,
    canvas: Point,
    fragments: &RayFragments,
    planes: &[PlaneFragment],
) -> Option<EntityId> {
    let solid = fragments.transparent.iter().rev().find(|f| f.rgba[3] > 0.);
    for plane in planes.iter().rev() {
        if solid.is_some_and(|f| in_front(f.key(), plane.key())) {
            break;
        }
        if let Some(id) = items.planes[plane.index].1.pick(canvas, plane.depth) {
            return Some(id);
        }
    }
    solid.map(|f| f.id)
}
