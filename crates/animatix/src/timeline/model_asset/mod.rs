//! Static triangle meshes prepared once at asset load time.

mod glb;
mod glb_decode;
mod math;

use std::sync::Arc;

use peniko::Extend;

use crate::scene::{SpatialMesh, SpatialTexture, SpatialTextureFilter};

use super::image::SceneImage;

pub(super) const MAX_MODEL_BYTES: usize = 32 * 1024 * 1024;
const MAX_TRIANGLES: usize = 100_000;
type Matrix = [[f64; 4]; 4];

#[derive(Debug)]
pub(super) struct ModelAsset {
    pub parts: Vec<ModelPart>,
    /// Rest bounds of the complete asset in Animatix model coordinates.
    pub bounds: [[f64; 3]; 2],
}

#[derive(Debug)]
pub(super) struct ModelPart {
    /// Samples in the local rigid frame of the mesh-bearing GLB node.
    pub mesh: Arc<SpatialMesh>,
    /// Exact glTF node name, when one was authored.
    pub node_name: Option<String>,
    /// glTF node index disambiguates repeated names that contribute parts.
    pub node_index: Option<usize>,
    /// Rigid portion of the converted node world transform. Scale and shear
    /// stay baked into `mesh`, preserving the static GLB appearance.
    pub node_pose: Option<ModelNodePose>,
    pub color: [f32; 3],
    pub texture: Option<SpatialTexture>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ModelNodePose {
    pub origin: [f64; 3],
    pub u: [f64; 3],
    pub v: [f64; 3],
    pub n: [f64; 3],
}

impl ModelNodePose {
    fn local_point(self, point: [f64; 3]) -> [f64; 3] {
        let relative = std::array::from_fn(|i| point[i] - self.origin[i]);
        [
            math::dot(relative, self.u),
            math::dot(relative, self.v),
            math::dot(relative, self.n),
        ]
    }

    fn local_vector(self, vector: [f64; 3]) -> [f64; 3] {
        [
            math::dot(vector, self.u),
            math::dot(vector, self.v),
            math::dot(vector, self.n),
        ]
    }
}

impl SpatialTexture {
    pub(crate) fn replacement(image: SceneImage) -> Self {
        Self {
            image: image.data,
            wrap: [Extend::Pad; 2],
            filter: [SpatialTextureFilter::Linear; 2],
        }
    }

    pub(crate) fn rgb_nearest(&self, uv: [f64; 2]) -> [f32; 3] {
        let dimensions = [self.image.width, self.image.height];
        let [x, y] = std::array::from_fn(|i| {
            let size = i64::from(dimensions[i]);
            texel(self.wrap[i], size, (uv[i] * size as f64).floor() as i64)
        });
        let sample = (y * self.image.width as usize + x) * 4;
        let pixels = self.image.data.data();
        std::array::from_fn(|i| f32::from(pixels[sample + i]) / 255.)
    }

    pub(crate) fn rgb_linear(&self, uv: [f64; 2]) -> [f32; 3] {
        let dimensions = [self.image.width, self.image.height];
        let pixels = self.image.data.data();
        let index = |x, y| (y * self.image.width as usize + x) * 4;
        let mut axes =
            uv.into_iter().zip(self.wrap).zip(dimensions).map(|((coordinate, mode), size)| {
                let size = i64::from(size);
                let pixel = coordinate * size as f64 - 0.5;
                let start = pixel.floor() as i64;
                (
                    texel(mode, size, start),
                    texel(mode, size, start.saturating_add(1)),
                    (pixel - pixel.floor()) as f32,
                )
            });
        let (x0, x1, fx) = axes.next().unwrap();
        let (y0, y1, fy) = axes.next().unwrap();
        let [a, b, c, d] = [index(x0, y0), index(x1, y0), index(x0, y1), index(x1, y1)];
        std::array::from_fn(|i| {
            let top = f32::from(pixels[a + i]) * (1. - fx) + f32::from(pixels[b + i]) * fx;
            let bottom = f32::from(pixels[c + i]) * (1. - fx) + f32::from(pixels[d + i]) * fx;
            (top * (1. - fy) + bottom * fy) / 255.
        })
    }
}

fn texel(mode: Extend, size: i64, i: i64) -> usize {
    (match mode {
        Extend::Pad => i.clamp(0, size - 1),
        Extend::Repeat => i.rem_euclid(size),
        Extend::Reflect => {
            let index = i.rem_euclid(size * 2);
            index.min(size * 2 - 1 - index)
        },
    }) as usize
}

fn texture_filters(min: Option<u32>, mag: Option<u32>) -> [SpatialTextureFilter; 2] {
    use SpatialTextureFilter::{Linear, Nearest};
    [
        match min {
            Some(9728 | 9984 | 9986) => Nearest,
            _ => Linear,
        },
        if mag == Some(9728) { Nearest } else { Linear },
    ]
}

impl ModelAsset {
    pub fn decode(bytes: &[u8], glb: bool) -> Result<Arc<Self>, String> {
        if bytes.len() > MAX_MODEL_BYTES {
            return Err("Mesh3D source exceeds 32 MiB".into());
        }
        let asset = if glb {
            Self::glb(bytes)?
        } else {
            Self::stl(bytes)?
        };
        if asset.parts.is_empty() {
            return Err("Mesh3D source has no triangles".into());
        }
        Ok(Arc::new(asset))
    }

    fn stl(bytes: &[u8]) -> Result<Self, String> {
        let mesh = stl_io::read_stl(&mut std::io::Cursor::new(bytes))
            .map_err(|error| format!("Invalid STL: {error}"))?;
        let vertices = mesh.vertices.iter().map(|v| [v[0], v[1], v[2]].map(f64::from)).collect();
        let triangles = mesh.faces.iter().map(|face| face.vertices).collect();
        let mesh = checked_mesh(vertices, triangles, None, None, false, MAX_TRIANGLES)?;
        Ok(Self {
            bounds: mesh.bounds,
            parts: vec![ModelPart {
                mesh: Arc::new(mesh),
                node_name: None,
                node_index: None,
                node_pose: None,
                color: [1.; 3],
                texture: None,
            }],
        })
    }
}

fn checked_mesh(
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[usize; 3]>,
    uv: Option<Vec<[f32; 2]>>,
    normals: Option<Vec<[f32; 3]>>,
    two_sided: bool,
    budget: usize,
) -> Result<SpatialMesh, String> {
    if triangles.is_empty() || triangles.len() > budget {
        return Err(format!("Mesh3D requires 1 to {MAX_TRIANGLES} triangles"));
    }
    if triangles.iter().flatten().any(|&index| index >= vertices.len())
        || vertices.iter().flatten().any(|value| !value.is_finite())
    {
        return Err("Mesh3D contains invalid vertices or indices".into());
    }
    let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for vertex in &vertices {
        for (axis, &coordinate) in vertex.iter().enumerate() {
            bounds[0][axis] = bounds[0][axis].min(coordinate);
            bounds[1][axis] = bounds[1][axis].max(coordinate);
        }
    }
    Ok(SpatialMesh {
        id: crate::scene::next_spatial_mesh_id(),
        vertices,
        triangles,
        bounds,
        buffer_origin: bounds[0],
        prefix: None,
        uv,
        normals,
        two_sided,
    })
}
