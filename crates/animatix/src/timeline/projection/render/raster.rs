use super::*;
// Bound per-pixel work to objects that touch the same screen tile. Orthographic
// depth can still change at every sample within a tile.
const TILE_SIZE: usize = 16;
#[derive(Default)]
pub(super) struct Tile {
    pub(super) solids: Vec<usize>,
    pub(super) surfaces: Vec<usize>,
}
pub(super) struct Tiles {
    tiles: Vec<Tile>,
    columns: usize,
}
impl Tiles {
    pub(super) fn new(
        solids: &[(usize, Solid)],
        planes: &[(usize, Surface)],
        bounds: Rect,
        scale: f64,
    ) -> Self {
        let columns = (bounds.width() as usize).div_ceil(TILE_SIZE);
        let rows = (bounds.height() as usize).div_ceil(TILE_SIZE);
        let mut tiles: Vec<_> = (0..rows * columns).map(|_| Tile::default()).collect();
        let mut index = |area: Rect, id: usize, solid: bool| {
            let area = Affine::scale(scale).transform_rect_bbox(area).intersect(bounds);
            if area.is_zero_area() {
                return;
            }
            let left = ((area.x0 - bounds.x0) as usize) / TILE_SIZE;
            let right = (((area.x1 - bounds.x0).ceil() as usize).div_ceil(TILE_SIZE)).min(columns);
            let top = ((area.y0 - bounds.y0) as usize) / TILE_SIZE;
            let bottom = (((area.y1 - bounds.y0).ceil() as usize).div_ceil(TILE_SIZE)).min(rows);
            for row in top..bottom {
                for tile in &mut tiles[row * columns + left..row * columns + right] {
                    if solid {
                        tile.solids.push(id);
                    } else {
                        tile.surfaces.push(id);
                    }
                }
            }
        };
        for (i, (_, s)) in solids.iter().enumerate() {
            index(s.bounds, i, true);
        }
        for (i, (_, s)) in planes.iter().enumerate() {
            index(s.bounds, i, false);
        }
        Self { tiles, columns }
    }
    pub(super) fn get(&self, x: usize, y: usize) -> &Tile {
        &self.tiles[(y / TILE_SIZE) * self.columns + x / TILE_SIZE]
    }
}

pub(super) struct Solid {
    pub(super) id: EntityId,
    pub(super) bounds: Rect,
    pub(super) geometry: Geometry,
    pub(super) paint: SolidPaint,
}
pub(super) enum SolidPaint {
    Constant([u8; 4]),
    Matte([f32; 4]),
}
impl SolidPaint {
    pub(super) fn new(color: [f32; 4], flat: bool, geometry: &Geometry, light: V3) -> Self {
        if flat {
            Self::Constant(paint_rgba(color, 1.))
        } else if let Geometry::Triangle { normal, .. } = geometry {
            Self::Constant(paint_rgba(color, diffuse(dot(*normal, light))))
        } else {
            Self::Matte(color)
        }
    }
    pub(super) fn rgba(&self, normal: V3, light: V3) -> [u8; 4] {
        match *self {
            Self::Constant(rgba) => rgba,
            Self::Matte(color) => paint_rgba(color, diffuse(dot(normal, light))),
        }
    }
}
fn paint_rgba(color: [f32; 4], shade: f32) -> [u8; 4] {
    std::array::from_fn(|i| {
        (color[i] * if i == 3 { 1. } else { shade } * 255.).clamp(0., 255.) as u8
    })
}

pub(super) fn trace_solids<'a>(
    solids: &'a [(usize, Solid)],
    indices: &[usize],
    canvas: Point,
    pt: Point,
    q: V3,
    authored: bool,
) -> (f64, Option<(usize, &'a Solid, V3)>) {
    let mut hit = None;
    let mut z = f64::NEG_INFINITY;
    let mut best_order = 0;
    for &i in indices {
        let (order, solid) = &solids[i];
        if !solid.bounds.contains(canvas) || authored && *order < best_order {
            continue;
        }
        if let Some((depth, normal)) = solid.geometry.intersect(q, pt)
            && (depth >= z || authored && *order > best_order)
        {
            z = depth;
            best_order = *order;
            hit = Some((*order, solid, normal));
        }
    }
    (z, hit)
}

pub(super) fn diffuse(cosine: f64) -> f32 {
    (0.4 + 0.6 * cosine.max(0.)).powf(1. / 2.2) as f32
}

pub(super) fn sample_rgba(
    x: f64,
    y: f64,
    step: f64,
    mut sample: impl FnMut(Point) -> Option<[u8; 4]>,
) -> [u8; 4] {
    let mut sum = [0u32; 4];
    for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
        if let Some(c) = sample(Point::new(x + dx * step, y + dy * step)) {
            let a = u32::from(c[3]);
            for i in 0..3 {
                sum[i] += u32::from(c[i]) * a;
            }
            sum[3] += a;
        }
    }
    if sum[3] == 0 {
        return [0; 4];
    }
    [
        (sum[0] / sum[3]) as u8,
        (sum[1] / sum[3]) as u8,
        (sum[2] / sum[3]) as u8,
        ((sum[3] + 2) / 4) as u8,
    ]
}
pub(super) fn draw_pixels(scene: &mut Scene, bounds: Rect, scale: f64, pixels: Vec<u8>) {
    let brush = peniko::ImageBrush::new(peniko::ImageData {
        data: pixels.into(),
        format: peniko::ImageFormat::Rgba8,
        alpha_type: peniko::ImageAlphaType::Alpha,
        width: bounds.width() as u32,
        height: bounds.height() as u32,
    });
    scene.draw_image(&brush, Affine::scale(1. / scale) * Affine::translate((bounds.x0, bounds.y0)));
}
pub(super) fn paint_actor_solids(
    solids: &[(usize, Solid)],
    bounds: Rect,
    cam: Camera,
    world: Affine,
    canvas: Rect,
    light: V3,
    scale: f64,
    scene: &mut Scene,
) {
    let b = bounds.expand().intersect(canvas);
    if b.width() <= 0. || b.height() <= 0. {
        return;
    }
    let inv = world.inverse();
    for_pixels(b, scale, |chunk| {
        let mut pixels = Vec::with_capacity(chunk.width() as usize * chunk.height() as usize * 4);
        let tiles = (solids.len() > 1).then(|| Tiles::new(solids, &[], chunk, scale));
        for y in 0..chunk.height() as usize {
            for x in 0..chunk.width() as usize {
                let sx = (chunk.x0 + x as f64) / scale;
                let sy = (chunk.y0 + y as f64) / scale;
                let candidates = tiles.as_ref().map_or(&[0][..], |t| &t.get(x, y).solids);
                pixels.extend(sample_rgba(sx, sy, 1. / scale, |p| {
                    let pt = inv * p;
                    let q = add(mul(cam.right, pt.x), mul(cam.down, pt.y));
                    trace_solids(solids, candidates, p, pt, q, false)
                        .1
                        .map(|(_, s, n)| s.paint.rgba(n, light))
                }));
            }
        }
        draw_pixels(scene, chunk, scale, pixels);
    });
}

// Keep the working buffer below 4 MiB, including on high-density exports.
pub(super) fn for_pixels(bounds: Rect, scale: f64, mut visit: impl FnMut(Rect)) {
    let b = Affine::scale(scale).transform_rect_bbox(bounds).expand();
    let max_x = b.x1 as usize;
    let max_y = b.y1 as usize;
    for y in (b.y0 as usize..max_y).step_by(1024) {
        for x in (b.x0 as usize..max_x).step_by(1024) {
            visit(Rect::new(
                x as f64,
                y as f64,
                (x.saturating_add(1024).min(max_x)) as f64,
                (y.saturating_add(1024).min(max_y)) as f64,
            ));
        }
    }
}
