//! Static triangle meshes prepared once at asset load time.
use std::collections::HashMap;
use std::sync::Arc;

use gltf::texture::{MagFilter, MinFilter, WrappingMode};
use peniko::Extend;

use super::image::SceneImage;
use crate::scene::{SpatialMesh, SpatialTexture, SpatialTextureFilter};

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
            dot(relative, self.u),
            dot(relative, self.v),
            dot(relative, self.n),
        ]
    }

    fn local_vector(self, vector: [f64; 3]) -> [f64; 3] {
        [
            dot(vector, self.u),
            dot(vector, self.v),
            dot(vector, self.n),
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

fn texture_filters(min: Option<MinFilter>, mag: Option<MagFilter>) -> [SpatialTextureFilter; 2] {
    use SpatialTextureFilter::{Linear, Nearest};
    [
        match min {
            Some(
                MinFilter::Nearest
                | MinFilter::NearestMipmapNearest
                | MinFilter::NearestMipmapLinear,
            ) => Nearest,
            _ => Linear,
        },
        if mag == Some(MagFilter::Nearest) {
            Nearest
        } else {
            Linear
        },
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
            bounds: [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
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
                    decoder.primitive(primitive, matrix, node.index(), node.name())?;
                }
            }
            nodes.extend(node.children().map(|child| (child, matrix)));
        }
        Ok(Self {
            parts: decoder.parts,
            bounds: decoder.bounds,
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

struct GlbDecoder<'a> {
    blob: &'a [u8],
    textures: HashMap<usize, SpatialTexture>,
    remaining_triangles: usize,
    parts: Vec<ModelPart>,
    bounds: [[f64; 3]; 2],
}

impl GlbDecoder<'_> {
    fn primitive(
        &mut self,
        primitive: gltf::Primitive<'_>,
        matrix: Matrix,
        node_index: usize,
        node_name: Option<&str>,
    ) -> Result<(), String> {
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
        let normal_accessor = primitive.get(&Semantic::Normals).filter(|a| {
            a.count() == position.count()
                && a.dimensions() == Dimensions::Vec3
                && a.data_type() == DataType::F32
        });
        for accessor in std::iter::once(position)
            .chain(index.iter().cloned())
            .chain(uv_accessor)
            .chain(normal_accessor.clone())
        {
            self.check_accessor(&accessor)?;
        }
        let reader = primitive.reader(|_| Some(self.blob));
        let positions = reader
            .read_positions()
            .ok_or("GLB has no readable positions")?
            .collect::<Vec<_>>();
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
        let node_pose = node_pose(matrix);
        let normals = normal_accessor.and_then(|_| {
            let raw: Vec<[f32; 3]> = reader.read_normals()?.collect();
            (raw.len() == positions.len() && raw.iter().flatten().all(|v| v.is_finite())).then(
                || {
                    let x3 = [x[0], x[1], x[2]];
                    let y3 = [y[0], y[1], y[2]];
                    let z3 = [z[0], z[1], z[2]];
                    let c0 = cross(y3, z3);
                    let c1 = cross(z3, x3);
                    let c2 = cross(x3, y3);
                    let sign = if determinant < 0. { -1. } else { 1. };
                    raw.into_iter()
                        .map(|n| {
                            let world = std::array::from_fn(|i| {
                                sign * (c0[i] * f64::from(n[0])
                                    + c1[i] * f64::from(n[1])
                                    + c2[i] * f64::from(n[2]))
                            });
                            unit(node_pose.local_vector(world), [0., 0., 1.]).map(|v| v as f32)
                        })
                        .collect()
                },
            )
        });
        let world_vertices =
            positions.into_iter().map(|vertex| point(matrix, vertex)).collect::<Vec<_>>();
        for vertex in &world_vertices {
            for (axis, value) in vertex.iter().copied().enumerate() {
                self.bounds[0][axis] = self.bounds[0][axis].min(value);
                self.bounds[1][axis] = self.bounds[1][axis].max(value);
            }
        }
        let mesh = checked_mesh(
            world_vertices.iter().map(|&vertex| node_pose.local_point(vertex)).collect(),
            triangles.to_vec(),
            uv,
            normals,
            primitive.material().double_sided(),
            self.remaining_triangles,
        )?;
        let texture = texture_info.map(|info| self.texture(info.texture())).transpose()?;
        let [r, g, b, _] = material.base_color_factor();
        self.parts.push(ModelPart {
            mesh: Arc::new(mesh),
            node_name: node_name.map(str::to_owned),
            node_index: Some(node_index),
            node_pose: Some(node_pose),
            color: [r, g, b].map(|v| v.powf(1. / 2.2)),
            texture,
        });
        self.remaining_triangles -= triangles.len();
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
            filter: texture_filters(sampler.min_filter(), sampler.mag_filter()),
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

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(value: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    let length = dot(value, value).sqrt();
    if length.is_finite() && length > 1.0e-12 {
        value.map(|component| component / length)
    } else {
        fallback
    }
}

fn orthogonal_unit(value: [f64; 3]) -> [f64; 3] {
    let axis = if value[0].abs() <= value[1].abs() && value[0].abs() <= value[2].abs() {
        [1., 0., 0.]
    } else if value[1].abs() <= value[2].abs() {
        [0., 1., 0.]
    } else {
        [0., 0., 1.]
    };
    unit(std::array::from_fn(|i| axis[i] - value[i] * dot(value, axis)), [0., 1., 0.])
}

/// Split a converted node matrix into a rigid world pose and a residual
/// affine transform that remains in the local vertex coordinates. This keeps
/// static geometry exact even when parent transforms introduce shear.
fn node_pose(matrix: Matrix) -> ModelNodePose {
    let column = |index: usize| -> [f64; 3] { std::array::from_fn(|row| matrix[index][row]) };
    let x = column(0);
    let y = column(1);
    let u = unit(x, [1., 0., 0.]);
    let projected_y = std::array::from_fn(|i| y[i] - u[i] * dot(u, y));
    let v = unit(projected_y, orthogonal_unit(u));
    let n = unit(cross(u, v), [0., 0., 1.]);
    ModelNodePose {
        origin: [matrix[3][0], matrix[3][1], matrix[3][2]],
        u,
        v,
        n,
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
