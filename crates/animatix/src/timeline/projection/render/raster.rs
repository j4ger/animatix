use super::geometry::HitFace;
use super::*;
use crate::scene::{SpatialTexture, SpatialTextureFilter};
// Bound per-pixel work to objects that touch the same screen tile. Orthographic
// depth can still change at every sample within a tile.
const TILE_SIZE: usize = 16;
#[derive(Default)]
pub(super) struct Tile {
    pub(super) solids: Vec<usize>,
    pub(super) surfaces: Vec<usize>,
    pub(super) interior: Option<BoxInterior>,
}
#[derive(Clone, Copy)]
pub(super) struct BoxInterior {
    pub(super) index: usize,
    pub(super) color: [u8; 4],
}
pub(super) struct Tiles {
    tiles: Vec<Tile>,
    columns: usize,
    broad_solids: Vec<usize>,
}
impl Tiles {
    pub(super) fn new(
        solids: &[(usize, Solid)],
        planes: &[(usize, Surface)],
        bounds: Rect,
        scale: f64,
    ) -> Self {
        Self::build(solids, planes, bounds, scale, usize::MAX)
    }

    pub(super) fn bounded(
        solids: &[(usize, Solid)],
        planes: &[(usize, Surface)],
        bounds: Rect,
        scale: f64,
    ) -> Self {
        Self::build(solids, planes, bounds, scale, 256)
    }

    fn build(
        solids: &[(usize, Solid)],
        planes: &[(usize, Surface)],
        bounds: Rect,
        scale: f64,
        max_cells_per_solid: usize,
    ) -> Self {
        let columns = (bounds.width() as usize).div_ceil(TILE_SIZE);
        let rows = (bounds.height() as usize).div_ceil(TILE_SIZE);
        let mut tiles: Vec<_> = (0..rows * columns).map(|_| Tile::default()).collect();
        let mut broad_solids = Vec::new();
        let mut index = |area: Rect, id: usize, solid: bool| {
            let area = Affine::scale(scale).transform_rect_bbox(area).intersect(bounds);
            if area.is_zero_area() {
                return;
            }
            let left = ((area.x0 - bounds.x0) as usize) / TILE_SIZE;
            let right = (((area.x1 - bounds.x0).ceil() as usize).div_ceil(TILE_SIZE)).min(columns);
            let top = ((area.y0 - bounds.y0) as usize) / TILE_SIZE;
            let bottom = (((area.y1 - bounds.y0).ceil() as usize).div_ceil(TILE_SIZE)).min(rows);
            // Very large projected triangles can touch thousands of cells.
            // Keep a single index for these pieces instead of copying it to each tile.
            if solid && (right - left) * (bottom - top) > max_cells_per_solid {
                broad_solids.push(id);
                return;
            }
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
        Self {
            tiles,
            columns,
            broad_solids,
        }
    }
    pub(super) fn classify_interiors(
        &mut self,
        solids: &[(usize, Solid)],
        bounds: Rect,
        scale: f64,
        inverse: Affine,
    ) {
        let step = 1. / scale;
        for (i, tile) in self.tiles.iter_mut().enumerate() {
            if tile.solids.is_empty()
                || tile.solids.len() > 8
                || tile.solids.iter().any(|index| solids[*index].1.sections.is_some())
            {
                continue;
            }
            let x = bounds.x0 + (i % self.columns * TILE_SIZE) as f64;
            let y = bounds.y0 + (i / self.columns * TILE_SIZE) as f64;
            let right = (x + TILE_SIZE as f64).min(bounds.x1);
            let bottom = (y + TILE_SIZE as f64).min(bounds.y1);
            let corners = [
                Point::new(x * step, y * step),
                Point::new(right * step, y * step),
                Point::new(x * step, bottom * step),
                Point::new(right * step, bottom * step),
            ];
            tile.interior =
                uniform_box_color(solids, &tile.solids, corners, corners.map(|p| inverse * p));
        }
    }

    pub(super) fn solid_candidates<'a>(
        &'a self,
        tile: &'a Tile,
    ) -> impl Iterator<Item = usize> + Clone + 'a {
        self.broad_solids.iter().chain(&tile.solids).copied()
    }

    pub(super) fn get(&self, x: usize, y: usize) -> &Tile {
        &self.tiles[(y / TILE_SIZE) * self.columns + x / TILE_SIZE]
    }
}

// A box face and its projected footprint are affine and convex. If the
// entire tile is inside one face and it is strictly ahead of every competing
// primitive, every subsample has the same color. Touching or ambiguous tiles
// go through the ordinary depth tests and keep the original edge coverage.
fn uniform_box_color(
    solids: &[(usize, Solid)],
    indices: &[usize],
    corners: [Point; 4],
    local: [Point; 4],
) -> Option<BoxInterior> {
    let mut front: Option<(f64, BoxInterior)> = None;
    let mut other_max = f64::NEG_INFINITY;
    for &index in indices {
        let solid = &solids[index].1;
        match &solid.geometry {
            Geometry::Box(ray) => {
                let face = (|| {
                    let (first_depth, face) = ray.intersect(local[0])?;
                    let mut min = first_depth;
                    let mut max = first_depth;
                    for point in &local[1..] {
                        let (depth, axis) = ray.intersect(*point)?;
                        if axis != face {
                            return None;
                        }
                        min = min.min(depth);
                        max = max.max(depth);
                    }
                    corners.iter().all(|&p| solid.bounds.contains(p)).then_some((min, max, face))
                })();
                if let Some((min, max, face)) = face
                    && min > other_max + 1e-7
                {
                    front = Some((
                        min,
                        BoxInterior {
                            index,
                            color: premultiply(solid.paint.rgba(HitFace::Box(face))),
                        },
                    ));
                    other_max = max;
                } else {
                    let max = face.map_or(ray.max_depth, |(_, max, _)| max);
                    if front.is_some_and(|(min, _)| min <= max + 1e-7) {
                        front = None;
                    }
                    other_max = other_max.max(max);
                }
            },
            Geometry::Sphere {
                center_depth,
                radius,
                ..
            } => {
                let max = center_depth + radius;
                if front.is_some_and(|(min, _)| min <= max + 1e-7) {
                    front = None;
                }
                other_max = other_max.max(max);
            },
            _ => return None,
        }
    }
    front.map(|(_, interior)| interior)
}

#[derive(Clone, PartialEq)]
pub(super) struct Solid {
    pub(super) id: EntityId,
    pub(super) bounds: Rect,
    pub(super) geometry: Geometry,
    pub(super) paint: SolidPaint,
    pub(super) sections: Option<std::sync::Arc<[super::SectionPlane]>>,
}
#[derive(Clone, PartialEq)]
pub(super) enum SolidPaint {
    Constant([u8; 4]),
    BoxFaces {
        faces: [[u8; 4]; 6],
        color: [f32; 4],
        light: V3,
    },
    Lit {
        color: [f32; 4],
        light: V3,
    },
    SmoothTriangle {
        color: [f32; 4],
        normals: [V3; 3],
        light: V3,
        two_sided: bool,
    },
    Textured {
        color: [f32; 4],
        uv: [[f32; 2]; 3],
        texture: SpatialTexture,
        filter: SpatialTextureFilter,
        smooth: Option<([V3; 3], V3, bool)>,
    },
}
impl SolidPaint {
    pub(super) fn new(
        color: [f32; 4],
        flat: bool,
        geometry: &Geometry,
        light: V3,
        camera: Camera,
    ) -> Self {
        if flat {
            Self::Constant(paint_rgba(color, 1.))
        } else if let Geometry::Triangle { normal, .. } = geometry {
            Self::Constant(paint_rgba(color, diffuse(dot(*normal, light))))
        } else if let Geometry::Box(ray) = geometry {
            Self::BoxFaces {
                faces: ray.normals().map(|normal| paint_rgba(color, diffuse(dot(normal, light)))),
                color,
                light,
            }
        } else if let Geometry::Sphere { radius, .. } = geometry {
            let camera_light =
                [camera.right, camera.down, camera.eye].map(|axis| dot(axis, light) / radius);
            Self::Lit {
                color,
                light: camera_light,
            }
        } else if matches!(geometry, Geometry::Cylinder { .. }) {
            Self::Lit { color, light }
        } else {
            unreachable!("unlit solids have a constant paint")
        }
    }

    pub(super) fn triangle(
        color: [f32; 4],
        flat: bool,
        geometry: &Geometry,
        light: V3,
        normals: Option<[V3; 3]>,
        two_sided: bool,
    ) -> Self {
        if flat {
            return Self::Constant(paint_rgba(color, 1.));
        }
        if let Some(normals) = normals {
            return Self::SmoothTriangle {
                color,
                normals,
                light,
                two_sided,
            };
        }
        let Geometry::Triangle { normal, .. } = geometry else {
            unreachable!("triangle paint requires triangle geometry")
        };
        let ndl = dot(*normal, light);
        Self::Constant(paint_rgba(color, diffuse(if two_sided { ndl.abs() } else { ndl })))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn textured(
        mut color: [f32; 4],
        flat: bool,
        geometry: &Geometry,
        light: V3,
        normals: Option<[V3; 3]>,
        two_sided: bool,
        uv: [[f32; 2]; 3],
        texture: SpatialTexture,
        raster: Affine,
    ) -> Self {
        let smooth = if !flat {
            if let Some(normals) = normals {
                Some((normals, light, two_sided))
            } else {
                if let Geometry::Triangle { normal, .. } = geometry {
                    let ndl = dot(*normal, light);
                    let shade = diffuse(if two_sided { ndl.abs() } else { ndl });
                    for channel in &mut color[..3] {
                        *channel *= shade;
                    }
                }
                None
            }
        } else {
            None
        };
        // Each triangle has affine UVs, so the filter is constant across its samples.
        let [min, mag] = texture.filter;
        let filter = if min != mag && texel_footprint(geometry, uv, &texture, raster) > 1. {
            min
        } else {
            mag
        };
        Self::Textured {
            color,
            uv,
            texture,
            filter,
            smooth,
        }
    }
    pub(super) fn is_opaque(&self) -> bool {
        match self {
            Self::Constant(color) => color[3] == u8::MAX,
            Self::BoxFaces { color, .. }
            | Self::Lit { color, .. }
            | Self::SmoothTriangle { color, .. }
            | Self::Textured { color, .. } => color[3] >= 1.,
        }
    }

    pub(super) fn rgba(&self, face: HitFace) -> [u8; 4] {
        match (self, face) {
            (Self::Constant(rgba), _) => *rgba,
            (Self::BoxFaces { faces, .. }, HitFace::Box(axis)) => faces[axis],
            (Self::BoxFaces { color, light, .. }, HitFace::Section(normal)) => {
                paint_rgba(*color, diffuse(dot(normal, *light)))
            },
            (Self::Lit { color, light }, HitFace::Normal(sample)) => {
                paint_rgba(*color, diffuse(dot(sample, *light)))
            },
            (Self::Lit { color, light }, HitFace::Section(normal)) => {
                paint_rgba(*color, diffuse(dot(normal, *light)))
            },
            (
                Self::SmoothTriangle {
                    color,
                    normals,
                    light,
                    two_sided,
                },
                HitFace::Triangle([a, b]),
            ) => {
                let shade = smooth_triangle_shade(*normals, [a, b], *light, *two_sided);
                paint_rgba(*color, shade)
            },
            (
                Self::Textured {
                    color,
                    uv,
                    texture,
                    filter,
                    smooth,
                },
                HitFace::Triangle([a, b]),
            ) => {
                let uv = std::array::from_fn(|i| {
                    (1. - a - b) * f64::from(uv[0][i])
                        + a * f64::from(uv[1][i])
                        + b * f64::from(uv[2][i])
                });
                let [r, g, b_ch] = match filter {
                    SpatialTextureFilter::Nearest => texture.rgb_nearest(uv),
                    SpatialTextureFilter::Linear => texture.rgb_linear(uv),
                };
                let shade = smooth.map_or(1., |(normals, light, two_sided)| {
                    smooth_triangle_shade(normals, [a, b], light, two_sided)
                });
                paint_rgba([color[0] * r, color[1] * g, color[2] * b_ch, color[3]], shade)
            },
            _ => unreachable!("solid paint and geometry must agree"),
        }
    }
}

fn smooth_triangle_shade(normals: [V3; 3], [a, b]: [f64; 2], light: V3, two_sided: bool) -> f32 {
    let w0 = 1. - a - b;
    let n = std::array::from_fn(|i| w0 * normals[0][i] + a * normals[1][i] + b * normals[2][i]);
    let len = dot(n, n).sqrt();
    let ndl = if len > 1e-12 {
        dot(mul(n, 1. / len), light)
    } else {
        0.
    };
    diffuse(if two_sided { ndl.abs() } else { ndl })
}
fn texel_footprint(
    geometry: &Geometry,
    uv: [[f32; 2]; 3],
    texture: &SpatialTexture,
    raster: Affine,
) -> f64 {
    let Geometry::Triangle { u, v, .. } = geometry else {
        return 0.;
    };
    let [a, b, c, d, _, _] = raster.as_coeffs();
    let to_canvas = |p: kurbo::Vec2| kurbo::Vec2::new(a * p.x + c * p.y, b * p.x + d * p.y);
    let u = to_canvas(*u);
    let v = to_canvas(*v);
    let area = u.cross(v).abs();
    let gradient = |i: usize, size: u32| {
        let delta_u = (f64::from(uv[1][i]) - f64::from(uv[0][i])) * f64::from(size);
        let delta_v = (f64::from(uv[2][i]) - f64::from(uv[0][i])) * f64::from(size);
        [delta_u * v.y - delta_v * u.y, delta_v * u.x - delta_u * v.x]
    };
    let [tx, ty] = gradient(0, texture.image.width);
    let [sx, sy] = gradient(1, texture.image.height);
    tx.hypot(sx).max(ty.hypot(sy)) / area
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
    inverse_distance: f64,
    authored: bool,
) -> (f64, Option<(usize, &'a Solid, HitFace)>) {
    let mut hit = None;
    let mut z = f64::NEG_INFINITY;
    let mut best_order = 0;
    for &i in indices {
        let (order, solid) = &solids[i];
        if !solid.bounds.contains(canvas) || authored && *order < best_order {
            continue;
        }
        if let Some((depth, normal)) =
            solid
                .geometry
                .intersect_sectioned(pt, inverse_distance, solid.sections.as_deref())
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

fn premultiply(mut rgba: [u8; 4]) -> [u8; 4] {
    if rgba[3] == 255 {
        return rgba;
    }
    let alpha = u16::from(rgba[3]);
    for channel in &mut rgba[..3] {
        *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
    }
    rgba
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
    premultiply([
        (sum[0] / sum[3]) as u8,
        (sum[1] / sum[3]) as u8,
        (sum[2] / sum[3]) as u8,
        ((sum[3] + 2) / 4) as u8,
    ])
}
pub(super) fn draw_pixels(scene: &mut Scene, bounds: Rect, scale: f64, pixels: Vec<u8>) {
    let brush = peniko::ImageBrush::new(peniko::ImageData {
        data: pixels.into(),
        format: peniko::ImageFormat::Rgba8,
        alpha_type: peniko::ImageAlphaType::AlphaPremultiplied,
        width: bounds.width() as u32,
        height: bounds.height() as u32,
    });
    scene.draw_image(&brush, Affine::scale(1. / scale) * Affine::translate((bounds.x0, bounds.y0)));
}
pub(super) fn paint_actor_solids(
    solids: &[(usize, Solid)],
    bounds: Rect,
    world: Affine,
    camera: Camera,
    canvas: Rect,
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
        let has_boxes =
            !camera.is_perspective() && matches!(solids[0].1.geometry, Geometry::Box(_));
        let tiles = (solids.len() > 1 || has_boxes).then(|| {
            let mut tiles = Tiles::new(solids, &[], chunk, scale);
            if has_boxes && solids.iter().all(|(_, solid)| solid.sections.is_none()) {
                tiles.classify_interiors(solids, chunk, scale, inv);
            }
            tiles
        });
        for y in 0..chunk.height() as usize {
            for x in 0..chunk.width() as usize {
                let sx = (chunk.x0 + x as f64) / scale;
                let sy = (chunk.y0 + y as f64) / scale;
                let tile = tiles.as_ref().map(|t| t.get(x, y));
                let color = if let Some(interior) = tile.and_then(|tile| tile.interior) {
                    interior.color
                } else {
                    let candidates = tile.map_or(&[0][..], |tile| &tile.solids);
                    sample_rgba(sx, sy, 1. / scale, |p| {
                        trace_solids(solids, candidates, p, inv * p, camera.inverse_distance, false)
                            .1
                            .map(|(_, s, n)| s.paint.rgba(n))
                    })
                };
                pixels.extend(color);
            }
        }
        draw_pixels(scene, chunk, scale, pixels);
    });
}

// Keep the working buffer below 4 MiB, including on high-density exports.
pub(super) fn for_pixels(bounds: Rect, scale: f64, visit: impl FnMut(Rect)) {
    pixel_chunks(bounds, scale, 1024, visit);
}

pub(super) fn pixel_chunks(bounds: Rect, scale: f64, extent: usize, mut visit: impl FnMut(Rect)) {
    let b = Affine::scale(scale).transform_rect_bbox(bounds).expand();
    let max_x = b.x1 as usize;
    let max_y = b.y1 as usize;
    for y in (b.y0 as usize..max_y).step_by(extent) {
        for x in (b.x0 as usize..max_x).step_by(extent) {
            visit(Rect::new(
                x as f64,
                y as f64,
                (x.saturating_add(extent).min(max_x)) as f64,
                (y.saturating_add(extent).min(max_y)) as f64,
            ));
        }
    }
}
