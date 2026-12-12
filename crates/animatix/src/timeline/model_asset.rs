//! Static triangle meshes prepared once at asset load time.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use peniko::Extend;

use super::image::SceneImage;
use crate::scene::{SpatialMesh, SpatialTexture, SpatialTextureFilter};
use serde_json::Value as Json;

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

    fn glb(bytes: &[u8]) -> Result<Self, String> {
        let (document, blob) = parse_glb(bytes)?;
        let buffers = document.get("buffers").and_then(as_array).unwrap_or(&[]);
        if document
            .get("extensionsRequired")
            .and_then(as_array)
            .is_some_and(|extensions| !extensions.is_empty())
            || buffers.len() != 1
            || buffers[0].get("uri").is_some()
            || buffers[0]
                .get("byteLength")
                .and_then(as_usize)
                .is_none_or(|length| length > blob.len())
        {
            return Err("Mesh3D requires one embedded GLB buffer and no required extensions".into());
        }
        let scenes = document.get("scenes").and_then(as_array).ok_or("GLB has no scene")?;
        let scene_index = document.get("scene").and_then(as_usize).unwrap_or(0);
        let scene = scenes.get(scene_index).ok_or("GLB has no scene")?;
        let mut decoder = GlbDecoder {
            document: &document,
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
        let node_list = document.get("nodes").and_then(as_array).unwrap_or(&[]);
        let mut nodes = scene
            .get("nodes")
            .and_then(as_array)
            .unwrap_or(&[])
            .iter()
            .map(|node| Ok((node.as_usize().ok_or("GLB scene node must be an index")?, axes)))
            .collect::<Result<Vec<_>, String>>()?;
        let mut visited = HashSet::new();
        while let Some((node_index, parent)) = nodes.pop() {
            if !visited.insert(node_index) {
                return Err("GLB scene nodes must form a tree".into());
            }
            let node = node_list.get(node_index).ok_or("GLB node index is out of range")?;
            if node.get("skin").is_some_and(|skin| !matches!(skin, Json::Null)) {
                return Err("Mesh3D supports static geometry; GLB skins are unsupported".into());
            }
            let matrix = compose(parent, node_matrix(node)?);
            if let Some(mesh_index) = node.get("mesh") {
                let mesh_index = mesh_index.as_usize().ok_or("GLB mesh must be an index")?;
                let mesh = document
                    .get("meshes")
                    .and_then(as_array)
                    .and_then(|meshes| meshes.get(mesh_index))
                    .ok_or("GLB mesh index is out of range")?;
                for primitive in mesh.get("primitives").and_then(as_array).unwrap_or(&[]) {
                    decoder.primitive(
                        primitive,
                        matrix,
                        node_index,
                        node.get("name").and_then(as_str),
                    )?;
                }
            }
            for child in node.get("children").and_then(as_array).unwrap_or(&[]) {
                nodes.push((child.as_usize().ok_or("GLB node child must be an index")?, matrix));
            }
        }
        Ok(Self {
            parts: decoder.parts,
            bounds: decoder.bounds,
        })
    }
}

fn as_array(value: &Json) -> Option<&[Json]> {
    value.as_array().map(Vec::as_slice)
}

trait JsonExt {
    fn as_usize(&self) -> Option<usize>;
}

impl JsonExt for Json {
    fn as_usize(&self) -> Option<usize> {
        self.as_u64().and_then(|value| value.try_into().ok())
    }
}

fn as_object(value: &Json) -> Option<&serde_json::Map<String, Json>> {
    value.as_object()
}

fn as_str(value: &Json) -> Option<&str> {
    value.as_str()
}

fn as_bool(value: &Json) -> Option<bool> {
    value.as_bool()
}

fn as_usize(value: &Json) -> Option<usize> {
    value.as_u64().and_then(|value| value.try_into().ok())
}

fn as_u32(value: &Json) -> Option<u32> {
    value.as_u64().and_then(|value| value.try_into().ok())
}

fn as_f64(value: &Json) -> Option<f64> {
    value.as_f64()
}

fn as_f32(value: &Json) -> Option<f32> {
    value.as_f64().map(|value| value as f32)
}

/// Split a binary glTF container into its JSON document and binary payload.
fn parse_glb(bytes: &[u8]) -> Result<(Json, &[u8]), String> {
    let word = |offset: usize| {
        bytes
            .get(offset..offset + 4)
            .map(|slice| u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    };
    if bytes.get(0..4) != Some(b"glTF") {
        return Err("Invalid GLB: missing glTF magic".into());
    }
    let length = word(8).ok_or("Invalid GLB: truncated header")? as usize;
    if word(4) != Some(2) || length != bytes.len() {
        return Err("Invalid GLB: unsupported version or length".into());
    }
    let (mut document, mut blob, mut at) = (None, &[][..], 12);
    while at < length {
        let size = word(at).ok_or("Invalid GLB: truncated chunk")? as usize;
        let kind = word(at + 4).ok_or("Invalid GLB: truncated chunk")?;
        let start = at + 8;
        let end = start.checked_add(size).ok_or("Invalid GLB: truncated chunk")?;
        let chunk = bytes.get(start..end).ok_or("Invalid GLB: truncated chunk")?;
        match kind {
            0x4e4f534a => {
                document = Some(
                    serde_json::from_slice(chunk)
                        .map_err(|error| format!("Invalid GLB: malformed JSON chunk: {error}"))?,
                )
            },
            0x004e4942 => blob = chunk,
            _ => {},
        }
        at = end;
    }
    Ok((document.ok_or("Invalid GLB: missing JSON chunk")?, blob))
}

fn node_matrix(node: &Json) -> Result<Matrix, String> {
    if let Some(values) = node.get("matrix").and_then(as_array) {
        if values.len() != 16 {
            return Err("GLB node matrix must have 16 components".into());
        }
        let mut matrix = [[0.; 4]; 4];
        for (index, value) in values.iter().enumerate() {
            matrix[index % 4][index / 4] =
                as_f64(value).ok_or("GLB node matrix must be numeric")?;
        }
        return Ok(matrix);
    }
    let tuple = |key: &str, length: usize| -> Result<Option<Vec<f64>>, String> {
        let Some(values) = node.get(key).and_then(as_array) else {
            return Ok(None);
        };
        if values.len() != length {
            return Err("GLB node transform has the wrong number of components".into());
        }
        let values = values
            .iter()
            .map(|value| as_f64(value).ok_or("GLB node transform must be numeric"))
            .collect::<Result<Vec<_>, _>>()
            .map_err(String::from)?;
        Ok(Some(values))
    };
    let translation = tuple("translation", 3)?.unwrap_or(vec![0.; 3]);
    let rotation = tuple("rotation", 4)?.unwrap_or(vec![0., 0., 0., 1.]);
    let scale = tuple("scale", 3)?.unwrap_or(vec![1.; 3]);
    let [x, y, z, w] = [rotation[0], rotation[1], rotation[2], rotation[3]];
    let [x2, y2, z2] = [x + x, y + y, z + z];
    let rotation = [
        [1. - y2 * y - z2 * z, x2 * y + z2 * w, x2 * z - y2 * w, 0.],
        [x2 * y - z2 * w, 1. - x2 * x - z2 * z, y2 * z + x2 * w, 0.],
        [x2 * z + y2 * w, y2 * z - x2 * w, 1. - x2 * x - y2 * y, 0.],
        [0., 0., 0., 1.],
    ];
    Ok([
        rotation[0].map(|value| value * scale[0]),
        rotation[1].map(|value| value * scale[1]),
        rotation[2].map(|value| value * scale[2]),
        [translation[0], translation[1], translation[2], 1.],
    ])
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
    document: &'a Json,
    blob: &'a [u8],
    textures: HashMap<usize, SpatialTexture>,
    remaining_triangles: usize,
    parts: Vec<ModelPart>,
    bounds: [[f64; 3]; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccessorType {
    U8,
    U16,
    U32,
    F32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccessorDimensions {
    Scalar,
    Vec2,
    Vec3,
}

impl AccessorDimensions {
    fn components(self) -> usize {
        match self {
            Self::Scalar => 1,
            Self::Vec2 => 2,
            Self::Vec3 => 3,
        }
    }
}

struct Accessor {
    view_offset: usize,
    count: usize,
    stride: usize,
    dimensions: AccessorDimensions,
    data_type: AccessorType,
}

struct TextureInfo {
    index: usize,
    tex_coord: usize,
}

struct PrimitiveMaterial {
    color: [f32; 3],
    double_sided: bool,
    texture: Option<TextureInfo>,
}

impl GlbDecoder<'_> {
    fn primitive(
        &mut self,
        primitive: &Json,
        matrix: Matrix,
        node_index: usize,
        node_name: Option<&str>,
    ) -> Result<(), String> {
        if primitive.get("mode").and_then(as_usize).unwrap_or(4) != 4
            || primitive
                .get("targets")
                .and_then(as_array)
                .is_some_and(|targets| !targets.is_empty())
        {
            return Err("Mesh3D GLB primitives must be static triangle lists".into());
        }
        let material_index = match primitive.get("material") {
            Some(material) => Some(material.as_usize().ok_or("GLB material must be an index")?),
            None => None,
        };
        let material = self.material(material_index)?;
        let attributes =
            primitive.get("attributes").and_then(as_object).ok_or("GLB has no positions")?;
        let position_json = attributes.get("POSITION").ok_or("GLB has no positions")?;
        let position = self
            .accessor(position_json.as_usize().ok_or("GLB positions must be an accessor index")?)?;
        let index = match primitive.get("indices") {
            Some(index) => Some(
                self.accessor(index.as_usize().ok_or("GLB indices must be an accessor index")?)?,
            ),
            None => None,
        };
        let index_count = index.as_ref().map_or(position.count, |accessor| accessor.count);
        if index_count > self.remaining_triangles * 3 || position.count > MAX_TRIANGLES * 3 {
            return Err(format!("Mesh3D requires 1 to {MAX_TRIANGLES} triangles"));
        }
        if position.dimensions != AccessorDimensions::Vec3
            || position.data_type != AccessorType::F32
            || index.as_ref().is_some_and(|accessor| {
                accessor.dimensions != AccessorDimensions::Scalar
                    || !matches!(
                        accessor.data_type,
                        AccessorType::U8 | AccessorType::U16 | AccessorType::U32
                    )
            })
        {
            return Err("GLB positions and indices have unsupported types".into());
        }
        let uv_set = material.texture.as_ref().map_or(0, |texture| texture.tex_coord);
        let uv_json = attributes.get(&format!("TEXCOORD_{uv_set}"));
        let uv_accessor = match uv_json {
            Some(uv) => Some(
                self.accessor(uv.as_usize().ok_or("GLB texcoords must be an accessor index")?)?,
            ),
            None => None,
        };
        if uv_accessor.as_ref().is_some_and(|accessor| {
            accessor.count != position.count
                || accessor.dimensions != AccessorDimensions::Vec2
                || !matches!(
                    accessor.data_type,
                    AccessorType::U8 | AccessorType::U16 | AccessorType::F32
                )
        }) {
            return Err("GLB has invalid texture coordinates".into());
        }
        let normal_accessor = match attributes.get("NORMAL") {
            Some(normal) => {
                let accessor = self
                    .accessor(normal.as_usize().ok_or("GLB normals must be an accessor index")?)?;
                (accessor.count == position.count
                    && accessor.dimensions == AccessorDimensions::Vec3
                    && accessor.data_type == AccessorType::F32)
                    .then_some(accessor)
            },
            None => None,
        };
        let positions = self.read_positions(&position)?;
        let indices = index.as_ref().map_or_else(
            || Ok((0..positions.len()).collect()),
            |accessor| self.read_indices(accessor),
        )?;
        if !indices.len().is_multiple_of(3) {
            return Err("GLB triangle indices must come in triples".into());
        }
        let mut triangles = indices.as_chunks::<3>().0.to_vec();
        let x = matrix[0];
        let y = matrix[1];
        let z = matrix[2];
        let determinant = x[0] * (y[1] * z[2] - y[2] * z[1])
            + x[1] * (y[2] * z[0] - y[0] * z[2])
            + x[2] * (y[0] * z[1] - y[1] * z[0]);
        if determinant < 0. {
            for triangle in &mut triangles {
                triangle.swap(1, 2);
            }
        }
        let uv = match uv_accessor.as_ref() {
            Some(accessor) => Some(self.read_uv(accessor)?),
            None => None,
        };
        if uv.as_ref().is_some_and(|uv| {
            uv.len() != positions.len() || uv.iter().flatten().any(|value| !value.is_finite())
        }) || material.texture.is_some() && uv.is_none()
        {
            return Err("GLB material has missing or invalid texture coordinates".into());
        }
        let node_pose = node_pose(matrix);
        let normals = normal_accessor.and_then(|accessor| {
            let raw = self.read_normals(&accessor).ok()?;
            (raw.len() == positions.len() && raw.iter().flatten().all(|value| value.is_finite()))
                .then(|| {
                    let x3 = [x[0], x[1], x[2]];
                    let y3 = [y[0], y[1], y[2]];
                    let z3 = [z[0], z[1], z[2]];
                    let c0 = cross(y3, z3);
                    let c1 = cross(z3, x3);
                    let c2 = cross(x3, y3);
                    let sign = if determinant < 0. { -1. } else { 1. };
                    raw.into_iter()
                        .map(|normal| {
                            let world = std::array::from_fn(|i| {
                                sign * (c0[i] * f64::from(normal[0])
                                    + c1[i] * f64::from(normal[1])
                                    + c2[i] * f64::from(normal[2]))
                            });
                            unit(node_pose.local_vector(world), [0., 0., 1.])
                                .map(|value| value as f32)
                        })
                        .collect()
                })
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
            triangles.clone(),
            uv,
            normals,
            material.double_sided,
            self.remaining_triangles,
        )?;
        let texture = material.texture.map(|info| self.texture(info.index)).transpose()?;
        self.parts.push(ModelPart {
            mesh: Arc::new(mesh),
            node_name: node_name.map(str::to_owned),
            node_index: Some(node_index),
            node_pose: Some(node_pose),
            color: material.color,
            texture,
        });
        self.remaining_triangles -= triangles.len();
        Ok(())
    }

    /// Validate a dense accessor and keep the metadata needed for typed reads.
    fn accessor(&self, index: usize) -> Result<Accessor, String> {
        let accessor = self
            .document
            .get("accessors")
            .and_then(as_array)
            .and_then(|accessors| accessors.get(index))
            .ok_or("GLB accessor index is out of range")?;
        if accessor.get("sparse").is_some_and(|sparse| !matches!(sparse, Json::Null)) {
            return Err("Mesh3D supports dense GLB vertex and index buffers".into());
        }
        let view_index = accessor
            .get("bufferView")
            .and_then(as_usize)
            .ok_or("Mesh3D supports dense GLB vertex and index buffers")?;
        let view = self
            .document
            .get("bufferViews")
            .and_then(as_array)
            .and_then(|views| views.get(view_index))
            .ok_or("GLB accessor is outside its buffer")?;
        if view.get("buffer").and_then(as_usize).unwrap_or(0) != 0 {
            return Err("GLB accessor is outside its buffer".into());
        }
        let view_offset = view.get("byteOffset").and_then(as_usize).unwrap_or(0);
        let view_length = view
            .get("byteLength")
            .and_then(as_usize)
            .ok_or("GLB accessor is outside its buffer")?;
        let byte_offset = accessor.get("byteOffset").and_then(as_usize).unwrap_or(0);
        let count = accessor.get("count").and_then(as_usize).ok_or("GLB accessor has no count")?;
        let (data_type, component_size) = match accessor.get("componentType").and_then(as_usize) {
            Some(5121) => (AccessorType::U8, 1),
            Some(5123) => (AccessorType::U16, 2),
            Some(5125) => (AccessorType::U32, 4),
            Some(5126) => (AccessorType::F32, 4),
            _ => return Err("GLB accessors have unsupported component types".into()),
        };
        let dimensions = match accessor.get("type").and_then(as_str) {
            Some("SCALAR") => AccessorDimensions::Scalar,
            Some("VEC2") => AccessorDimensions::Vec2,
            Some("VEC3") => AccessorDimensions::Vec3,
            _ => return Err("GLB accessors have unsupported dimensions".into()),
        };
        let element_size = component_size * dimensions.components();
        let stride = match view.get("byteStride") {
            Some(stride) => stride.as_usize().ok_or("GLB accessor is outside its buffer")?,
            None => element_size,
        };
        let end = count
            .checked_sub(1)
            .and_then(|count| count.checked_mul(stride))
            .and_then(|length| length.checked_add(element_size))
            .and_then(|length| length.checked_add(byte_offset));
        if count == 0
            || stride < element_size
            || end.is_none_or(|end| end > view_length)
            || view_offset.checked_add(view_length).is_none_or(|end| end > self.blob.len())
        {
            return Err("GLB accessor is outside its buffer".into());
        }
        let view_offset = view_offset
            .checked_add(byte_offset)
            .ok_or("GLB accessor is outside its buffer")?;
        Ok(Accessor {
            view_offset,
            count,
            stride,
            dimensions,
            data_type,
        })
    }

    fn read_positions(&self, accessor: &Accessor) -> Result<Vec<[f32; 3]>, String> {
        let mut positions = Vec::with_capacity(accessor.count);
        for index in 0..accessor.count {
            let offset = accessor.view_offset + index * accessor.stride;
            positions.push([
                self.f32_at(offset)?,
                self.f32_at(offset + 4)?,
                self.f32_at(offset + 8)?,
            ]);
        }
        Ok(positions)
    }

    fn read_indices(&self, accessor: &Accessor) -> Result<Vec<usize>, String> {
        let mut indices = Vec::with_capacity(accessor.count);
        for index in 0..accessor.count {
            let offset = accessor.view_offset + index * accessor.stride;
            let value = match accessor.data_type {
                AccessorType::U8 => usize::from(self.byte_at(offset)?),
                AccessorType::U16 => usize::from(self.u16_at(offset)?),
                AccessorType::U32 => self.u32_at(offset)? as usize,
                AccessorType::F32 => return Err("GLB has unreadable indices".into()),
            };
            indices.push(value);
        }
        Ok(indices)
    }

    fn read_uv(&self, accessor: &Accessor) -> Result<Vec<[f32; 2]>, String> {
        let mut uv = Vec::with_capacity(accessor.count);
        for index in 0..accessor.count {
            let offset = accessor.view_offset + index * accessor.stride;
            uv.push(match accessor.data_type {
                AccessorType::U8 => [
                    f32::from(self.byte_at(offset)?) / 255.,
                    f32::from(self.byte_at(offset + 1)?) / 255.,
                ],
                AccessorType::U16 => [
                    f32::from(self.u16_at(offset)?) / 65535.,
                    f32::from(self.u16_at(offset + 2)?) / 65535.,
                ],
                AccessorType::F32 => [self.f32_at(offset)?, self.f32_at(offset + 4)?],
                AccessorType::U32 => return Err("GLB has invalid texture coordinates".into()),
            });
        }
        Ok(uv)
    }

    fn read_normals(&self, accessor: &Accessor) -> Result<Vec<[f32; 3]>, String> {
        let mut normals = Vec::with_capacity(accessor.count);
        for index in 0..accessor.count {
            let offset = accessor.view_offset + index * accessor.stride;
            normals.push([
                self.f32_at(offset)?,
                self.f32_at(offset + 4)?,
                self.f32_at(offset + 8)?,
            ]);
        }
        Ok(normals)
    }

    fn byte_at(&self, offset: usize) -> Result<u8, String> {
        self.blob.get(offset).copied().ok_or("GLB accessor data is truncated".into())
    }

    fn u16_at(&self, offset: usize) -> Result<u16, String> {
        let bytes = self.blob.get(offset..offset + 2).ok_or("GLB accessor data is truncated")?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32_at(&self, offset: usize) -> Result<u32, String> {
        let bytes = self.blob.get(offset..offset + 4).ok_or("GLB accessor data is truncated")?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn f32_at(&self, offset: usize) -> Result<f32, String> {
        self.u32_at(offset).map(f32::from_bits)
    }

    fn material(&self, index: Option<usize>) -> Result<PrimitiveMaterial, String> {
        let Some(index) = index else {
            return Ok(PrimitiveMaterial {
                color: [1.; 3],
                double_sided: false,
                texture: None,
            });
        };
        let material = self
            .document
            .get("materials")
            .and_then(as_array)
            .and_then(|materials| materials.get(index))
            .ok_or("GLB material index is out of range")?;
        if material.get("alphaMode").and_then(as_str).unwrap_or("OPAQUE") != "OPAQUE" {
            return Err("Mesh3D GLB materials must be opaque".into());
        }
        let pbr = material.get("pbrMetallicRoughness");
        let base = pbr.and_then(|pbr| pbr.get("baseColorFactor"));
        let color = match base {
            Some(values) => {
                let values = as_array(values).ok_or("GLB base color must be an array")?;
                if values.len() != 4 {
                    return Err("GLB base color must have four components".into());
                }
                [
                    as_f32(&values[0]).ok_or("GLB base color must be numeric")?,
                    as_f32(&values[1]).ok_or("GLB base color must be numeric")?,
                    as_f32(&values[2]).ok_or("GLB base color must be numeric")?,
                ]
                .map(|value| value.powf(1. / 2.2))
            },
            None => [1.; 3],
        };
        let texture = match pbr.and_then(|pbr| pbr.get("baseColorTexture")) {
            Some(info) => {
                let index = info
                    .get("index")
                    .and_then(as_usize)
                    .ok_or("GLB base color texture has no index")?;
                let tex_coord = info.get("texCoord").and_then(as_usize).unwrap_or(0);
                Some(TextureInfo { index, tex_coord })
            },
            None => None,
        };
        Ok(PrimitiveMaterial {
            color,
            double_sided: material.get("doubleSided").and_then(as_bool).unwrap_or(false),
            texture,
        })
    }

    fn texture(&mut self, index: usize) -> Result<SpatialTexture, String> {
        if let Some(cached) = self.textures.get(&index) {
            return Ok(cached.clone());
        }
        let texture = self
            .document
            .get("textures")
            .and_then(as_array)
            .and_then(|textures| textures.get(index))
            .ok_or("GLB texture index is out of range")?;
        let image = texture
            .get("source")
            .and_then(as_usize)
            .and_then(|source| {
                self.document
                    .get("images")
                    .and_then(as_array)
                    .and_then(|images| images.get(source))
            })
            .ok_or("Mesh3D GLB base-color images must be embedded")?;
        if image.get("uri").is_some() {
            return Err("Mesh3D GLB base-color images must be embedded".into());
        }
        if !matches!(image.get("mimeType").and_then(as_str), Some("image/png" | "image/jpeg")) {
            return Err("Mesh3D GLB base-color images must be PNG or JPEG".into());
        }
        let view_index = image
            .get("bufferView")
            .and_then(as_usize)
            .ok_or("Mesh3D GLB base-color images must be embedded")?;
        let view = self
            .document
            .get("bufferViews")
            .and_then(as_array)
            .and_then(|views| views.get(view_index))
            .ok_or("Invalid GLB image range")?;
        let offset = view.get("byteOffset").and_then(as_usize).unwrap_or(0);
        let length = view.get("byteLength").and_then(as_usize).ok_or("Invalid GLB image range")?;
        let end = offset.checked_add(length).ok_or("Invalid GLB image range")?;
        let bytes = self.blob.get(offset..end).ok_or("Invalid GLB image range")?;
        let sampler = match texture.get("sampler") {
            Some(sampler) => {
                let sampler = sampler.as_usize().ok_or("GLB sampler must be an index")?;
                Some(
                    self.document
                        .get("samplers")
                        .and_then(as_array)
                        .and_then(|samplers| samplers.get(sampler))
                        .ok_or("GLB sampler index is out of range")?,
                )
            },
            None => None,
        };
        let min = sampler.and_then(|sampler| sampler.get("minFilter")).and_then(as_u32);
        let mag = sampler.and_then(|sampler| sampler.get("magFilter")).and_then(as_u32);
        let wrap_s = sampler
            .and_then(|sampler| sampler.get("wrapS"))
            .and_then(as_u32)
            .unwrap_or(10497);
        let wrap_t = sampler
            .and_then(|sampler| sampler.get("wrapT"))
            .and_then(as_u32)
            .unwrap_or(10497);
        let texture_data = SpatialTexture {
            image: decode_texture(bytes)?,
            filter: texture_filters(min, mag),
            wrap: [wrap_s, wrap_t].map(|mode| match mode {
                33071 => Extend::Pad,
                33648 => Extend::Reflect,
                _ => Extend::Repeat,
            }),
        };
        self.textures.insert(index, texture_data.clone());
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
