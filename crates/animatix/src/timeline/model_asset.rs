//! Static triangle meshes prepared once at asset load time.
use std::collections::HashMap;
use std::sync::Arc;

use gltf::texture::WrappingMode;
use peniko::Extend;

use super::image::SceneImage;
use crate::scene::{SpatialMesh, SpatialTexture};

pub(super) const MAX_MODEL_BYTES: usize = 32 * 1024 * 1024;
const MAX_TRIANGLES: usize = 100_000;
type Matrix = [[f64; 4]; 4];

#[derive(Debug)]
pub(super) struct ModelAsset {
    pub parts: Vec<ModelPart>,
}

#[derive(Debug)]
pub(super) struct ModelPart {
    pub mesh: Arc<SpatialMesh>,
    pub color: [f32; 3],
    pub texture: Option<SpatialTexture>,
}

impl SpatialTexture {
    pub(crate) fn replacement(image: SceneImage) -> Self {
        Self {
            image: image.data,
            wrap: [Extend::Pad; 2],
        }
    }

    pub(crate) fn rgb(&self, uv: [f64; 2]) -> [f32; 3] {
        let mut axes =
            uv.into_iter().zip(self.wrap).zip([self.image.width, self.image.height]).map(
                |((coordinate, mode), size)| {
                    let size = i64::from(size);
                    let pixel = coordinate * size as f64 - 0.5;
                    let start = pixel.floor() as i64;
                    let wrap = |i: i64| match mode {
                        Extend::Pad => i.clamp(0, size - 1),
                        Extend::Repeat => i.rem_euclid(size),
                        Extend::Reflect => {
                            let index = i.rem_euclid(size * 2);
                            index.min(size * 2 - 1 - index)
                        },
                    };
                    (
                        wrap(start) as usize,
                        wrap(start.saturating_add(1)) as usize,
                        (pixel - pixel.floor()) as f32,
                    )
                },
            );
        let (x0, x1, fx) = axes.next().unwrap();
        let (y0, y1, fy) = axes.next().unwrap();
        let pixels = self.image.data.data();
        let index = |x, y| (y * self.image.width as usize + x) * 4;
        let [a, b, c, d] = [index(x0, y0), index(x1, y0), index(x0, y1), index(x1, y1)];
        std::array::from_fn(|i| {
            let top = f32::from(pixels[a + i]) * (1. - fx) + f32::from(pixels[b + i]) * fx;
            let bottom = f32::from(pixels[c + i]) * (1. - fx) + f32::from(pixels[d + i]) * fx;
            (top * (1. - fy) + bottom * fy) / 255.
        })
    }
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
        Ok(Self {
            parts: vec![ModelPart {
                mesh: Arc::new(checked_mesh(vertices, triangles, None, MAX_TRIANGLES)?),
                color: [1.; 3],
                texture: None,
            }],
        })
    }

    fn glb(bytes: &[u8]) -> Result<Self, String> {
        let file =
            gltf::Gltf::from_slice(bytes).map_err(|error| format!("Invalid GLB: {error}"))?;
        let blob = file.blob.as_deref().ok_or("Mesh3D requires a self-contained binary GLB")?;
        if file.extensions_required().next().is_some()
            || file.buffers().len() != 1
            || file.buffers().any(|buffer| {
                !matches!(buffer.source(), gltf::buffer::Source::Bin)
                    || buffer.length() > blob.len()
            })
        {
            return Err("Mesh3D requires one embedded GLB buffer and no required extensions".into());
        }
        let scene = file
            .default_scene()
            .or_else(|| file.scenes().next())
            .ok_or("GLB has no scene")?;
        let mut decoder = GlbDecoder {
            blob,
            textures: HashMap::new(),
            remaining_triangles: MAX_TRIANGLES,
            parts: Vec::new(),
        };
        // Preserve handedness while converting glTF +Y up to Animatix +Z up.
        let axes = [
            [1., 0., 0., 0.],
            [0., 0., 1., 0.],
            [0., -1., 0., 0.],
            [0., 0., 0., 1.],
        ];
        let mut nodes: Vec<_> = scene.nodes().map(|node| (node, axes)).collect();
        let mut visited = std::collections::HashSet::new();
        while let Some((node, parent)) = nodes.pop() {
            if !visited.insert(node.index()) {
                return Err("GLB scene nodes must form a tree".into());
            }
            if node.skin().is_some() {
                return Err("Mesh3D supports static geometry; GLB skins are unsupported".into());
            }
            let matrix =
                compose(parent, node.transform().matrix().map(|column| column.map(f64::from)));
            if let Some(mesh) = node.mesh() {
                for primitive in mesh.primitives() {
                    decoder.primitive(primitive, matrix)?;
                }
            }
            nodes.extend(node.children().map(|child| (child, matrix)));
        }
        Ok(Self {
            parts: decoder.parts,
        })
    }
}

fn compose(parent: Matrix, local: Matrix) -> Matrix {
    local.map(|column| std::array::from_fn(|i| (0..4).map(|j| parent[j][i] * column[j]).sum()))
}

fn point(matrix: Matrix, vertex: [f32; 3]) -> [f64; 3] {
    std::array::from_fn(|i| {
        matrix[3][i] + (0..3).map(|j| matrix[j][i] * f64::from(vertex[j])).sum::<f64>()
    })
}

fn checked_mesh(
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[usize; 3]>,
    uv: Option<Vec<[f32; 2]>>,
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
        vertices,
        triangles,
        bounds,
        buffer_origin: bounds[0],
        prefix: None,
        uv,
    })
}

struct GlbDecoder<'a> {
    blob: &'a [u8],
    textures: HashMap<usize, SpatialTexture>,
    remaining_triangles: usize,
    parts: Vec<ModelPart>,
}

impl GlbDecoder<'_> {
    fn primitive(&mut self, primitive: gltf::Primitive<'_>, matrix: Matrix) -> Result<(), String> {
        use gltf::accessor::{DataType, Dimensions};
        use gltf::mesh::Semantic;

        if primitive.mode() != gltf::mesh::Mode::Triangles
            || primitive.morph_targets().next().is_some()
        {
            return Err("Mesh3D GLB primitives must be static triangle lists".into());
        }
        if primitive.material().alpha_mode() != gltf::material::AlphaMode::Opaque {
            return Err("Mesh3D GLB materials must be opaque".into());
        }
        let position = primitive.get(&Semantic::Positions).ok_or("GLB has no positions")?;
        let index = primitive.indices();
        let index_count =
            index.as_ref().map_or_else(|| position.count(), |accessor| accessor.count());
        if index_count > self.remaining_triangles * 3 || position.count() > MAX_TRIANGLES * 3 {
            return Err(format!("Mesh3D requires 1 to {MAX_TRIANGLES} triangles"));
        }
        if position.dimensions() != Dimensions::Vec3
            || position.data_type() != DataType::F32
            || index.as_ref().is_some_and(|a| {
                a.dimensions() != Dimensions::Scalar
                    || !matches!(a.data_type(), DataType::U8 | DataType::U16 | DataType::U32)
            })
        {
            return Err("GLB positions and indices have unsupported types".into());
        }
        let material = primitive.material().pbr_metallic_roughness();
        let texture_info = material.base_color_texture();
        let uv_set = texture_info.as_ref().map_or(0, gltf::texture::Info::tex_coord);
        let uv_accessor = primitive.get(&Semantic::TexCoords(uv_set));
        if uv_accessor.as_ref().is_some_and(|a| {
            a.count() != position.count()
                || a.dimensions() != Dimensions::Vec2
                || !matches!(a.data_type(), DataType::U8 | DataType::U16 | DataType::F32)
        }) {
            return Err("GLB has invalid texture coordinates".into());
        }
        for accessor in std::iter::once(position).chain(index.iter().cloned()).chain(uv_accessor) {
            self.check_accessor(&accessor)?;
        }
        let reader = primitive.reader(|_| Some(self.blob));
        let positions = reader.read_positions().ok_or("GLB has no readable positions")?;
        let mut indices = if index.is_some() {
            let indices = reader.read_indices().ok_or("GLB has unreadable indices")?;
            indices.into_u32().map(|index| index as usize).collect::<Vec<_>>()
        } else {
            (0..positions.len()).collect()
        };
        let (triangles, remainder) = indices.as_chunks_mut::<3>();
        if !remainder.is_empty() {
            return Err("GLB triangle indices must come in triples".into());
        }
        let x = matrix[0];
        let y = matrix[1];
        let z = matrix[2];
        let determinant = x[0] * (y[1] * z[2] - y[2] * z[1])
            + x[1] * (y[2] * z[0] - y[0] * z[2])
            + x[2] * (y[0] * z[1] - y[1] * z[0]);
        if determinant < 0. {
            for triangle in &mut *triangles {
                triangle.swap(1, 2);
            }
        }
        let uv: Option<Vec<_>> = reader.read_tex_coords(uv_set).map(|uv| uv.into_f32().collect());
        if uv.as_ref().is_some_and(|uv| {
            uv.len() != positions.len() || uv.iter().flatten().any(|v| !v.is_finite())
        }) || texture_info.is_some() && uv.is_none()
        {
            return Err("GLB material has missing or invalid texture coordinates".into());
        }
        let mesh = checked_mesh(
            positions.map(|vertex| point(matrix, vertex)).collect(),
            triangles.to_vec(),
            uv,
            self.remaining_triangles,
        )?;
        let texture = texture_info.map(|info| self.texture(info.texture())).transpose()?;
        let [r, g, b, _] = material.base_color_factor();
        self.parts.push(ModelPart {
            mesh: Arc::new(mesh),
            color: [r, g, b].map(|v| v.powf(1. / 2.2)),
            texture,
        });
        self.remaining_triangles -= indices.len() / 3;
        Ok(())
    }

    fn check_accessor(&self, accessor: &gltf::Accessor<'_>) -> Result<(), String> {
        let view = accessor
            .view()
            .filter(|_| accessor.sparse().is_none())
            .ok_or("Mesh3D supports dense GLB vertex and index buffers")?;
        let size = accessor.size();
        let stride = view.stride().unwrap_or(size);
        let end = accessor
            .count()
            .checked_sub(1)
            .and_then(|count| count.checked_mul(stride))
            .and_then(|length| length.checked_add(size))
            .and_then(|length| length.checked_add(accessor.offset()));
        if stride < size
            || end.is_none_or(|end| end > view.length())
            || view.offset().checked_add(view.length()).is_none_or(|end| end > self.blob.len())
        {
            return Err("GLB accessor is outside its buffer".into());
        }
        Ok(())
    }

    fn texture(&mut self, texture: gltf::Texture<'_>) -> Result<SpatialTexture, String> {
        if let Some(cached) = self.textures.get(&texture.index()) {
            return Ok(cached.clone());
        }
        let gltf::image::Source::View { view, mime_type } = texture.source().source() else {
            return Err("Mesh3D GLB base-color images must be embedded".into());
        };
        if !matches!(mime_type, "image/png" | "image/jpeg") {
            return Err("Mesh3D GLB base-color images must be PNG or JPEG".into());
        }
        let end = view.offset().checked_add(view.length()).ok_or("Invalid GLB image range")?;
        let bytes = self.blob.get(view.offset()..end).ok_or("Invalid GLB image range")?;
        let sampler = texture.sampler();
        let texture_data = SpatialTexture {
            image: decode_texture(bytes)?,
            wrap: [sampler.wrap_s(), sampler.wrap_t()].map(|mode| match mode {
                WrappingMode::ClampToEdge => Extend::Pad,
                WrappingMode::Repeat => Extend::Repeat,
                WrappingMode::MirroredRepeat => Extend::Reflect,
            }),
        };
        self.textures.insert(texture.index(), texture_data.clone());
        Ok(texture_data)
    }
}

fn decode_texture(bytes: &[u8]) -> Result<peniko::ImageData, String> {
    #[cfg(feature = "image-decode")]
    return super::image::load_image_from_bytes(bytes).map(|image| image.data);
    #[cfg(not(feature = "image-decode"))]
    {
        let _ = bytes;
        Err("Mesh3D textures require image decoding".into())
    }
}
