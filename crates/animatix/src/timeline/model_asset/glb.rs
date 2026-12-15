use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value as Json;

use crate::scene::SpatialTexture;

use super::glb_decode::{AccessorDimensions, AccessorType};
use super::math::{compose, cross, node_pose, point, unit};
use super::{MAX_TRIANGLES, Matrix, ModelAsset, ModelNodePose, ModelPart, checked_mesh};

impl ModelAsset {
    pub(super) fn glb(bytes: &[u8]) -> Result<Self, String> {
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

pub(super) fn as_array(value: &Json) -> Option<&[Json]> {
    value.as_array().map(Vec::as_slice)
}

pub(super) trait JsonExt {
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

pub(super) fn as_str(value: &Json) -> Option<&str> {
    value.as_str()
}

pub(super) fn as_bool(value: &Json) -> Option<bool> {
    value.as_bool()
}

pub(super) fn as_usize(value: &Json) -> Option<usize> {
    value.as_u64().and_then(|value| value.try_into().ok())
}

pub(super) fn as_u32(value: &Json) -> Option<u32> {
    value.as_u64().and_then(|value| value.try_into().ok())
}

fn as_f64(value: &Json) -> Option<f64> {
    value.as_f64()
}

pub(super) fn as_f32(value: &Json) -> Option<f32> {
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

pub(super) struct GlbDecoder<'a> {
    pub(super) document: &'a Json,
    pub(super) blob: &'a [u8],
    pub(super) textures: HashMap<usize, SpatialTexture>,
    remaining_triangles: usize,
    parts: Vec<ModelPart>,
    bounds: [[f64; 3]; 2],
}

fn transform_normals(
    raw: Vec<[f32; 3]>,
    matrix: Matrix,
    determinant: f64,
    pose: ModelNodePose,
) -> Vec<[f32; 3]> {
    let x3 = [matrix[0][0], matrix[0][1], matrix[0][2]];
    let y3 = [matrix[1][0], matrix[1][1], matrix[1][2]];
    let z3 = [matrix[2][0], matrix[2][1], matrix[2][2]];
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
            unit(pose.local_vector(world), [0., 0., 1.]).map(|value| value as f32)
        })
        .collect()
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
        let [x, y, z] = [matrix[0], matrix[1], matrix[2]];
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
        let pose = node_pose(matrix);
        let normals = normal_accessor.and_then(|accessor| {
            let raw = self.read_normals(&accessor).ok()?;
            (raw.len() == positions.len() && raw.iter().flatten().all(|value| value.is_finite()))
                .then(|| transform_normals(raw, matrix, determinant, pose))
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
            world_vertices.iter().map(|&vertex| pose.local_point(vertex)).collect(),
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
            node_pose: Some(pose),
            color: material.color,
            texture,
        });
        self.remaining_triangles -= triangles.len();
        Ok(())
    }
}
