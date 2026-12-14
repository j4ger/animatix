use peniko::Extend;
use serde_json::Value as Json;

use crate::scene::SpatialTexture;

use super::glb::{GlbDecoder, JsonExt, as_array, as_bool, as_f32, as_str, as_u32, as_usize};
use super::texture_filters;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AccessorType {
    U8,
    U16,
    U32,
    F32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AccessorDimensions {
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

pub(super) struct Accessor {
    view_offset: usize,
    pub(super) count: usize,
    stride: usize,
    pub(super) dimensions: AccessorDimensions,
    pub(super) data_type: AccessorType,
}

pub(super) struct TextureInfo {
    pub(super) index: usize,
    pub(super) tex_coord: usize,
}

pub(super) struct PrimitiveMaterial {
    pub(super) color: [f32; 3],
    pub(super) double_sided: bool,
    pub(super) texture: Option<TextureInfo>,
}

impl GlbDecoder<'_> {
    /// Validate a dense accessor and keep the metadata needed for typed reads.
    pub(super) fn accessor(&self, index: usize) -> Result<Accessor, String> {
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

    pub(super) fn read_positions(&self, accessor: &Accessor) -> Result<Vec<[f32; 3]>, String> {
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

    pub(super) fn read_indices(&self, accessor: &Accessor) -> Result<Vec<usize>, String> {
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

    pub(super) fn read_uv(&self, accessor: &Accessor) -> Result<Vec<[f32; 2]>, String> {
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

    pub(super) fn read_normals(&self, accessor: &Accessor) -> Result<Vec<[f32; 3]>, String> {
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

    pub(super) fn material(&self, index: Option<usize>) -> Result<PrimitiveMaterial, String> {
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

    pub(super) fn texture(&mut self, index: usize) -> Result<SpatialTexture, String> {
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

fn decode_texture(bytes: &[u8]) -> Result<peniko::ImageData, String> {
    #[cfg(feature = "image-decode")]
    return crate::timeline::image::load_image_from_bytes(bytes).map(|image| image.data);
    #[cfg(not(feature = "image-decode"))]
    {
        let _ = bytes;
        Err("Mesh3D textures require image decoding".into())
    }
}
