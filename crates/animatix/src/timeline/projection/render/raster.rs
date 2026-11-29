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
    pub(super) fn new(items: &Contents, bounds: Rect, scale: f64) -> Self {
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
        for (i, (_, s)) in items.solids.iter().enumerate() {
            index(s.bounds, i, true);
        }
        for (i, (_, s)) in items.planes.iter().enumerate() {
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
    pub(super) kind: Kind,
    pub(super) pose: Pose,
    pub(super) half: V3,
    pub(super) color: [f32; 4],
    pub(super) flat: bool,
    pub(super) dir: V3,
    pub(super) eye: V3,
    pub(super) center_depth: f64,
}
impl Solid {
    pub(super) fn intersect(&self, q: V3) -> Option<(f64, V3)> {
        if self.kind == Kind::Sphere {
            let c = self.center_depth;
            let [x, y, z] = self.pose.o;
            // The camera-plane point and the orthogonal projection of the sphere
            // center lie at the same depth. A sphere needs no local rotation.
            let dx = q[0] - (x - c * self.eye[0]);
            let dy = q[1] - (y - c * self.eye[1]);
            let dz = q[2] - (z - c * self.eye[2]);
            let r = self.half[0];
            let h2 = r * r - (dx * dx + dy * dy + dz * dz);
            if h2 < 0. {
                return None;
            }
            let h = h2.sqrt();
            return Some((
                c + h,
                [
                    (dx + h * self.eye[0]) / r,
                    (dy + h * self.eye[1]) / r,
                    (dz + h * self.eye[2]) / r,
                ],
            ));
        }
        let o = self.pose.local_point(q);
        let mut far = f64::NEG_INFINITY;
        let mut near = f64::INFINITY;
        let mut axis = 0;
        let axes = 0..o.len();
        for i in axes {
            let d = self.dir[i];
            let w = self.half[i];
            if d.abs() < 1e-10 {
                if o[i].abs() > w {
                    return None;
                }
                continue;
            }
            let a = (-w - o[i]) / d;
            let b = (w - o[i]) / d;
            far = far.max(a.min(b));
            if a.max(b) < near {
                near = a.max(b);
                axis = i;
            }
        }
        if far > near {
            return None;
        }
        let mut n = [0.; 3];
        n[axis] = self.dir[axis].signum();
        Some((near, self.pose.vector(n)))
    }
    pub(super) fn rgba(&self, normal: V3, light: V3) -> [u8; 4] {
        let k = if self.flat {
            1.
        } else {
            diffuse(dot(normal, light))
        };
        std::array::from_fn(|i| {
            (self.color[i] * if i == 3 { 1. } else { k } * 255.).clamp(0., 255.) as u8
        })
    }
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
pub(super) fn paint_single_solid(
    s: &Solid,
    cam: Camera,
    world: Affine,
    canvas: Rect,
    light: V3,
    scale: f64,
    scene: &mut Scene,
) {
    let b = s.bounds.expand().intersect(canvas);
    if b.width() <= 0. || b.height() <= 0. {
        return;
    }
    let inv = world.inverse();
    for_pixels(b, scale, |chunk| {
        let mut pixels = Vec::with_capacity(chunk.width() as usize * chunk.height() as usize * 4);
        for y in chunk.y0 as usize..chunk.y1 as usize {
            for x in chunk.x0 as usize..chunk.x1 as usize {
                pixels.extend(sample_rgba(x as f64 / scale, y as f64 / scale, 1. / scale, |p| {
                    let pt = inv * p;
                    let q = add(mul(cam.right, pt.x), mul(cam.down, pt.y));
                    s.intersect(q).map(|(_, n)| s.rgba(n, light))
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
